//! Source-built native 7.0.2 finite-difference plan for IBStageFlowTest p01.

use crate::{
    Encoder, R, geometry_source::schema_fingerprint, inline_gates_full, internal_stage_flow,
    invalid, source::ProjectSources,
};
use serde_json::Value;
use std::path::Path;

pub(crate) const PROFILE: &str = "internal-stage-flow-7.0.2-1d";

pub(crate) fn require_profile(sources: &ProjectSources, manifest: &Value) -> R<()> {
    if sources.project.file_name().and_then(|name| name.to_str()) != Some("IBStageFlowTest.prj")
        || sources.plan_number != "01"
        || sources.geometry_number != "01"
        || sources
            .unsteady
            .extension()
            .and_then(|extension| extension.to_str())
            != Some("u01")
        || !sources.english
        || sources.sediment_active
        || sources.projection.is_some()
        || sources.gridded_dss.is_some()
    {
        return Err(invalid("unsupported IBStageFlowTest p01 profile").into());
    }
    for (role, hash) in [
        (
            "project",
            "827d098b54090798594cfe0050943ba48ce3beeea68df462cc285be44f44aeef",
        ),
        (
            "plan",
            "c998ade63d1b99f7924398a89535043e2599a0fe98f88adebed1513626e9c925",
        ),
        (
            "geometry",
            "2f023c7061d8102de168e964b1e69a9b3bbd833e950fba01d817ad180404e556",
        ),
        (
            "unsteady",
            "28f8134019faf309b3f3496c3c9136e722f62801362b2bd165e0383abba39da7",
        ),
        (
            "mapper",
            "c166db2a999e7c7d0e3fa5f3f605a2c482197eb6e272aa3492e0f31a339865a3",
        ),
    ] {
        if manifest["inputs"][role]["sha256"] != hash {
            return Err(
                invalid(&format!("unqualified IBStageFlowTest p01 {role} revision")).into(),
            );
        }
    }
    Ok(())
}

pub(crate) fn require_geometry(schema: &Value, directory: &Path) -> R<()> {
    if schema_fingerprint(schema, directory)?
        != "d1d8bf6bbd610787972c7bdabee02a266feb39b703341e4a3926857e135fdd50"
    {
        return Err(invalid(
            "IBStageFlowTest p01 requires a qualified refreshed g01.hdf geometry payload",
        )
        .into());
    }
    Ok(())
}

pub(crate) fn append(enc: &mut Encoder<'_>, schema: &mut Value, sources: &ProjectSources) -> R<()> {
    // The finite-difference engine receives gate openings and observations
    // through the boundary sidecar. The plan HDF stores external conditions.
    inline_gates_full::append(enc, schema, sources)
}

pub(crate) fn boundary(sources: &ProjectSources) -> R<Vec<u8>> {
    inline_gates_full::boundary_for(sources, &internal_stage_flow::compile(sources)?)
}

pub(crate) fn execution(sources: &ProjectSources) -> R<Vec<u8>> {
    inline_gates_full::execution(sources)
}
