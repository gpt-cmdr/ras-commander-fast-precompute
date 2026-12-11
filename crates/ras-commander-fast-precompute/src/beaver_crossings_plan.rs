//! Authored plan handoff for the stock Beaver Creek crossing examples on HEC-RAS 7.0.2.

use crate::{
    Encoder, R, dataset,
    geometry_source::schema_fingerprint_with_fill_values,
    group, invalid, junction_hdf,
    source::ProjectSources,
    stock_1d::{self, StorageRatingProfile},
    two_gates::gate_records_for,
};
use hdf5_reader::Hdf5File;
use serde_json::{Value, json};
use std::{fs, path::Path};

pub(crate) const PROFILE: &str = "beaver-crossings-7.0.2-1d";
const LATERAL_FLOW: &str = "a620bca968dcbef6853201acfb376372a1904e40469fae8e80e0b79e13b60450";

struct Revision {
    profile: StorageRatingProfile,
    inputs: [&'static str; 4],
    geometry_cache: &'static str,
}

fn revision(sources: &ProjectSources) -> R<Revision> {
    let project = sources.project.file_name().and_then(|name| name.to_str());
    match (
        project,
        sources.plan_number.as_str(),
        sources.geometry_number.as_str(),
    ) {
        (Some("Beav_Culvert.prj"), "01", "01") => Ok(Revision {
            profile: StorageRatingProfile::Culvert,
            inputs: [
                "098dc4e3c5a1c6d6ad1afb77fa2ff1a2a0a241a7665e7c6ae5fc7b0b0a722bb3",
                "7f02cb1c2eae4a17f55ce9986802360654bc2dda78cd51e001cf041342753303",
                "b9d83a44a618212cd4579c1ee21399e778db583ee197e5445c568fc706f6c5af",
                "9869e130182825fd31b3aaa991bb6a04298ee5407c0c53fb7a13f4b127e63f6d",
            ],
            geometry_cache: "4f8c0d492bf66c4ac4afb160ad702a6a7154b1eb155d2dfb1d142af42afbf469",
        }),
        (Some("CulvertFlap.prj"), "01", "01") => Ok(Revision {
            profile: StorageRatingProfile::CulvertFlap,
            inputs: [
                "4fb35a75c305e5246477bb338333a4bd22c34bd6fddc1fe8e4a286b9c76de4ee",
                "336cd079d9309e6d98ca4218631d2b84a4cf791380da4c6c6266818badc0ae65",
                "c8d85dc4a073e20289da10e7fdacf061ca90a8888da8fa6b896cd8877f007d36",
                "3dbe04d24a07f8294435b2b6bf17fccc5498ff42c62233158c4d31e8d2f38cb2",
            ],
            geometry_cache: "e812753045cb8a98892f1182a464e3e72f6d27371733821994d2521e08260250",
        }),
        (Some("UnsteadyEncroachment.prj"), "02", "01") => Ok(Revision {
            profile: StorageRatingProfile::Encroachment,
            inputs: [
                "6ddbcdb3cddd0f3747849d28cc95f8bc7b11168a24a3d84a72f463ecedd82e13",
                "b4fd1a724db14667d4ee78093a6a2e62e085fff191c310c86f8b8e62110f165d",
                "7b8b029d059443fa24ddcd4483631c7af132b086aaf90f0a07c1e6246cddfd3e",
                "c2a8eb55a5549bcff6085dc452ab9ebd8fa7e3c1802fed9389550c64cf6c2e60",
            ],
            geometry_cache: "e7331c671eeee430ff5ecec7580d41e767a5fd961fe4066f7ea91ecfc34f32bf",
        }),
        (Some("LatMultXS.prj"), "01", "01") => Ok(Revision {
            profile: StorageRatingProfile::LateralSpan,
            inputs: [
                "7a702e2a2dd57163d0b5fa5796fb8a3cfbbce4dc4008ba295a4179551f7f3ebe",
                "73318c42af010cd5212830d533b3616035774875f76203450ae65301703c254e",
                "28a480b8d8b9fba1c34905f871eee1a8810818d5f62adb7982005237536d416b",
                LATERAL_FLOW,
            ],
            geometry_cache: "a6dd6694607125be55b4b7c8e45f37ed97adb497639da484157b68e7580835a2",
        }),
        (Some("LatWeirCulverts.prj"), "01", "01") => Ok(Revision {
            profile: StorageRatingProfile::LateralCulvert,
            inputs: [
                "29f724eb6b9853c093e663fe681623400849431902f2b2c1fdd2770ce8c858a2",
                "1a92d49cd9bc833f14a3f206a2ae4ab685471c3fbdb9251b0f9ca3d37acefd3a",
                "ada6864b57fd7ff3d73d78343e161bcdf3e26c61f27a2fa8135f965c344da3fb",
                LATERAL_FLOW,
            ],
            geometry_cache: "d5b5d4f1d9f8130ebfdbdd601d8ae7808f5d7953154efaf25b37a00ea3071da4",
        }),
        (Some("Beav_Lateral.prj"), "01", "01") => Ok(Revision {
            profile: StorageRatingProfile::LateralGate,
            inputs: [
                "05fa8b525fda53daacb383ad3d9141b4928287664a6784fdd2c1d1281751a8e8",
                "255be152c5e4eb86c608a98f6c1e91f50b4761511067d98760db4fe6071ce5a1",
                "1068940e220e3cbcaac0b29b3aa25c6f5a6720523685d8f71d5b49fd88d0bdf2",
                "9435f6120fb93b38ccc18e8b7cac480329bf79f53a973c38483af1f94ec3315f",
            ],
            geometry_cache: "5fdc58316c6097c319305a3281428759f69e280fa23fc6b323523b6d85c10f19",
        }),
        (Some("beaver.prj"), "03", "01") => Ok(Revision {
            profile: StorageRatingProfile::Bridge,
            inputs: [
                "b1025c88f378f345a45d4867d7dcec35eae7967b321b02a25614af5b5f3b08f3",
                "3eebc722043eac296d73079ab88c3b9f90e615e037ccd901d25c69e0e38d5ad3",
                "3f184bce86141f212d7dc92bba02e025cccb409b5c08975dd564582f962fed4a",
                "cdc16493256bc283d88410aff41e17fbf5aadf638d00113a1d70f32cf21dab03",
            ],
            geometry_cache: "5116408c6e8598c54c4d9598aaab77eb1a0e77fa96ad432161a23c2e484d817d",
        }),
        (Some("BeaverSALeak.prj"), "01", "01") => Ok(Revision {
            profile: StorageRatingProfile::GroundwaterLeak,
            inputs: [
                "577c01b8be2fecd18b9b4ad8cd6856e70ec433f1ff7384c38f17b165591a4ad1",
                "0e2d2e1cb5b8ccd10206f14b3f1ac8585c1392d931daae02bc57b88797399e9c",
                "6514895d044cf16b7520829fa737277326c29c274cc270c30c3abf90931909e6",
                "9f30db53cf31d2b13f133f9464ebb0732d1470d2cd9936ce367507ed8a235e5f",
            ],
            geometry_cache: "9d83a2eaddd0bc833b84813f8085debcaa1ce73de4bde795628aa1c6552e7571",
        }),
        _ => Err(invalid("unsupported Beaver crossing plan and geometry pair").into()),
    }
}

pub(crate) fn require_profile(sources: &ProjectSources, manifest: &Value) -> R<()> {
    if !sources.english
        || sources.sediment_active
        || sources.mapper.is_some()
        || sources.projection.is_some()
        || sources.gridded_dss.is_some()
    {
        return Err(invalid("unsupported stock Beaver crossing profile").into());
    }
    let revision = revision(sources)?;
    for (role, hash) in ["project", "plan", "geometry", "unsteady"]
        .into_iter()
        .zip(revision.inputs)
    {
        if !crate::project_revision::role_matches(sources, manifest, role, hash) {
            return Err(invalid(&format!("unqualified Beaver crossing {role} revision")).into());
        }
    }
    Ok(())
}

pub(crate) fn require_geometry(
    schema: &Value,
    directory: &Path,
    sources: &ProjectSources,
) -> R<()> {
    let row = crate::provenance_pin::encroachment_row(
        sources.project.file_name().and_then(|name| name.to_str()),
        &sources.plan_number,
        &sources.geometry_number,
    );
    if schema_fingerprint_with_fill_values(schema, directory)? != revision(sources)?.geometry_cache
        && !match row {
            Some(row) => crate::provenance_pin::admits(row, schema, directory)?,
            None => false,
        }
    {
        return Err(invalid(
            "stock Beaver crossing requires its qualified refreshed 7.0.2 geometry",
        )
        .into());
    }
    Ok(())
}

pub(crate) fn append(enc: &mut Encoder<'_>, schema: &mut Value, sources: &ProjectSources) -> R<()> {
    let profile = revision(sources)?.profile;
    stock_1d::append_for(enc, schema, sources, profile)?;
    if profile == StorageRatingProfile::Bridge {
        append_high_water_marks(enc, schema, sources)?;
    }
    Ok(())
}

pub(crate) fn boundary(sources: &ProjectSources) -> R<Vec<u8>> {
    let profile = revision(sources)?.profile;
    let gate_records = if profile == StorageRatingProfile::LateralGate {
        gate_records_for(sources, 1)?
    } else {
        "       0       0       0       0\n".to_owned()
    };
    stock_1d::boundary_for(sources, profile, &gate_records)
}

fn append_high_water_marks(
    enc: &mut Encoder<'_>,
    schema: &mut Value,
    sources: &ProjectSources,
) -> R<()> {
    const OBSERVED: &str = "/Event Conditions/Observed Data";
    const HIGH_WATER_MARKS: &str = "/Event Conditions/Observed Data/High Water Mark";
    // HDF5 compound Type and Name are 30-byte null-padded names. The Value
    // member is one little-endian float32 at offset 60.
    const MARK_TYPE: &str = concat!(
        "0300160300004000000054797065000000000000000000000000000000000000000000000000000000000000000000000000130000001e000000",
        "4e616d65000000001e00000000000000000000000000000000000000000000000000000000000000130000001e000000",
        "56616c75650000003c0000000000000000000000000000000000000000000000000000000000000011201f000400000000002000170800177f000000",
    );
    let flow = fs::read_to_string(&sources.unsteady)?;
    let cache = Hdf5File::open(&sources.geometry_hdf)?;
    let nodes = cache.dataset("/Geometry/GeomPreprocess/Node Info/Node Attributes")?;
    let mut raw = Vec::new();
    for record in flow
        .lines()
        .filter_map(|line| line.strip_prefix("Observed HWM="))
    {
        let fields: Vec<_> = record.split(',').map(str::trim).collect();
        let &[river, reach, station, "", level] = fields.as_slice() else {
            return Err(invalid("invalid authored Beaver high-water mark location").into());
        };
        junction_hdf::node_index(&nodes, [river, reach, station])?;
        let name = format!("{river}, {reach} ({station})");
        let level: f32 = level.parse()?;
        if name.len() > 30 || !name.is_ascii() || !level.is_finite() {
            return Err(invalid("invalid authored Beaver high-water mark").into());
        }
        let mut mark = [0; 64];
        mark[..2].copy_from_slice(b"XS");
        mark[30..30 + name.len()].copy_from_slice(name.as_bytes());
        mark[60..].copy_from_slice(&level.to_le_bytes());
        raw.extend(mark);
    }
    if raw.is_empty() {
        return Err(invalid("missing authored Beaver high-water marks").into());
    }
    schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing Beaver HDF groups"))?
        .extend([
            group(OBSERVED, vec![]),
            group(
                HIGH_WATER_MARKS,
                vec![enc.string("Data Type", &["Constant"], false)?],
            ),
        ]);
    let path = format!("{HIGH_WATER_MARKS}/Attributes");
    let mut attributes = dataset(
        enc.data(&path, Some(vec![raw.len() / 64]), MARK_TYPE, 64, &raw)?,
        vec![],
    );
    attributes["max_shape"] = json!([u64::MAX]);
    schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing Beaver HDF datasets"))?
        .push(attributes);
    Ok(())
}
