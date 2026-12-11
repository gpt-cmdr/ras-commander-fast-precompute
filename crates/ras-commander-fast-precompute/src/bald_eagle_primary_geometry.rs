//! Admission by the logical HDF contents of a qualified native refresh.

use crate::{
    R, bald_eagle_g09_geometry, bald_eagle_g12_geometry, geometry_source, invalid,
    source::{self, ProjectSources},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, path::Path};

const HEC_RAS_VERSION: &str = "HEC-RAS 7.0.2 October 2026";
const STOCK_INPUTS: &str = include_str!("bald_eagle_primary_inputs.json");

const QUALIFIED_GEOMETRY: &[(&str, &str, &str)] = include!("bald_eagle_primary_fingerprints.in");

/// The qualified fingerprint pinned for a plan/geometry pair, if any.
#[cfg(test)]
pub(crate) fn pinned(plan: &str, geometry: &str) -> Option<&'static str> {
    QUALIFIED_GEOMETRY
        .iter()
        .find(|(p, g, _)| *p == plan && *g == geometry)
        .map(|(_, _, digest)| *digest)
}

pub(crate) fn expected(sources: &ProjectSources) -> R<&'static str> {
    if sources.project.file_name().and_then(|name| name.to_str()) != Some("BaldEagleDamBrk.prj")
        || !sources.english
        || sources.sediment_active
    {
        return Err(invalid(
            "primary geometry is limited to qualified 7.0.2 BaldEagle stock profiles",
        )
        .into());
    }
    QUALIFIED_GEOMETRY
        .iter()
        .find(|(plan, geometry, _)| {
            *plan == sources.plan_number && *geometry == sources.geometry_number
        })
        .map(|(_, _, digest)| *digest)
        .ok_or_else(|| {
            invalid(&format!(
                "no primary geometry fingerprint for BaldEagle p{}/g{}",
                sources.plan_number, sources.geometry_number,
            ))
            .into()
        })
}

pub(crate) fn check_sources(sources: &ProjectSources) -> R<()> {
    expected(sources)?;
    if sources.unsteady_hdf.is_some() || sources.sediment.is_some() {
        return Err(
            invalid("unexpected unsteady HDF or sediment input for primary geometry").into(),
        );
    }
    let fingerprints: BTreeMap<String, BTreeMap<String, String>> =
        serde_json::from_str(STOCK_INPUTS)?;
    let files = fingerprints
        .get(&sources.plan_number)
        .ok_or_else(|| invalid("missing stock-input fingerprint for this plan"))?;
    let root = sources.project.parent().unwrap_or_else(|| Path::new("."));
    for (relative, expected) in files {
        let actual = source::assessment(&root.join(relative))
            .map_err(|error| invalid(&format!("primary geometry input {relative}: {error}")))?;
        if actual["sha256"] != *expected {
            return Err(invalid(&format!(
                "primary geometry fingerprint mismatch for stock input {relative}"
            ))
            .into());
        }
    }
    Ok(())
}

fn check_version(schema: &Value, directory: &Path) -> R<()> {
    let filename = schema["groups"]
        .as_array()
        .and_then(|groups| groups.iter().find(|group| group["name"] == "/"))
        .and_then(|group| group["attrs"].as_array())
        .and_then(|attrs| attrs.iter().find(|attr| attr["name"] == "File Version"))
        .and_then(|attr| attr["data"].as_str())
        .ok_or_else(|| invalid("primary geometry HDF lacks its HEC-RAS File Version"))?;
    let bytes = fs::read(directory.join(filename))?;
    let version = String::from_utf8_lossy(&bytes);
    let version = version.trim_end_matches(['\0', ' ']);
    if version != HEC_RAS_VERSION {
        return Err(invalid(&format!(
            "primary geometry HEC-RAS File Version differs: expected {HEC_RAS_VERSION}, found {version:?}"
        )).into());
    }
    Ok(())
}

pub(crate) fn verify(sources: &ProjectSources, schema: &Value, directory: &Path) -> R<Value> {
    let expected = expected(sources)?;
    check_version(schema, directory)?;
    let g09 = bald_eagle_g09_geometry::applies_to(&sources.plan_number, &sources.geometry_number);
    let (observed, scheme) = if g09 {
        (
            bald_eagle_g09_geometry::verify(schema, directory, &[expected])?,
            "hdf-geometry-schema-with-fill/g09-timestamps-v1",
        )
    } else if bald_eagle_g12_geometry::applies_to(&sources.plan_number, &sources.geometry_number) {
        let normalized = geometry_source::normalized_bald_eagle_g12(schema, directory)?;
        let observed = format!("{:x}", Sha256::digest(serde_json::to_vec(&normalized)?));
        if observed != expected {
            return Err(invalid(
                "primary geometry content differs from the qualified native refresh",
            )
            .into());
        }
        (observed, "hdf-geometry-schema-with-fill/g12-timestamps-v1")
    } else {
        let observed = geometry_source::schema_fingerprint_with_fill_values(schema, directory)?;
        if observed != expected {
            return Err(invalid(
                "primary geometry content differs from the qualified native refresh",
            )
            .into());
        }
        (observed, "hdf-geometry-schema-with-fill/v1")
    };
    Ok(json!({
        "basis": "qualified HEC-RAS 7.0.2 native geometry contents",
        "scheme": scheme,
        "hec_ras_version": HEC_RAS_VERSION,
        "content_sha256": observed,
    }))
}
