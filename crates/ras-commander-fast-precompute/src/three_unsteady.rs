//! Guarded preparation for the stock HEC-RAS 7.0.2 Three Reaches confluence.

use crate::{
    R, geometry_source, invalid, source::ProjectSources, three_reaches, three_reaches_full_x,
};
use serde_json::Value;
use std::path::Path;

pub(crate) use three_reaches::{append, boundary};
pub(crate) use three_reaches_full_x::compile_confluence as execution;

pub(crate) const PROFILE: &str = "three-reach-unsteady-7.0.2-1d";

pub(crate) fn require_profile(sources: &ProjectSources, manifest: &Value) -> R<()> {
    if sources.project.file_name().and_then(|name| name.to_str()) != Some("3ReachUnsteady.prj")
        || sources.plan_number != "02"
        || sources.geometry_number != "02"
        || !sources.english
        || sources.sediment_active
        || sources.projection.is_some()
        || sources.gridded_dss.is_some()
    {
        return Err(invalid("unsupported 3ReachUnsteady p02 profile").into());
    }
    for (role, expected) in [
        (
            "project",
            "4e82e9afef16deab57c0c369f2e6ddcc8575ef4173744d8003e6b0320b3a5d6e",
        ),
        (
            "plan",
            "cf42592a5f65ca5d50eb9c5f638e2c2adad7eb36017cc26523408a3717e32c8b",
        ),
        (
            "geometry",
            "071a993cdaaaf4c87604d0ee240624d185fb6c199ebd8c65f257698e353072aa",
        ),
        (
            "unsteady",
            "4cfd0a20b2bd3214c0921755484bad0c7773942f8d1ee6552c6c9ad99508cb8b",
        ),
    ] {
        if manifest["inputs"][role]["sha256"] != expected {
            return Err(invalid(&format!("unqualified 3ReachUnsteady p02 {role} revision")).into());
        }
    }
    Ok(())
}

pub(crate) fn require_geometry(schema: &Value, directory: &Path) -> R<()> {
    if geometry_source::schema_fingerprint_with_fill_values(schema, directory)?
        != "fa08c2c7b9e3955f26886e0f0bf42c4af1f1ceabf9f0f1490b2bfe9934f57a2b"
    {
        return Err(
            invalid("3ReachUnsteady p02 requires qualified refreshed 7.0.2 geometry").into(),
        );
    }
    Ok(())
}
