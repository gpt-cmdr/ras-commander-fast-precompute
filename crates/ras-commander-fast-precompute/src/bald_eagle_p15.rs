//! Coupled Bald Eagle Creek 7.0.2 p15 plan and event input.

use crate::{
    CONDITIONS, Encoder, R, bald_eagle_g01::Release, dataset, event_date, external_faces,
    geometry_source, group, invalid, junction_hdf, muncie_event, parse_dates, read_series,
    series_rows, source::ProjectSources, value, weise_plan,
};
use hdf5_reader::Hdf5File;
use serde_json::Value;
use std::fs;

#[path = "bald_eagle_p15_boundary.rs"]
mod boundary;

#[path = "bald_eagle_p15_execution.rs"]
pub(crate) mod execution;
use crate::sidecar::Sidecars;

pub(crate) const PROFILE: &str = "bald-eagle-7.0.2-g08-p15";
const AREA: &str = "BaldEagleCr";
const NODES: &str = "/Geometry/GeomPreprocess/Node Info/Node Attributes";
const INITIAL: &str = "/Event Conditions/Unsteady/Initial Conditions";
const BREACHES: &str = "/Plan Data/Breach Data";
const PLAN_INFO: &str = "/Plan Data/Plan Information";

pub(crate) fn require_profile(sources: &ProjectSources, manifest: &Value) -> R<()> {
    if sources.project.file_name().and_then(|name| name.to_str()) != Some("BaldEagleDamBrk.prj")
        || sources.plan_number != "15"
        || sources.geometry_number != "08"
        || sources.unsteady.extension().and_then(|ext| ext.to_str()) != Some("u12")
        || !sources.english
        || sources.sediment_active
        || sources.gridded_dss.is_some()
    {
        return Err(invalid("requires Bald Eagle p15/g08/u12 coupled 7.0.2 profile").into());
    }
    for (role, hash) in [
        (
            "project",
            "a112974c1216382971d60926aaf5f1d0324a4b3da0fe0309bd58e8d13f61a082",
        ),
        (
            "plan",
            "1bc9cf311aaf19a564022176ea4afd66431e12335cfa81f8669bbad728b4e263",
        ),
        (
            "geometry",
            "3885934292e8ebd279d94be20bd18dafae9936bbeac8b3611db05a0845d69e24",
        ),
        (
            "unsteady",
            "ad41e5fd39479765d9c854d9f8a86208256f04a9e1dca08505ac27ed74f3acd3",
        ),
        (
            "projection",
            "2a9f311e4f888ebb17c49fb71d1152dbc9f993378f38eda19f2fb107944a9cc4",
        ),
    ] {
        if !crate::project_revision::role_matches(sources, manifest, role, hash) {
            return Err(invalid(&format!("unqualified Bald Eagle p15 {role} revision")).into());
        }
    }
    Ok(())
}

fn records<'a>(text: &'a str, key: &'a str) -> impl Iterator<Item = &'a str> {
    text.lines().filter_map(move |line| {
        let (found, contents) = line.split_once('=')?;
        (found == key).then_some(contents)
    })
}

fn parts(line: &str) -> Vec<&str> {
    line.split(',').map(str::trim).collect()
}

