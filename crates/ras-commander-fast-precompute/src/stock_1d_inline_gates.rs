//! Source-derived gate sections for stock Inline_3Gates, HEC-RAS 7.0.2.

use std::{fmt::Write, io};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn positional(output: &mut String, fields: &[&str]) -> Result<()> {
    for field in fields {
        if field.len() > 8 || !field.is_ascii() {
            return Err(invalid("invalid eight-column gate record").into());
        }
        write!(output, "{field:>8}")?;
    }
    output.push_str("\r\n");
    Ok(())
}

fn fixed_numbers(line: &str) -> Result<Vec<&str>> {
    line.trim_end_matches('\r')
        .as_bytes()
        .chunks(8)
        .map(|field| {
            let value = std::str::from_utf8(field)?.trim();
            if !value.parse::<f32>().is_ok_and(f32::is_finite) {
                return Err(
                    invalid(&format!("invalid gate ordinate {value:?} in line {line:?}")).into(),
                );
            }
            Ok(value)
        })
        .collect()
}

fn legacy_numeric(field: &str) -> &str {
    let without_zero = field.strip_prefix('0').unwrap_or(field);
    if without_zero.starts_with('.') {
        without_zero
    } else {
        field
    }
}

fn record<'a>(text: &'a str, key: &str) -> Result<&'a str> {
    text.lines()
        .find_map(|line| {
            let (name, value) = line.split_once('=')?;
            (name.trim() == key).then_some(value.trim())
        })
        .ok_or_else(|| invalid(key).into())
}

fn csv(line: &str) -> Vec<&str> {
    line.split(',').map(str::trim).collect()
}

const GATE_HEADER: &str =
    "IW Gate Name Wd,H,Inv,GCoef,Exp_T,Exp_O,Exp_H,Type,WCoef,Is_Ogee,SpillHt,DesHd,#Openings";

pub(crate) struct InlineGateSections {
    pub(crate) boundary: String,
    pub(crate) execution: String,
}

