//! Stock TwoGateGrps p01 event HDF and boundary sidecar for HEC-RAS 7.0.2.

use crate::{
    Encoder, R, geometry_source, invalid, parse_dates, read_series,
    source::{ProjectSources, read_ras_text},
    stock_1d::{self, StorageRatingProfile},
    stock_1d_execution::columns,
    structure_edit_clamp, value,
};
use hdf5_reader::Hdf5File;
use serde_json::Value;
use std::{fmt::Write, path::Path};

pub(crate) const PROFILE: &str = "two-gates-7.0.2-1d";

pub(crate) fn require_profile(sources: &ProjectSources, manifest: &Value) -> R<()> {
    if sources.project.file_name().and_then(|name| name.to_str()) != Some("TwoGateGrps.prj")
        || sources.plan_number != "01"
        || sources.geometry_number != "01"
        || !sources.english
        || sources.sediment_active
        || sources.gridded_dss.is_some()
        || sources.projection.is_some()
    {
        return Err(invalid("expected the stock TwoGateGrps p01 1D plan").into());
    }
    for (role, digest) in [
        (
            "project",
            "e7984a5c5079c3e07bb96182eb4653653890c9c9b8218896dbaefa26f92a9b19",
        ),
        (
            "plan",
            "85cd60223d7145b9aff0194a5aea69d054beb732f989656ef527a4589055e8c8",
        ),
        (
            "geometry",
            "e41b4607b40aa59cff1a17855cfdd1846d285153d6367b9912537948bef6193d",
        ),
        (
            "unsteady",
            "a24f2afc0173a72f2e8a3768cb862d833907af9f73e26c4b2a9e5e4f6cd76e3e",
        ),
        (
            "mapper",
            "20ec7b8d63ff6f75f914f7899ed513f4fd02f1d6de91ffbcafbbd8cf4f4654d9",
        ),
    ] {
        if manifest["inputs"][role]["sha256"] != digest {
            return Err(invalid(&format!("unqualified TwoGateGrps p01 {role} revision")).into());
        }
    }
    Ok(())
}

/// Admit the refreshed 7.0.2 geometry by its fingerprint with the lateral
/// structure's host-dependent `Last Edited` stamp masked; the stamp itself must
/// follow the 7.0.2 clamp rule for the staged inputs (see [`structure_edit_clamp`]).
pub(crate) fn require_geometry(
    schema: &Value,
    directory: &Path,
    sources: &ProjectSources,
) -> R<Value> {
    let verified =
        structure_edit_clamp::verify(schema, directory, &sources.geometry, &sources.geometry_hdf)?;
    if verified.fingerprint != MASKED_GEOMETRY {
        return Err(invalid("TwoGateGrps p01 requires qualified refreshed 7.0.2 geometry").into());
    }
    Ok(verified.evidence)
}

/// Schema fingerprint of the stock 7.0.2 refresh with structure `Last Edited`
/// masked. The win702-d (America/New_York, 2026-11-30) and win702-c (America/Chicago,
/// 2026-12-08) natives both export to this value; the former unmasked pin was
/// cacfc92a… (win702-d staging only).
const MASKED_GEOMETRY: &str = "27978a2da5e66bcd6ca3b4d91b333de3d0846a1632c01cd5b8305fc03c823fcd";

fn lateral_node(sources: &ProjectSources, location: [&str; 3]) -> R<usize> {
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let nodes = file.dataset("/Geometry/GeomPreprocess/Node Info/Node Attributes")?;
    let size = nodes.raw_element_size()?;
    let fields = ["River", "Reach", "Station", "Type"]
        .map(|name| geometry_source::compound(&nodes, name))
        .into_iter()
        .collect::<R<Vec<_>>>()?;
    let raw = nodes.read_raw_bytes()?;
    if size == 0 || !raw.len().is_multiple_of(size) {
        return Err(invalid("invalid TwoGateGrps solver nodes").into());
    }
    let expected = [location[0], location[1], location[2], "Lateral Struct"];
    let mut match_node = None;
    for (index, row) in raw.chunks_exact(size).enumerate() {
        let values = fields
            .iter()
            .map(|&(_, offset, width)| geometry_source::trim_field(&row[offset..offset + width]))
            .collect::<R<Vec<_>>>()?;
        if values == expected && match_node.replace(index + 1).is_some() {
            return Err(invalid("ambiguous TwoGateGrps lateral node").into());
        }
    }
    match_node.ok_or_else(|| invalid("missing TwoGateGrps lateral node").into())
}

