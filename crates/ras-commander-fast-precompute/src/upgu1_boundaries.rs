//! Source-built Upper Guadalupe normal-depth component for archived comparison.

use crate::{
    CONDITIONS, Encoder, R, dataset, event_date, external_faces, geometry_source::area_node, group,
    invalid, invoke_writer, parse_dates, source::ProjectSources, stage_publication, value,
};
use hdf5_reader::Hdf5File;
use serde_json::{Value, json};
use std::{fs, path::Path};

const AREA: &str = "UPGU1_2DArea";

fn append(
    encoder: &mut Encoder<'_>,
    schema: &mut Value,
    sources: &ProjectSources,
) -> R<Vec<Value>> {
    let geometry = Hdf5File::open(&sources.geometry_hdf)?;
    let node = area_node(&geometry, AREA)?;
    let mut bindings = external_faces::read(&geometry, AREA)?;
    let plan = fs::read_to_string(&sources.plan)?;
    let (start, end) = parse_dates(&plan)?;
    if end <= start {
        return Err(invalid("Upper Guadalupe requires a positive plan window").into());
    }
    let (start, end) = (event_date(start), event_date(end));
    let unsteady = fs::read_to_string(&sources.unsteady)?;
    let normal = format!("{CONDITIONS}/Normal Depths");
    let mut datasets = Vec::new();
    let mut written = Vec::new();
    let mut inactive = Vec::new();
    for block in unsteady.split("\nBoundary Location=").skip(1) {
        let (location, settings) = block
            .split_once('\n')
            .ok_or_else(|| invalid("missing Upper Guadalupe boundary settings"))?;
        let location: Vec<_> = location.split(',').map(str::trim).collect();
        let ["", "", "", "", "", AREA, "", label, ""] = location.as_slice() else {
            return Err(invalid("unsupported Upper Guadalupe boundary location").into());
        };
        let Some(binding) = bindings.remove(*label) else {
            if !matches!(*label, "Overflow_to_UPGU2" | "Outflow_UPGU1") || inactive.contains(label)
            {
                return Err(invalid("unresolved or duplicated Upper Guadalupe boundary").into());
            }
            inactive.push(*label);
            continue;
        };
        let (slope, flag) = value(settings, "Friction Slope")?
            .split_once(',')
            .ok_or_else(|| invalid("missing Upper Guadalupe normal-depth flag"))?;
        let slope: f32 = slope.trim().parse()?;
        if flag.trim() != "0" || !slope.is_finite() || slope <= 0.0 {
            return Err(invalid("unsupported Upper Guadalupe normal-depth setting").into());
        }
        let name = format!("{normal}/2D: {AREA} BCLine: {label}");
        let count = binding.faces.len();
        let attrs = vec![
            encoder.string("2D Flow Area", &[AREA], false)?,
            encoder.string("BC Line", &[label], false)?,
            // The archived native 6.3.1 normal-depth layout carries these
            // water-surface and event-window attributes. Release qualification
            // uses the attributes required by that release's handoff.
            encoder.string("BC Line WS", &["Multiple"], false)?,
            encoder.string("Check TW Stage", &["False"], false)?,
            encoder.string("Interval", &["Days"], false)?,
            encoder.string("Start Date", &[&start], false)?,
            encoder.string("End Date", &[&end], false)?,
            encoder.i32s("Node Index", &[node], false)?,
            encoder.i32s("Face Indexes", &binding.faces, true)?,
            encoder.i32s("Face Point Indexes", &binding.points, true)?,
            encoder.f32s("Face Fraction", &binding.fractions, Some(vec![count]))?,
        ];
        datasets.push(dataset(
            encoder.f32s(&name, &[slope], Some(vec![1]))?,
            attrs,
        ));
        written.push(json!({
            "path": name,
            "boundary": label,
            "slope": slope,
            "node_index": node,
            "faces": count,
            "face_points": binding.points.len(),
        }));
    }
    if !bindings.is_empty() || written.len() != 2 || inactive.len() != 2 {
        return Err(invalid("unexpected Upper Guadalupe normal-depth inventory").into());
    }
    schema["groups"] = json!([
        group("/Event Conditions", vec![]),
        group("/Event Conditions/Unsteady", vec![]),
        group(CONDITIONS, vec![]),
        group(&normal, vec![]),
    ]);
    schema["datasets"] = json!(datasets);
    Ok(written)
}

pub(crate) fn build(sources: &ProjectSources, writer: &Path, destination: &Path) -> R<()> {
    if !sources.english
        || sources.sediment_active
        || sources.plan_number != "01"
        || sources.geometry_number != "01"
        || sources.project.file_name().and_then(|s| s.to_str()) != Some("UPGU1.prj")
        || sources.unsteady.extension().and_then(|s| s.to_str()) != Some("u01")
    {
        return Err(invalid("expected the Upper Guadalupe p01/g01/u01 profile").into());
    }
    let inputs = sources.manifest()?;
    if inputs["inputs"]["geometry_hdf"]["sha256"]
        != "03bdb8e33b23dd437303bdbc88b00be90138afddeb65774751d693052ac19625"
    {
        return Err(invalid("requires the Upper Guadalupe authored geometry revision").into());
    }
    let (_lock, stage) = stage_publication(destination)?;
    let schema_dir = stage.path().join("schema");
    let output = stage.path().join("output");
    fs::create_dir(&schema_dir)?;
    fs::create_dir(&output)?;
    let mut encoder = Encoder {
        dir: &schema_dir,
        next: 0,
    };
    let mut schema = json!({});
    let boundaries = append(&mut encoder, &mut schema, sources)?;
    let schema_path = schema_dir.join("normal-depths.json");
    fs::write(&schema_path, serde_json::to_vec_pretty(&schema)?)?;
    let path = output.join("UPGU1.p01.normal-depths.hdf");
    invoke_writer(writer, &[&schema_path, &path])?;
    if sources.manifest()? != inputs {
        return Err(invalid("Upper Guadalupe inputs changed during compilation").into());
    }
    let mut artifact = crate::source::assessment(&path)?;
    artifact["path"] = json!("UPGU1.p01.normal-depths.hdf");
    let receipt = json!({
        "scope": "Normal Depths HDF component only",
        "reference_layout": "HEC-RAS 6.3.1",
        "input_manifest": inputs,
        "boundaries": boundaries,
        "artifact": artifact,
    });
    fs::write(
        output.join("normal-depths.json"),
        serde_json::to_vec_pretty(&receipt)?,
    )?;
    fs::rename(output, destination)?;
    Ok(())
}