/// Render complete gate sections for the supported stock structure using authored
/// geometry and inline openings. The caller supplies hours in the simulation window.
pub(crate) fn compile(
    geometry: &str,
    flow: &str,
    duration_hours: usize,
) -> Result<InlineGateSections> {
    let (river, reach) = record(geometry, "River Reach")?
        .split_once(',')
        .ok_or_else(|| invalid("invalid inline structure reach"))?;
    let (river, reach) = (river.trim(), reach.trim());
    let mut groups_at_structure = None;
    for (node, section) in geometry
        .split("\nType RM Length L Ch R =")
        .skip(1)
        .enumerate()
    {
        let Some((header, body)) = section.split_once('\n') else {
            continue;
        };
        let location = csv(header);
        if let ["5", station, "", "", ""] = location.as_slice() {
            if groups_at_structure
                .replace((node + 1, *station, body))
                .is_some()
            {
                return Err(invalid("expected a single gated inline structure").into());
            }
        }
    }
    let (node, station, section) =
        groups_at_structure.ok_or_else(|| invalid("missing inline gated structure"))?;
    if [(river, 16), (reach, 16), (station, 8)]
        .iter()
        .any(|(field, width)| !field.is_ascii() || field.len() > *width)
    {
        return Err(invalid("inline gate location exceeds legacy width").into());
    }

    let mut geometry_gates = Vec::new();
    let mut execution = String::from("Section - Gate Data\r\n");
    for group in section.split(GATE_HEADER).skip(1) {
        let mut lines = group.lines().skip(1);
        let fields = csv(lines
            .next()
            .ok_or_else(|| invalid("missing inline gate definition"))?);
        let &[
            name,
            width,
            height,
            invert,
            coefficient,
            tail_exp,
            opening_exp,
            head_exp,
            "1",
            weir_coefficient,
            "-1",
            spill_height,
            design_head,
            openings,
            max_opening,
            tolerance,
            "0",
        ] = fields.as_slice()
        else {
            return Err(invalid("unsupported Inline_3Gates ogee gate definition").into());
        };
        if !name.is_ascii() || name.len() > 12 || geometry_gates.contains(&name) {
            return Err(invalid("invalid or duplicate inline gate name").into());
        }
        let gate_count = openings.parse::<usize>()?;
        let centerlines = fixed_numbers(
            lines
                .next()
                .ok_or_else(|| invalid("missing gate centerlines"))?,
        )?;
        if centerlines.len() != gate_count {
            return Err(invalid("inline gate centerline count mismatch").into());
        }
        write!(execution, "{name:<16}")?;
        positional(
            &mut execution,
            &[
                height,
                width,
                invert,
                legacy_numeric(tolerance),
                "F",
                openings,
                "F",
                "F",
            ],
        )?;
        execution.push_str("Section - Hydraulic Gate Computation Data\r\n");
        positional(
            &mut execution,
            &[
                height,
                legacy_numeric(coefficient),
                tail_exp,
                opening_exp,
                legacy_numeric(head_exp),
                weir_coefficient,
                design_head,
                "T",
                "F",
                "F",
            ],
        )?;
        positional(&mut execution, &["F", "F", "F", "1", spill_height])?;
        execution.push_str("Section - Gate Opening Data\r\n");
        positional(&mut execution, &[openings, max_opening])?;
        execution.push_str("Section - Gate Centerline Data\r\n");
        positional(&mut execution, &[openings])?;
        positional(&mut execution, &centerlines)?;
        geometry_gates.push(name);
    }

    let flow_section = flow
        .split("\nBoundary Location=")
        .skip(1)
        .filter_map(|block| block.split_once('\n'))
        .find_map(|(header, block)| {
            let values = csv(header);
            matches!(values.as_slice(), [r, re, s, "", "", "", tail @ ..] if *r == river && *re == reach && *s == station && tail.iter().all(|entry| entry.is_empty())).then_some(block)
        })
        .ok_or_else(|| invalid("missing inline gate opening boundary"))?;
    let flow_section = flow_section
        .strip_prefix("Gate Name=")
        .ok_or_else(|| invalid("missing first inline gate series"))?;
    let mut flow_gates = flow_section.split("\nGate Name=");
    if geometry_gates.len() != 3 {
        return Err(invalid("expected three Inline_3Gates gate groups").into());
    }
    let count = duration_hours
        .checked_add(1)
        .ok_or_else(|| invalid("gate time window overflow"))?;
    let total = count
        .checked_mul(geometry_gates.len())
        .ok_or_else(|| invalid("gate ordinate count overflow"))?;
    let mut boundary = String::from("Number of Gate Groups and Internal Boundaries with Gates\r\n");
    positional(
        &mut boundary,
        &[
            &geometry_gates.len().to_string(),
            &total.to_string(),
            "1",
            "0",
        ],
    )?;
    write!(
        boundary,
        "Time Series of Gate Opening Data for:{river:<16}{reach:<16}{station:<8}\r\n"
    )?;
    positional(
        &mut boundary,
        &[
            &node.to_string(),
            &geometry_gates.len().to_string(),
            "T",
            "F",
            "F",
        ],
    )?;
    for name in geometry_gates {
        let gate = flow_gates
            .next()
            .ok_or_else(|| invalid("missing inline gate series"))?;
        let (flow_name, settings) = gate
            .split_once('\n')
            .ok_or_else(|| invalid("incomplete inline gate series"))?;
        if flow_name.trim() != name
            || record(settings, "Gate Time Interval")? != "1HOUR"
            || record(settings, "Gate Use DSS")? != "False"
            || record(settings, "Gate Use Fixed Start Time")? != "False"
        {
            return Err(invalid("unsupported inline gate series configuration").into());
        }
        let authored_count = record(settings, "Gate Openings")?.parse::<usize>()?;
        let values = settings
            .lines()
            .skip_while(|line| !line.starts_with("Gate Openings="))
            .skip(1)
            .take(authored_count.div_ceil(10))
            .map(fixed_numbers)
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();
        if values.len() != authored_count || count > authored_count {
            return Err(
                invalid("inline gate ordinates do not span the full simulation window").into(),
            );
        }
        write!(boundary, "Gate:{name:<12}\r\n")?;
        positional(&mut boundary, &[&count.to_string()])?;
        for (row, entries) in values[..count].chunks(5).enumerate() {
            let hours = (row * 5..row * 5 + entries.len())
                .map(|hour| hour.to_string())
                .collect::<Vec<_>>();
            let fields = hours
                .iter()
                .zip(entries)
                .flat_map(|(hour, opening)| [hour.as_str(), legacy_numeric(opening)])
                .collect::<Vec<_>>();
            positional(&mut boundary, &fields)?;
        }
    }
    if flow_gates.next().is_some() {
        return Err(invalid("extra inline gate opening series").into());
    }
    Ok(InlineGateSections {
        boundary,
        execution,
    })
}

