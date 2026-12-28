//! Source-built pre-solve assembly for the same-area p01 profiles (WA2 7.0.1, WA3 7.0.2).

use crate::{
    CONDITIONS, Encoder, R, dataset, davis_sidecars, event_date, external_faces,
    geometry_source::{area_node, schema_fingerprint},
    group, invalid, invoke_writer, one_core, parse_dates,
    same_area::{self, Profile},
    source::{self, ProjectSources},
    stage_publication, value, wa2_dss, wa2_execution, wa2_metadata,
};
use hdf5_reader::Hdf5File;
use serde_json::{Value, json};
use std::{fs, path::Path};

pub(crate) fn binding_attrs(
    encoder: &mut Encoder<'_>,
    label: &str,
    binding: external_faces::Binding,
) -> R<Vec<Value>> {
    Ok(vec![
        encoder.string("BC Line", &[label], false)?,
        encoder.string("Check TW Stage", &["False"], false)?,
        encoder.i32s("Face Indexes", &binding.faces, true)?,
        encoder.i32s("Face Point Indexes", &binding.points, true)?,
        encoder.f32s(
            "Face Fraction",
            &binding.fractions,
            Some(vec![binding.faces.len()]),
        )?,
    ])
}

pub(crate) fn append(
    encoder: &mut Encoder<'_>,
    schema: &mut Value,
    inputs: &ProjectSources,
    profile: &Profile,
) -> R<Value> {
    let area = same_area::area_name(&fs::read_to_string(&inputs.geometry)?, profile)?;
    let area = area.as_str();
    let file = Hdf5File::open(&inputs.geometry_hdf)?;
    let node = area_node(&file, area)?;
    let mut bindings = external_faces::read_deriving_missing(&file, area)?;
    let mut flow_hydrographs = false;
    let (forcing, mut receipt) = wa2_dss::read(&inputs.plan, &inputs.unsteady, profile.dss)?;
    let plan = fs::read_to_string(&inputs.plan)?;
    let (start, end) = parse_dates(&plan)?;
    let window = end - start;
    let (start, end) = (event_date(start), event_date(end));
    let mut boundary_receipts = Vec::new();
    let mut written = Vec::new();
    for boundary in forcing {
        let metadata = boundary.metadata;
        let text = |key: &str| {
            metadata[key]
                .as_str()
                .ok_or_else(|| invalid(&format!("missing forcing field {key}")))
        };
        if text("area")? != area {
            return Err(invalid("forcing must address the compiled area").into());
        }
        let mut attrs = vec![
            encoder.string("2D Flow Area", &[area], false)?,
            encoder.i32s("Node Index", &[node], false)?,
            encoder.string("Interval", &["Days"], false)?,
            encoder.string("Data Type", &[text("data_type")?], false)?,
            encoder.string("Start Date", &[&start], false)?,
            encoder.string("End Date", &[&end], false)?,
        ];
        let line = text("boundary_line")?;
        if !line.is_empty() {
            let binding = bindings
                .remove(line)
                .ok_or_else(|| invalid("flow hydrograph has no geometry binding"))?;
            if binding.faces.is_empty() {
                return Err(invalid("flow hydrograph line has no external faces").into());
            }
            attrs.extend(binding_attrs(encoder, line, binding)?);
            let slope = metadata["distribution_slope"]
                .as_f64()
                .ok_or_else(|| invalid("missing DSS flow distribution slope"))?
                as f32;
            attrs.push(encoder.f32s("EG Slope For Distributing Flow", &[slope], None)?);
            flow_hydrographs = true;
        }
        let rows = boundary.rows;
        let item = encoder.f32s(
            text("hdf_path")?,
            rows.as_flattened(),
            Some(vec![rows.len(), 2]),
        )?;
        written.push(dataset(item, attrs));
        boundary_receipts.push(metadata);
    }

    let unsteady = fs::read_to_string(&inputs.unsteady)?;
    if matches!(profile.dss, same_area::DssRules::LegacyInlineFlows) {
        let mut count = 0;
        for block in unsteady.split("\nBoundary Location=").skip(1) {
            if value(block, "Flow Hydrograph").is_err() {
                continue;
            }
            let location = block
                .lines()
                .next()
                .unwrap_or("")
                .split(',')
                .map(str::trim)
                .collect::<Vec<_>>();
            let ["", "", "", "", "", bound_area, "", label] = location.as_slice() else {
                return Err(invalid("expected an inline 2D flow boundary").into());
            };
            if *bound_area != area
                || value(block, "Interval")? != "1HOUR"
                || value(block, "Use DSS")? != "False"
                || value(block, "Use Fixed Start Time")? != "False"
                || value(block, "Is Critical Boundary")? != "False"
            {
                return Err(invalid("unqualified inline hourly boundary").into());
            }
            let series = crate::read_series(block, "Flow Hydrograph")?;
            let n = usize::try_from(window.num_seconds())?.div_ceil(3600) + 1;
            if series.len() < n {
                return Err(invalid("incomplete inline hydrograph").into());
            }
            let rows: Vec<_> = series[..n]
                .iter()
                .enumerate()
                .flat_map(|(i, &v)| [i as f32 / 24., v])
                .collect();
            let binding = bindings
                .remove(*label)
                .ok_or_else(|| invalid("inline flow boundary has no binding"))?;
            let mut attrs = binding_attrs(encoder, label, binding)?;
            attrs.extend([
                encoder.string("2D Flow Area", &[area], false)?,
                encoder.i32s("Node Index", &[node], false)?,
                encoder.string("Interval", &["Days"], false)?,
                encoder.string("Data Type", &["INST-VAL"], false)?,
                encoder.string("Start Date", &[&start], false)?,
                encoder.string("End Date", &[&end], false)?,
                encoder.f32s(
                    "EG Slope For Distributing Flow",
                    &[value(block, "Flow Hydrograph Slope")?.parse()?],
                    None,
                )?,
            ]);
            let name = format!("{CONDITIONS}/Flow Hydrographs/2D: {area} BCLine: {label}");
            written.push(dataset(
                encoder.f32s(&name, &rows, Some(vec![n, 2]))?,
                attrs,
            ));
            count += 1;
        }
        if count != 10 {
            return Err(
                invalid("the inline-inflow profile requires ten inline hydrographs").into(),
            );
        }
        flow_hydrographs = true;
    }
    let mut normal_count = 0;
    for block in unsteady.split("\nBoundary Location=").skip(1) {
        let Ok(slope) = value(block, "Friction Slope") else {
            continue;
        };
        let location: Vec<_> = block
            .lines()
            .next()
            .unwrap_or("")
            .split(',')
            .map(str::trim)
            .collect();
        let ["", "", "", "", "", location_area, "", label] = location.as_slice() else {
            return Err(invalid("invalid normal-depth boundary location").into());
        };
        if *location_area != area {
            return Err(invalid("normal-depth boundary addresses another area").into());
        }
        let slope: f32 = slope.parse()?;
        if !slope.is_finite() || slope <= 0.0 {
            return Err(invalid("invalid normal-depth slope").into());
        }
        let binding = bindings
            .remove(*label)
            .ok_or_else(|| invalid("normal depth has no geometry binding"))?;
        if binding.faces.is_empty() {
            return Err(invalid("normal-depth boundary line has no external faces").into());
        }
        let mut attrs = binding_attrs(encoder, label, binding)?;
        attrs.extend([
            encoder.string("2D Flow Area", &[area], false)?,
            encoder.i32s("Node Index", &[node], false)?,
        ]);
        let name = format!("{CONDITIONS}/Normal Depths/2D: {area} BCLine: {label}");
        written.push(dataset(
            encoder.f32s(&name, &[slope], Some(vec![1]))?,
            attrs,
        ));
        normal_count += 1;
    }
    if profile
        .normal_depths
        .is_some_and(|expected| normal_count != expected)
        || normal_count == 0
        || !bindings.is_empty()
    {
        return Err(invalid("unresolved external boundary bindings").into());
    }

    let startup = encoder.string("Startup Mode", &["Computed"], false)?;
    schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing geometry groups"))?
        .extend([
            group("/Event Conditions/Unsteady", vec![]),
            group(
                "/Event Conditions/Unsteady/Initial Conditions",
                vec![startup],
            ),
            group(CONDITIONS, vec![]),
        ]);
    // Native creates the flow-hydrograph group only when a discharge boundary exists.
    if flow_hydrographs {
        groups_mut(schema)?.push(group(&format!("{CONDITIONS}/Flow Hydrographs"), vec![]));
    }
    groups_mut(schema)?.extend([
        group(&format!("{CONDITIONS}/Normal Depths"), vec![]),
        group(&format!("{CONDITIONS}/Precipitation Hydrographs"), vec![]),
    ]);
    schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing geometry datasets"))?
        .extend(written);
    receipt["boundaries"] = json!(boundary_receipts);
    Ok(receipt)
}

