//! HEC-RAS 6.6 one-core US Customary plan profiles.
use crate::{
    Encoder, R, bald_eagle_event, bald_eagle_p18, bald_eagle_plan, geometry_source, group, invalid,
    invoke_writer, junction_hdf, parse_dates, source::ProjectSources, weise_plan,
};
use serde_json::{Value, json};
use std::{fs, path::Path};

fn append(
    enc: &mut Encoder<'_>,
    schema: &mut Value,
    sources: &ProjectSources,
    project_filename: &str,
) -> R<()> {
    let plan = fs::read_to_string(&sources.plan)?;
    let (start, end) = parse_dates(&plan)?;
    match sources.plan_number.as_str() {
        #[cfg(feature = "dss")]
        "01" if sources.project.ends_with("MIDG02.prj")
            || sources.project.ends_with("UPGU3.prj") =>
        {
            crate::legacy66_texas::append(enc, schema, sources)?;
            crate::legacy66_rain::append(enc, schema, sources)?;
        }
        #[cfg(feature = "dss")]
        "01" => {
            let profile = crate::same_area::legacy_profile(&sources.project)?;
            crate::wa2_metadata::append(enc, schema, sources, &profile)?;
            crate::wa2_event::append(enc, schema, sources, &profile)?;
        }
        "02" => {
            let flow = fs::read_to_string(&sources.unsteady)?;
            junction_hdf::append_plan_with_output_interval(
                enc,
                schema,
                sources,
                "Mapping Interval",
            )?;
            weise_plan::append_2d_parameters(enc, &plan, schema, &["Perimeter 1"])?;
            let bc = "/Event Conditions/Unsteady/Boundary Conditions";
            schema["groups"]
                .as_array_mut()
                .ok_or_else(|| invalid("missing groups"))?
                .extend([
                    group(&format!("{bc}/Stage Hydrographs"), vec![]),
                    group(&format!("{bc}/Flow Hydrographs"), vec![]),
                ]);
            let arrays = [
                crate::chippewa_plan::emit_series(enc, schema, &flow, start, end, 0)?,
                crate::chippewa_plan::emit_series(enc, schema, &flow, start, end, 1)?,
                crate::dataset(
                    enc.string(
                        "/Plan Data/Plan Information/Debug Commands",
                        &[crate::value(&plan, "Extra Computation Commands")?],
                        true,
                    )?,
                    vec![],
                ),
            ];
            schema["datasets"]
                .as_array_mut()
                .ok_or_else(|| invalid("missing datasets"))?
                .extend(arrays);
        }
        "19" => {
            bald_eagle_plan::append_plan(enc, schema, sources, start, end, false)?;
            bald_eagle_event::append_g01(enc, schema, sources)?;
        }
        "18" => {
            let geom = fs::read_to_string(&sources.geometry)?;
            let flow = fs::read_to_string(&sources.unsteady)?;
            let (_, areas, _) = bald_eagle_p18::connection(&geom)?;
            let file = hdf5_reader::Hdf5File::open(&sources.geometry_hdf)?;
            junction_hdf::append_plan_with_output_interval(
                enc,
                schema,
                sources,
                "Mapping Interval",
            )?;
            weise_plan::append_2d_parameters(enc, &plan, schema, &areas)?;
            let bc = "/Event Conditions/Unsteady/Boundary Conditions";
            schema["groups"]
                .as_array_mut()
                .ok_or_else(|| invalid("missing groups"))?
                .extend([
                    group(&format!("{bc}/Normal Depths"), vec![]),
                    group(&format!("{bc}/Flow Hydrographs"), vec![]),
                ]);
            bald_eagle_p18::boundary_arrays(
                enc,
                &plan,
                &flow,
                areas,
                schema["datasets"]
                    .as_array_mut()
                    .ok_or_else(|| invalid("missing datasets"))?,
                Some(&file),
            )?;
        }
        #[cfg(feature = "dss")]
        "06" => {
            bald_eagle_plan::append_plan(enc, schema, sources, start, end, false)?;
            bald_eagle_event::append(enc, schema, sources, start, end)?;
            crate::bald_eagle_rain::append(enc, schema, sources)?;
        }
        _ => return Err(invalid("unqualified 6.6 plan").into()),
    }

    // Version 6.6 has no reproducibility-mode attribute. Its normal-depth
    // boundary records carry the water-surface distribution setting.
    for g in schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing 6.6 groups"))?
    {
        let is_params = g["name"] == "/Plan Data/Plan Parameters";
        let is_info = g["name"] == "/Plan Data/Plan Information";
        if !is_params && !is_info {
            continue;
        }
        let attrs = g["attrs"]
            .as_array_mut()
            .ok_or_else(|| invalid("missing plan attributes"))?;
        if is_params {
            attrs.retain(|v| v["name"] != "Reproducibility Mode");
            if sources.plan_number == "01" {
                if sources.project.ends_with("Amite_WA3.prj") {
                    // The WA3 plan has no 1D partial-inertia settings in the 6.6 handoff.
                    attrs.retain(|v| {
                        !v["name"]
                            .as_str()
                            .is_some_and(|n| n.starts_with("1D Partial Inertia"))
                    });
                }
                let extra: Vec<_> = plan
                    .lines()
                    .filter_map(|line| line.strip_prefix("HDF Additional Output Variable="))
                    .collect();
                if !extra.is_empty() {
                    attrs.push(enc.string("HDF Additional Output Variables", &extra, true)?);
                }
            }
        }
        for attr in attrs {
            let name = attr["name"]
                .as_str()
                .ok_or_else(|| invalid("missing attribute name"))?;
            if is_info && name == "Project Filename" {
                *attr = enc.string(name, &[project_filename], false)?;
            } else if is_params
                && (sources.plan_number == "02"
                    || sources.project.ends_with("MIDG02.prj")
                    || sources.project.ends_with("UPGU3.prj"))
            {
                // These single-area profiles use diffusion wave with no
                // turbulence. The 6.6 writer clears the dormant SWE coefficients.
                match name {
                    "Gravity" if sources.plan_number == "02" => {
                        *attr =
                            enc.f32s(name, &[crate::value(&plan, "UNET Gravity")?.parse()?], None)?
                    }
                    "2D Longitudinal Mixing Coefficient"
                    | "2D Transverse Mixing Coefficient"
                    | "2D Smagorinsky Mixing Coefficient" => {
                        *attr = enc.f32s(name, &[0.], Some(vec![1]))?
                    }
                    _ => {}
                }
            }
        }
    }
    for ds in schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing 6.6 datasets"))?
    {
        if ds["name"].as_str().is_some_and(|s| {
            s.starts_with("/Event Conditions/Unsteady/Boundary Conditions/Normal Depths/")
        }) {
            let attrs = ds["attrs"]
                .as_array_mut()
                .ok_or_else(|| invalid("missing normal depth attributes"))?;
            if !attrs.iter().any(|a| a["name"] == "BC Line WS") {
                attrs.push(enc.string("BC Line WS", &["Multiple"], false)?);
            }
        }
    }
    crate::one_core::apply(
        enc,
        schema,
        if sources.project.ends_with("Amite_WA3.prj")
            || crate::same_area::is_inline_inflow_project(&sources.project)
        {
            crate::one_core::CoreParameters::OneDimensional
        } else {
            crate::one_core::CoreParameters::Mesh
        },
    )?;
    Ok(())
}

