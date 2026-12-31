//! The `.bNN` boundary and `.xNN` execution sidecars, written positionally from typed values.
//!
//! Both use CRLF line ends for both releases, as native HEC-RAS does. Nothing here searches the
//! emitted text, so authored titles cannot move or replace a record.

use super::{Release, plan::Plan, refuse};
use crate::{
    R, event_date,
    sidecar::{EtherRelease, synthetic_execution},
};

/// Section headings of both sidecars. Authored titles may not start with one.
pub(super) const HEADINGS: &[&str] = &[
    "HEC-RAS 6.6 ",
    "HEC-RAS 7.0.2 ",
    "Initial Conditions Flow Information",
    "Flow and Seasonal Roughness Flag (plan)",
    "Project Title, Plan Title and Plan ShortID",
    "Job Control Information",
    "Computation Interval",
    "Warmup Interval",
    "Instantaneous Profile",
    "Hydrograph Interval",
    "Theta Simulation",
    "Theta Warmup",
    "Friction Slope Method",
    "Maximum Iterations",
    "Max Iter WOImprovement",
    "Number Warmup Steps",
    "Abort DZ Tolerance",
    "DZ Tolerance",
    "DZSA Tolerance",
    "DQ Tolerance",
    "Weir Flow Stability",
    "Spillway Stability",
    "Write Restart File",
    "Echo Input TS",
    "Echo Parameters",
    "Echo Output TS",
    "DSS Message Level",
    "Write HDF5 File",
    "Write DSS File",
    "Computational Time Window",
    "Start Date/Time",
    "End Date/Time",
    "Initial Conditions (use restart file?)",
    "Log File Information",
    "Computation Level Output",
    "Mixed Flow - ",
    "Number of Gate Groups and Internal Boundaries with Gates",
    "Breach Data",
    "Hydrograph Data",
    "Upstream Flow Hydrograph - ",
    "Downstream Normal Depth",
    "Internal Observed Stage/Flow Boundaries",
    "Ground Water Interflows",
    "Old River Diversions",
    "Lateral Inflows, Ungaged Lateral Inflows, Outlet TS, and Observed DSS",
    "Stage and Flow Boundary and Ungaged Areas",
    "Time Slicing Parameters",
    "HYDROGRAPH LOCATIONS",
    "Rules (number of rule sets, number of lookbacks, number of tables)",
    "Extra Commands",
    "Section - ",
    "NODE   ",
];

fn crlf(lines: &[String]) -> Vec<u8> {
    let mut text = lines.join("\r\n");
    text.push_str("\r\n");
    text.into_bytes()
}

