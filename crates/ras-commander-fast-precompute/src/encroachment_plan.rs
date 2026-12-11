//! Stock p03 plan assembly with independently qualified encroached geometry.

use crate::{
    Encoder, R, dataset, encroachment_execution,
    geometry_source::{compound, schema_fingerprint_with_fill_values, trim_field},
    group, invalid,
    source::{ProjectSources, assessment, read_ras_text},
    stock_1d::{self, StorageRatingProfile},
    value,
};
use hdf5_reader::Hdf5File;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

pub(crate) const PROFILE: &str = "stock-encroachment-7.0.2-1d-p03";
const ROOT: &str = "/Plan Data/Encroachments";
const RESULT_XS: &str = "/Results/Unsteady/Geometry Info/Cross Section Attributes";
const MAXIMUM: &str = concat!(
    "/Results/Unsteady/Output/Output Blocks/Base Output/Summary Output/",
    "Cross Sections/Maximum Water Surface"
);
const ATTRIBUTE_TYPE: &str = concat!(
    "0300160d00005000000052697665720000000000000000000000000000000000000000000000000000000000000000000000",
    "1300000010000000526561636800000010000000000000000000000000000000000000000000000000000000000000001300",
    "0000100000005253000000000000200000000000000000000000000000000000000000000000000000000000000013000000",
    "0800000058534944000000002800000000000000000000000000000000000000000000000000000000000000100800000400",
    "0000000020004d6574686f6400002c0000000000000000000000000000000000000000000000000000000000000010080000",
    "04000000000020004c6566742053746174696f6e000000003000000000000000000000000000000000000000000000000000",
    "00000000000011201f000400000000002000170800177f00000052696768742053746174696f6e0000003400000000000000",
    "00000000000000000000000000000000000000000000000011201f000400000000002000170800177f000000546f70205769",
    "64746800000000000000380000000000000000000000000000000000000000000000000000000000000011201f0004000000",
    "00002000170800177f0000004b20526564756374696f6e00000000003c000000000000000000000000000000000000000000",
    "0000000000000000000011201f000400000000002000170800177f0000004b20526973652057530000000000000040000000",
    "0000000000000000000000000000000000000000000000000000000011201f000400000000002000170800177f000000496e",
    "697469616c204b20526973652057530000000000000044000000000000000000000000000000000000000000000000000000",
    "0000000011201f000400000000002000170800177f0000005753204c696d6974000000000000000048000000000000000000",
    "0000000000000000000000000000000000000000000011201f000400000000002000170800177f0000004547204c696d6974",
    "00000000000000004c0000000000000000000000000000000000000000000000000000000000000011201f00040000000000",
    "2000170800177f000000",
);

fn base_result(sources: &ProjectSources) -> R<PathBuf> {
    let plan = read_ras_text(&sources.plan)?;
    if value(&plan, "Unsteady Encroach Base Plan File")? != "p02" {
        return Err(invalid("stock encroachment requires its completed p02 base result").into());
    }
    Ok(sources.project.with_extension("p02.hdf"))
}

pub(crate) fn base_assessment(sources: &ProjectSources) -> R<Value> {
    Ok(assessment(&base_result(sources)?)?)
}

pub(crate) fn require_profile(sources: &ProjectSources, manifest: &Value) -> R<()> {
    if sources.plan_number != "03"
        || sources.geometry_number != "01"
        || !sources.english
        || sources.sediment_active
        || sources.mapper.is_some()
        || sources.projection.is_some()
        || sources.gridded_dss.is_some()
    {
        return Err(invalid("unsupported stock encroachment profile").into());
    }
    for (role, digest) in [
        (
            "project",
            "6ddbcdb3cddd0f3747849d28cc95f8bc7b11168a24a3d84a72f463ecedd82e13",
        ),
        (
            "plan",
            "0001f6c36b76b6a39a23560ccaf825a044f20b8abd463707fe1af7546e0648c8",
        ),
        (
            "geometry",
            "7b8b029d059443fa24ddcd4483631c7af132b086aaf90f0a07c1e6246cddfd3e",
        ),
        (
            "unsteady",
            "61be6dc995bac56f1640371b4e34d72887f86a80b056d50b2f446b4d4dc9aa6b",
        ),
        (
            "encroachment_base_result",
            "b1ddcd641ddd64b68c3a01d9f5996699ecbac4c1bbf455c87f7fa9bbcdafa9d4",
        ),
    ] {
        if manifest["inputs"][role]["sha256"] != digest {
            return Err(invalid(&format!("unqualified encroachment {role} revision")).into());
        }
    }
    Ok(())
}

pub(crate) fn require_geometry(schema: &Value, directory: &Path) -> R<()> {
    if schema_fingerprint_with_fill_values(schema, directory)?
        != "72094e97643753d104470b6aff6099c1b26ad46fcd6d1046cd2d4b75a84ad9ae"
    {
        return Err(
            invalid("stock p03 requires its qualified plan-conditioned geometry image").into(),
        );
    }
    Ok(())
}

