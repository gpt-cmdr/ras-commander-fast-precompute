//! Plan Data and Event Conditions of the plan HDF.

use super::{
    FLOW,
    boundary::storage_levels,
    compiled::{Compiled, End},
    flow::{Flow, Forcing, Ordinates},
    plan::Plan,
    refuse_as,
};
use crate::{CONDITIONS, Encoder, F32, R, dataset, event_date, group};
use serde_json::Value;

/// Names and titles the plan HDF records.
pub(super) struct Labels {
    pub(super) project_title: String,
    pub(super) project_path: String,
    pub(super) plan_file: String,
    pub(super) geometry_file: String,
    pub(super) geometry_title: String,
    pub(super) flow_file: String,
}

fn information(
    enc: &mut Encoder<'_>,
    plan: &Plan,
    flow: &Flow<Ordinates>,
    labels: &Labels,
) -> R<Vec<Value>> {
    let stamp = |time: chrono::NaiveDateTime| time.format("%d%b%Y %H:%M:%S").to_string();
    let (start, end) = (stamp(plan.start), stamp(plan.end));
    let window = format!("{start} to {end}");
    [
        ("Base Output Interval", plan.mapping),
        ("Computation Time Step Base", plan.compute),
        ("Flow Filename", &labels.flow_file),
        ("Flow Title", &flow.title),
        ("Geometry Filename", &labels.geometry_file),
        ("Geometry Title", &labels.geometry_title),
        ("Plan Filename", &labels.plan_file),
        ("Plan Name", &plan.title),
        ("Plan ShortID", &plan.short_id),
        ("Plan Title", &plan.title),
        ("Project Filename", &labels.project_path),
        ("Project Title", &labels.project_title),
        ("Simulation End Time", &end),
        ("Simulation Start Time", &start),
        ("Time Window", &window),
    ]
    .into_iter()
    .map(|(name, text)| enc.string(name, &[text], false))
    .collect()
}

fn parameters(enc: &mut Encoder<'_>, plan: &Plan, cores: i32) -> R<Vec<Value>> {
    let mut attrs = Vec::new();
    for (name, count) in [
        ("1D Cores", cores),
        ("1D Maximum Iterations", plan.max_iterations),
        ("1D Maximum Iterations Without Improvement", 0),
        ("1D-2D Maximum Number of Time Slices", plan.max_slices),
        ("1D-2D Number of Warmup Steps", plan.warmup_steps),
        ("HDF Compression", 1),
        ("HDF Fixed Rows", 1),
        ("HDF Spatial Parts", 1),
        ("HDF Use Max Rows", 0),
    ] {
        attrs.push(enc.i32s(name, &[count], false)?);
    }
    for (name, number) in [
        // The blank `UNET QTol=` card is stored as this quiet NaN.
        ("1D Flow Tolerance", f32::from_bits(0xffc0_0000)),
        ("1D Maximum Water Surface Error To Abort", plan.abort.value),
        ("1D Storage Area Elevation Tolerance", plan.zsa_tol.value),
        ("1D Theta", plan.theta.value),
        ("1D Theta Warmup", plan.theta_warmup.value),
        ("1D Water Surface Elevation Tolerance", plan.z_tol.value),
        (
            "1D-2D Gate Flow Submergence Decay Exponent",
            plan.spillway_exponent.value,
        ),
        ("1D-2D IS Stablity Factor", plan.spillway_stability.value),
        ("1D-2D LS Stablity Factor", plan.weir_stability.value),
        ("1D-2D Minimum Time Step for Slicing(hours)", 0.0),
        ("1D-2D Warmup Time Step (hours)", 0.0),
        (
            "1D-2D Weir Flow Submergence Decay Exponent",
            plan.weir_exponent.value,
        ),
        ("Gravity", 32.17405),
        ("HDF Chunk Size", 1.0),
    ] {
        attrs.push(enc.f32s(name, &[number], None)?);
    }
    if plan.mixed {
        for (name, field) in [
            ("1D Partial Inertia Limit", &plan.froude_limit),
            ("1D Partial Inertia Power", &plan.froude_power),
        ] {
            attrs.push(enc.f32s(name, &[field.value], None)?);
        }
    }
    for (name, text) in [
        ("1D Methodology", "Finite Difference"),
        ("2D Coriolis", if plan.coriolis { "True" } else { "False" }),
        ("2D Only", "False"),
        ("Friction Slope Average Method (BR)", "Average Conveyance"),
        (
            "Friction Slope Average Method (XS)",
            "Average Friction Slope",
        ),
        ("HDF Flush Buffer", "False"),
        ("HDF Write Time Slices", "False"),
        ("HDF Write Warmup", "False"),
        ("Pardiso Solver", "False"),
    ] {
        attrs.push(enc.string(name, &[text], false)?);
    }
    Ok(attrs)
}