/// `hydrographs` counts the flow and stage lines. The synthetic reach adds one, and
/// normal-depth outlets add none.
pub(super) fn boundary(
    release: Release,
    plan: &Plan,
    project_title: &str,
    dss: &str,
    hydrographs: usize,
) -> Vec<u8> {
    let compute = plan.compute;
    let lines = [
        release.banner().to_owned(),
        "       1       1       0       0".into(),
        "       0       0".into(),
        "       F".into(),
        "       1".into(),
        "Initial Conditions Flow Information".into(),
        "       1        Initial Profile".into(),
        " 3.1E+38       2".into(),
        "Flow and Seasonal Roughness Flag (plan)".into(),
        "       F       F".into(),
        "       2       0       0".into(),
        "       3       0    .001".into(),
        " 3.1E+38".into(),
        "       1       1       0       0".into(),
        "       0       0".into(),
        "       F".into(),
        "Project Title, Plan Title and Plan ShortID".into(),
        project_title.to_owned(),
        plan.title.clone(),
        format!("{:<64}", plan.short_id),
        "Job Control Information".into(),
        format!("  Computation Interval  = {compute}"),
        format!("  Warmup Interval       =  {} ", plan.warmup_step.deck),
        format!("  Instantaneous Profile = {}", plan.instantaneous),
        format!("  Hydrograph Interval   = {}", plan.output),
        format!("  Theta Simulation      = {:>8}", plan.theta.deck),
        format!("  Theta Warmup          = {:>8}", plan.theta_warmup.deck),
        "  Friction Slope Method =        2".into(),
        format!("  Maximum Iterations    = {:>8}", plan.max_iterations),
        "  Max Iter WOImprovement=        0".into(),
        format!("  Number Warmup Steps   = {:>8}", plan.warmup_steps),
        format!("  Abort DZ Tolerance    = {:>8}", plan.abort.deck),
        format!("  DZ Tolerance          = {:>8}", plan.z_tol.deck),
        format!("  DZSA Tolerance        = {:>8}", plan.zsa_tol.deck),
        "  DQ Tolerance          =  3.1E+38".into(),
        format!("  Weir Flow Stability   = {:>8}", plan.weir_stability.deck),
        format!(
            "  Spillway Stability    = {:>8}",
            plan.spillway_stability.deck
        ),
        "  Write Restart File    =        F       F".into(),
        "  Echo Input TS         =        F".into(),
        "  Echo Parameters       =        F".into(),
        "  Echo Output TS        =        F".into(),
        format!("  DSS Message Level     = {:>8}", plan.dss_level),
        "  Write HDF5 File       =        T".into(),
        "  Write DSS File        =        T".into(),
        dss.to_owned(),
        "Computational Time Window".into(),
        format!("  Start Date/Time       = {}", event_date(plan.start)),
        format!("  End Date/Time         = {}", event_date(plan.end)),
        "Initial Conditions (use restart file?)".into(),
        "       F".into(),
        "Log File Information".into(),
        "       T-3.4E+38 3.4E+38".into(),
        "Computation Level Output".into(),
        format!(
            "       F-3.4E+38 3.4E+38{}{:>8}",
            "       F".repeat(9),
            plan.mapping
        ),
        "Mixed Flow - Acceleration term reduction based on Froude number".into(),
        format!(
            "       F{:>8}{:>8}       1",
            plan.froude_power.deck, plan.froude_limit.deck
        ),
        "Number of Gate Groups and Internal Boundaries with Gates".into(),
        "       0       0       0       0".into(),
        "Breach Data".into(),
        "       0".into(),
        "Hydrograph Data".into(),
        format!("{:>8}", hydrographs + 1),
        "       F       F       T       F       F               F".into(),
        "Upstream Flow Hydrograph - River: Fake River  Reach: Fake Reach  RS: 100".into(),
        "       2".into(),
        "       0     100    8760     100".into(),
        " 3.4E+38".into(),
        "       F       F       F       T       F".into(),
        "Downstream Normal Depth".into(),
        "    .001".into(),
        "Internal Observed Stage/Flow Boundaries".into(),
        "       0".into(),
        "Ground Water Interflows".into(),
        "       0".into(),
        "Old River Diversions".into(),
        "       F".into(),
        "Lateral Inflows, Ungaged Lateral Inflows, Outlet TS, and Observed DSS".into(),
        "       0       0       0       0".into(),
        "Stage and Flow Boundary and Ungaged Areas".into(),
        "       0       0".into(),
        "Time Slicing Parameters".into(),
        "       F".into(),
        "HYDROGRAPH LOCATIONS".into(),
        " 0 ".into(),
        "Rules (number of rule sets, number of lookbacks, number of tables)".into(),
        "       0       0       0".into(),
        "Extra Commands".into(),
        "       0".into(),
    ];
    crlf(&lines)
}

/// The synthetic-reach execution deck: 49 lines for 7.0.2, 59 for 6.6.
pub(super) fn execution(
    release: Release,
    plan: &Plan,
    perimeter_points: usize,
    losses: (&str, &str),
) -> R<Vec<u8>> {
    let area = [
        format!("SA     8{:56}{:<16}", "", plan.area),
        format!("       0       0       0{perimeter_points:>8}       T"),
    ];
    let (layout, losses, lines) = match release {
        Release::V702 => (EtherRelease::V702, losses, 49),
        // The 6.6 deck uses the earlier section layout under its own version line.
        Release::V66 => (EtherRelease::V701, ("0", "0"), 59),
    };
    let deck = match synthetic_execution(
        &plan.short_id,
        [&area[0], &area[1]],
        layout,
        losses,
        "       1       1       1       F       F       1",
    ) {
        Ok(deck) => String::from_utf8(deck)?,
        Err(detail) => return refuse(detail),
    };
    let Some(body) = deck.strip_prefix(layout.label()) else {
        return refuse("the execution deck has no version line");
    };
    let deck = format!("{}{body}", release.banner());
    if deck.matches("\r\n").count() != lines || deck.replace("\r\n", "").contains(['\r', '\n']) {
        return refuse(format!(
            "the execution deck is not {lines} CRLF-terminated lines"
        ));
    }
    Ok(deck.into_bytes())
}
