//! Source records for the stock calibration network's lateral weirs.

use super::mannings_calibration_execution::Reach;
use crate::{
    R,
    bald_eagle_p15::execution::profiles,
    invalid,
    pumps_plan::{Location, Nodes, fields},
    stock_1d_execution::{Section, columns, fixed_fields, node_header, numeric},
    value,
};

pub(super) fn lateral(
    out: &mut String,
    reach: &Reach<'_>,
    section: &Section<'_>,
    nodes: &Nodes,
) -> R<()> {
    let body = section.body;
    let (length, mode) = match value(body, "Lateral Weir Pos")? {
        "0" => (0, "2"),
        "3" => (2, "4"),
        _ => return Err(invalid("unsupported Manning calibration lateral position").into()),
    };
    let end = fields(value(body, "Lateral Weir End")?);
    let ["", "", "", storage] = end.as_slice() else {
        return Err(invalid("unsupported Manning calibration lateral destination").into());
    };
    let (has_storage, receiver) = if storage.is_empty() {
        ("F", 0)
    } else {
        ("T", nodes.named(storage, "Storage Area")?)
    };
    let anchor = fields(value(body, "Lateral Weir HW RS Station")?);
    let [first, start_distance] = anchor.as_slice() else {
        return Err(invalid("invalid Manning calibration lateral headwater tie").into());
    };
    let own = reach
        .nodes
        .iter()
        .position(|item| item.kind == "6" && item.section.station == section.station)
        .ok_or_else(|| invalid("unresolved Manning calibration lateral weir"))?;
    let head = reach.nodes[..own]
        .iter()
        .rposition(|node| node.kind == "1")
        .ok_or_else(|| invalid("missing Manning calibration lateral headwater station"))?;
    if !reach.nodes[..own]
        .iter()
        .any(|node| node.kind == "1" && node.section.station == *first)
    {
        return Err(invalid("unresolved Manning calibration authored lateral tie").into());
    }
    let profile_count = value(body, "Lateral Weir SE")?.parse::<usize>()?;
    let profile = fixed_fields(body, "Lateral Weir SE", profile_count * 2, 10, 8)?;
    if profile_count < 2 {
        return Err(invalid("short Manning calibration lateral weir crest").into());
    }
    let terminus = profile[profile.len() - 2].parse::<f32>()?;
    let mut distance = start_distance.parse::<f32>()?;
    let mut cover = Vec::new();
    for node in reach.nodes[head..].iter().filter(|node| node.kind == "1") {
        let id = nodes.lookup(
            Location {
                river: reach.key[0],
                reach: reach.key[1],
                station: node.section.station,
            },
            "Cross Section",
        )?;
        cover.extend([id.to_string(), profiles::number(distance)]);
        if distance >= terminus {
            break;
        }
        distance += node.section.lengths[length].parse::<f32>()?;
    }
    if cover.len() < 4 {
        return Err(invalid("missing Manning calibration lateral cover stations").into());
    }
    if value(body, "Lateral Weir WSCriteria")? != "-1"
        || value(body, "Lateral Weir Type")? != "0"
        || value(body, "Lateral Weir Flap Gates")? != "0"
        || value(body, "Lateral Weir TW Multiple XS")? != "0"
        || fields(value(body, "Lateral Weir Hagers EQN")?).first() != Some(&"0")
    {
        return Err(invalid("unsupported Manning calibration lateral hydraulics").into());
    }
    let mut header = String::new();
    node_header(&mut header, 6, reach.key[1], section, None)?;
    if let Ok(name) = value(body, "Node Name") {
        if !name.is_ascii() || name.len() > 16 {
            return Err(invalid("invalid Manning calibration lateral node name").into());
        }
        header.replace_range(64..80, &format!("{name:<16}"));
    }
    out.push_str(&header);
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
    columns(
        out,
        &[
            "2",
            &profile_count.to_string(),
            "T",
            mode,
            numeric(value(body, "Lateral Weir Distance")?),
            "F",
            "0",
            "F",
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
            has_storage,
            &receiver.to_string(),
            "F",
            "0",
            "F",
            "F",
            "F",
            "0",
            "0",
            "T",
            &(cover.len() / 2).to_string(),
            "0",
            "F",
        ],
    )?;
    for row in cover.chunks(10) {
        columns(out, &row.iter().map(String::as_str).collect::<Vec<_>>())?;
    }
    for row in profile.chunks(10) {
        columns(out, row)?;
    }
    out.push_str(" 3.4E+38\nSection - Gate Data\n");
    Ok(())
}

