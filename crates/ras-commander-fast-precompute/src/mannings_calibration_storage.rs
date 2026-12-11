//! User-volume storage areas and broad-crested connections in the stock network.

use crate::{
    R, invalid,
    pumps_plan::{Nodes, fields, records},
    stock_1d_execution::{columns, fixed_fields, numeric},
    value,
};
use std::fmt::Write;

pub(super) struct StorageCounts {
    pub(super) areas: usize,
    pub(super) connections: usize,
    pub(super) volume_points: usize,
    pub(super) crest_points: usize,
}

fn objects<'a>(text: &'a str, marker: &str) -> R<Vec<(&'a str, &'a str)>> {
    text.split(marker)
        .skip(1)
        .map(|entry| {
            let (row, body) = entry
                .split_once('\n')
                .ok_or_else(|| invalid("short Manning calibration storage record"))?;
            let row = fields(row);
            let [name, _, _] = row.as_slice() else {
                return Err(invalid("invalid Manning calibration storage object location").into());
            };
            if name.is_empty() || name.len() > 16 || !name.is_ascii() {
                return Err(invalid("invalid Manning calibration storage object name").into());
            }
            Ok((*name, body))
        })
        .collect()
}

fn storage(out: &mut String, name: &str, body: &str) -> R<usize> {
    if value(body, "Storage Area Type")? != "1" || value(body, "Storage Area Is2D")? != "0" {
        return Err(invalid("Manning calibration needs 1D volume-elevation storage areas").into());
    }
    let vertices = value(body, "Storage Area Surface Line")?.parse::<usize>()?;
    let count = value(body, "Storage Area Vol Elev")?.parse::<usize>()?;
    let curve = fixed_fields(body, "Storage Area Vol Elev", count * 2, 10, 8)?;
    let minimum = curve
        .first()
        .ok_or_else(|| invalid("missing Manning calibration storage elevation table"))?;
    let polygon = fixed_fields(body, "Storage Area Surface Line", vertices * 3, 3, 16)?;
    writeln!(out, "SA     8{:56}{name:<16}", "")?;
    columns(
        out,
        &[
            "0",
            numeric(minimum),
            &count.to_string(),
            &vertices.to_string(),
            "F",
        ],
    )?;
    for row in curve.chunks(10) {
        columns(out, row)?;
    }
    for row in polygon.chunks(15) {
        for point in row.chunks_exact(3) {
            let [x, y, _] = point else { unreachable!() };
            write!(out, "{x:>16}{y:>16}")?;
        }
        out.push('\n');
    }
    Ok(count)
}

fn connection(out: &mut String, name: &str, body: &str, nodes: &Nodes) -> R<usize> {
    let spill = match value(body, "Conn Routing Type")? {
        "1" => false,
        "4" => true,
        _ => return Err(invalid("unsupported Manning calibration connection routing").into()),
    };
    if value(body, "Conn Weir Is Ogee")? != "0"
        || value(body, "Conn Use RC Family")? != "True"
        || records(body, "Conn Culv").next().is_some()
    {
        return Err(invalid("unsupported Manning calibration connection hydraulics").into());
    }
    let up = nodes.named(value(body, "Connection Up SA")?, "Storage Area")?;
    let down = nodes.named(value(body, "Connection Dn SA")?, "Storage Area")?;
    writeln!(out, "Conn  10{:56}{name:<16}", "")?;
    columns(out, &[&up.to_string(), &down.to_string()])?;
    columns(
        out,
        &[
            "F",
            numeric(value(body, "Conn Weir Coef")?),
            ".98",
            "F",
            "",
            "",
            if spill { "T" } else { "F" },
            "F",
            "T",
            "F",
        ],
    )?;
    if spill {
        columns(
            out,
            &[
                numeric(value(body, "Conn Simple Spill Pos Coef")?),
                numeric(value(body, "Conn Simple Spill Neg Coef")?),
                numeric(value(body, "Conn Simple Spill Elev")?),
            ],
        )?;
    }
    columns(
        out,
        &[
            "F",
            "0",
            "0",
            numeric(value(body, "Conn Weir WD")?),
            "0",
            "F",
            "0",
            if spill { "F" } else { "T" },
            "F",
            "F",
            "F",
            "F",
        ],
    )?;
    out.push_str("Section - Gate Data\n       1       F\n");
    let count = value(body, "Conn Weir SE")?.parse::<usize>()?;
    if spill {
        columns(out, &["0"])?;
    } else {
        columns(out, &[&count.to_string()])?;
        let profile = fixed_fields(body, "Conn Weir SE", count * 2, 10, 8)?;
        for row in profile.chunks(10) {
            columns(out, row)?;
        }
    }
    out.push_str(concat!(
        "Section - XS Manning's/Roughness Data\n       0       F       F       0\n",
        "                                       F       F                       F       F      .1      .3                \n",
        "       0       0       F\n       0       F\n                       0\n",
    ));
    if !spill {
        let hw = value(body, "Conn HTab HWMax")?;
        let tw = value(body, "Conn HTab TWMax")?;
        let q = value(body, "Conn HTab MaxFlow").unwrap_or("");
        columns(
            out,
            &["50", "50", "20", numeric(hw), numeric(tw), "0", numeric(q)],
        )?;
        let flag = |value: &str| if value.is_empty() { "F" } else { "T" };
        columns(out, &[flag(hw), flag(tw), "F", flag(q)])?;
        columns(out, &["F"])?;
    }
    Ok(count)
}

pub(super) fn records_for_network(
    out: &mut String,
    geometry: &str,
    nodes: &Nodes,
) -> R<StorageCounts> {
    let (areas, _) = geometry
        .split_once("\nConnection=")
        .ok_or_else(|| invalid("missing Manning calibration storage connections"))?;
    let areas = objects(areas, "\nStorage Area=")?;
    let connections = objects(geometry, "\nConnection=")?;
    let mut volume_points = 0;
    let mut crest_points = 0;
    out.push_str("Section - Storage Area Data\n");
    for (index, (name, body)) in areas.iter().enumerate() {
        if nodes.named(name, "Storage Area")? != index + 1 {
            return Err(invalid(
                "Manning calibration storage order differs from compiled geometry",
            )
            .into());
        }
        volume_points += storage(out, name, body)?;
    }
    out.push_str("Section - Storage Area Connection Data\n");
    for (name, body) in &connections {
        crest_points += connection(out, name, body, nodes)?;
    }
    Ok(StorageCounts {
        areas: areas.len(),
        connections: connections.len(),
        volume_points,
        crest_points,
    })
}
