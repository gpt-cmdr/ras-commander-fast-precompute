//! Source-built plan HDF qualification for Bald Eagle storage-area profiles.

use crate::{
    Encoder, R, bald_eagle_event, bald_eagle_g01_x, bald_eagle_plan, bald_eagle_sidecar,
    geometry_source, invalid, invoke_writer, parse_dates,
    source::{ProjectSources, assessment},
    stage_publication, value,
};
use serde_json::{Value, json};
use std::{fs, path::Path};

#[derive(Clone, Copy)]
pub(crate) enum Release {
    V701,
    V702,
}

impl Release {
    fn version(self) -> &'static str {
        match self {
            Self::V701 => "7.0.1",
            Self::V702 => "7.0.2",
        }
    }

    pub(crate) fn banner(self) -> &'static str {
        match self {
            Self::V701 => bald_eagle_sidecar::RELEASE,
            Self::V702 => "HEC-RAS 7.0.2 October 2026",
        }
    }
}

fn require_profile(
    sources: &ProjectSources,
    manifest: &Value,
    primary_geometry: bool,
) -> R<Release> {
    const G01: &str = "a6790d0f1867a9f994c2c8e5f8eac0c053d0afc34343ffa1d3f4651a6572eb58";
    const G01_STOCK_CACHE: &str =
        "3ca8e37368efb346a2e69153e23760a52f37d5e845878a0ec075a77064a9f373";
    const U01: &str = "4c372e3c447cd8bd2b303747a5c4b7b520ae60778604336992b9d013a8f506d6";
    let (geometry, plan_hash, geometry_source_hash, geometry_hdf_hash, flow_hash) =
        match sources.plan_number.as_str() {
            "01" => (
                "01",
                "18ce65bf5f77ffcc1742a761b5ee0b5d58cf9b834c0a9d5a6d3b85955136372d",
                G01,
                "09ff0214677c99e82fc7660e805d8ee234d87f978a9f24f5bceb7bdd21b1cf86",
                U01,
            ),
            "02" => (
                "01",
                "4fe57c41303a87bb1762aa87dcf491fad3b6c6c5d35e56e92d73cfc07e20b557",
                G01,
                "fa5a6fe7d8f451797cb615da7c615b429f519e94e60e4e7a54c72d19afc49f95",
                U01,
            ),
            "04" => (
                "13",
                "2f4308dd1ea5010b4fd4e64de90f6d7ce247e2754e90f7f5025c245e8607e80d",
                "41e2e951e20dbacfb98f38bdfe7292e5c87571c9d2b203816ef5a24d697c8a5f",
                "c03620eda613e2edc400b913e4fb87b8f687f25296a959fcc4b6deb239bce4cd",
                U01,
            ),
            "19" => (
                "12",
                "fb6065673e9837a3eaa3b1cfb9576b44ff9c1246cce1c3153ef30cdde915baf9",
                "1cc541af33c3c45db3d02ca7d42e57c46839e0e702ee181bbff610a5d96d8acd",
                "b68b78c0dc854a2d5de2962466914416db5426f6365f1a74add073ce4ecf6b18",
                "bef466e1a4da3343099ac3ae6f143d1ad63985a4ed2688995dfecb2d2a3d06b4",
            ),
            _ => return Err(invalid("no qualified Bald Eagle storage-area source profile").into()),
        };
    if sources.geometry_number != geometry
        || !sources.english
        || sources.sediment_active
        || sources.gridded_dss.is_some()
    {
        return Err(invalid(
            "Bald Eagle storage-area profile requires its pinned clear-water English geometry",
        )
        .into());
    }
    for (role, expected) in [
        (
            "project",
            "a112974c1216382971d60926aaf5f1d0324a4b3da0fe0309bd58e8d13f61a082",
        ),
        ("plan", plan_hash),
        ("geometry", geometry_source_hash),
        ("unsteady", flow_hash),
        (
            "projection",
            "2a9f311e4f888ebb17c49fb71d1152dbc9f993378f38eda19f2fb107944a9cc4",
        ),
    ] {
        if manifest["inputs"][role]["sha256"] != expected {
            return Err(invalid(&format!(
                "unsupported Bald Eagle g{geometry} source revision for {role}"
            ))
            .into());
        }
    }
    if primary_geometry {
        return Ok(Release::V702);
    }
    let cache = &manifest["inputs"]["geometry_hdf"]["sha256"];
    let cache_702 = match sources.plan_number.as_str() {
        "01" => Some("af71cfafa6a1b1ab9cc6f9860a347f12fe7eb55ab0c82dce659f8b9c50774dfd"),
        "02" => Some("809ac5ee1a188556b4460f545543ff996e2e72b3967bb7a65a68db8419eea59a"),
        _ => None,
    };
    if cache_702.is_some_and(|expected| cache == expected) {
        return Ok(Release::V702);
    }
    if geometry == "01" && cache == G01_STOCK_CACHE {
        return Err(invalid(
            "Bald Eagle stock g01.hdf lacks compiled node and weir connectivity; a qualified compiled geometry cache is required",
        )
        .into());
    }
    if cache != geometry_hdf_hash && matches!(sources.plan_number.as_str(), "04" | "19") {
        // The complete exported geometry is checked below for the 7.0.2 cases.
        return Ok(Release::V702);
    }
    if cache != geometry_hdf_hash {
        return Err(invalid(&format!(
            "unsupported Bald Eagle g{geometry} source revision for geometry_hdf"
        ))
        .into());
    }
    Ok(Release::V701)
}

