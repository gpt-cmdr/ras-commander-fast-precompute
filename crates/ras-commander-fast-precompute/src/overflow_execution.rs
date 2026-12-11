//! Execution records for the stock Overflow broad-crested inline gate plans.

use crate::{
    R, invalid,
    junction_execution::{intersection, polylines, table_attributes},
    source::ProjectSources,
    stock_1d::BANNER,
    stock_1d_execution::{Section, columns, cross_section, fixed_fields, node_header, numeric},
    value,
};
use hdf5_reader::Hdf5File;
use std::{fmt::Write, fs};

fn fields<const N: usize>(record: &str) -> R<[&str; N]> {
    record
        .split(',')
        .map(str::trim)
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| invalid(&format!("unexpected Overflow execution record: {record}")).into())
}

fn points(body: &str, key: &str, pairs_per_row: usize) -> R<Vec<[f32; 2]>> {
    let count: usize = value(body, key)?.parse()?;
    fixed_fields(body, key, count * 2, pairs_per_row * 2, 8)?
        .chunks_exact(2)
        .map(|p| Ok([p[0].parse()?, p[1].parse()?]))
        .collect()
}

fn coefficient_flag(flag: &str) -> R<&'static str> {
    match flag {
        "0" => Ok("F"),
        "-1" => Ok("T"),
        _ => Err(invalid("unsupported Overflow coefficient flag").into()),
    }
}

// Native intersects the horizontal crest with each outer terrain segment in f32.
fn crest_intersection(outer: [f32; 2], inner: [f32; 2], crest: [f32; 2]) -> R<[f32; 2]> {
    if crest[0] != outer[0] || !(inner[1] < crest[1] && crest[1] < outer[1]) {
        return Err(invalid("unsupported Overflow crest intersection").into());
    }
    let station = (crest[1] - outer[1]) * (inner[0] - outer[0]) / (inner[1] - outer[1]) + outer[0];
    Ok([format!("{station:.6}").parse()?, crest[1]])
}

pub(crate) enum GateOpening<'a> {
    Unspecified,
    Full,
    RuleInitial(&'a str),
}

