//! Source-built HDF and boundary artifacts for the all-2D bridge plan.

use crate::{
    CONDITIONS, Encoder, R,
    bald_eagle_1d::{self, boundary::node_records},
    bald_eagle_plan, bald_eagle_sidecar, dataset, event_date, external_faces, geometry_source,
    group, invalid, invoke_writer, junction_hdf, parse_dates, provenance_pin, series_rows,
    source::{ProjectSources, read_ras_text},
    stage_publication,
    stock_1d::BANNER,
    value, weise_plan,
};
use hdf5_reader::Hdf5File;
use serde_json::{Value, json};
use std::{fs, path::Path};

pub(crate) const PROFILE: &str = "bald-eagle-7.0.2-g03-p05";
const AREA: &str = "BaldEagleCr";
const INLET: &str = "Upstream Inflow";
const OUTLETS: [&str; 2] = ["DSNormalDepth", "DS2NormalDepth"];
const NODES: &str = "/Geometry/GeomPreprocess/Node Info/Node Attributes";

pub(crate) fn require_profile(sources: &ProjectSources, manifest: &Value) -> R<()> {
    if sources.plan_number != "05"
        || sources.geometry_number != "03"
        || !sources.english
        || sources.sediment_active
        || sources.gridded_dss.is_some()
    {
        return Err(invalid("unsupported stock g03 bridge plan").into());
    }
    for (role, expected) in [
        (
            "project",
            "a112974c1216382971d60926aaf5f1d0324a4b3da0fe0309bd58e8d13f61a082",
        ),
        (
            "plan",
            "6621958c21194416810cea50413076eaffb5054f0ced43d88cc0f72a7041419a",
        ),
        (
            "geometry",
            "ccc5175a8a62b2dfcd28ad9e29f3b42734f3cfaeccb0c6c2eab109ffe343584b",
        ),
        (
            "unsteady",
            "9a7072d2fdfc111fdfec04a63cf2f508962cfca9c9dadfd57a1400e73fab9614",
        ),
        (
            "mapper",
            "3addd19b8a231a3bdd1ffae41f8cce5059745d5080758c29118da061512bca53",
        ),
        (
            "projection",
            "2a9f311e4f888ebb17c49fb71d1152dbc9f993378f38eda19f2fb107944a9cc4",
        ),
    ] {
        if !crate::project_revision::role_matches(sources, manifest, role, expected) {
            return Err(invalid(&format!("unqualified p05 {role} revision")).into());
        }
    }
    Ok(())
}

pub(crate) fn require_geometry(schema: &Value, dir: &Path) -> R<()> {
    if geometry_source::schema_fingerprint_with_fill_values(schema, dir)?
        != "62edd5862f6ac2bdfee0688a70e2eeb5396d9d17fbce73e06138566bf897aeba"
        && !provenance_pin::admits(provenance_pin::BALD_EAGLE_P05, schema, dir)?
    {
        return Err(invalid("p05 requires its qualified refreshed 7.0.2 bridge geometry").into());
    }
    Ok(())
}

fn plan_groups(
    enc: &mut Encoder<'_>,
    schema: &mut Value,
    sources: &ProjectSources,
    plan: &str,
    geom: &str,
) -> R<()> {
    junction_hdf::append_plan_with_output_interval(enc, schema, sources, "Mapping Interval")?;
    weise_plan::append_2d_parameters(enc, plan, schema, &[AREA])?;
    let groups = schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing p05 HDF groups"))?;
    let params = groups
        .iter_mut()
        .find(|item| item["name"] == "/Plan Data/Plan Parameters")
        .and_then(|item| item["attrs"].as_array_mut())
        .ok_or_else(|| invalid("missing p05 plan parameters"))?;
    let cores = params
        .iter_mut()
        .find(|item| item["name"] == "2D Cores (per mesh)")
        .ok_or_else(|| invalid("missing p05 mesh processor count"))?;
    // Native 7.0.2 clamps the request for ten cores on the qualified worker.
    *cores = enc.i32s("2D Cores (per mesh)", &[8], true)?;
    groups.push(group("/Plan Data/Breach Data", vec![]));
    bald_eagle_plan::append_breaches(enc, schema, plan, geom)?;
    let commands = plan
        .lines()
        .filter_map(|line| line.strip_prefix("Extra Computation Commands="))
        .map(str::trim)
        .collect::<Vec<_>>();
    if commands.len() != 2 || commands.iter().any(|command| !command.is_empty()) {
        return Err(invalid("unsupported p05 computation command").into());
    }
    let item = enc.data(
        "/Plan Data/Plan Information/Debug Commands",
        Some(vec![commands.len()]),
        "03001300000001000000",
        1,
        &vec![0; commands.len()],
    )?;
    schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing p05 HDF datasets"))?
        .push(dataset(item, vec![]));
    Ok(())
}