fn plan_attributes(plan: &str, base: &Hdf5File) -> R<Vec<u8>> {
    let authored = encroachment_execution::records(plan)?;
    let mut records = authored
        .iter()
        .map(|card| (card.station, card))
        .collect::<BTreeMap<_, _>>();
    let identities = base.dataset(RESULT_XS)?;
    let raw = identities.read_raw_bytes()?;
    let width = identities.raw_element_size()?;
    if records.len() != 32 || width == 0 || raw.len() != 31 * width {
        return Err(invalid("unexpected stock encroachment station count").into());
    }
    let [r, n, s] = ["River", "Reach", "Station"]
        .map(|field| compound(&identities, field))
        .into_iter()
        .collect::<R<Vec<_>>>()?
        .try_into()
        .map_err(|_| invalid("missing base cross-section identity fields"))?;
    let mut bytes = Vec::with_capacity(31 * 80);
    for (index, raw) in raw.chunks_exact(width).enumerate() {
        let get =
            |(_, offset, size): (usize, usize, usize)| trim_field(&raw[offset..offset + size]);
        let (river, reach, station) = (get(r)?, get(n)?, get(s)?);
        if river != value(plan, "Unsteady Encroach River")?
            || reach != value(plan, "Unsteady Encroach Reach")?
            || river.len() > 16
            || reach.len() > 16
            || station.len() > 8
        {
            return Err(invalid(
                "base cross-section identity disagrees with the encroachment plan",
            )
            .into());
        }
        let card = records
            .remove(station)
            .ok_or_else(|| invalid("missing authored encroachment station"))?;
        let mut row = [0u8; 80];
        row[..river.len()].copy_from_slice(river.as_bytes());
        row[16..16 + reach.len()].copy_from_slice(reach.as_bytes());
        row[32..32 + station.len()].copy_from_slice(station.as_bytes());
        row[40..44].copy_from_slice(&i32::try_from(index)?.to_le_bytes());
        row[44..48].copy_from_slice(&card.method.parse::<i32>()?.to_le_bytes());
        row[48..52].copy_from_slice(&card.left.parse::<f32>()?.to_le_bytes());
        row[52..56].copy_from_slice(&card.right.parse::<f32>()?.to_le_bytes());
        for missing in row[56..].chunks_exact_mut(4) {
            missing.copy_from_slice(&0xffc0_0000u32.to_le_bytes());
        }
        bytes.extend_from_slice(&row);
    }
    if records.len() != 1 || !records.contains_key("5.4") {
        return Err(
            invalid("expected only the bridge card outside the base cross-section list").into(),
        );
    }
    Ok(bytes)
}

pub(crate) fn append(enc: &mut Encoder<'_>, schema: &mut Value, sources: &ProjectSources) -> R<()> {
    stock_1d::append_for(enc, schema, sources, StorageRatingProfile::Encroachment)?;
    let plan = read_ras_text(&sources.plan)?;
    let base_path = base_result(sources)?;
    let filename = base_path
        .file_name()
        .and_then(|s| s.to_str())
        .and_then(|s| s.strip_suffix(".hdf"))
        .ok_or_else(|| invalid("invalid encroachment base result name"))?;
    let base = Hdf5File::open(&base_path)?;
    let raw = plan_attributes(&plan, &base)?;
    let maximum = base.dataset(MAXIMUM)?;
    let levels = maximum.read_raw_bytes()?;
    if maximum.raw_element_size()? != 4 || levels.len() != 3 * 31 * 4 {
        return Err(invalid("unexpected base maximum water surface dimensions").into());
    }
    let attr_group = vec![
        enc.string("Base Plan Filename", &[filename], false)?,
        enc.i32s(
            "Maximum Iterations",
            &[value(&plan, "Unsteady Encroach Maximum Iterations")?.parse()?],
            false,
        )?,
        enc.f32s(
            "Maximum Target Rise",
            &[value(&plan, "Unsteady Encroach Maximum Rise")?.parse()?],
            None,
        )?,
        enc.f32s(
            "Minumum Bank Offset",
            &[value(&plan, "Unsteady Encroach Minimum Bank Offset")?.parse()?],
            None,
        )?,
        enc.string(
            "Overbank Encroachment Method",
            &["Preserve Prior Conveyance Ratio"],
            false,
        )?,
    ];
    let mut attrs = dataset(
        enc.data(
            &format!("{ROOT}/Attributes"),
            Some(vec![31]),
            ATTRIBUTE_TYPE,
            80,
            &raw,
        )?,
        vec![],
    );
    attrs["max_shape"] = json!([u64::MAX]);
    let maximum = dataset(
        enc.data(
            &format!("{ROOT}/Base Maximum Water Surface"),
            Some(vec![3, 31]),
            crate::F32,
            4,
            &levels,
        )?,
        vec![],
    );
    schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing encroachment groups"))?
        .push(group(ROOT, attr_group));
    schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing encroachment datasets"))?
        .extend([attrs, maximum]);
    Ok(())
}

pub(crate) fn boundary(sources: &ProjectSources) -> R<Vec<u8>> {
    stock_1d::boundary_for(
        sources,
        StorageRatingProfile::Encroachment,
        "       0       0       0       0\n",
    )
}