const VERSION: &str = "HEC-RAS 6.6 September 2024";
const INPUTS: &str = include_str!("legacy66_inputs.json");
pub(crate) const RUNTIME_PROJECT: &str = "FAST_PRECOMPUTE_66_PROJECT_FILENAME";

/// These 6.6 raster timestamps depend on the file copy. This projection
/// applies only to the fingerprint, never to the emitted plan geometry.
pub(super) fn layer_stamp(group: &str, attr: &Value, dir: &Path) -> R<bool> {
    let name = attr["name"].as_str().unwrap_or_default();
    let Some(layer) = name
        .strip_suffix(" File Date")
        .or_else(|| name.strip_suffix(" Date Last Modified"))
    else {
        return Ok(false);
    };
    if !matches!(
        layer,
        "Infiltration" | "Percent Impervious" | "Land Cover" | "Sediment Bed Material"
    ) {
        return Ok(false);
    }
    if group != "/Geometry" {
        let Some(relative) = group.strip_prefix("/Geometry/2D Flow Areas/") else {
            return Ok(false);
        };
        let mut parts = relative.split('/');
        if parts.next().is_none_or(str::is_empty)
            || parts.next().is_some_and(|sub| sub != layer)
            || parts.next().is_some()
        {
            return Ok(false);
        }
    }
    let path = attr["data"]
        .as_str()
        .ok_or_else(|| invalid("missing raster timestamp payload"))?;
    Ok(crate::bald_eagle_g09_geometry::is_hec_ras_stamp(&fs::read(
        dir.join(path),
    )?))
}