fn groups_mut(schema: &mut Value) -> R<&mut Vec<Value>> {
    schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing geometry groups").into())
}

pub(crate) fn build(
    sources: &ProjectSources,
    writer: &Path,
    destination: &Path,
    profile: &Profile,
    admission: Option<&Value>,
) -> R<()> {
    let inputs = sources.manifest()?;
    require_profile(sources, &inputs, profile)?;
    if admission.is_some() {
        require_one_core_plan(sources)?;
    }
    let (_lock, stage) = stage_publication(destination)?;
    let schema_dir = stage.path().join("schema");
    invoke_writer(
        writer,
        &[Path::new("export"), &sources.geometry_hdf, &schema_dir],
    )?;
    let mut schema: Value = serde_json::from_slice(&fs::read(schema_dir.join("schema.json"))?)?;
    let geometry_fingerprint = schema_fingerprint(&schema, &schema_dir)?;
    if geometry_fingerprint != profile.geometry_fingerprint {
        return Err(invalid(&format!(
            "{} requires the qualified {} geometry payload (observed fingerprint {geometry_fingerprint})",
            profile.name,
            profile.release.banner()
        ))
        .into());
    }

    let mut encoder = Encoder {
        dir: &schema_dir,
        next: 0,
    };
    let turbulence = wa2_metadata::append(&mut encoder, &mut schema, sources, profile)?;
    if admission.is_some() {
        one_core::apply(
            &mut encoder,
            &mut schema,
            one_core::CoreParameters::OneDimensional,
        )?;
    }
    let forcing = append(&mut encoder, &mut schema, sources, profile)?;
    let writer_schema = schema_dir.join("rust-plan-schema.json");
    fs::write(&writer_schema, serde_json::to_vec_pretty(&schema)?)?;

    let output = stage.path().join("bundle");
    fs::create_dir(&output)?;
    let [hdf_name, b_name, x_name] = sources.solver_names()?;
    invoke_writer(writer, &[&writer_schema, &output.join(&hdf_name)])?;
    fs::write(
        output.join(&b_name),
        davis_sidecars::wa2_boundary(sources, profile)?,
    )?;
    fs::write(
        output.join(&x_name),
        wa2_execution::compile(sources, profile)?,
    )?;
    let plan_name = sources
        .plan
        .file_name()
        .ok_or_else(|| invalid("missing plan filename"))?;
    fs::copy(&sources.plan, output.join(plan_name))?;
    let mut paths = [hdf_name.as_os_str(), &b_name, &x_name, plan_name]
        .into_iter()
        .map(std::path::PathBuf::from)
        .collect::<Vec<_>>();
    let project_root = sources.unsteady.canonicalize()?;
    let project_root = project_root
        .parent()
        .ok_or_else(|| invalid("missing project directory"))?;
    let boundaries = forcing["boundaries"]
        .as_array()
        .ok_or_else(|| invalid("missing DSS input inventory"))?;
    for boundary in boundaries {
        let dss = &boundary["dss"];
        let path = dss["path"]
            .as_str()
            .ok_or_else(|| invalid("missing DSS source"))?;
        let path = Path::new(path);
        let relative = path.strip_prefix(project_root)?;
        let staged = output.join(relative);
        fs::create_dir_all(
            staged
                .parent()
                .ok_or_else(|| invalid("missing DSS output directory"))?,
        )?;
        fs::copy(path, &staged)?;
        if source::assessment(path)? != *dss
            || source::assessment(&staged)?["sha256"] != dss["sha256"]
        {
            return Err(invalid("DSS6 source changed during compilation").into());
        }
        paths.push(relative.to_path_buf());
    }
    let outputs = paths
        .into_iter()
        .map(|path| {
            let mut record = source::assessment(&output.join(&path))?;
            record["path"] = json!(path);
            Ok(record)
        })
        .collect::<R<Vec<_>>>()?;
    if sources.manifest()? != inputs || outputs[3]["sha256"] != inputs["inputs"]["plan"]["sha256"] {
        return Err(invalid("source inputs changed during compilation").into());
    }
    let mut receipt = json!({
        "schema_version": 1,
        "profile": profile.name,
        "input_manifest": inputs,
        "geometry_fingerprint": geometry_fingerprint,
        "boundary_forcing": forcing,
        "outputs": outputs,
    });
    if let Some(evidence) = admission {
        receipt["one_core_feature_admission"] = evidence.clone();
    }
    // Present only when the plan text carries a turbulence block, so a plan without one keeps
    // a byte-identical receipt.
    if let Some(record) = turbulence {
        receipt["plan_text_turbulence"] = record;
    }
    fs::write(
        output.join("build-receipt.json"),
        serde_json::to_vec_pretty(&receipt)?,
    )?;
    fs::rename(output, destination)?;
    Ok(())
}