pub(crate) fn append(enc: &mut Encoder<'_>, schema: &mut Value, sources: &ProjectSources) -> R<()> {
    let plan = read_ras_text(&sources.plan)?;
    let flow = read_ras_text(&sources.unsteady)?;
    let geometry = read_ras_text(&sources.geometry)?;
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let (start, end) = parse_dates(&plan)?;
    plan_groups(enc, schema, sources, &plan, &geometry)?;
    let in_group = format!("{CONDITIONS}/Flow Hydrographs");
    let out_group = format!("{CONDITIONS}/Normal Depths");
    let node = geometry_source::area_node(&file, AREA)?;
    let mut faces = external_faces::read_clipped(&file, AREA)?;
    let mut datasets = Vec::new();
    for block in flow.split("\nBoundary Location=").skip(1) {
        let (header, body) = block
            .split_once('\n')
            .ok_or_else(|| invalid("missing p05 boundary record"))?;
        let header = header.split(',').map(str::trim).collect::<Vec<_>>();
        let name = match header.as_slice() {
            &["", "", "", "", "", AREA, "", name] => name,
            &["", "", "", "", "Sayers Dam", "", "", ""] => continue,
            _ => return Err(invalid("unsupported p05 boundary binding").into()),
        };
        if name == "DS2NormalD"
            && !faces.contains_key(name)
            && value(body, "Friction Slope")? == "0.0003,0"
        {
            // The retained plan lists the obsolete spelling as well as the
            // active geometry line. The geometry binds only the active name.
            continue;
        }
        let face = faces
            .remove(name)
            .ok_or_else(|| invalid("missing compiled p05 boundary face"))?;
        let mut attrs = vec![
            enc.string("2D Flow Area", &[AREA], false)?,
            enc.string("BC Line", &[name], false)?,
            enc.string("Check TW Stage", &["False"], false)?,
            enc.i32s("Node Index", &[node], false)?,
            enc.i32s("Face Indexes", &face.faces, true)?,
            enc.i32s("Face Point Indexes", &face.points, true)?,
            enc.f32s(
                "Face Fraction",
                &face.fractions,
                Some(vec![face.fractions.len()]),
            )?,
        ];
        let item = if name == INLET {
            if value(body, "Interval")? != "1HOUR"
                || value(body, "Use DSS")? != "False"
                || value(body, "Use Fixed Start Time")? != "False"
                || value(body, "Is Critical Boundary")? != "False"
            {
                return Err(invalid("unsupported p05 inline inflow settings").into());
            }
            let (interval, data) =
                bald_eagle_1d::series(body, "Flow Hydrograph", None, start, end)?;
            let rows = series_rows(&data, interval, (end - start).num_seconds())?;
            attrs.extend([
                enc.string("Interval", &["Days"], false)?,
                enc.string("Data Type", &["INST-VAL"], false)?,
                enc.string("Start Date", &[&event_date(start)], false)?,
                enc.string("End Date", &[&event_date(end)], false)?,
                enc.f32s(
                    "EG Slope For Distributing Flow",
                    &[value(body, "Flow Hydrograph Slope")?.parse()?],
                    None,
                )?,
            ]);
            enc.f32s(
                &format!("{in_group}/2D: {AREA} BCLine: {name}"),
                &rows,
                Some(vec![rows.len() / 2, 2]),
            )?
        } else if OUTLETS.contains(&name) {
            let (slope, flag) = value(body, "Friction Slope")?
                .split_once(',')
                .ok_or_else(|| invalid("missing p05 normal depth slope flag"))?;
            if flag.trim() != "0" {
                return Err(invalid("unsupported p05 normal depth slope flag").into());
            }
            enc.f32s(
                &format!("{out_group}/2D: {AREA} BCLine: {name}"),
                &[slope.trim().parse()?],
                Some(vec![1]),
            )?
        } else {
            return Err(invalid("unrecognized p05 external boundary").into());
        };
        datasets.push(dataset(item, attrs));
    }
    if datasets.len() != 3 {
        return Err(invalid("incomplete p05 external boundary set").into());
    }
    schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing g03 HDF groups"))?
        .extend([group(&in_group, vec![]), group(&out_group, vec![])]);
    schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing g03 HDF datasets"))?
        .extend(datasets);
    Ok(())
}