struct Conditions<'a> {
    upstream: [&'a str; 3],
    gate: [&'a str; 3],
    gate_body: &'a str,
    flow: Vec<f32>,
    normals: Vec<(&'a str, f32)>,
}

impl<'a> Conditions<'a> {
    fn parse(text: &'a str) -> R<Self> {
        if value(text, "Use Restart")? != "0" {
            return Err(invalid("Bald Eagle p15 requires computed initial conditions").into());
        }
        let mut upstream = None;
        let mut gate = None;
        let mut normals = Vec::new();
        for block in text.split("\nBoundary Location=").skip(1) {
            let (location, body) = block
                .split_once('\n')
                .ok_or_else(|| invalid("missing p15 boundary settings"))?;
            match parts(location).as_slice() {
                &[river, reach, station, "", "", "", "", ""]
                    if !river.is_empty() && !reach.is_empty() && !station.is_empty() =>
                {
                    let location = [river, reach, station];
                    if body.starts_with("Gate Name=") {
                        if gate.replace((location, body)).is_some() {
                            return Err(invalid("multiple p15 gate series").into());
                        }
                    } else if value(body, "Interval")? != "15MIN"
                        || value(body, "Use DSS")? != "False"
                        || value(body, "Use Fixed Start Time")? != "False"
                        || value(body, "Is Critical Boundary")? != "False"
                        || upstream
                            .replace((location, read_series(body, "Flow Hydrograph")?))
                            .is_some()
                    {
                        return Err(invalid("unsupported p15 inflow settings").into());
                    }
                }
                &["", "", "", "", "", AREA, "", name] if !name.is_empty() => {
                    normals.push((name, value(body, "Friction Slope")?.parse::<f32>()?));
                }
                _ => return Err(invalid("unexpected p15 boundary binding").into()),
            }
        }
        let (upstream, flow) = upstream.ok_or_else(|| invalid("missing p15 inflow"))?;
        let (gate, gate_body) = gate.ok_or_else(|| invalid("missing p15 gate series"))?;
        if normals.len() != 2
            || flow.iter().any(|discharge| !discharge.is_finite())
            || normals
                .iter()
                .any(|(_, slope)| !slope.is_finite() || *slope <= 0.)
        {
            return Err(invalid("invalid p15 boundary data").into());
        }
        Ok(Self {
            upstream,
            gate,
            gate_body,
            flow,
            normals,
        })
    }
}

fn append_parameters(enc: &mut Encoder<'_>, schema: &mut Value, plan: &str) -> R<()> {
    // The older g08 plan leaves the mixing coefficient blank. RAS uses zero.
    let mesh_plan = plan
        .replace("UNET D2 Eddy Viscosity=\n", "UNET D2 Eddy Viscosity=0\n")
        .replace(
            "UNET D2 Eddy Viscosity=\r\n",
            "UNET D2 Eddy Viscosity=0\r\n",
        );
    weise_plan::append_2d_parameters(enc, &mesh_plan, schema, &[AREA])?;
    let attrs = schema["groups"]
        .as_array_mut()
        .and_then(|groups| {
            groups
                .iter_mut()
                .find(|item| item["name"] == "/Plan Data/Plan Parameters")
        })
        .and_then(|item| item["attrs"].as_array_mut())
        .ok_or_else(|| invalid("missing p15 plan parameters"))?;
    attrs.retain(|item| {
        !matches!(
            item["name"].as_str(),
            Some("2D Only" | "1D-2D Warmup Time Step (hours)")
        )
    });
    let automatic = |setting| -> R<f32> {
        let number = value(plan, setting)?;
        if number.is_empty() || number == "3.402823E+38" {
            Ok(f32::from_bits(0xffc00000))
        } else {
            Ok(number.parse()?)
        }
    };
    attrs.extend([
        enc.string("2D Only", &["False"], false)?,
        enc.f32s(
            "1D-2D Warmup Time Step (hours)",
            &[automatic("UNET DtIC")?],
            None,
        )?,
    ]);
    Ok(())
}

fn storage(flow: &str) -> R<(&str, &str)> {
    let raw = value(flow, "Initial Storage Elev")?;
    let (name, elevation) = raw
        .split_once(',')
        .ok_or_else(|| invalid("missing p15 initial storage elevation"))?;
    Ok((name.trim(), elevation.trim()))
}

fn append_arrays(
    enc: &mut Encoder<'_>,
    schema: &mut Value,
    file: &Hdf5File,
    plan: &str,
    flow: &str,
    conditions: &Conditions<'_>,
) -> R<()> {
    let (start, end) = parse_dates(plan)?;
    let flow_group = format!("{CONDITIONS}/Flow Hydrographs");
    let depth_group = format!("{CONDITIONS}/Normal Depths");
    schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing p15 groups"))?
        .extend([
            group(BREACHES, vec![]),
            group(&flow_group, vec![]),
            group(&depth_group, vec![]),
        ]);
    let arrays = schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing p15 datasets"))?;
    let [river, reach, station] = conditions.upstream;
    let flow_node = junction_hdf::node_index(&file.dataset(NODES)?, conditions.upstream)?;
    let rows = series_rows(&conditions.flow, 15, (end - start).num_seconds())?;
    let attributes = vec![
        enc.string("River", &[river], false)?,
        enc.string("Reach", &[reach], false)?,
        enc.string("RS", &[station], false)?,
        enc.i32s("Node Index", &[flow_node], false)?,
        muncie_event::cross_section_coordinates(file, enc, conditions.upstream)?,
        enc.string("Data Type", &["INST-VAL"], false)?,
        enc.string("Interval", &["Days"], false)?,
        enc.string("Start Date", &[&event_date(start)], false)?,
        enc.string("End Date", &[&event_date(end)], false)?,
    ];
    arrays.push(dataset(
        enc.f32s(
            &format!("{flow_group}/River: {river}  Reach: {reach}  RS: {station}"),
            &rows,
            Some(vec![rows.len() / 2, 2]),
        )?,
        attributes,
    ));
    let area_node = geometry_source::area_node(file, AREA)?;
    let mut bindings = external_faces::read_clipped(file, AREA)?;
    for &(name, slope) in &conditions.normals {
        let binding = bindings
            .remove(name)
            .ok_or_else(|| invalid("missing p15 external face binding"))?;
        let attrs = vec![
            enc.string("2D Flow Area", &[AREA], false)?,
            enc.string("BC Line", &[name], false)?,
            enc.string("Check TW Stage", &["False"], false)?,
            enc.i32s("Node Index", &[area_node], false)?,
            enc.i32s("Face Indexes", &binding.faces, true)?,
            enc.i32s("Face Point Indexes", &binding.points, true)?,
            enc.f32s(
                "Face Fraction",
                &binding.fractions,
                Some(vec![binding.fractions.len()]),
            )?,
        ];
        arrays.push(dataset(
            enc.f32s(
                &format!("{depth_group}/2D: {AREA} BCLine: {name}"),
                &[slope],
                Some(vec![1]),
            )?,
            attrs,
        ));
    }
    let (name, elevation) = storage(flow)?;
    let name = format!("{name:<16}");
    let commands = records(plan, "Extra Computation Commands")
        .map(str::trim)
        .collect::<Vec<_>>();
    let (location, body) = plan
        .split_once("\nBreach Loc=")
        .and_then(|(_, block)| block.split_once('\n'))
        .ok_or_else(|| invalid("missing active p15 inline breach"))?;
    let [river, reach, station] = conditions.gate;
    if parts(location) != [river, reach, station, "True", ""] {
        return Err(
            invalid("p15 gate and active breach must use the same inline structure").into(),
        );
    }
    let geometry = parts(value(body, "Breach Geom")?);
    let &[_, width, _, left, right, "True", _, _, _, _] = geometry.as_slice() else {
        return Err(invalid("invalid p15 inline breach geometry").into());
    };
    let breach_name = format!("Inline Structure|{river}|{reach}|{station}");
    arrays.extend(
        [
            enc.f32s(
                &format!("{INITIAL}/Storage Area Elevations"),
                &[elevation.parse()?],
                Some(vec![1]),
            )?,
            enc.data(
                &format!("{INITIAL}/Storage Area Fixed"),
                Some(vec![1]),
                "0300100000000100000000000800",
                1,
                &[0],
            )?,
            enc.string(&format!("{INITIAL}/Storage Area Names"), &[&name], true)?,
            enc.string(&format!("{PLAN_INFO}/Debug Commands"), &commands, true)?,
            enc.f32s(
                &format!("{BREACHES}/Bottom Widths"),
                &[width.parse()?],
                Some(vec![1]),
            )?,
            enc.string(&format!("{BREACHES}/Names"), &[&breach_name], true)?,
            enc.f32s(
                &format!("{BREACHES}/Side Slopes"),
                &[left.parse()?, right.parse()?],
                Some(vec![1, 2]),
            )?,
        ]
        .into_iter()
        .map(|item| dataset(item, vec![])),
    );
    Ok(())
}

fn compile_components(
    enc: &mut Encoder<'_>,
    schema: &mut Value,
    sources: &ProjectSources,
) -> R<Vec<u8>> {
    let plan = fs::read_to_string(&sources.plan)?;
    let flow = fs::read_to_string(&sources.unsteady)?;
    let project = fs::read_to_string(&sources.project)?;
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let conditions = Conditions::parse(&flow)?;
    let cache = geometry_source::schema_fingerprint_with_fill_values(schema, enc.dir)?;
    if cache != "25b248f3c26863f2b9d12f63dfd21b710950b2bbaf6044ba96ef08c01489ae33"
        && !crate::provenance_pin::admits(crate::provenance_pin::BALD_EAGLE_P15, schema, enc.dir)?
    {
        return Err(invalid(&format!(
            "unqualified Bald Eagle p15 geometry cache {cache}"
        ))
        .into());
    }
    junction_hdf::append_plan_with_output_interval(enc, schema, sources, "Mapping Interval")?;
    append_parameters(enc, schema, &plan)?;
    append_arrays(enc, schema, &file, &plan, &flow, &conditions)?;
    let dss = sources.project.with_extension("dss");
    let dss = dss
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| invalid("invalid p15 DSS output filename"))?;
    boundary::compile(
        Release::V702.banner(),
        &project,
        &plan,
        &flow,
        &file,
        &conditions,
        dss,
    )
}

pub(crate) fn compile(
    enc: &mut Encoder<'_>,
    schema: &mut Value,
    sources: &ProjectSources,
) -> R<Sidecars> {
    Ok(Sidecars {
        boundary: compile_components(enc, schema, sources)
            .map_err(|e| invalid(&format!("p15 plan or boundary: {e}")))?,
        execution: execution::compile(sources)
            .map_err(|e| invalid(&format!("p15 execution: {e}")))?,
    })
}