pub(crate) fn build(
    sources: &crate::source::ProjectSources,
    destination: &std::path::Path,
) -> crate::R<()> {
    use crate::{parse_dates, source::assessment, stage_publication};
    use serde_json::json;
    use sha2::{Digest, Sha256};
    use std::fs;

    if sources.project.file_name().and_then(|name| name.to_str()) != Some("Inline_3Gates.prj")
        || sources.plan_number != "01"
        || sources.geometry_number != "01"
        || !sources.english
        || sources.sediment_active
    {
        return Err(invalid("unsupported Inline_3Gates p01 gate-section profile").into());
    }
    let mut inputs = json!({});
    let mut authored = Vec::new();
    for (role, path, required_hash) in [
        ("project", &sources.project, None),
        ("plan", &sources.plan, None),
        (
            "geometry",
            &sources.geometry,
            Some("2f023c7061d8102de168e964b1e69a9b3bbd833e950fba01d817ad180404e556"),
        ),
        (
            "unsteady",
            &sources.unsteady,
            Some("cfe39af9e6d52dd9cd594609676ce48da2dc073ed3fed880c38149eb10c0819e"),
        ),
    ] {
        let text = fs::read_to_string(path)?;
        let sha256 = format!("{:x}", Sha256::digest(text.as_bytes()));
        if required_hash.is_some_and(|hash| hash != sha256) {
            return Err(invalid(&format!("unqualified Inline_3Gates p01 {role} revision")).into());
        }
        inputs[role] = json!({"path": path, "bytes": text.len(), "sha256": sha256});
        authored.push(text);
    }
    let [_, plan, geometry, flow] = authored.as_slice() else {
        return Err(invalid("missing Inline_3Gates gate-section sources").into());
    };
    let (start, end) = parse_dates(plan)?;
    let duration = (end - start).num_seconds();
    if duration < 0 || duration % 3600 != 0 {
        return Err(
            invalid("inline gate sections require an hour-aligned simulation window").into(),
        );
    }
    let sections = compile(geometry, flow, usize::try_from(duration / 3600)?)?;
    let (_lock, stage) = stage_publication(destination)?;
    let bundle = stage.path().join("bundle");
    fs::create_dir(&bundle)?;
    let mut outputs = Vec::new();
    for (name, contents) in [
        ("inline-gates-boundary.txt", sections.boundary),
        ("inline-gates-execution.txt", sections.execution),
    ] {
        let path = bundle.join(name);
        fs::write(&path, contents)?;
        let mut evidence = assessment(&path)?;
        evidence["path"] = json!(name);
        outputs.push(evidence);
    }
    for (role, path) in [
        ("project", &sources.project),
        ("plan", &sources.plan),
        ("geometry", &sources.geometry),
        ("unsteady", &sources.unsteady),
    ] {
        if assessment(path)? != inputs[role] {
            return Err(
                invalid(&format!("Inline_3Gates {role} changed during compilation")).into(),
            );
        }
    }
    fs::write(
        bundle.join("build-receipt.json"),
        serde_json::to_vec_pretty(&json!({
            "schema_version": 1,
            "profile": "inline-3gates-gate-sections-7.0.2",
            "simulation_duration_hours": duration / 3600,
            "input_manifest": {"inputs": inputs},
            "outputs": outputs,
        }))?,
    )?;
    fs::rename(bundle, destination)?;
    Ok(())
}