/// The boundary conditions of the outer ends of the network, by group.
fn boundaries(
    enc: &mut Encoder<'_>,
    geometry: &Compiled,
    plan: &Plan,
    flow: &Flow<Ordinates>,
) -> R<Vec<(&'static str, Value)>> {
    let mut out = Vec::new();
    for reach in &geometry.reaches {
        for (end, node) in [
            (&reach.up, reach.nodes.first()),
            (&reach.down, reach.nodes.last()),
        ] {
            let (End::External, Some(node)) = (end, node) else {
                continue;
            };
            let section = &geometry.sections[node.at];
            let [river, name, station] = &section.id;
            let (role, values, columns) = match flow.at(&section.id)? {
                Forcing::Flow(series) => ("Flow Hydrographs", series.days(), 2),
                Forcing::Stage(series) => ("Stage Hydrographs", series.days(), 2),
                Forcing::NormalDepth(slope) => ("Normal Depths", vec![*slope], 1),
                Forcing::Rating(rows) => {
                    ("Rating Curves", rows.iter().flatten().copied().collect(), 2)
                }
                _ => {
                    return refuse_as(
                        FLOW,
                        format!("the boundary condition at {river} {name} {station}"),
                    );
                }
            };
            let mut attrs = Vec::new();
            for (label, text) in [("RS", station), ("Reach", name), ("River", river)] {
                attrs.push(enc.string(label, &[text], false)?);
            }
            attrs.push(enc.i32s("Node Index", &[i32::try_from(node.number)?], false)?);
            if section.georeferenced {
                let raw: Vec<u8> = section
                    .cut
                    .iter()
                    .flatten()
                    .flat_map(|v| v.to_le_bytes())
                    .collect();
                attrs.push(enc.data(
                    "Coordinates",
                    Some(vec![section.cut.len(), 2]),
                    F64,
                    8,
                    &raw,
                )?);
            }
            if role.ends_with("Hydrographs") {
                for (label, text) in [
                    ("Data Type", "INST-VAL"),
                    ("Interval", "Days"),
                    ("Start Date", &event_date(plan.start)),
                    ("End Date", &event_date(plan.end)),
                ] {
                    attrs.push(enc.string(label, &[text], false)?);
                }
            }
            let shape = match columns {
                2 => vec![values.len() / 2, 2],
                _ => vec![1],
            };
            let path = format!("{CONDITIONS}/{role}/River: {river}  Reach: {name}  RS: {station}");
            out.push((role, dataset(enc.f32s(&path, &values, Some(shape))?, attrs)));
        }
    }
    Ok(out)
}

const F64: &str = "030011203f000800000000004000340b0034ff030000";