fn area_settings(plan: &str) -> R<&str> {
    let mut parts = plan.split("\nUNET D2 Name=").skip(1);
    let area = parts
        .next()
        .ok_or_else(|| invalid("missing Bald Eagle 2D plan area"))?;
    let (name, settings) = area
        .split_once('\n')
        .ok_or_else(|| invalid("missing Bald Eagle 2D area settings"))?;
    if name.trim() != "BaldEagleCr" || parts.next().is_some() {
        return Err(invalid("expected one BaldEagleCr plan area").into());
    }
    Ok(settings)
}

fn area_parameters(plan: &str) -> R<(&str, &str, &str, f32)> {
    let settings = area_settings(plan)?;
    let (equation, turbulence) = match value(settings, "UNET D2 Equation")? {
        "0" => ("Diffusion Wave", "None"),
        "1" => ("SWE-ELM", "Non-Conservative"),
        _ => return Err(invalid("unsupported Bald Eagle g01 equation code").into()),
    };
    let solver = match value(settings, "UNET D2 SolverType") {
        Ok("Pardiso (Direct)") => "Pardiso",
        Err(_) => "PARDISO",
        _ => return Err(invalid("unsupported Bald Eagle g01 matrix solver").into()),
    };
    let ramp: f32 = value(settings, "UNET D2 TotalICTime")?.parse()?;
    if !ramp.is_finite() || ramp < 0.0 {
        return Err(invalid("invalid Bald Eagle g01 ramp duration").into());
    }
    Ok((equation, solver, turbulence, ramp))
}

fn require_storage_702_geometry(
    schema: &Value,
    dir: &Path,
    geometry: &str,
    release: Release,
) -> R<()> {
    if !matches!(release, Release::V702) {
        return Ok(());
    }
    let expected = match geometry {
        "12" => "67b13ebecd5d2b8fc1d353f97f2e85c4bea220c0d06b052eb849b5ee1f94a538",
        "13" => "5c83e26904d537d5cd428a55d4b66c1aadf36ed3eb1ff297ff4832e5f210195e",
        _ => return Ok(()),
    };
    if geometry_source::schema_fingerprint_with_fill_values(schema, dir)? != expected {
        return Err(
            invalid("Bald Eagle requires its qualified 7.0.2 refreshed storage geometry").into(),
        );
    }
    Ok(())
}

pub(crate) fn plan_parameters(encoder: &mut Encoder<'_>, plan: &str) -> R<Vec<Value>> {
    let (equation, solver, turbulence, ramp) = area_parameters(plan)?;
    let fraction: f32 = value(area_settings(plan)?, "UNET D2 RampUpFraction")?.parse()?;
    let requested_cores: i32 = value(plan, "UNET D2 Cores")?.parse()?;
    if !(0.0..=1.0).contains(&fraction) || requested_cores < 0 {
        return Err(invalid("invalid Bald Eagle 2D ramp fraction or core count").into());
    }
    let mut attributes = vec![
        encoder.string("2D Equation Set", &[equation], true)?,
        encoder.string("2D Matrix Solver", &[solver], true)?,
        encoder.string("2D Turbulence Formulation", &[turbulence], true)?,
        encoder.f32s(
            "2D Initial Conditions Ramp Up Time (hrs)",
            &[ramp],
            Some(vec![1]),
        )?,
        encoder.f32s(
            "2D Boundary Condition Ramp Up Fraction",
            &[fraction],
            Some(vec![1]),
        )?,
    ];
    if requested_cores > 0 {
        attributes.push(encoder.i32s("2D Cores (per mesh)", &[requested_cores], true)?);
    }
    Ok(attributes)
}

