//! Qualified source revisions for the stock 7.0.2 Manning's n calibration plans.

use crate::{
    R, geometry_source, invalid,
    source::{ProjectSources, assessment},
};
use serde_json::Value;
use std::path::Path;

pub(crate) const PROFILE: &str = "stock-mannings-calibration-7.0.2-1d";

const COMMON_INPUTS: &[(&str, &str)] = &[
    (
        "project",
        "f0b2aaf36b51448ad9575a5a84dae05737307208327c7224eb0395ccac02d566",
    ),
    (
        "geometry",
        "f04f47076294784644c6cc26bcdf0662d48218bf097c72ab693d207bfdfba2c7",
    ),
    (
        "unsteady",
        "11d9165a974014e3a0be416620f8e5332592e93a1a70acf86a30e438af1f1ebd",
    ),
];

const PLAN_INPUTS: &[(&str, &str)] = &[
    (
        "01",
        "cbc156d83d36cf7f15523ca2808b136ee2546ba00237b09577d40746ffc8123b",
    ),
    (
        "02",
        "7cfc7562380a8bd6f2cdef4dd8f542a53aee55fd7a6b7d4240bb38c9002f9ee0",
    ),
    (
        "03",
        "84975db1be5e446911ff4de0e62e9adc2bf9a1fe869f621ed9bd78deb8c556c5",
    ),
    (
        "04",
        "3a0a6b58b6133a03741985b4464ce56c32f18c8fe49995dbd895269753295829",
    ),
    (
        "05",
        "96568fb4bea5c92ab53c398279dc89108140b11d854828716b99a6b7b4b57d84",
    ),
];

pub(crate) fn dss_assessment(sources: &ProjectSources) -> R<Value> {
    let directory = sources
        .project
        .parent()
        .ok_or_else(|| invalid("Manning calibration project has no directory"))?;
    Ok(assessment(&directory.join("LMRFC.dss"))?)
}

pub(crate) fn require_profile(sources: &ProjectSources, manifest: &Value) -> R<()> {
    if sources.project.file_name().and_then(|name| name.to_str()) != Some("Manning'snCalibra.prj")
        || sources.geometry_number != "01"
        || !sources.english
        || sources.sediment_active
        || sources.projection.is_some()
        || sources.gridded_dss.is_some()
        || !COMMON_INPUTS
            .iter()
            .all(|(role, hash)| manifest["inputs"][role]["sha256"] == *hash)
        || !PLAN_INPUTS.iter().any(|(number, hash)| {
            sources.plan_number == *number && manifest["inputs"]["plan"]["sha256"] == *hash
        })
    {
        return Err(invalid("unqualified Manning calibration model").into());
    }
    if dss_assessment(sources)?["sha256"]
        != "ab1d8dba6ffc3b7cf8635279942410dd6ed237f505d61dc67b1266bfa1adab6e"
    {
        return Err(invalid("unqualified Manning calibration DSS6 input").into());
    }
    Ok(())
}

pub(crate) fn require_geometry(
    schema: &Value,
    directory: &Path,
    sources: &ProjectSources,
) -> R<()> {
    let digest = geometry_source::schema_fingerprint_with_fill_values(schema, directory)?;
    let expected = match sources.plan_number.as_str() {
        "01" | "02" | "03" | "05" => {
            "ade72b9d8ad13fc576f9fd577b7a1d65449a49af8d4d3ea95834a0e0758dd645"
        }
        "04" => "f41dc5d998a946aa5b2d576e8c1ae06d6edf325bbbff3c48f5fc5e6a4cbca786",
        _ => return Err(invalid("unqualified Manning calibration plan").into()),
    };
    if digest != expected {
        return Err(
            invalid("Manning calibration requires its refreshed 7.0.2 geometry cache").into(),
        );
    }
    Ok(())
}