pub(super) fn inline(
    out: &mut String,
    reach: &Reach<'_>,
    section: &Section<'_>,
    upstream: &Section<'_>,
    properties: &str,
    full_opening: bool,
) -> R<()> {
    let body = section.body;
    let mut rows = body.lines();
    if value(body, "IW Pilot Flow")? != "0"
        || value(body, "Inline Weir Flap Gates")? != "0"
        || !rows.any(|row| row.starts_with("IW Dist,WD,Coef,Skew,"))
    {
        return Err(invalid("unsupported Manning calibration inline structure").into());
    }
    let weir = fields(rows.next().unwrap_or_default());
    let [
        distance,
        width,
        rate,
        "0",
        submergence,
        "",
        "0",
        "",
        "",
        "0",
        "0",
        "",
    ] = weir.as_slice()
    else {
        return Err(invalid("unexpected Manning calibration inline weir parameters").into());
    };
    let gate_groups = body
        .lines()
        .filter(|row| row.starts_with("IW Gate Name Wd,"))
        .count();
    if gate_groups == 0 {
        return Err(invalid("missing Manning calibration inline gate groups").into());
    }
    node_header(out, 5, reach.key[1], section, None)?;
    columns(
        out,
        &[
            "F",
            numeric(rate),
            numeric(submergence),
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
            &gate_groups.to_string(),
            numeric(distance),
            numeric(width),
            &profiles::number(downstream),
            "F",
            "0",
            "F",
            "F",
            "F",
            "F",
            "F",
        ],
    )?;
    out.push_str("Section - Gate Data\n");
    while rows.any(|row| row.starts_with("IW Gate Name Wd,")) {
        let gate = fields(
            rows.next()
                .ok_or_else(|| invalid("missing Manning calibration inline gate"))?,
        );
        let [
            name,
            width,
            height,
            invert,
            "",
            "0",
            "1",
            "0.5",
            "3",
            weir,
            "0",
            "",
            "",
            "1",
            "0",
            orifice,
            "0",
            "",
            "",
            "0",
            "0",
            "0",
            "0",
        ] = gate.as_slice()
        else {
            return Err(invalid("unsupported Manning calibration inline gate parameters").into());
        };
        if !name.is_ascii() || name.is_empty() || name.len() > 12 {
            return Err(invalid("invalid Manning calibration inline gate name").into());
        }
        let center = rows
            .next()
            .ok_or_else(|| invalid("missing Manning calibration gate center"))?
            .trim();
        let _ = center.parse::<f32>()?;
        let definition = rows
            .next()
            .and_then(|row| row.strip_prefix("IW Gate Opening="))
            .ok_or_else(|| invalid("missing Manning calibration gate opening record"))?;
        if fields(definition).as_slice() != ["1", "Opening #1", "0"] {
            return Err(invalid("unsupported Manning calibration gate opening binding").into());
        }
        use std::fmt::Write;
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
            &["0", "", "0", "0", "0", numeric(weir), "", "F", "T", "T"],
        )?;
        columns(out, &["F", "F", "F", "1", ""])?;
        out.push_str("Section - Gate Opening Data\n");
        if full_opening {
            columns(out, &["1", numeric(height)])?;
        } else {
            columns(out, &["1"])?;
        }
        out.push_str("Section - Gate Centerline Data\n");
        columns(out, &["1"])?;
        columns(out, &[center])?;
    }
    let crest_size = value(body, "#Inline Weir SE")?.parse::<usize>()?;
    let crest = profiles::points(&fixed_fields(
        body,
        "#Inline Weir SE",
        crest_size * 2,
        10,
        8,
    )?)?;
    let ground = profiles::terrain(upstream.body)?;
    let mut effective = profiles::through_crest(&ground, &crest)?;
    // HEC-RAS writes both sides of a vertical crest end inside the ground profile.
    for (edge, downstream) in [(crest[0], false), (crest[crest.len() - 1], true)] {
        if edge.station > ground[0].station
            && edge.station < ground[ground.len() - 1].station
            && let Some(elevation) = profiles::height(&ground, edge.station)
                .filter(|elevation| *elevation < edge.elevation)
        {
            let insertion = effective.partition_point(|point| {
                point.station < edge.station || (downstream && point.station == edge.station)
            });
            effective.insert(
                insertion,
                profiles::Point {
                    station: edge.station,
                    elevation,
                },
            );
        }
    }
    effective.dedup();
    out.push_str("       1       F\n");
    profiles::profile(out, &effective)?;
    out.push_str(properties);
    Ok(())
}