pub(crate) fn boundary_sidecar(sources: &ProjectSources, release: &str) -> R<Vec<u8>> {
    let file = hdf5_reader::Hdf5File::open(&sources.geometry_hdf)?;
    let nodes = file.dataset("/Geometry/GeomPreprocess/Node Info/Node Attributes")?;
    let bytes = nodes.read_raw_bytes()?;
    let (row_width, _, _) = geometry_source::compound(&nodes, "Type")?;
    let find_node = |fields: &[(&str, &str)]| -> R<u32> {
        let members = fields
            .iter()
            .map(|(name, expected)| {
                let (_, offset, width) = geometry_source::compound(&nodes, name)?;
                Ok((offset, width, *expected))
            })
            .collect::<R<Vec<_>>>()?;
        let mut ids = bytes
            .chunks_exact(row_width)
            .enumerate()
            .filter_map(|(index, row)| {
                members
                    .iter()
                    .all(|(at, len, value)| {
                        geometry_source::trim_field(&row[*at..*at + *len])
                            .is_ok_and(|text| text == *value)
                    })
                    .then_some(index + 1)
            });
        let index = ids
            .next()
            .ok_or_else(|| invalid("missing g01 boundary sidecar node"))?;
        if ids.next().is_some() || !bytes.len().is_multiple_of(row_width) {
            return Err(invalid("ambiguous g01 boundary sidecar node").into());
        }
        Ok(u32::try_from(index)?)
    };
    let reservoir_node = find_node(&[("Type", "Storage Area"), ("Name", "Reservoir Pool")])?;
    let initial_node = find_node(&[
        ("Type", "Cross Section"),
        ("River", "Fake River"),
        ("Reach", "Fake Reach"),
        ("Station", "100"),
    ])?;
    let connections = geometry_source::connection_ids(&file)?;
    let bindings: Vec<_> = connections
        .iter()
        .map(|(name, id)| (name.as_str(), *id))
        .collect();
    bald_eagle_sidecar::compile_g01_boundary(
        release,
        &fs::read_to_string(&sources.project)?,
        &fs::read_to_string(&sources.plan)?,
        &fs::read_to_string(&sources.geometry)?,
        &fs::read_to_string(&sources.unsteady)?,
        &bindings,
        initial_node,
        reservoir_node,
    )
    .map_err(|message| invalid(&message).into())
}

