//! Plan Data and Event Conditions, written from the typed plan and flow values.

use super::{
    Release,
    boundaries::Faces,
    flow::{Flow, Forcing},
    plan::{Cores, Plan},
    refuse,
};
use crate::{CONDITIONS, Encoder, R, dataset, event_date, group};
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

fn information(enc: &mut Encoder<'_>, plan: &Plan, flow: &Flow, labels: &Labels) -> R<Vec<Value>> {
    let stamp = |time: chrono::NaiveDateTime| time.format("%d%b%Y %H:%M:%S").to_string();
    let (start, end) = (stamp(plan.start), stamp(plan.end));
    let window = format!("{start} to {end}");
    let mut attrs = Vec::new();
    for (name, text) in [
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
    ] {
        attrs.push(enc.string(name, &[text], false)?);
    }
    if let Some(courant) = plan.courant {
        let name = |rest: &str| format!("Computation Time Step {rest}");
        attrs.push(enc.string(
            "Computation Time Courant Method",
            &["Representative Length/Velocity"],
            false,
        )?);
        attrs.push(enc.f32s(&name("Max Courant"), &[courant.max], None)?);
        attrs.push(enc.f32s(&name("Min Courant"), &[courant.min], None)?);
        for (rest, count) in [
            ("Count To Double", courant.count_to_double),
            ("Max Doubling", courant.max_doubling),
            ("Max Halving", courant.max_halving),
        ] {
            attrs.push(enc.i32s(&name(rest), &[count], false)?);
        }
    }
    Ok(attrs)
}