pub(crate) fn write_inline(
    out: &mut String,
    reach: &str,
    section: &Section<'_>,
    upstream: &Section<'_>,
    approach_properties: &str,
    opening: GateOpening<'_>,
) -> R<usize> {
    const WEIR_HEADER: &str = "IW Dist,WD,Coef,Skew,MaxSub,Min_El,Is_Ogee,SpillHt,DesHd";
    const GATE_HEADER: &str =
        "IW Gate Name Wd,H,Inv,GCoef,Exp_T,Exp_O,Exp_H,Type,WCoef,Is_Ogee,SpillHt,DesHd,#Openings";
    let body = section.body;
    let mut lines = body.lines();
    if !lines.any(|line| line == WEIR_HEADER) {
        return Err(invalid("missing Overflow inline weir parameters").into());
    }
    let [
        distance,
        width,
        coefficient,
        "0",
        max_submergence,
        "",
        "0",
        "",
        "",
        "0",
        "0",
        "",
    ] = fields(lines.next().unwrap_or_default())?
    else {
        return Err(invalid("expected a broad-crested unskewed Overflow weir").into());
    };
    if lines.next() != Some(GATE_HEADER) || value(body, "IW Pilot Flow")? != "0" {
        return Err(invalid("expected one Overflow gate group and zero pilot flow").into());
    }
    let [
        name,
        gate_width,
        height,
        invert,
        sluice,
        "0",
        "1",
        "0.5",
        method,
        weir_coefficient,
        "0",
        design_height,
        "",
        openings,
        preload,
        orifice,
        "0",
        "",
        "",
        reference,
        rehbock,
        kindsvater,
        kc_method,
    ] = fields(lines.next().unwrap_or_default())?
    else {
        return Err(invalid("unsupported Overflow gate geometry").into());
    };
    let (structure_weir, open_air) = match (method, &opening, preload, reference) {
        ("2", GateOpening::Unspecified | GateOpening::Full, "0", "-1") if !sluice.is_empty() => {
            ("T", "F")
        }
        ("3", GateOpening::Unspecified | GateOpening::Full, "0", "-1") if sluice.is_empty() => {
            ("T", "T")
        }
        ("0", GateOpening::RuleInitial(_), "", "0") if !sluice.is_empty() => ("F", "F"),
        _ => return Err(invalid("unsupported inline gate method").into()),
    };
    let count: usize = openings.parse()?;
    if count == 0 || name.is_empty() || name.len() > 12 || !name.is_ascii() {
        return Err(invalid("invalid Overflow gate identity").into());
    }
    let stations = lines
        .next()
        .filter(|line| line.is_ascii() && line.len() == count * 8)
        .ok_or_else(|| invalid("invalid Overflow opening stations"))?;
    let stations = stations
        .as_bytes()
        .chunks_exact(8)
        .map(|field| Ok(std::str::from_utf8(field)?.trim()))
        .collect::<R<Vec<_>>>()?;

    node_header(out, 5, reach, section, None)?;
    columns(
        out,
        &[
            "F",
            numeric(coefficient),
            numeric(max_submergence),
            "F",
            "",
            "",
            "F",
            "F",
            "T",
            "F",
        ],
    )?;
    let downstream =
        upstream.lengths[1].parse::<f32>()? - distance.parse::<f32>()? - width.parse::<f32>()?;
    columns(
        out,
        &[
            "T",
            "1",
            numeric(distance),
            numeric(width),
            numeric(&downstream.to_string()),
            "F",
            "0",
            "F",
            "F",
            "F",
            "F",
            "F",
        ],
    )?;
    writeln!(out, "Section - Gate Data")?;
    write!(out, "{name:<16}")?;
    let [opening_first, opening_second] = if matches!(&opening, GateOpening::RuleInitial(_)) {
        [height, gate_width]
    } else {
        [gate_width, height]
    };
    columns(
        out,
        &[
            numeric(opening_first),
            numeric(opening_second),
            numeric(invert),
            numeric(orifice),
            "F",
            openings,
            "F",
            "F",
        ],
    )?;
    writeln!(out, "Section - Hydraulic Gate Computation Data")?;
    columns(
        out,
        &[
            "0",
            numeric(sluice),
            "0",
            if structure_weir == "T" { "0" } else { "1" },
            if structure_weir == "T" { "0" } else { ".5" },
            numeric(weir_coefficient),
            "",
            "F",
            structure_weir,
            open_air,
        ],
    )?;
    columns(
        out,
        &[
            structure_weir,
            coefficient_flag(kindsvater)?,
            coefficient_flag(rehbock)?,
            &(kc_method.parse::<u32>()? + 1).to_string(),
            numeric(design_height),
        ],
    )?;
    writeln!(out, "Section - Gate Opening Data")?;
    match opening {
        GateOpening::Unspecified => columns(out, &[openings])?,
        GateOpening::Full => columns(out, &[openings, numeric(height)])?,
        GateOpening::RuleInitial(value) => columns(out, &[openings, numeric(value)])?,
    }
    writeln!(out, "Section - Gate Centerline Data")?;
    columns(out, &[openings])?;
    for row in stations.chunks(10) {
        columns(out, row)?;
    }

    let crest = points(body, "#Inline Weir SE", 4)?;
    let &[left, right] = crest.as_slice() else {
        return Err(invalid("expected two authored Overflow crest points").into());
    };
    let terrain = points(upstream.body, "#Sta/Elev", 5)?;
    let &[first, second, .., penultimate, last] = terrain.as_slice() else {
        return Err(invalid("missing Overflow approach terrain").into());
    };
    let profile = [
        first,
        crest_intersection(first, second, left)?,
        crest_intersection(last, penultimate, right)?,
        last,
    ];
    out.push_str("       1       F\n");
    columns(out, &[&profile.len().to_string()])?;
    let coordinates = profile
        .iter()
        .flatten()
        .map(ToString::to_string)
        .collect::<Vec<_>>();
    columns(
        out,
        &coordinates.iter().map(|s| numeric(s)).collect::<Vec<_>>(),
    )?;
    out.push_str(approach_properties);

    // Native reserves capacity for all approach and crest points before clipping.
    Ok(terrain.len() + crest.len())
}

