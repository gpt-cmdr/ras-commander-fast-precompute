//! Source guards and event preparation for the HEC-RAS 7.0.2 ModPuls routing example.

use crate::{Encoder, R, geometry_source, invalid, source::ProjectSources, stock_1d};
use serde_json::Value;
use std::path::Path;

pub(crate) const PROFILE: &str = "modpuls-rating-7.0.2-1d";

struct Revision {
    plan: &'static str,
    geometry: &'static str,
    geometry_cache: &'static str,
}

fn revision(sources: &ProjectSources) -> R<Revision> {
    match (
        sources.plan_number.as_str(),
        sources.geometry_number.as_str(),
    ) {
        ("03", "02") => Ok(Revision {
            plan: "2bd60c2e76da6b63dc2890c173a6fd3437619b9308991ec6a150e40a5a0ebf07",
            geometry: "fb35027879be1e68aa2c3b22828fdf185a7212827061f6c1737634d154f5a66b",
            geometry_cache: "c07c3a878009009c2c5179f990202c0537362add016c4e620b1cb1426151f8a3",
        }),
        ("06", "03") => Ok(Revision {
            plan: "e2e3a4ec616b9ab8eae4522e3b29fa177f56821f8210f50385a318a5c3cf042e",
            geometry: "63ddb5fa99ef3b0530b2b1ca263fa2f3150b5259ad0cebb0344e853f3f9609ca",
            geometry_cache: "468abff7c8a4876b38b0e6d9711c72730486acd31cb4b918063c3f54201ef51d",
        }),
        _ => Err(invalid("unsupported ModPuls plan and geometry pair").into()),
    }
}

pub(crate) fn require_profile(sources: &ProjectSources, manifest: &Value) -> R<()> {
    if !sources.english
        || sources.sediment_active
        || sources.mapper.is_some()
        || sources.projection.is_some()
        || sources.unsteady_hdf.is_some()
        || sources.gridded_dss.is_some()
        || sources.project.file_name().and_then(|name| name.to_str())
            != Some("ModPulsRoutingTes.prj")
    {
        return Err(invalid("unsupported ModPuls routing profile").into());
    }
    let revision = revision(sources)?;
    for (role, hash) in [
        (
            "project",
            "d468d753dc2d6579c88b8b51bdb8f05d53117335dcf5cb0346be22d5c65ad5bd",
        ),
        ("plan", revision.plan),
        ("geometry", revision.geometry),
        (
            "unsteady",
            "d94c4b10fb62e7ffee77d7ad4d43460ce1350243734fe551c5accdb60c90787c",
        ),
    ] {
        if !crate::project_revision::role_matches(sources, manifest, role, hash) {
            return Err(invalid(&format!(
                "unqualified ModPuls p{} {role} revision",
                sources.plan_number,
            ))
            .into());
        }
    }
    Ok(())
}

pub(crate) fn require_geometry(
    schema: &Value,
    directory: &Path,
    sources: &ProjectSources,
) -> R<()> {
    let digest = geometry_source::schema_fingerprint_with_fill_values(schema, directory)?;
    if digest != revision(sources)?.geometry_cache {
        return Err(invalid(&format!(
            "ModPuls p{} requires qualified 7.0.2 refreshed g{}.hdf geometry",
            sources.plan_number, sources.geometry_number,
        ))
        .into());
    }
    Ok(())
}

pub(crate) fn append(enc: &mut Encoder<'_>, schema: &mut Value, sources: &ProjectSources) -> R<()> {
    stock_1d::append_for(
        enc,
        schema,
        sources,
        stock_1d::StorageRatingProfile::ModPuls,
    )
}

pub(crate) fn boundary(sources: &ProjectSources) -> R<Vec<u8>> {
    stock_1d::boundary_for(
        sources,
        stock_1d::StorageRatingProfile::ModPuls,
        "       0       0       0       0\n",
    )
}