fn gate_records(sources: &ProjectSources) -> R<String> {
    gate_records_for(sources, 2)
}

pub(crate) fn gate_records_for(sources: &ProjectSources, expected: usize) -> R<String> {
    let plan = read_ras_text(&sources.plan)?;
    let flow = read_ras_text(&sources.unsteady)?.replace("\r\n", "\n");
    let geometry = read_ras_text(&sources.geometry)?;
    let (start, end) = parse_dates(&plan)?;
    let seconds = (end - start).num_seconds();
    if seconds <= 0 || seconds % 3600 != 0 {
        return Err(invalid("expected a whole-hour TwoGateGrps event").into());
    }
    let rows = usize::try_from(seconds / 3600 + 1)?;
    let gate_block = flow
        .split("\nBoundary Location=")
        .skip(1)
        .filter_map(|block| block.split_once('\n'))
        .find(|(_, body)| body.starts_with("Gate Name="))
        .ok_or_else(|| invalid("missing authored lateral gate boundary"))?;
    let location: Vec<_> = gate_block.0.split(',').map(str::trim).collect();
    let &[river, reach, station, ref inactive @ ..] = location.as_slice() else {
        return Err(invalid("invalid lateral gate boundary location").into());
    };
    if inactive.len() < 3 || inactive.iter().any(|item| !item.is_empty()) {
        return Err(invalid("expected a gate at a lateral structure station").into());
    }
    let gate_names = geometry
        .lines()
        .filter(|line| line.starts_with("LW Gate Name "))
        .count();
    let node = lateral_node(sources, [river, reach, station])?;
    let groups = gate_block
        .1
        .strip_prefix("Gate Name=")
        .ok_or_else(|| invalid("missing first lateral gate group"))?;
    let mut out = String::new();
    let group_count = gate_names.to_string();
    columns(
        &mut out,
        &[&group_count, &(rows * gate_names).to_string(), "1", "0"],
    )?;
    writeln!(
        out,
        "Time Series of Gate Opening Data for:{river:<16}{reach:<16}{station:<8}"
    )?;
    columns(&mut out, &[&node.to_string(), &group_count, "T", "F", "F"])?;
    let mut names = Vec::new();
    for group in groups.split("\nGate Name=") {
        let (name, body) = group
            .split_once('\n')
            .ok_or_else(|| invalid("invalid lateral gate group"))?;
        let name = name.trim();
        if name.is_empty()
            || name.len() > 12
            || !name.is_ascii()
            || names.contains(&name)
            || value(body, "Gate Use DSS")? != "False"
            || value(body, "Gate Use Fixed Start Time")? != "False"
            || value(body, "Gate Time Interval")? != "1HOUR"
        {
            return Err(invalid("unsupported lateral gate opening configuration").into());
        }
        names.push(name);
        let data = read_series(body, "Gate Openings")?;
        let selected = data
            .get(..rows)
            .ok_or_else(|| invalid("short lateral gate series"))?;
        if selected.iter().any(|opening| !opening.is_finite()) {
            return Err(invalid("invalid lateral gate opening").into());
        }
        writeln!(out, "Gate:{name:<12}")?;
        columns(&mut out, &[&rows.to_string()])?;
        for (index, chunk) in selected.chunks(5).enumerate() {
            let values: Vec<_> = chunk
                .iter()
                .enumerate()
                .flat_map(|(offset, opening)| {
                    [
                        (index * 5 + offset).to_string(),
                        stock_1d::decimal(*opening),
                    ]
                })
                .collect();
            columns(
                &mut out,
                &values.iter().map(String::as_str).collect::<Vec<_>>(),
            )?;
        }
    }
    if names.len() != gate_names || gate_names != expected {
        return Err(invalid("inconsistent authored lateral gate groups").into());
    }
    Ok(out)
}

pub(crate) fn append(enc: &mut Encoder<'_>, schema: &mut Value, sources: &ProjectSources) -> R<()> {
    stock_1d::append_for(enc, schema, sources, StorageRatingProfile::TwoGates)
}

pub(crate) fn boundary(sources: &ProjectSources) -> R<Vec<u8>> {
    stock_1d::boundary_for(
        sources,
        StorageRatingProfile::TwoGates,
        &gate_records(sources)?,
    )
}