pub(crate) fn compile(sources: &ProjectSources) -> R<Vec<u8>> {
    let geometry = fs::read_to_string(&sources.geometry)?;
    let plan = fs::read_to_string(&sources.plan)?;
    let flow = fs::read_to_string(&sources.unsteady)?;
    let tabulate_full_opening = !flow
        .lines()
        .any(|line| line.starts_with("Elev Controlled Gate="));
    let [river, reach] = fields(value(&geometry, "River Reach")?)?;
    let mut nodes = Vec::new();
    for block in geometry.split("\nType RM Length L Ch R =").skip(1) {
        let (header, body) = block
            .split_once('\n')
            .ok_or_else(|| invalid("missing Overflow node body"))?;
        let [kind @ ("1" | "5"), station, left, channel, right] = fields(header)? else {
            return Err(invalid("unsupported Overflow node").into());
        };
        nodes.push((
            kind,
            Section {
                station,
                lengths: [left, channel, right],
                body,
            },
        ));
    }
    if nodes.iter().filter(|(kind, _)| *kind == "5").count() != 1
        || nodes.first().is_none_or(|(kind, _)| *kind != "1")
        || nodes.last().is_none_or(|(kind, _)| *kind != "1")
    {
        return Err(invalid("expected one inline gate between Overflow cross sections").into());
    }
    let keys = nodes
        .iter()
        .filter(|(kind, _)| *kind == "1")
        .map(|(_, section)| [river, reach, section.station])
        .collect::<Vec<_>>();
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let tables = table_attributes(&file, &keys)?;
    let center = polylines(&file, "/Geometry/River Centerlines", 1)?;
    let cutlines = polylines(&file, "/Geometry/Cross Sections", keys.len())?;
    let mut body = String::new();
    let mut coefficient_rows = Vec::new();
    let mut previous_coefficients = None;
    let mut previous_section = String::new();
    let mut previous_roughness = 0;
    let mut index = 0;
    let mut roughness = 0;
    let mut elevations = 0;
    const PROPERTIES: &str = "Section - XS Manning's/Roughness Data\n";
    for (position, (kind, section)) in nodes.iter().enumerate() {
        if *kind == "5" {
            let start = previous_section
                .find(PROPERTIES)
                .ok_or_else(|| invalid("missing Overflow approach properties"))?;
            elevations += write_inline(
                &mut body,
                reach,
                section,
                &nodes[position - 1].1,
                &previous_section[start..],
                if tabulate_full_opening {
                    GateOpening::Full
                } else {
                    GateOpening::Unspecified
                },
            )?;
            roughness += previous_roughness;
            continue;
        }
        let [expansion, contraction] = fields(value(section.body, "Exp/Cntr")?)?;
        if previous_coefficients != Some([contraction, expansion]) {
            coefficient_rows.push([
                numeric(contraction).to_owned(),
                numeric(expansion).to_owned(),
                (position + 1).to_string(),
            ]);
            previous_coefficients = Some([contraction, expansion]);
        }
        previous_section.clear();
        let (n, z) = cross_section(
            &mut previous_section,
            reach,
            section,
            intersection(&cutlines[index], &center[0])?,
            tables[index],
        )?;
        previous_roughness = n;
        roughness += n;
        elevations += z;
        index += 1;
        body.push_str(&previous_section);
    }
    let short = value(&plan, "Short Identifier")?;
    if short.len() > 64 || !short.is_ascii() {
        return Err(invalid("invalid Overflow plan short identifier").into());
    }
    let count = nodes.len();
    let coefficient_count = coefficient_rows.len().to_string();
    let mut out = format!("{BANNER}\nSection - Arrays Sizes\n{short:<64}\n");
    columns(
        &mut out,
        &[
            "1",
            &coefficient_count,
            "0",
            &roughness.to_string(),
            &elevations.to_string(),
            "F",
        ],
    )?;
    columns(
        &mut out,
        &[
            &count.to_string(),
            &(count + 2).to_string(),
            "0",
            "0",
            "0",
            "0",
            "1",
            "0",
        ],
    )?;
    columns(
        &mut out,
        &["0", "1", "0", "F", "T", "0", "0", "0", "0", "0", "0", "0"],
    )?;
    columns(
        &mut out,
        &["0", "0", "F", "F", "0", "0", "0", "F", "0", "0", "F"],
    )?;
    columns(&mut out, &["0"])?;
    columns(
        &mut out,
        &[
            "1",
            &coefficient_count,
            "0",
            "F",
            "T",
            "F",
            "0",
            &count.to_string(),
            value(&plan, "Split Flow NTrial")?,
            "F",
            "F",
            "F",
            "0",
        ],
    )?;
    columns(
        &mut out,
        &[
            value(&plan, "K Sum by GR")?,
            numeric(value(&plan, "Std Step Tol")?),
            "F",
            numeric(value(&plan, "Critical Tol")?),
            value(&plan, "Num of Std Step Trials")?,
            numeric(value(&plan, "Max Error Tol")?),
            ".01",
            "T",
            value(&geometry, "Composite Channel Slope").unwrap_or("5"),
            "T",
            "F",
        ],
    )?;
    out.push_str("Section - Expansion and Contraction Coefficients\n");
    for rows in coefficient_rows.chunks(3) {
        columns(
            &mut out,
            &rows
                .iter()
                .flatten()
                .map(String::as_str)
                .collect::<Vec<_>>(),
        )?;
    }
    out.push_str("Section - Job Control\n       1       1       1       F       F       1\nSection - Junction Information\nSection - Reach Boundaries\n");
    writeln!(
        out,
        "       T       T       1{count:>8}{:8}{river:<16}       F       F",
        ""
    )?;
    out.push_str(concat!(
        "Section - Encroachment Data\nSection - Observed Water Surface Data\nSection - Roughness Change Factors\nSection - Breach Data\n",
        "Section - Storage Area Data\nSection - Storage Area Connection Data\nSection - Pump Station Data\nSection - River Reach Data\n",
    ));
    out.push_str(&body);
    Ok(out.replace('\n', "\r\n").into_bytes())
}
