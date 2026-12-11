//! Stock three-reach confluences with bridges and culverts on HEC-RAS 7.0.2.

use crate::{
    CONDITIONS, Encoder, R,
    geometry_source::{compound, schema_fingerprint_with_fill_values, trim_field},
    invalid,
    source::ProjectSources,
    stock_1d::coordinates,
    three_reaches,
};
use hdf5_reader::Hdf5File;
use serde_json::Value;
use std::{collections::HashMap, path::Path};

pub(crate) use crate::three_reaches_full_x::compile_crossings as execution;
pub(crate) use three_reaches::boundary;

pub(crate) const PROFILE: &str = "stock-crossings-7.0.2-1d";
const JUNCTION_MAPPER: &str = "9b8dcf0ec03b89c00963434edbe7f26e4ac1d21118b013f326caefff66a66a35";
const JUNCTION_PROJECT: &str = "d9ffa55b05aa43617b5ab989fa603728c9e55ffcd8ba94cb6c3e728d8a5ddb51";
const FLOW: &str = "4cfd0a20b2bd3214c0921755484bad0c7773942f8d1ee6552c6c9ad99508cb8b";

struct Revision {
    project: &'static str,
    plan: &'static str,
    geometry: &'static str,
    geometry_cache: &'static str,
    mapper: Option<&'static str>,
    coordinates: bool,
}

fn revision(sources: &ProjectSources) -> R<Revision> {
    match (
        sources.project.file_name().and_then(|name| name.to_str()),
        sources.plan_number.as_str(),
        sources.geometry_number.as_str(),
    ) {
        (Some("JunctionHydraulics.prj"), "01", "01") => Ok(Revision {
            project: JUNCTION_PROJECT,
            plan: "468170e1e918f5a1a4e1c01855b4ae84601c44787976abf9dfa932c4cfd2b76b",
            geometry: "15786b53dce343608dd39b759b7e73901b102e2923fead74c241b4ecc95d7432",
            geometry_cache: "47cdee75d70b945e85ffd409345c6a8bef2d217abf85e6c10f4580e635cfcaf8",
            mapper: Some(JUNCTION_MAPPER),
            coordinates: false,
        }),
        (Some("JunctionHydraulics.prj"), "02", "02") => Ok(Revision {
            project: JUNCTION_PROJECT,
            plan: "27f811ee38575e439d8a27af23539d4eafc8471ca6025ae20eab00ba6aae589b",
            geometry: "9619c99a23dfef030841d8a10324e1b0125b73a5769c357019830ff2a5c14241",
            geometry_cache: "4c95489ac0db3ff19bb32ee7b047f0c55caebe28bb2e9279618ad91e31881ae1",
            mapper: Some(JUNCTION_MAPPER),
            coordinates: true,
        }),
        (Some("3ReachUnsteady.prj"), "01", "01") => Ok(Revision {
            project: "4e82e9afef16deab57c0c369f2e6ddcc8575ef4173744d8003e6b0320b3a5d6e",
            plan: "fd703168e607b2dd44b93bd53ce1a6bdd3363e22dbf28f5802425fe2682c8141",
            geometry: "d7cf6672f836c66ad32c286b53bd9a767cf29b1f169deb2db6c120720fc0aaaa",
            geometry_cache: "7075b2f85d3d1a23b17a3d0d4dfb6a8517341de482db6468321a9beba6157039",
            mapper: None,
            coordinates: false,
        }),
        _ => Err(invalid("unsupported stock crossing plan and geometry pair").into()),
    }
}

pub(crate) fn require_profile(sources: &ProjectSources, manifest: &Value) -> R<()> {
    if !sources.english
        || sources.sediment_active
        || sources.projection.is_some()
        || sources.gridded_dss.is_some()
    {
        return Err(invalid("unsupported stock crossing profile").into());
    }
    let revision = revision(sources)?;
    for (role, hash) in [
        ("project", revision.project),
        ("plan", revision.plan),
        ("geometry", revision.geometry),
        ("unsteady", FLOW),
    ] {
        if manifest["inputs"][role]["sha256"] != hash {
            return Err(invalid(&format!("unqualified stock crossing {role} revision")).into());
        }
    }
    if sources.mapper.is_some()
        && !revision
            .mapper
            .is_some_and(|hash| manifest["inputs"]["mapper"]["sha256"] == hash)
    {
        return Err(invalid("unexpected mapper in stock crossing inputs").into());
    }
    Ok(())
}

pub(crate) fn require_geometry(
    schema: &Value,
    directory: &Path,
    sources: &ProjectSources,
) -> R<()> {
    let digest = schema_fingerprint_with_fill_values(schema, directory)?;
    if digest != revision(sources)?.geometry_cache {
        return Err(invalid(&format!(
            "stock crossing p{} requires qualified 7.0.2 refreshed g{}.hdf geometry",
            sources.plan_number, sources.geometry_number,
        ))
        .into());
    }
    Ok(())
}

pub(crate) fn append(enc: &mut Encoder<'_>, schema: &mut Value, sources: &ProjectSources) -> R<()> {
    three_reaches::append(enc, schema, sources)?;
    if !revision(sources)?.coordinates {
        return Ok(());
    }
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let sections = file.dataset("/Geometry/Cross Sections/Attributes")?;
    let size = sections.raw_element_size()?;
    let columns = ["River", "Reach", "RS"]
        .map(|name| compound(&sections, name))
        .into_iter()
        .collect::<R<Vec<_>>>()?;
    let raw = sections.read_raw_bytes()?;
    if size == 0 || !raw.len().is_multiple_of(size) {
        return Err(invalid("invalid stock crossing cross-section table").into());
    }
    let mut indices = HashMap::new();
    for (index, row) in raw.chunks_exact(size).enumerate() {
        let fields = columns
            .iter()
            .map(|&(_, offset, width)| trim_field(&row[offset..offset + width]))
            .collect::<R<Vec<_>>>()?;
        let [river, reach, station] = fields.as_slice() else {
            return Err(invalid("incomplete stock crossing location fields").into());
        };
        let label = format!("River: {river}  Reach: {reach}  RS: {station}");
        if indices.insert(label, index).is_some() {
            return Err(invalid("ambiguous stock crossing coordinate lookup").into());
        }
    }
    let datasets = schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing stock crossing datasets"))?;
    for dataset in datasets.iter_mut().rev().take(3) {
        let location = dataset["name"]
            .as_str()
            .and_then(|name| name.strip_prefix(CONDITIONS))
            .and_then(|name| name.rsplit_once('/').map(|(_, label)| label))
            .ok_or_else(|| invalid("missing stock crossing boundary name"))?;
        let index = *indices
            .get(location)
            .ok_or_else(|| invalid("missing stock crossing cut line"))?;
        dataset["attrs"]
            .as_array_mut()
            .ok_or_else(|| invalid("missing stock crossing boundary attributes"))?
            .push(coordinates(enc, &file, index)?);
    }
    Ok(())
}