fn parameters(enc: &mut Encoder<'_>, release: Release, plan: &Plan, cores: Cores) -> R<Vec<Value>> {
    let mut attrs = Vec::new();
    for (name, count) in [
        ("1D Cores", cores.one_d),
        ("1D Maximum Iterations", plan.max_iterations),
        ("1D Maximum Iterations Without Improvement", 0),
        ("1D-2D Maximum Iterations", 0),
        ("1D-2D Maximum Number of Time Slices", plan.max_slices),
        ("1D-2D Number of Warmup Steps", plan.warmup_steps),
        ("HDF Compression", 1),
        ("HDF Fixed Rows", 1),
        ("HDF Spatial Parts", 1),
        ("HDF Use Max Rows", 0),
    ] {
        attrs.push(enc.i32s(name, &[count], false)?);
    }
    if release == Release::V702 {
        attrs.push(enc.i32s("Reproducibility Mode", &[0], false)?);
    }
    for (name, number) in [
        // The blank `UNET QTol=` card is stored as this quiet NaN.
        ("1D Flow Tolerance", f32::from_bits(0xffc0_0000)),
        ("1D Maximum Water Surface Error To Abort", plan.abort.value),
        ("1D Storage Area Elevation Tolerance", plan.zsa_tol.value),
        ("1D Theta", plan.theta.value),
        ("1D Theta Warmup", plan.theta_warmup.value),
        ("1D Water Surface Elevation Tolerance", plan.z_tol.value),
        ("1D-2D Flow Tolerance", plan.d1d2[1]),
        ("1D-2D Gate Flow Submergence Decay Exponent", 1.0),
        ("1D-2D IS Stablity Factor", plan.spillway_stability.value),
        ("1D-2D LS Stablity Factor", plan.weir_stability.value),
        ("1D-2D Minimum Flow Tolerance", plan.d1d2[2]),
        ("1D-2D Minimum Time Step for Slicing(hours)", 0.0),
        ("1D-2D Warmup Time Step (hours)", plan.warmup_step.value),
        ("1D-2D Water Surface Tolerance", plan.d1d2[0]),
        ("1D-2D Weir Flow Submergence Decay Exponent", 1.0),
        ("Gravity", 32.17405),
        ("HDF Chunk Size", 1.0),
    ] {
        attrs.push(enc.f32s(name, &[number], None)?);
    }
    for (name, text) in [
        ("1D Methodology", "Finite Difference"),
        ("2D Coriolis", "False"),
        ("2D Only", "True"),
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

    // One value per 2D flow area.
    for (name, text) in [
        ("2D Boundary Condition Volume Check", "False"),
        ("2D Equation Set", "Diffusion Wave"),
        ("2D Matrix Solver", "PARDISO"),
        ("2D Names", plan.area.as_str()),
        ("2D Turbulence Formulation", "None"),
    ] {
        attrs.push(enc.string(name, &[text], true)?);
    }
    for (name, count) in [
        ("2D Cores (per mesh)", cores.mesh),
        ("2D Maximum Iterations", plan.d2_max_iterations),
        ("2D Number of Time Slices", 1),
    ] {
        attrs.push(enc.i32s(name, &[count], true)?);
    }
    for (name, number) in [
        (
            "2D Boundary Condition Ramp Up Fraction",
            plan.d2_ramp_fraction,
        ),
        (
            "2D Initial Conditions Ramp Up Time (hrs)",
            plan.d2_warmup_hours,
        ),
        ("2D Latitude for Coriolis", f32::MAX),
        // Zero without a turbulence formulation, whatever the dormant cards say.
        ("2D Longitudinal Mixing Coefficient", 0.0),
        ("2D Smagorinsky Mixing Coefficient", 0.0),
        ("2D Theta", plan.d2_theta),
        ("2D Theta Warmup", plan.d2_theta_warmup),
        ("2D Transverse Mixing Coefficient", 0.0),
        ("2D Volume Tolerance", plan.d2_volume_tol),
        ("2D WS Max Tolerance", 0.0),
        ("2D WS RMS Tolerance", 0.0),
        ("2D WS Stalling Tolerance", 0.0),
        ("2D Water Surface Tolerance", plan.d2_z_tol),
    ] {
        attrs.push(enc.f32s(name, &[number], Some(vec![1]))?);
    }
    attrs.push(enc.data(
        "2D Advanced Convergence",
        Some(vec![1]),
        "0300100000000100000000000800",
        1,
        &[0],
    )?);
    if !plan.output_variables.is_empty() {
        let names: Vec<&str> = plan.output_variables.iter().map(String::as_str).collect();
        attrs.push(enc.string("HDF Additional Output Variables", &names, true)?);
    }
    Ok(attrs)
}

/// The group a boundary belongs to, its values, their columns and its attributes.
fn boundary(
    enc: &mut Encoder<'_>,
    release: Release,
    plan: &Plan,
    line: &str,
    forcing: &Forcing,
    faces: Option<&Faces>,
) -> R<(&'static str, Value)> {
    let (role, values, columns) = match forcing {
        Forcing::Flow { rows, .. } => ("Flow Hydrographs", rows.clone(), 2),
        Forcing::Stage { rows, .. } => ("Stage Hydrographs", rows.clone(), 2),
        Forcing::NormalDepth { slope } => ("Normal Depths", vec![*slope], 1),
    };
    let mut attrs = Vec::new();
    for (name, text) in [
        ("2D Flow Area", plan.area.as_str()),
        ("BC Line", line),
        ("Check TW Stage", "False"),
    ] {
        attrs.push(enc.string(name, &[text], false)?);
    }
    attrs.push(enc.i32s("Node Index", &[1], false)?);
    if let Some(faces) = faces {
        attrs.push(enc.f32s(
            "Face Fraction",
            &faces.fractions,
            Some(vec![faces.fractions.len()]),
        )?);
        attrs.push(enc.i32s("Face Indexes", &faces.faces, true)?);
        attrs.push(enc.i32s("Face Point Indexes", &faces.points, true)?);
    }
    match forcing {
        Forcing::NormalDepth { .. } => {
            if release == Release::V66 {
                attrs.push(enc.string("BC Line WS", &["Multiple"], false)?);
            }
        }
        Forcing::Flow { slope, .. } => {
            attrs.push(enc.f32s("EG Slope For Distributing Flow", &[*slope], None)?);
        }
        Forcing::Stage {
            use_initial_stage, ..
        } => {
            let text = if *use_initial_stage { "True" } else { "False" };
            attrs.push(enc.string("Use Initial Stage", &[text], false)?);
        }
    }
    let shape = if columns == 2 {
        for (name, text) in [
            ("Data Type", "INST-VAL"),
            ("Interval", "Days"),
            ("Start Date", &event_date(plan.start)),
            ("End Date", &event_date(plan.end)),
        ] {
            attrs.push(enc.string(name, &[text], false)?);
        }
        vec![values.len() / 2, 2]
    } else {
        vec![1]
    };
    let path = format!("{CONDITIONS}/{role}/2D: {} BCLine: {line}", plan.area);
    Ok((role, dataset(enc.f32s(&path, &values, Some(shape))?, attrs)))
}

/// Add the plan and event groups to the geometry schema.
pub(super) fn append(
    enc: &mut Encoder<'_>,
    schema: &mut Value,
    release: Release,
    plan: &Plan,
    cores: Cores,
    flow: &Flow,
    faces: &[Option<Faces>],
    labels: &Labels,
) -> R<()> {
    let mut groups = vec![
        group("/Plan Data", vec![]),
        group(
            "/Plan Data/Plan Information",
            information(enc, plan, flow, labels)?,
        ),
        group(
            "/Plan Data/Plan Parameters",
            parameters(enc, release, plan, cores)?,
        ),
        group(
            "/Event Conditions",
            vec![
                enc.string("Completed Successfully", &["True"], false)?,
                enc.string("Date Processed", &["1/1/2000 12:00:00 AM"], false)?,
            ],
        ),
        group("/Event Conditions/Unsteady", vec![]),
        group(
            "/Event Conditions/Unsteady/Initial Conditions",
            vec![enc.string("Startup Mode", &["Computed"], false)?],
        ),
        group(CONDITIONS, vec![]),
    ];
    let mut datasets = Vec::new();
    let mut roles = Vec::new();
    for (item, faces) in flow.boundaries.iter().zip(faces) {
        let (role, item) = boundary(
            enc,
            release,
            plan,
            &item.line,
            &item.forcing,
            faces.as_ref(),
        )?;
        if !roles.contains(&role) {
            roles.push(role);
            groups.push(group(&format!("{CONDITIONS}/{role}"), vec![]));
        }
        datasets.push(item);
    }
    for (kind, items) in [("groups", groups), ("datasets", datasets)] {
        match schema[kind].as_array_mut() {
            Some(list) => list.extend(items),
            None => return refuse(format!("the exported geometry has no {kind}")),
        }
    }
    Ok(())
}
