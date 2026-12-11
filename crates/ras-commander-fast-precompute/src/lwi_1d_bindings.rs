//! Resolve DSS-backed West Fork 1D boundaries against a compiled solver node table.

use crate::{
    R,
    geometry_source::{compound, trim_field},
    invalid,
    source::read_ras_text,
};
use hdf5_reader::Hdf5File;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

const NODE_ATTRIBUTES: &str = "/Geometry/GeomPreprocess/Node Info/Node Attributes";
type Reach<'a> = [&'a str; 2];

struct Node<'a> {
    reach: Reach<'a>,
    station: &'a str,
    kind: &'a str,
}

pub(crate) fn bindings(flow: &Path, geometry: &Path) -> R<Value> {
    let flow_text = read_ras_text(flow)?;
    let file = Hdf5File::open(geometry)?;
    let data = file.dataset(NODE_ATTRIBUTES)?;
    let width = data.raw_element_size()?;
    let raw = data.read_raw_bytes()?;
    if width == 0 || raw.is_empty() || !raw.len().is_multiple_of(width) {
        return Err(invalid("missing or truncated 1D solver node table").into());
    }
    let fields = ["River", "Reach", "Station", "Type"]
        .into_iter()
        .map(|field| {
            let (_, start, length) = compound(&data, field)?;
            let end = start
                .checked_add(length)
                .filter(|end| *end <= width && length != 0)
                .ok_or_else(|| invalid("invalid 1D solver node field width"))?;
            Ok(start..end)
        })
        .collect::<R<Vec<_>>>()?;
    let mut nodes = Vec::with_capacity(raw.len() / width);
    let mut sections = HashMap::new();
    let mut first = HashMap::new();
    let mut previous_reach = None;
    for (offset, row) in raw.chunks_exact(width).enumerate() {
        let river = trim_field(&row[fields[0].clone()])?;
        let reach = trim_field(&row[fields[1].clone()])?;
        let station = trim_field(&row[fields[2].clone()])?;
        let kind = trim_field(&row[fields[3].clone()])?;
        let reach = [river, reach];
        if reach.contains(&"") || station.is_empty() || kind.is_empty() {
            return Err(invalid("incomplete 1D solver node identity").into());
        }
        if previous_reach != Some(reach) {
            if first.insert(reach, offset).is_some() {
                return Err(invalid("1D solver reach nodes must be contiguous").into());
            }
            previous_reach = Some(reach);
        }
        if kind == "Cross Section" && sections.insert((reach, station), offset + 1).is_some() {
            return Err(invalid("duplicate 1D solver cross-section key").into());
        }
        nodes.push(Node {
            reach,
            station,
            kind,
        });
    }

    let mut entries = Vec::new();
    let mut seen = HashSet::new();
    let mut upstream = 0;
    let mut lateral = 0;
    let mut uniform_lateral = 0;
    for block in flow_text.split("\nBoundary Location=").skip(1) {
        let (location, parameters) = block
            .split_once('\n')
            .ok_or_else(|| invalid("missing DSS flow boundary parameters"))?;
        let dss = parameters
            .lines()
            .filter_map(|line| line.split_once('='))
            .filter_map(|(name, value)| (name.trim() == "Use DSS").then_some(value.trim()))
            .collect::<Vec<_>>();
        match dss.as_slice() {
            [] | ["False"] => continue,
            ["True"] => (),
            _ => return Err(invalid("ambiguous DSS activation in 1D boundary").into()),
        }
        let kinds = parameters
            .lines()
            .filter_map(|line| line.split_once('='))
            .filter_map(|(name, _)| match name.trim() {
                "Flow Hydrograph" => Some("upstream"),
                "Lateral Inflow Hydrograph" => Some("lateral"),
                "Uniform Lateral Inflow Hydrograph" => Some("uniform_lateral"),
                _ => None,
            })
            .collect::<Vec<_>>();
        let &[kind] = kinds.as_slice() else {
            return Err(invalid("unsupported or ambiguous DSS 1D boundary type").into());
        };
        let fields = location.split(',').map(str::trim).collect::<Vec<_>>();
        let &[river, reach, station, end, ref extra @ ..] = fields.as_slice() else {
            return Err(invalid("incomplete DSS 1D boundary location").into());
        };
        let reach_key = [river, reach];
        if reach_key.contains(&"")
            || station.is_empty()
            || extra.iter().any(|s| !s.is_empty())
            || !seen.insert((kind, reach_key, station, end))
        {
            return Err(invalid("unsupported or duplicate DSS 1D boundary location").into());
        }
        let section_index = |at: &str| {
            sections.get(&(reach_key, at)).copied().ok_or_else(|| {
                invalid(&format!(
                    "missing solver cross section {river}/{reach}/{at}"
                ))
            })
        };
        let index = section_index(station)?;
        let reach_offset = first[&reach_key];
        let (second_index, downstream_station) = match (kind, end) {
            ("upstream", "") if index == reach_offset + 1 => {
                upstream += 1;
                (None, None)
            }
            ("lateral", "") => {
                // Native b01 uses the reach's zero-based start in the second
                // numeric column and the next solver row for the station label.
                let next = nodes
                    .get(index)
                    .filter(|row| row.reach == reach_key && row.kind == "Cross Section")
                    .ok_or_else(|| {
                        invalid("point lateral requires an adjacent downstream cross section")
                    })?;
                lateral += 1;
                (Some(reach_offset), Some(next.station))
            }
            ("uniform_lateral", end) if !end.is_empty() => {
                let second = section_index(end)?;
                if index >= second {
                    return Err(invalid(
                        "uniform lateral endpoints must follow solver reach order",
                    )
                    .into());
                }
                uniform_lateral += 1;
                (Some(second), Some(end))
            }
            _ => return Err(invalid("unsupported DSS 1D boundary topology").into()),
        };
        let dss_file = crate::value(parameters, "DSS File")?;
        let dss_path = crate::value(parameters, "DSS Path")?;
        if dss_file.is_empty() || dss_path.is_empty() {
            return Err(invalid("missing DSS file or pathname in 1D boundary").into());
        }
        entries.push(json!({
            "kind": kind,
            "river": river,
            "reach": reach,
            "station": station,
            "node_index": index,
            "second_index": second_index,
            "downstream_station": downstream_station,
            "dss_file": dss_file,
            "dss_path": dss_path,
        }));
    }
    if entries.is_empty() {
        return Err(invalid("no active DSS 1D boundaries found").into());
    }
    Ok(json!({
        "flow": flow,
        "geometry": geometry,
        "solver_node_count": nodes.len(),
        "upstream_count": upstream,
        "lateral_count": lateral,
        "uniform_lateral_count": uniform_lateral,
        "bindings": entries,
    }))
}