/// The single-core route requires the authored plan to pin one 2D core.
fn require_one_core_plan(sources: &ProjectSources) -> R<()> {
    one_core_plan_text(&fs::read_to_string(&sources.plan)?)
}

fn one_core_plan_text(plan: &str) -> R<()> {
    // 6.x text keeps the setting under the area name; 5.x text keeps one global setting.
    let settings = plan
        .split_once("\nUNET D2 Name=")
        .map_or(plan, |(_, area)| area);
    if value(settings, "UNET D2 Cores")? != "1" {
        return Err(invalid("--cores 1 requires an authored single-core 2D plan").into());
    }
    Ok(())
}

fn require_profile(sources: &ProjectSources, manifest: &Value, profile: &Profile) -> R<()> {
    if sources.plan_number != "01"
        || sources.geometry_number != "01"
        || !profile.admits_project(&sources.project)
        || sources.unsteady.extension().and_then(|name| name.to_str()) != Some("u01")
        || !sources.english
        || sources.sediment_active
        || sources.gridded_dss.is_some()
    {
        return Err(invalid(&format!(
            "unsupported {} p01/g01/u01 precompute profile",
            profile.name
        ))
        .into());
    }
    for (role, expected) in profile.pins {
        if expected.is_empty() || manifest["inputs"][role]["sha256"] != expected {
            return Err(invalid(&format!("unqualified {} {role} revision", profile.name)).into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_core_plan_reads_named_and_global_settings() {
        assert!(one_core_plan_text("UNET D2 Cores= 1\n").is_ok());
        assert!(one_core_plan_text("UNET D2 Cores= 0\n").is_err());
        assert!(one_core_plan_text("UNET D2 Cores= 8\nUNET D2 Name=A\nUNET D2 Cores= 1\n").is_ok());
        assert!(
            one_core_plan_text("UNET D2 Cores= 1\nUNET D2 Name=A\nUNET D2 Cores= 4\n").is_err()
        );
        assert!(one_core_plan_text("UNET D1 Cores= 1\n").is_err());
    }
}
