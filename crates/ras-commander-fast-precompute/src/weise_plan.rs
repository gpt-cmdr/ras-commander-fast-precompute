//! Hydraulic plan and inline boundary assembly for the qualified SI Weise model.

use crate::{
    CONDITIONS, Encoder, R, dataset, event_date, external_faces, geometry_source, group, invalid,
    junction_hdf, parse_dates, read_series, series_rows, source::ProjectSources, value,
};
use chrono::NaiveDateTime;
use hdf5_reader::Hdf5File;
use serde_json::Value;
use std::{fs, path::Path};

pub(crate) const PROFILE: &str = "weise-7.0.2-sediment";
pub(crate) const AREA: &str = "2DArea";

pub(crate) fn require_profile(sources: &ProjectSources, manifest: &Value) -> R<()> {
    if sources.english
        || !sources.sediment_active
        || sources.plan_number != "01"
        || sources.geometry_number != "08"
        || sources.projection.is_some()
        || sources.gridded_dss.is_some()
    {
        return Err(invalid("Weise requires its stock SI 2D sediment profile").into());
    }
    for (role, expected) in [
        (
            "project",
            "94da44a4fc39c4f43ea54b4fb1ac850e731b985a469b64a932ce8c34213d769b",
        ),
        (
            "plan",
            "603196ede9e4b7a71ca8f0a31847470cb53f43c682c1d4524cb36e593173a856",
        ),
        (
            "geometry",
            "6b44898b114ba2f5af42429f4ffbc2b75731d7754d856d9b7310faade01f1ab1",
        ),
        (
            "unsteady",
            "e3b8b68026a3b93a1040df44520728adc4030dbd76d7a71d73f9310db19a5806",
        ),
        (
            "sediment",
            "d452b3652583c1817913e3444ea88db00740724f9889dc539bb5b6819ce2bc54",
        ),
        (
            "mapper",
            "bd3367f108c991c1e541cb112a5eb6fa2576fb8920f1b384afede3dd78c9ff54",
        ),
    ] {
        if manifest["inputs"][role]["sha256"] != expected {
            return Err(invalid(&format!("unqualified Weise {role} revision")).into());
        }
    }
    Ok(())
}

pub(crate) fn require_geometry(schema: &Value, directory: &Path) -> R<()> {
    if geometry_source::schema_fingerprint_with_fill_values(schema, directory)?
        != "8e53a2fccc7e89ea8b018bcb3d1c2fa76402c747348d5eeee4276573f3070b5f"
    {
        return Err(invalid("Weise requires the qualified 7.0.2 refreshed SI geometry").into());
    }
    Ok(())
}