/// Publish the selected artifacts from pinned authored inputs and compiled geometry.
pub(crate) fn build(
    sources: &ProjectSources,
    writer: &Path,
    destination: &Path,
    full_bundle: bool,
    one_core: bool,
    geometry_refresh: Option<&Path>,
    primary_geometry: bool,
) -> R<()> {
    let input_manifest = sources.manifest()?;
    let release = require_profile(sources, &input_manifest, primary_geometry)?;
    if one_core && !matches!(release, Release::V702) {
        return Err(invalid("--cores 1 requires a 7.0.2 BaldEagleCrkMulti2D profile").into());
    }
    let (_lock, stage) = stage_publication(destination)?;
    let schema_dir = stage.path().join("schema");
    invoke_writer(
        writer,
        &[Path::new("export"), &sources.geometry_hdf, &schema_dir],
    )?;
    let mut schema: Value = serde_json::from_slice(&fs::read(schema_dir.join("schema.json"))?)?;
    let admitted_primary = if primary_geometry {
        Some(crate::bald_eagle_primary_geometry::verify(
            sources,
            &schema,
            &schema_dir,
        )?)
    } else {
        require_storage_702_geometry(&schema, &schema_dir, &sources.geometry_number, release)?;
        None
    };
    let mut encoder = Encoder {
        dir: &schema_dir,
        next: 0,
    };
    let plan = fs::read_to_string(&sources.plan)?;
    let (start, end) = parse_dates(&plan)?;
    bald_eagle_plan::append(&mut encoder, &mut schema, sources, start, end)?;
    bald_eagle_event::append_g01(&mut encoder, &mut schema, sources)?;
    if one_core {
        crate::one_core::apply(
            &mut encoder,
            &mut schema,
            crate::one_core::CoreParameters::Mesh,
        )?;
    }
    let refreshed = geometry_refresh
        .map(|cache| {
            crate::bald_eagle_geometry_refresh::apply(
                writer,
                &sources.geometry_hdf,
                cache,
                &schema_dir,
                &mut schema,
                None,
            )
        })
        .transpose()?;
    let plan_schema = schema_dir.join("plan.json");
    fs::write(&plan_schema, serde_json::to_vec_pretty(&schema)?)?;
    let output_dir = stage.path().join("bundle");
    fs::create_dir(&output_dir)?;
    let [hdf_name, boundary_name, execution_name] = sources.solver_names()?;
    let hdf = output_dir.join(&hdf_name);
    invoke_writer(writer, &[&plan_schema, &hdf])?;
    let boundary = output_dir.join(&boundary_name);
    fs::write(&boundary, boundary_sidecar(sources, release.banner())?)?;
    let mut names = vec![hdf_name, boundary_name];
    if full_bundle {
        let geometry = fs::read_to_string(&sources.geometry)?;
        let layout = match sources.geometry_number.as_str() {
            "01" => bald_eagle_g01_x::Layout::G01,
            "12" => bald_eagle_g01_x::Layout::G12,
            "13" => bald_eagle_g01_x::Layout::G13,
            _ => return Err(invalid("unsupported Bald Eagle storage execution layout").into()),
        };
        let execution =
            bald_eagle_g01_x::compile(&schema, &schema_dir, &plan, &geometry, release, layout)?;
        fs::write(output_dir.join(&execution_name), execution)?;
        let plan_name = sources
            .plan
            .file_name()
            .ok_or_else(|| invalid("missing plan filename"))?;
        if one_core {
            crate::one_core::stage_plan(&sources.plan, &output_dir.join(plan_name))?;
        } else {
            fs::copy(&sources.plan, output_dir.join(plan_name))?;
        }
        names.extend([execution_name, plan_name.to_owned()]);
    }
    if sources.manifest()? != input_manifest {
        return Err(invalid("source inputs changed during Bald Eagle g01 compilation").into());
    }
    let outputs = names
        .into_iter()
        .map(|name| {
            let mut artifact = assessment(&output_dir.join(&name))?;
            artifact["path"] = json!(Path::new(&name));
            Ok(artifact)
        })
        .collect::<R<Vec<_>>>()?;
    let mut receipt = json!({
        "schema_version": 1,
        "scope": if admitted_primary.is_some() {
            "source-built plan HDF and both sidecars using content-qualified primary geometry"
        } else if full_bundle {
            "source-built plan HDF and both sidecars using pinned compiled geometry"
        } else {
            "source-built plan HDF and boundary sidecar using pinned compiled geometry"
        },
        "profile": format!("bald-eagle-{}-g{}-p{}", release.version(), sources.geometry_number, sources.plan_number),
        "input_manifest": input_manifest,
        "outputs": outputs,
    });
    if one_core {
        receipt["core_override"] = json!(1);
    }
    if let Some(identity) = refreshed {
        receipt["geometry_refresh"] = identity;
    }
    if let Some(identity) = admitted_primary {
        receipt["primary_geometry_admission"] = identity;
    }
    let receipt_name = if full_bundle {
        "build-receipt.json"
    } else {
        "qualification-receipt.json"
    };
    fs::write(
        output_dir.join(receipt_name),
        serde_json::to_vec_pretty(&receipt)?,
    )?;
    fs::rename(output_dir, destination)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn area_settings_take_precedence_over_general_equation() {
        let plan = "\
UNET D2 Equation=0
UNET D2 Name=BaldEagleCr
UNET D2 Equation=1
UNET D2 TotalICTime=2
";
        assert_eq!(
            area_parameters(plan).unwrap(),
            ("SWE-ELM", "PARDISO", "Non-Conservative", 2.0)
        );
        let diffusion =
            plan.replace("Equation=1", "Equation=0") + "UNET D2 SolverType=Pardiso (Direct)\n";
        assert_eq!(
            area_parameters(&diffusion).unwrap(),
            ("Diffusion Wave", "Pardiso", "None", 2.0)
        );
    }

    #[test]
    fn invalid_or_multiple_area_settings_fail_closed() {
        let plan = "Title=g01\nUNET D2 Name=BaldEagleCr\nUNET D2 Equation=2\n";
        assert!(area_parameters(plan).is_err());
        let plan = "Title=g01\nUNET D2 Name=BaldEagleCr\nUNET D2 Name=Other\n";
        assert!(area_parameters(plan).is_err());
    }
}