fn legacy_banner(text: &str) -> bool {
    text.trim_end_matches([' ', '\0']) == VERSION
}

fn admission(version: &str) -> R<bool> {
    if legacy_banner(version) {
        return Ok(true);
    }
    if version.starts_with("HEC-RAS 6.") || version.starts_with("HEC-RAS 5.") {
        return Err(invalid(
            "unsupported legacy geometry version; expected HEC-RAS 6.6 September 2024",
        )
        .into());
    }
    Ok(false)
}

pub(crate) fn is_legacy(sources: &ProjectSources) -> R<bool> {
    let Ok(file) = hdf5_reader::Hdf5File::open(&sources.geometry_hdf) else {
        return Ok(false);
    };
    let version = file
        .root_group()
        .and_then(|root| root.attribute("File Version"))
        .and_then(|a| a.read_string());
    match version {
        Ok(text) => admission(&text),
        Err(_) => Ok(false),
    }
}

// A native remesh can change node numbering. Accept a second numbering only
// when its complete fingerprint has an independent pre-solve comparison.
fn geometry_matches(pin: &Value, produced: bool, hash: &str) -> bool {
    let variant = if produced { "cold" } else { "native_refresh" };
    pin["content"] == hash || pin[variant] == hash
}

fn check_inputs(manifest: &Value, pin: &Value) -> R<()> {
    let required = pin["inputs"]
        .as_object()
        .ok_or_else(|| invalid("unqualified HEC-RAS 6.6 plan"))?;
    let inputs = manifest["inputs"]
        .as_object()
        .ok_or_else(|| invalid("missing input revisions"))?;
    if required.len() + 1 != inputs.len() || !inputs.contains_key("geometry_hdf") {
        return Err(invalid("unexpected HEC-RAS 6.6 input set").into());
    }
    for (key, expected) in required {
        if inputs.get(key).and_then(|v| v["sha256"].as_str()) != expected.as_str() {
            return Err(invalid(&format!("6.6 input fingerprint mismatch for {key}")).into());
        }
    }
    Ok(())
}

// A UNC file path needs a server, a share and a file name: \\server\share\file.
fn is_unc_file(path: &str) -> bool {
    path.strip_prefix("\\\\").is_some_and(|rest| {
        let parts: Vec<&str> = rest.split('\\').collect();
        parts.len() >= 3 && parts.iter().all(|part| !part.trim().is_empty())
    })
}

// The boundary file stores the full Windows output DSS path. For a Linux
// build a caller can bind the target Windows project without accessing it.
pub(crate) fn checked_project_path(path: &str, basename: &str) -> R<String> {
    let normalized = path.replace('/', "\\");
    let bytes = normalized.as_bytes();
    let absolute = matches!(bytes,[drive,b':',b'\\',..] if drive.is_ascii_alphabetic())
        || is_unc_file(&normalized);
    if !absolute
        || !normalized.is_ascii()
        || bytes.iter().any(|c| c.is_ascii_control())
        || normalized.rsplit('\\').next() != Some(basename)
        || normalized.split('\\').any(|p| matches!(p, "." | ".."))
    {
        return Err(invalid(
            "6.6 requires an absolute Windows runtime path with the same project filename",
        )
        .into());
    }
    Ok(normalized)
}