pub(crate) fn append_2d_parameters(
    enc: &mut Encoder<'_>,
    plan: &str,
    schema: &mut Value,
    names: &[&str],
) -> R<()> {
    let mut options = plan.split("\nUNET D2 Name=");
    let global = options
        .next()
        .ok_or_else(|| invalid("missing global 2D plan options"))?;
    let areas = options.collect::<Vec<_>>();
    if areas.len() != names.len()
        || areas
            .iter()
            .zip(names)
            .any(|(area, name)| area.lines().next().map(str::trim) != Some(name))
    {
        return Err(invalid("unexpected order of 2D mesh options").into());
    }
    let attrs = schema["groups"]
        .as_array_mut()
        .and_then(|groups| {
            groups
                .iter_mut()
                .find(|item| item["name"] == "/Plan Data/Plan Parameters")
        })
        .and_then(|item| item["attrs"].as_array_mut())
        .ok_or_else(|| invalid("missing 2D plan parameters"))?;
    attrs.retain(|attr| !matches!(attr["name"].as_str(), Some("2D Only" | "2D Coriolis")));
    let coriolis = match value(global, "UNET D2 Coriolis")? {
        "-1" | "1" => "True",
        "0" => "False",
        _ => return Err(invalid("invalid global 2D Coriolis flag").into()),
    };
    attrs.extend([
        enc.string("2D Only", &["True"], false)?,
        enc.string("2D Coriolis", &[coriolis], false)?,
        enc.string("2D Names", names, true)?,
    ]);
    let setting = |area, key, fallback| {
        value(area, key)
            .or_else(|_| value(global, key))
            .unwrap_or(fallback)
    };
    let equations = areas
        .iter()
        .map(|area| match setting(area, "UNET D2 Equation", "0") {
            "0" => Ok("Diffusion Wave"),
            "1" => Ok("SWE-ELM"),
            _ => Err(invalid("unsupported 2D equation option").into()),
        })
        .collect::<R<Vec<_>>>()?;
    attrs.push(enc.string("2D Equation Set", &equations, true)?);
    let solvers = areas
        .iter()
        .map(
            |area| match setting(area, "UNET D2 SolverType", "PARDISO (Direct)") {
                "PARDISO (Direct)" => Ok("PARDISO"),
                "Pardiso (Direct)" => Ok("Pardiso"),
                _ => Err(invalid("unsupported 2D matrix solver").into()),
            },
        )
        .collect::<R<Vec<_>>>()?;
    attrs.push(enc.string("2D Matrix Solver", &solvers, true)?);
    if areas
        .iter()
        .any(|area| setting(area, "UNET D2 BCVolumeCheck", "0") != "0")
    {
        return Err(invalid("unsupported 2D boundary volume check flag").into());
    }
    attrs.push(enc.string(
        "2D Boundary Condition Volume Check",
        &vec!["False"; areas.len()],
        true,
    )?);
    let turbulence = areas
        .iter()
        .map(|area| setting(area, "UNET D2 Turbulence Formulation", "None"))
        .collect::<Vec<_>>();
    attrs.push(enc.string("2D Turbulence Formulation", &turbulence, true)?);
    let shape = Some(vec![areas.len()]);
    let latitudes = areas
        .iter()
        .map(|area| -> R<f32> {
            let latitude = setting(area, "UNET D2 Latitude", "");
            Ok(if latitude.is_empty() {
                f32::MAX
            } else {
                latitude.parse()?
            })
        })
        .collect::<R<Vec<_>>>()?;
    attrs.push(enc.f32s("2D Latitude for Coriolis", &latitudes, shape.clone())?);
    for (name, key, fallback) in [
        ("2D Cores (per mesh)", "UNET D2 Cores", "8"),
        ("2D Maximum Iterations", "UNET D2 Max Iterations", "20"),
        ("2D Number of Time Slices", "UNET D2 TimeSlices", "0"),
    ] {
        let values = areas
            .iter()
            .map(|area| Ok(setting(area, key, fallback).parse()?))
            .collect::<R<Vec<_>>>()?;
        attrs.push(enc.i32s(name, &values, true)?);
    }
    if areas
        .iter()
        .any(|area| setting(area, "UNET D2 Advanced Convergence", "0") != "0")
    {
        return Err(invalid("unsupported 2D advanced convergence settings").into());
    }
    attrs.push(enc.data(
        "2D Advanced Convergence",
        shape.clone(),
        "0300100000000100000000000800",
        1,
        &vec![0; areas.len()],
    )?);
    attrs.push(enc.i32s(
        "1D-2D Maximum Iterations",
        &[value(plan, "UNET D1D2 MaxIter")?.parse()?],
        false,
    )?);
    for (name, key, fallback) in [
        (
            "2D Boundary Condition Ramp Up Fraction",
            "UNET D2 RampUpFraction",
            "0.5",
        ),
        (
            "2D Initial Conditions Ramp Up Time (hrs)",
            "UNET D2 TotalICTime",
            "0",
        ),
        ("2D Theta", "UNET D2 Theta", "1"),
        ("2D Theta Warmup", "UNET D2 Theta Warmup", "1"),
        ("2D Volume Tolerance", "UNET D2 Volume Tol", "0.01"),
        ("2D Water Surface Tolerance", "UNET D2 Z Tol", "0.01"),
        (
            "2D Longitudinal Mixing Coefficient",
            "UNET D2 Eddy Viscosity",
            "0",
        ),
        (
            "2D Transverse Mixing Coefficient",
            "UNET D2 Transverse Eddy Viscosity",
            "0",
        ),
        (
            "2D Smagorinsky Mixing Coefficient",
            "UNET D2 Smagorinsky Mixing",
            "0",
        ),
    ] {
        let values = areas
            .iter()
            .map(|area| {
                let authored = setting(area, key, fallback);
                let text = if authored.is_empty()
                    && matches!(
                        key,
                        "UNET D2 TotalICTime"
                            | "UNET D2 Eddy Viscosity"
                            | "UNET D2 Transverse Eddy Viscosity"
                            | "UNET D2 Smagorinsky Mixing"
                    ) {
                    fallback
                } else {
                    authored
                };
                text.parse::<f32>().map_err(|error| {
                    invalid(&format!("invalid {key} value {text:?}: {error}")).into()
                })
            })
            .collect::<R<Vec<_>>>()?;
        attrs.push(enc.f32s(name, &values, shape.clone())?);
    }
    for name in [
        "2D WS Max Tolerance",
        "2D WS RMS Tolerance",
        "2D WS Stalling Tolerance",
    ] {
        attrs.push(enc.f32s(name, &vec![0.0; areas.len()], shape.clone())?);
    }
    for (name, key) in [
        ("1D-2D Flow Tolerance", "UNET D1D2 QTol"),
        ("1D-2D Minimum Flow Tolerance", "UNET D1D2 MinQTol"),
        ("1D-2D Water Surface Tolerance", "UNET D1D2 ZTol"),
    ] {
        let text = value(plan, key)?;
        let tolerance = if text.is_empty() {
            f32::from_bits(0xffc0_0000)
        } else {
            text.parse()?
        };
        attrs.push(enc.f32s(name, &[tolerance], None)?);
    }
    Ok(())
}