pub(crate) fn boundary(sources: &ProjectSources) -> R<Vec<u8>> {
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let dataset = file.dataset(NODES)?;
    let bytes = dataset.read_raw_bytes()?;
    let nodes = node_records(&dataset, &bytes)?;
    let initial = nodes
        .iter()
        .position(|row| row[..4] == ["Fake River", "Fake Reach", "100", "Cross Section"])
        .ok_or_else(|| invalid("missing p05 synthetic initial flow node"))?
        + 1;
    let gate = nodes
        .iter()
        .position(|row| row[3] == "SA 2D Conn" && row[4] == "Sayers Dam")
        .ok_or_else(|| invalid("missing p05 authored gate binding"))?
        + 1;
    bald_eagle_sidecar::compile_g03_boundary(
        BANNER,
        &read_ras_text(&sources.project)?,
        &read_ras_text(&sources.plan)?,
        &read_ras_text(&sources.geometry)?,
        &read_ras_text(&sources.unsteady)?,
        &[("Sayers Dam", u32::try_from(gate)?)],
        u32::try_from(initial)?,
    )
    .map_err(|error| invalid(&error).into())
}

pub(crate) fn build_components(sources: &ProjectSources, writer: &Path, dest: &Path) -> R<()> {
    let manifest = sources.manifest()?;
    require_profile(sources, &manifest)?;
    let (_lock, stage) = stage_publication(dest)?;
    let schema_dir = stage.path().join("schema");
    invoke_writer(
        writer,
        &[Path::new("export"), &sources.geometry_hdf, &schema_dir],
    )?;
    let mut schema: Value = serde_json::from_slice(&fs::read(schema_dir.join("schema.json"))?)?;
    require_geometry(&schema, &schema_dir)?;
    append(
        &mut Encoder {
            dir: &schema_dir,
            next: 0,
        },
        &mut schema,
        sources,
    )?;
    let compiled = stage.path().join("components");
    fs::create_dir(&compiled)?;
    let names = sources.solver_names()?;
    let path = schema_dir.join("plan.json");
    fs::write(&path, serde_json::to_vec_pretty(&schema)?)?;
    invoke_writer(writer, &[&path, &compiled.join(&names[0])])?;
    fs::write(compiled.join(&names[1]), boundary(sources)?)?;
    if sources.manifest()? != manifest {
        return Err(invalid("p05 inputs changed during compilation").into());
    }
    fs::write(
        compiled.join("receipt.json"),
        serde_json::to_vec_pretty(&json!({
            "profile": PROFILE, "scope": "source-built temporary HDF and boundary sidecar", "source": manifest,
        }))?,
    )?;
    fs::rename(compiled, dest)?;
    Ok(())
}