pub(crate) fn build(sources: &ProjectSources, writer: &Path, destination: &Path) -> R<()> {
    let project = sources
        .project
        .file_name()
        .and_then(|v| v.to_str())
        .ok_or_else(|| invalid("invalid 6.6 project"))?;
    let plan = sources.plan_number.as_str();
    let pins: Value = serde_json::from_str(INPUTS)?;
    let (key, regional_dss) = match (project, plan) {
        ("BaldEagleDamBrk.prj", "19" | "18" | "06") | ("Chippewa_2D.prj", "02") => (plan, None),
        ("Amite_WA3.prj", "01") => ("wa3", Some("Input_DSS/WA3_hms_output.dss")),
        ("MIDG02.prj", "01") => ("midg02", None),
        ("UPGU3.prj", "01") => ("upgu3", Some("DSS_Input/UPGU2.dss")),
        (_, "01") if crate::same_area::is_inline_inflow_project(&sources.project) => {
            ("amite-inline", Some("Input_DSS/1pct.dss"))
        }
        _ => return Err(invalid("unqualified 6.6 project and plan").into()),
    };
    let pin = &pins[key];
    if !sources.english || sources.sediment_active || pin["geometry"] != sources.geometry_number {
        return Err(invalid("unqualified HEC-RAS 6.6 plan or geometry").into());
    }
    #[cfg(not(feature = "dss"))]
    if matches!(plan, "06" | "01") {
        return Err(invalid(crate::DSS_BUILD_REQUIRED).into());
    }
    // Additional, active DSS series are not part of the gridded-rain
    // inventory. The inline-inflow project has inactive DSS paths.
    let dss_relative = regional_dss.map(Path::new);
    let root = sources
        .project
        .parent()
        .ok_or_else(|| invalid("missing project root"))?;
    let snapshot = || -> R<Value> {
        let mut manifest = sources.manifest()?;
        if let Some(relative) = &dss_relative {
            manifest["inputs"]["boundary_dss"] = crate::source::assessment(&root.join(relative))?;
        }
        Ok(manifest)
    };
    let manifest = snapshot()?;
    check_inputs(&manifest, pin)?;
    let runtime = match std::env::var_os(RUNTIME_PROJECT) {
        Some(v) => v
            .into_string()
            .map_err(|_| invalid("invalid runtime project name"))?,
        None => std::path::absolute(&sources.project)?
            .to_str()
            .ok_or_else(|| invalid("invalid project path"))?
            .to_owned(),
    };
    let path = checked_project_path(&runtime, project)?;
    let (_lock, stage) = crate::stage_publication(destination)?;
    let dir = stage.path().join("schema");
    invoke_writer(writer, &[Path::new("export"), &sources.geometry_hdf, &dir])?;
    let mut schema: Value = serde_json::from_slice(&fs::read(dir.join("schema.json"))?)?;
    // Native 6.6 copies the geometry producer into the temporary plan.
    // Ignore it only in the admission copy, not in the schema we emit.
    let (produced, hash) = {
        let mut admission = schema.clone();
        let produced = geometry_source::remove_fast_preprocess_producer(&mut admission);
        if produced {
            let file = hdf5_reader::Hdf5File::open(&sources.geometry_hdf)?;
            let marker = file
                .root_group()?
                .attribute(geometry_source::FAST_PREPROCESS_PRODUCER)?
                .read_string()?;
            if marker.trim_end_matches([' ', '\0']) != "ras-preprocess build-hdf" {
                return Err(invalid("unrecognized 6.6 preprocessing marker").into());
            }
        }
        let hash = geometry_source::legacy66_fingerprint(&admission, &dir)?;
        (produced, hash)
    };
    if !geometry_matches(pin, produced, &hash) {
        return Err(invalid(&format!(
            "6.6 geometry fingerprint mismatch for p{plan}: {hash}"
        ))
        .into());
    }
    let mut enc = Encoder { dir: &dir, next: 0 };
    append(&mut enc, &mut schema, sources, &path)?;
    let sidecars = crate::legacy66_sidecars::compile(sources, &schema, &dir, &path)?;
    let schema_file = dir.join("plan.json");
    fs::write(&schema_file, serde_json::to_vec(&schema)?)?;
    let out = stage.path().join("bundle");
    fs::create_dir(&out)?;
    let [hdf, b, x] = sources.solver_names()?.map(std::path::PathBuf::from);
    let plan_name = Path::new(
        sources
            .plan
            .file_name()
            .ok_or_else(|| invalid("missing 6.6 plan name"))?,
    )
    .to_owned();
    invoke_writer(writer, &[&schema_file, &out.join(&hdf)])?;
    fs::write(out.join(&b), sidecars.boundary)?;
    fs::write(out.join(&x), sidecars.execution)?;
    fs::copy(&sources.plan, out.join(&plan_name))?;
    let mut names = vec![hdf, b, x, plan_name];
    let mut copy_dss = |role: &str, relative: &Path| -> R<()> {
        let target = out.join(relative);
        fs::create_dir_all(
            target
                .parent()
                .ok_or_else(|| invalid("missing DSS output directory"))?,
        )?;
        fs::copy(root.join(relative), &target)?;
        if crate::source::assessment(&target)?["sha256"] != pin["inputs"][role] {
            return Err(invalid("DSS source changed during 6.6 compilation").into());
        }
        names.push(relative.to_owned());
        Ok(())
    };
    if let Some(dss) = &sources.gridded_dss {
        let relative = dss.canonicalize()?;
        copy_dss(
            "precipitation_dss",
            relative.strip_prefix(root.canonicalize()?)?,
        )?;
    }
    if let Some(relative) = dss_relative {
        copy_dss("boundary_dss", relative)?;
    }
    if snapshot()? != manifest {
        return Err(invalid("6.6 inputs changed during build").into());
    }
    let outputs = names
        .iter()
        .map(|name| -> R<Value> {
            let mut record = crate::source::assessment(&out.join(name))?;
            record["path"] = json!(name);
            Ok(record)
        })
        .collect::<R<Vec<_>>>()?;
    let mut admission = json!({
        "hec_ras_version": VERSION,
        "content_sha256": hash,
        "scheme": "hdf-geometry-6.6-v1",
    });
    let scope = if matches!(key, "midg02" | "upgu3") {
        // Both build and capabilities expose this object. Keep the warning
        // visible even when the caller does not retain the bundle receipt.
        admission["validation_limit"] = json!(
            "Partial match. DSS7 precipitation interpolation weights can differ by one float32 ULP."
        );
        "6.6 2D one-core plan and sidecars with partial precipitation parity"
    } else {
        "qualified 6.6 2D one-core plan and sidecars"
    };
    let receipt = json!({
        "schema_version": 1,
        "profile": format!("{}-6.6-p{plan}", project.trim_end_matches(".prj")),
        "scope": scope,
        "input_manifest": manifest,
        "outputs": outputs,
        "core_override": 1,
        "runtime_project": path,
        "geometry_source": if produced { "fast-preprocess" } else { "native" },
        "primary_geometry_admission": admission,
    });
    fs::write(
        out.join("build-receipt.json"),
        serde_json::to_vec_pretty(&receipt)?,
    )?;
    fs::rename(out, destination)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn alternate_numbering_is_limited_to_the_pinned_source() {
        let pin = json!({"content":"shared","cold":"derived","native_refresh":"remeshed"});
        for produced in [true, false] {
            assert!(geometry_matches(&pin, produced, "shared"));
            assert!(!geometry_matches(&pin, produced, "unrecognized"));
            assert_eq!(geometry_matches(&pin, produced, "derived"), produced);
            assert_eq!(geometry_matches(&pin, produced, "remeshed"), !produced);
        }
        assert!(!geometry_matches(
            &json!({"content":"original"}),
            false,
            "remeshed"
        ));
    }

    #[test]
    fn version_requires_the_exact_september_release() {
        assert!(admission(VERSION).unwrap());
        for unsupported in [
            "HEC-RAS 6.3",
            "HEC-RAS 6.4.1 June 2023",
            "HEC-RAS 6.6",
            "HEC-RAS 5.0.7",
        ] {
            assert!(admission(unsupported).is_err());
        }
        for current in ["HEC-RAS 7.0.1", "HEC-RAS 7.0.2 October 2026"] {
            assert!(!admission(current).unwrap());
        }
        assert!(legacy_banner("HEC-RAS 6.6 September 2024\0 "));
        for v in [
            "HEC-RAS 6.3",
            "HEC-RAS 6.4.1",
            "HEC-RAS 6.6",
            "HEC-RAS 6.6 September 2024 beta",
            "HEC-RAS 7.0.2 October 2026",
        ] {
            assert!(!legacy_banner(v));
        }
    }

    #[test]
    fn legacy_layer_stamps_require_a_known_location_and_real_date() -> R<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("date");
        fs::write(&path, b"12DEC2026 10:00:00")?;
        let attr = json!({"name":"Infiltration File Date","data":"date"});
        let parent = "/Geometry/2D Flow Areas/Area";
        for g in ["/Geometry", parent, &format!("{parent}/Infiltration")] {
            assert!(layer_stamp(g, &attr, tmp.path())?);
        }
        for g in [
            "/",
            "/Geometry/Other",
            &format!("{parent}/Land Cover"),
            &format!("{parent}/Infiltration/Nested"),
        ] {
            assert!(!layer_stamp(g, &attr, tmp.path())?);
        }
        fs::write(&path, b"invalid timestamp")?;
        assert!(!layer_stamp(parent, &attr, tmp.path())?);
        Ok(())
    }

    #[test]
    fn legacy_profiles_bind_every_authored_input() {
        let pins: Value = serde_json::from_str(INPUTS).unwrap();
        for (number, pin) in pins.as_object().unwrap() {
            assert_ne!(number, "03");
            let mut m = json!({"inputs":{"geometry_hdf":{}}});
            for (name, sha) in pin["inputs"].as_object().unwrap() {
                assert_eq!(sha.as_str().unwrap().len(), 64);
                m["inputs"][name] = json!({"sha256":sha});
            }
            check_inputs(&m, pin).unwrap();
            m["inputs"]["unsteady"]["sha256"] = json!("changed");
            assert!(check_inputs(&m, pin).is_err());
        }
        assert!(check_inputs(&json!({}), &pins["03"]).is_err());
    }
    #[test]
    fn inline_inflow_project_is_recognized_by_its_pinned_content() {
        let pins: Value = serde_json::from_str(INPUTS).unwrap();
        assert_eq!(
            pins["amite-inline"]["inputs"]["project"],
            crate::same_area::INLINE_INFLOW_PROJECT
        );
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("Case.prj");
        assert!(!crate::same_area::is_inline_inflow_project(&project));
        fs::write(&project, "Proj Title=Another project\n").unwrap();
        assert!(!crate::same_area::is_inline_inflow_project(&project));
        assert!(crate::same_area::legacy_profile(&project).is_err());
    }

    #[test]
    fn output_path_is_absolute_and_bound_to_the_source() {
        let name = "Case.prj";
        assert_eq!(
            checked_project_path("Z:/run/Case.prj", name).unwrap(),
            r"Z:\run\Case.prj"
        );
        for good in [r"\\server\share\Case.prj", r"\\server\share\run\Case.prj"] {
            assert_eq!(checked_project_path(good, name).unwrap(), good);
        }
        for bad in [
            "Case.prj",
            "C:/run/Other.prj",
            "C:/run/../Case.prj",
            "C:/run\n/Case.prj",
            r"\\Case.prj",
            r"\\server\Case.prj",
            r"\\\share\Case.prj",
            r"\\server\\Case.prj",
            r"\\ \share\Case.prj",
        ] {
            assert!(checked_project_path(bad, name).is_err(), "{bad}");
        }
    }
}