fn boundary<'a>(flow: &'a str, name: &str) -> R<&'a str> {
    let mut selected = flow.split("\nBoundary Location=").skip(1).filter(|block| {
        block.lines().next().is_some_and(|line| {
            let fields: Vec<_> = line.split(',').map(str::trim).collect();
            fields.get(5) == Some(&AREA) && fields.get(7) == Some(&name)
        })
    });
    let block = selected
        .next()
        .ok_or_else(|| invalid("missing Weise boundary"))?;
    if selected.next().is_some()
        || value(block, "Interval")? != "1HOUR"
        || value(block, "Use DSS")? != "False"
        || value(block, "Use Fixed Start Time")? != "False"
        || value(block, "Stage Hydrograph TW Check")? != "-1"
    {
        return Err(invalid("unsupported Weise inline boundary settings").into());
    }
    Ok(block)
}

fn emit_series(
    enc: &mut Encoder<'_>,
    flow: &str,
    event: (NaiveDateTime, NaiveDateTime),
    name: &str,
    label: &str,
    node: i32,
    binds: external_faces::Binding,
) -> R<Value> {
    let block = boundary(flow, name)?;
    let (start, end) = event;
    let rows = series_rows(&read_series(block, label)?, 60, (end - start).num_seconds())?;
    let mut attrs = vec![
        enc.string("2D Flow Area", &[AREA], false)?,
        enc.string("BC Line", &[name], false)?,
        enc.string("Check TW Stage", &["True"], false)?,
        enc.string("Data Type", &["INST-VAL"], false)?,
        enc.string("Interval", &["Days"], false)?,
        enc.string("Start Date", &[&event_date(start)], false)?,
        enc.string("End Date", &[&event_date(end)], false)?,
        enc.i32s("Node Index", &[node], false)?,
        enc.i32s("Face Indexes", &binds.faces, true)?,
        enc.i32s("Face Point Indexes", &binds.points, true)?,
        enc.f32s(
            "Face Fraction",
            &binds.fractions,
            Some(vec![binds.fractions.len()]),
        )?,
    ];
    if label == "Flow Hydrograph" {
        attrs.push(enc.f32s(
            "EG Slope For Distributing Flow",
            &[value(block, "Flow Hydrograph Slope")?.parse()?],
            None,
        )?);
    } else {
        if value(block, "Stage Hydrograph Use Initial Stage")? != "-1" {
            return Err(invalid("expected Weise downstream stage initialization").into());
        }
        attrs.push(enc.string("Use Initial Stage", &["True"], false)?);
    }
    let path = format!("{CONDITIONS}/{label}s/2D: {AREA} BCLine: {name}");
    Ok(dataset(
        enc.f32s(&path, &rows, Some(vec![rows.len() / 2, 2]))?,
        attrs,
    ))
}

pub(crate) fn append(enc: &mut Encoder<'_>, schema: &mut Value, sources: &ProjectSources) -> R<()> {
    let plan = fs::read_to_string(&sources.plan)?;
    let flow = fs::read_to_string(&sources.unsteady)?;
    junction_hdf::append_plan_with_output_interval(enc, schema, sources, "Mapping Interval")?;
    append_2d_parameters(enc, &plan, schema, &[AREA])?;
    schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing Weise groups"))?
        .extend([
            group("/Plan Data/Sediment", vec![]),
            group(&format!("{CONDITIONS}/Flow Hydrographs"), vec![]),
            group(&format!("{CONDITIONS}/Stage Hydrographs"), vec![]),
        ]);
    let geometry = Hdf5File::open(&sources.geometry_hdf)?;
    let node = geometry_source::area_node(&geometry, AREA)?;
    let mut bindings = external_faces::read_clipped(&geometry, AREA)?;
    let event = parse_dates(&plan)?;
    let datasets = schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing Weise datasets"))?;
    for (name, label) in [
        ("Upstream", "Flow Hydrograph"),
        ("Downstream", "Stage Hydrograph"),
    ] {
        let binds = bindings
            .remove(name)
            .ok_or_else(|| invalid("missing Weise compiled face bindings"))?;
        datasets.push(emit_series(enc, &flow, event, name, label, node, binds)?);
    }
    if !bindings.is_empty() {
        return Err(invalid("unexpected additional Weise flow boundaries").into());
    }
    Ok(())
}