/// Observed high water marks: a table of object type, object name and level.
fn marks(enc: &mut Encoder<'_>, flow: &Flow<Ordinates>) -> R<Value> {
    let names: Vec<String> = flow
        .marks
        .iter()
        .map(|([river, reach, station], _)| format!("{river}, {reach} ({station})"))
        .collect();
    let width = names.iter().map(String::len).max().unwrap_or(1);
    let size = 2 * width + 4;
    let mut raw = Vec::with_capacity(size * names.len());
    for (name, (_, level)) in names.iter().zip(&flow.marks) {
        for text in ["XS", name] {
            raw.extend(text.bytes().chain(std::iter::repeat(0)).take(width));
        }
        raw.extend(level.to_le_bytes());
    }
    let hex = |value: usize| -> String {
        (value as u32)
            .to_le_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    };
    let text = format!("13000000{}", hex(width));
    let member = |name: &str, offset: usize, dtype: &str| -> String {
        // Version 1 members: name padded to eight bytes, offset, no array dimensions.
        let mut bytes = name.as_bytes().to_vec();
        bytes.resize((name.len() / 8 + 1) * 8, 0);
        let name: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        format!("{name}{}{}{dtype}", hex(offset), "00".repeat(28))
    };
    let dtype = format!(
        "030016030000{}{}{}{}",
        hex(size),
        member("Type", 0, &text),
        member("Name", width, &text),
        member("Value", 2 * width, &F32[4..]),
    );
    enc.data(
        "/Event Conditions/Observed Data/High Water Mark/Attributes",
        Some(vec![names.len()]),
        &dtype,
        size,
        &raw,
    )
}

/// Add the plan and event groups to the geometry schema.
pub(super) fn append(
    enc: &mut Encoder<'_>,
    schema: &mut Value,
    geometry: &Compiled,
    plan: &Plan,
    cores: i32,
    flow: &Flow<Ordinates>,
    labels: &Labels,
) -> R<()> {
    const START: &str = "/Event Conditions/Unsteady/Initial Conditions";
    let mut groups = vec![
        group("/Plan Data", vec![]),
        group(
            "/Plan Data/Plan Information",
            information(enc, plan, flow, labels)?,
        ),
        group("/Plan Data/Plan Parameters", parameters(enc, plan, cores)?),
        group(
            "/Event Conditions",
            vec![
                enc.string("Completed Successfully", &["True"], false)?,
                enc.string("Date Processed", &["1/1/2000 12:00:00 AM"], false)?,
            ],
        ),
        group("/Event Conditions/Unsteady", vec![]),
        group(
            START,
            vec![enc.string("Startup Mode", &["Computed"], false)?],
        ),
        group(CONDITIONS, vec![]),
    ];
    let mut datasets = Vec::new();
    let levels = storage_levels(geometry, flow)?;
    if !levels.is_empty() {
        let count = levels.len();
        // The plan HDF keeps the order of the flow text, the boundary sidecar that of the solver.
        let kept = |name: &str| geometry.areas.iter().any(|area| area.name == name);
        let rows: Vec<_> = flow.storage.iter().filter(|(name, _)| kept(name)).collect();
        let levels: Vec<f32> = rows.iter().map(|(_, level)| *level).collect();
        let names: Vec<String> = rows.iter().map(|(name, _)| format!("{name:<16}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        for item in [
            enc.f32s(
                &format!("{START}/Storage Area Elevations"),
                &levels,
                Some(vec![count]),
            )?,
            enc.data(
                &format!("{START}/Storage Area Fixed"),
                Some(vec![count]),
                "0300100000000100000000000800",
                1,
                &vec![0; count],
            )?,
            enc.string(&format!("{START}/Storage Area Names"), &names, true)?,
        ] {
            datasets.push(dataset(item, vec![]));
        }
    }
    let mut roles = Vec::new();
    for (role, item) in boundaries(enc, geometry, plan, flow)? {
        if !roles.contains(&role) {
            roles.push(role);
            groups.push(group(&format!("{CONDITIONS}/{role}"), vec![]));
        }
        datasets.push(item);
    }
    if !flow.marks.is_empty() {
        let kind = enc.string("Data Type", &["Constant"], false)?;
        groups.push(group("/Event Conditions/Observed Data", vec![]));
        groups.push(group(
            "/Event Conditions/Observed Data/High Water Mark",
            vec![kind],
        ));
        datasets.push(dataset(marks(enc, flow)?, vec![]));
    }
    for (kind, items) in [("groups", groups), ("datasets", datasets)] {
        match schema[kind].as_array_mut() {
            Some(list) => list.extend(items),
            None => {
                return refuse_as(
                    super::COMPILED,
                    format!("the exported geometry has no {kind}"),
                );
            }
        }
    }
    Ok(())
}
