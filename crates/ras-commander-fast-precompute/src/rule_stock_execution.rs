//! Finite-difference geometry records for the stock rule-controlled ogee dam.

use crate::{
    R, invalid,
    junction_execution::{intersection, polylines, table_attributes},
    pumps_plan::{fields, records},
    source::{ProjectSources, read_ras_text},
    stock_1d::BANNER,
    stock_1d_execution::{
        Section, columns, cross_section, fixed_fields, node_header, numeric, storage_areas,
    },
    three_reaches_x_sections::normalize_manning,
    value,
};
use hdf5_reader::Hdf5File;
use std::fmt::Write;

#[path = "rule_canal_execution.rs"]
mod canal;

const ROUGHNESS: &str = "Section - XS Manning's/Roughness Data\n";

fn ogee(
    out: &mut String,
    reach: &str,
    section: &Section<'_>,
    upstream: &Section<'_>,
    approach_properties: &str,
    flow: &str,
) -> R<usize> {
    let body = section.body;
    let mut rows = body.lines();
    if !rows.any(|row| row.starts_with("IW Dist,WD,Coef,Skew,")) {
        return Err(invalid("missing stock rule ogee weir data").into());
    }
    let weir = fields(rows.next().unwrap_or_default());
    let [
        distance,
        width,
        coefficient,
        "0",
        submergence,
        "",
        "-1",
        _,
        des_head,
        _,
        _,
        "",
    ] = weir.as_slice()
    else {
        return Err(invalid("unsupported stock rule ogee weir layout").into());
    };
    let gates = rows
        .filter(|row| !row.trim().is_empty())
        .collect::<Vec<_>>();
    if gates.len() < 3
        || gates.len() % 3 != 0
        || gates
            .chunks_exact(3)
            .any(|rows| !rows[0].starts_with("IW Gate Name Wd,"))
    {
        return Err(invalid("invalid stock rule ogee gate groups").into());
    }
    if value(body, "IW Pilot Flow")? != "0" {
        return Err(invalid("nonzero stock rule pilot flow").into());
    }
    node_header(out, 5, reach, section, None)?;
    columns(
        out,
        &[
            "T",
            numeric(coefficient),
            numeric(submergence),
            "F",
            "",
            numeric(des_head),
            "F",
            "F",
            "F",
            "F",
        ],
    )?;
    let remainder =
        upstream.lengths[1].parse::<f32>()? - distance.parse::<f32>()? - width.parse::<f32>()?;
    columns(
        out,
        &[
            "T",
            &(gates.len() / 3).to_string(),
            numeric(distance),
            numeric(width),
            numeric(&remainder.to_string()),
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
    for rows in gates.chunks_exact(3) {
        ogee_gate(out, rows[1], rows[2], flow)?;
    }
    let count = value(body, "#Inline Weir SE")?.parse::<usize>()?;
    let crest = fixed_fields(body, "#Inline Weir SE", count * 2, 8, 8)?;
    let approach_count = value(upstream.body, "#Sta/Elev")?.parse::<usize>()?;
    let approach = fixed_fields(upstream.body, "#Sta/Elev", approach_count * 2, 10, 8)?;
    let profile = trim_crest(&crest, &approach)?;
    out.push_str("       1       F\n");
    columns(out, &[&profile.len().to_string()])?;
    for row in profile.chunks(5) {
        let packed = row
            .iter()
            .flatten()
            .map(|value| significant(*value))
            .collect::<Vec<_>>();
        columns(out, &packed.iter().map(String::as_str).collect::<Vec<_>>())?;
    }
    out.push_str(approach_properties);
    Ok(approach_count + count)
}

fn ogee_gate(out: &mut String, data: &str, centers: &str, flow: &str) -> R<()> {
    let gate = fields(data);
    let [
        name,
        width_gate,
        height,
        invert,
        sluice,
        "0",
        "1",
        "0.5",
        method @ ("0" | "3"),
        gate_weir,
        "-1",
        crest_el,
        gate_head,
        openings,
        initial,
        orifice,
        "0",
        _,
        "",
        "0",
        "0",
        "0",
        "0",
    ] = gate.as_slice()
    else {
        return Err(invalid("unsupported stock rule ogee gate layout").into());
    };
    let count = openings.parse::<usize>()?;
    if centers.len() != count * 8 || !centers.is_ascii() || name.is_empty() || name.len() > 12 {
        return Err(invalid("invalid stock rule ogee gate centerlines or name").into());
    }
    let gate_data = records(flow, "Rule Gate Data")
        .map(fields)
        .find(|terms| terms.first() == Some(name))
        .ok_or_else(|| invalid("missing stock rule ogee gate initial opening"))?;
    let [_, _, _, setting, _, _] = gate_data.as_slice() else {
        return Err(invalid("invalid stock rule ogee gate initial opening").into());
    };
    write!(out, "{name:<16}")?;
    columns(
        out,
        &[
            numeric(height),
            numeric(width_gate),
            numeric(invert),
            numeric(orifice),
            "F",
            openings,
            "F",
            "F",
        ],
    )?;
    out.push_str("Section - Hydraulic Gate Computation Data\n");
    let (secondary, energy_exponent, opening_exponent, submergence, opening) = if *method == "3" {
        ("0", "0", "0", "T", setting)
    } else {
        (*initial, "1", ".5", "F", height)
    };
    columns(
        out,
        &[
            numeric(secondary),
            numeric(sluice),
            "0",
            energy_exponent,
            opening_exponent,
            numeric(gate_weir),
            numeric(gate_head),
            "T",
            submergence,
            submergence,
        ],
    )?;
    columns(out, &["F", "F", "F", "1", numeric(crest_el)])?;
    out.push_str("Section - Gate Opening Data\n");
    columns(out, &[openings, numeric(opening)])?;
    out.push_str("Section - Gate Centerline Data\n");
    columns(out, &[openings])?;
    let centers = centers
        .as_bytes()
        .chunks_exact(8)
        .map(|field| std::str::from_utf8(field).map(str::trim))
        .collect::<Result<Vec<_>, _>>()?;
    for row in centers.chunks(10) {
        columns(out, row)?;
    }
    Ok(())
}

fn significant(value: f32) -> String {
    let places = if value == 0.0 {
        0
    } else {
        (6 - f64::from(value).abs().log10().floor() as i32).max(0) as usize
    };
    let text = format!("{value:.places$}");
    let compact = if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.')
    } else {
        &text
    };
    numeric(compact).to_owned()
}

fn trim_crest(crest: &[&str], approach: &[&str]) -> R<Vec<[f32; 2]>> {
    fn points(fields: &[&str]) -> R<Vec<[f32; 2]>> {
        let points = fields
            .chunks_exact(2)
            .map(|row| Ok([row[0].parse::<f32>()?, row[1].parse::<f32>()?]))
            .collect::<R<Vec<_>>>()?;
        if points.len() < 2
            || points.iter().flatten().any(|v| !v.is_finite())
            || points.windows(2).any(|row| row[0][0] >= row[1][0])
        {
            return Err(invalid("invalid stock rule crest profile").into());
        }
        Ok(points)
    }
    fn at(points: &[[f32; 2]], x: f32) -> (f32, f32) {
        let index = points
            .partition_point(|point| point[0] <= x)
            .saturating_sub(1)
            .min(points.len() - 2);
        let [a, b] = [points[index], points[index + 1]];
        let slope = (b[1] - a[1]) / (b[0] - a[0]);
        (
            if x == b[0] {
                b[1]
            } else {
                a[1] + slope * (x - a[0])
            },
            slope,
        )
    }
    let crest = points(crest)?;
    let approach = points(approach)?;
    let begin = approach[0][0];
    let end = approach[approach.len() - 1][0];
    if begin < crest[0][0] || end > crest[crest.len() - 1][0] {
        return Err(invalid("stock rule crest does not span the approach profile").into());
    }
    let mut knots = crest
        .iter()
        .chain(&approach)
        .map(|p| p[0])
        .filter(|x| begin <= *x && *x <= end)
        .collect::<Vec<_>>();
    knots.sort_by(f32::total_cmp);
    knots.dedup();
    let mut merged = Vec::new();
    for (index, &x) in knots.iter().enumerate() {
        let (c, cslope) = at(&crest, x);
        let (a, aslope) = at(&approach, x);
        if index == 0
            || index + 1 == knots.len()
            || (c >= a && crest.iter().any(|point| point[0] == x))
            || (a >= c && approach.iter().any(|point| point[0] == x))
        {
            merged.push([x, c.max(a)]);
        }
        if let Some(&next) = knots.get(index + 1) {
            let diff = c - a;
            let next_diff = at(&crest, next).0 - at(&approach, next).0;
            if (diff < 0.0 && next_diff > 0.0) || (diff > 0.0 && next_diff < 0.0) {
                let offset = diff / (aslope - cslope);
                merged.push([x + offset, a + aslope * offset]);
            }
        }
    }
    Ok(merged)
}

fn lateral(
    out: &mut String,
    reach: &str,
    prior: &Section<'_>,
    section: &Section<'_>,
    upstream: usize,
    downstream: usize,
) -> R<()> {
    let body = section.body;
    if value(body, "Lateral Weir Pos")? != "2"
        || value(body, "Lateral Weir Type")? != "0"
        || value(body, "Lateral Weir WSCriteria")? != "-1"
        || value(body, "Lateral Weir Flap Gates")? != "0"
        || !fields(value(body, "Lateral Weir End")?)
            .iter()
            .all(|value| value.is_empty())
    {
        return Err(invalid("unqualified stock rule lateral diversion form").into());
    }
    node_header(out, 6, reach, section, None)?;
    columns(
        out,
        &[
            "F",
            numeric(value(body, "Lateral Weir Coef")?),
            ".98",
            "F",
            "",
            "",
            "F",
            "F",
            "T",
            "F",
        ],
    )?;
    let profile = value(body, "Lateral Weir SE")?.parse::<usize>()?;
    columns(
        out,
        &[
            "2",
            "2",
            "T",
            "3",
            "0",
            "F",
            "0",
            "T",
            ".02",
            "F",
            "F",
            "F",
            "F",
            "",
            "",
            numeric(value(body, "Lateral Weir WD")?),
            "",
            "F",
            "F",
            "0",
        ],
    )?;
    columns(
        out,
        &[
            "F",
            "0",
            "F",
            "0",
            "F",
            "F",
            "F",
            "0",
            "0",
            "T",
            &profile.to_string(),
            "0",
            "F",
        ],
    )?;
    columns(out, &["0"])?;
    columns(
        out,
        &[
            &upstream.to_string(),
            numeric(value(body, "Lateral Weir Distance")?),
            &downstream.to_string(),
            numeric(prior.lengths[1]),
        ],
    )?;
    let crest = fixed_fields(body, "Lateral Weir SE", profile * 2, 10, 8)?;
    for row in crest.chunks(10) {
        columns(out, row)?;
    }
    out.push_str(" 3.4E+38\nSection - Gate Data\n");
    Ok(())
}

fn storage_outline(body: &str) -> R<String> {
    const FIELD: &str = "Storage Area Surface Line";
    let count = value(body, FIELD)?.parse::<usize>()?;
    let points = fixed_fields(body, FIELD, count * 3, 3, 16)?;
    let first = points
        .first_chunk::<3>()
        .ok_or_else(|| invalid("empty stock rule storage outline"))?;
    let mut points = points.chunks_exact(3).collect::<Vec<_>>();
    if points.last().is_none_or(|point| point[..2] != first[..2]) {
        points.push(first);
    }
    let (prefix, old) = body
        .split_once("Storage Area Surface Line=")
        .ok_or_else(|| invalid("missing stock rule storage outline"))?;
    let mut normalized = format!("{prefix}{FIELD}= {} \n", points.len());
    for row in points {
        writeln!(normalized, "{:>16}{:>16}{:>16}", row[0], row[1], row[2])?;
    }
    for line in old.split_inclusive('\n').skip(count + 1) {
        normalized.push_str(line);
    }
    Ok(normalized)
}

fn storage_connection(
    out: &mut String,
    connection: Option<&str>,
    areas: &[(&str, &str)],
) -> R<usize> {
    out.push_str("Section - Storage Area Connection Data\n");
    let Some(connection) = connection else {
        return Ok(0);
    };
    let (header, body) = connection
        .split_once('\n')
        .ok_or_else(|| invalid("missing stock rule storage connection details"))?;
    let name = fields(header)[0];
    if name.is_empty()
        || name.len() > 16
        || value(body, "Conn Routing Type")? != "2"
        || value(body, "Conn Weir Is Ogee")? != "0"
        || value(body, "Conn Use RC Family")? != "True"
    {
        return Err(invalid("unsupported stock rule storage connection").into());
    }
    let mut ids = Vec::new();
    for key in ["Connection Up SA", "Connection Dn SA"] {
        let target = value(body, key)?;
        let id = areas
            .iter()
            .position(|(name, _)| *name == target)
            .ok_or_else(|| invalid("missing stock rule storage connection endpoint"))?;
        ids.push((id + 1).to_string());
    }
    writeln!(out, "Conn  10{:56}{name:<16}", "")?;
    columns(out, &[&ids[0], &ids[1]])?;
    columns(
        out,
        &[
            "F",
            numeric(value(body, "Conn Weir Coef")?),
            ".98",
            "F",
            "",
            "",
            "F",
            "F",
            "T",
            "F",
        ],
    )?;
    columns(
        out,
        &[
            "T",
            "1",
            "0",
            numeric(value(body, "Conn Weir WD")?),
            "0",
            "F",
            "0",
            "F",
            "F",
            "F",
            "F",
            "F",
        ],
    )?;
    let mut rows = body.lines();
    if !rows.any(|row| row.starts_with("Conn Gate Name Wd,")) {
        return Err(invalid("missing stock rule storage connection gate").into());
    }
    let record = fields(rows.next().unwrap_or_default());
    let [
        name,
        width,
        height,
        invert,
        sluice,
        "0",
        "1",
        "0.5",
        "0",
        crest_coef,
        "0",
        "",
        "",
        "1",
        "",
        orifice,
        "0",
        "",
        "",
        "0",
        "0",
        "0",
        "0",
    ] = record.as_slice()
    else {
        return Err(invalid("unsupported stock rule storage connection gate").into());
    };
    out.push_str("Section - Gate Data\n");
    write!(out, "{name:<16}")?;
    columns(
        out,
        &[
            numeric(height),
            numeric(width),
            numeric(invert),
            numeric(orifice),
            "F",
            "1",
            "F",
            "F",
        ],
    )?;
    out.push_str("Section - Hydraulic Gate Computation Data\n");
    columns(
        out,
        &[
            "0",
            numeric(sluice),
            "0",
            "1",
            ".5",
            numeric(crest_coef),
            "",
            "F",
            "F",
            "F",
        ],
    )?;
    columns(out, &["F", "F", "F", "1", ""])?;
    out.push_str("Section - Gate Opening Data\n");
    columns(out, &["1", numeric(height)])?;
    out.push_str("Section - Gate Centerline Data\n");
    columns(out, &["1"])?;
    let center = rows.next().unwrap_or_default().trim();
    let _ = center.parse::<f32>()?;
    columns(out, &[numeric(center)])?;
    let count = value(body, "Conn Weir SE")?.parse::<usize>()?;
    let crest = fixed_fields(body, "Conn Weir SE", count * 2, 10, 8)?;
    out.push_str("       1       F\n");
    columns(out, &[&count.to_string()])?;
    for row in crest.chunks(10) {
        columns(out, row)?;
    }
    out.push_str(ROUGHNESS);
    columns(out, &["0", "F", "F", "0"])?;
    columns(
        out,
        &[
            "", "", "", "", "F", "F", "", "", "F", "F", ".1", ".3", "", "",
        ],
    )?;
    columns(out, &["0", "0", "F"])?;
    columns(out, &["0", "F"])?;
    columns(out, &["", "", "0"])?;
    Ok(count)
}

pub(crate) fn compile(sources: &ProjectSources) -> R<Vec<u8>> {
    let geometry = read_ras_text(&sources.geometry)?;
    let flow = read_ras_text(&sources.unsteady)?;
    let plan = read_ras_text(&sources.plan)?;
    if sources
        .project
        .file_stem()
        .is_some_and(|name| name == "Canal")
    {
        return canal::compile(sources, &geometry, &plan);
    }
    let (network, connection) = geometry
        .split_once("\nConnection=")
        .map_or((geometry.as_str(), None), |(network, connection)| {
            (network, Some(connection))
        });
    let mut areas = network.split("\nStorage Area=");
    let network = areas
        .next()
        .ok_or_else(|| invalid("missing stock rule reach"))?;
    let areas = areas
        .map(|storage| {
            let (header, body) = storage
                .split_once('\n')
                .ok_or_else(|| invalid("missing stock rule storage details"))?;
            let name = fields(header)[0];
            Ok((name, storage_outline(body)?))
        })
        .collect::<R<Vec<_>>>()?;
    let areas = areas
        .iter()
        .map(|(name, area)| (*name, area.as_str()))
        .collect::<Vec<_>>();
    if areas.len() != usize::from(connection.is_some()) * 2 {
        return Err(invalid("unsupported stock rule storage topology").into());
    }
    let reach_id = fields(value(&geometry, "River Reach")?);
    let [river, reach] = reach_id.as_slice() else {
        return Err(invalid("stock rule execution requires one reach").into());
    };
    let mut nodes = Vec::new();
    for block in network.split("\nType RM Length L Ch R =").skip(1) {
        let (record, body) = block
            .split_once('\n')
            .ok_or_else(|| invalid("missing stock rule node body"))?;
        let parts = fields(record);
        let [kind @ ("1" | "5" | "6"), station, left, channel, right] = parts.as_slice() else {
            return Err(invalid("unsupported stock rule node type").into());
        };
        nodes.push((
            *kind,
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
        return Err(invalid("stock rule execution requires one internal inline structure").into());
    }
    let keys = nodes
        .iter()
        .filter(|(kind, _)| *kind == "1")
        .map(|(_, section)| [*river, *reach, section.station])
        .collect::<Vec<_>>();
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let tables = table_attributes(&file, &keys)?;
    let center = polylines(&file, "/Geometry/River Centerlines", 1)?;
    let cutlines = polylines(&file, "/Geometry/Cross Sections", keys.len())?;
    let mut body = String::new();
    let mut coefficients = Vec::new();
    let mut previous_coefficients = None;
    let mut previous_section = String::new();
    let mut previous_roughness = 0;
    let mut index = 0;
    let mut roughness = 0;
    let mut storage = String::new();
    storage_areas(&mut storage, &areas)?;
    let storage_crest = storage_connection(&mut storage, connection, &areas)?;
    let connected = usize::from(connection.is_some());
    let first = areas.len() + connected + 1;
    let mut elevations = areas.len() + storage_crest;
    roughness += areas.len() + 3 * connected;
    for (position, (kind, section)) in nodes.iter().enumerate() {
        if *kind == "6" {
            lateral(
                &mut body,
                reach,
                &nodes[position - 1].1,
                section,
                first + position - 1,
                first + position + 1,
            )?;
            continue;
        }
        if *kind == "5" {
            let start = previous_section
                .find(ROUGHNESS)
                .ok_or_else(|| invalid("missing stock rule approach properties"))?;
            elevations += ogee(
                &mut body,
                reach,
                section,
                &nodes[position - 1].1,
                &previous_section[start..],
                &flow,
            )?;
            roughness += previous_roughness;
            continue;
        }
        let terms = fields(value(section.body, "Exp/Cntr")?);
        let [expansion, contraction] = terms.as_slice() else {
            return Err(invalid("invalid stock rule expansion coefficients").into());
        };
        if previous_coefficients != Some([*contraction, *expansion]) {
            coefficients.extend([
                numeric(contraction).to_owned(),
                numeric(expansion).to_owned(),
                (position + first).to_string(),
            ]);
            previous_coefficients = Some([*contraction, *expansion]);
        }
        previous_section.clear();
        let normalized = normalize_manning(section.body)?;
        let normalized = Section {
            body: &normalized,
            ..*section
        };
        let (_, count) = cross_section(
            &mut previous_section,
            reach,
            &normalized,
            intersection(&cutlines[index], &center[0])?,
            tables[index],
        )?;
        previous_roughness = fields(value(section.body, "#Mann")?)[0].parse::<usize>()?;
        roughness += previous_roughness;
        elevations += count;
        index += 1;
        body.push_str(&previous_section);
    }
    let count = nodes.len() + first - 1;
    let coefficient_count = (coefficients.len() / 3).to_string();
    let mut out = format!(
        "{BANNER}\nSection - Arrays Sizes\n{:<64}\n",
        value(&plan, "Short Identifier")?
    );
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
    let connections = connected.to_string();
    let storage_count = areas.len().to_string();
    let lateral_count = nodes.iter().filter(|(kind, _)| *kind == "6").count();
    let laterals = lateral_count.to_string();
    let gate_groups = geometry
        .lines()
        .filter(|line| line.starts_with("IW Gate Name Wd,"))
        .count();
    let gates = (gate_groups + connected).to_string();
    let inline_and_connection = (1 + connected).to_string();
    columns(
        &mut out,
        &[
            &count.to_string(),
            &(count + 2 + areas.len() + lateral_count).to_string(),
            "0",
            &connections,
            "0",
            "0",
            &gates,
            "0",
        ],
    )?;
    columns(
        &mut out,
        &[
            "0",
            &inline_and_connection,
            "0",
            "F",
            "T",
            &laterals,
            "0",
            "0",
            &storage_count,
            "0",
            "0",
            "0",
        ],
    )?;
    columns(
        &mut out,
        &[
            &connections,
            "0",
            "F",
            "F",
            "0",
            "0",
            "0",
            "F",
            "0",
            "0",
            "F",
        ],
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
    for row in coefficients.chunks(9) {
        columns(
            &mut out,
            &row.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    out.push_str("Section - Job Control\n       1       1       1       F       F       1\nSection - Junction Information\nSection - Reach Boundaries\n");
    writeln!(
        out,
        "       T       T{first:>8}{count:>8}{:8}{river:<16}       F       F",
        ""
    )?;
    out.push_str(concat!(
        "Section - Encroachment Data\nSection - Observed Water Surface Data\nSection - Roughness Change Factors\nSection - Breach Data\n",
    ));
    out.push_str(&storage);
    out.push_str("Section - Pump Station Data\nSection - River Reach Data\n");
    out.push_str(&body);
    Ok(out.replace('\n', "\r\n").into_bytes())
}
