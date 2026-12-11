//! HEC-RAS boundary sidecar for the guarded JunctionHydraulics split-flow profiles.
//! Handles one 1D split with cross sections only, inline hourly upstream flow,
//! normal-depth outlets, and default hydrograph locations. The caller selects
//! the supported source revision before using the positional defaults here.

use crate::{R, event_date, invalid, parse_dates, read_series, source::ProjectSources, value};
use std::{collections::HashMap, fmt::Write, fs};

const UNSET_TOLERANCE: &str = "3.1E+38";
type ReachKey<'a> = (&'a str, &'a str);
type Location<'a> = (&'a str, &'a str, &'a str);

struct Reach<'a> {
    key: ReachKey<'a>,
    stations: Vec<&'a str>,
    first: usize,
}

impl Reach<'_> {
    fn last(&self) -> usize {
        self.first + self.stations.len() - 1
    }
}

fn fields(text: &str) -> Vec<&str> {
    text.split(',').map(str::trim).collect()
}

fn records<'a>(text: &'a str, key: &'a str) -> impl Iterator<Item = &'a str> {
    text.lines()
        .filter_map(|line| line.split_once('='))
        .filter_map(move |(name, value)| (name.trim() == key).then_some(value.trim()))
}

fn reach_key(text: &str) -> R<ReachKey<'_>> {
    match fields(text).as_slice() {
        &[river, reach] if !river.is_empty() && !reach.is_empty() => Ok((river, reach)),
        _ => Err(invalid("invalid junction river/reach record").into()),
    }
}

fn split_reaches(geometry: &str) -> R<Vec<Reach<'_>>> {
    if records(geometry, "Junct Name").count() != 1
        || value(geometry, "Use User Specified Reach Order")? != "0"
    {
        return Err(invalid("expected one junction with default reach order").into());
    }
    let upstream = reach_key(value(geometry, "Up River,Reach")?)?;
    let downstream: Vec<_> = records(geometry, "Dn River,Reach")
        .map(reach_key)
        .collect::<R<_>>()?;
    let mut reaches = Vec::new();
    let mut first = 1;
    for block in geometry.split("\nRiver Reach=").skip(1) {
        let key = reach_key(block.lines().next().unwrap_or_default())?;
        let mut stations = Vec::new();
        for record in records(block, "Type RM Length L Ch R") {
            let &["1", station, _, _, _] = fields(record).as_slice() else {
                return Err(invalid("expected cross-section nodes in split geometry").into());
            };
            if station.is_empty() || stations.contains(&station) {
                return Err(invalid("empty or duplicate junction station").into());
            }
            stations.push(station);
        }
        if stations.len() < 2 || reaches.iter().any(|reach: &Reach<'_>| reach.key == key) {
            return Err(invalid("invalid junction reach endpoints").into());
        }
        let count = stations.len();
        reaches.push(Reach {
            key,
            stations,
            first,
        });
        first += count;
    }
    // In this cross-section-only split, the geometry's reach and section
    // order is the solver order. The junction adds no solver node.
    match (reaches.as_slice(), downstream.as_slice()) {
        ([inlet, left, right], [a, b])
            if records(geometry, "Up River,Reach").count() == 1
                && inlet.key == upstream
                && ((left.key == *a && right.key == *b) || (left.key == *b && right.key == *a)) =>
        {
            Ok(reaches)
        }
        _ => Err(invalid("expected one incoming and two outgoing junction reaches").into()),
    }
}

fn number(text: &str) -> R<&str> {
    if !text.parse::<f64>()?.is_finite() {
        return Err(invalid("non-finite junction sidecar number").into());
    }
    Ok(if text.starts_with("0.") {
        &text[1..]
    } else {
        text
    })
}

fn column(output: &mut String, field: &str) -> R<()> {
    if !field.is_ascii() || field.len() > 8 {
        return Err(invalid("junction positional field exceeds eight ASCII bytes").into());
    }
    write!(output, "{field:>8}")?;
    Ok(())
}

fn flag(text: &str) -> R<&'static str> {
    match text {
        "False" | "0" => Ok("F"),
        "True" | "1" | "-1" => Ok("T"),
        _ => Err(invalid("invalid junction logical flag").into()),
    }
}

pub(crate) fn job_control(output: &mut String, plan: &str, dss: &str) -> R<()> {
    job_control_with_warmup(output, plan, dss, "0")
}

pub(crate) fn job_control_with_warmup(
    output: &mut String,
    plan: &str,
    dss: &str,
    warmup_interval: &str,
) -> R<()> {
    job_control_settings(output, plan, dss, warmup_interval, None, false)
}

pub(crate) fn job_control_with_timed_restart(output: &mut String, plan: &str, dss: &str) -> R<()> {
    let interval = fields(value(plan, "IC Time")?);
    let &[hours, "", ""] = interval.as_slice() else {
        return Err(invalid("expected one elapsed restart output time").into());
    };
    let hours: u32 = hours.parse()?;
    let (start, end) = parse_dates(plan)?;
    if value(plan, "Write IC File at Fixed DateTime")? != "0"
        || !value(plan, "Write IC File Reoccurance")?.is_empty()
        || hours == 0
        || i64::from(hours) * 3600 >= (end - start).num_seconds()
    {
        return Err(invalid("invalid elapsed restart output schedule").into());
    }
    job_control_settings(output, plan, dss, "0", Some(hours), false)
}

/// Job control for a plan that writes its restart file at the end of the run: both
/// restart flags set and no authored elapsed output time. HEC-RAS 7.0.2 then lists the
/// whole simulation duration as the restart time (42 h for the ScienceBase Rio Toro Negro
/// Upper p05 development reference).
pub(crate) fn job_control_with_end_restart(output: &mut String, plan: &str, dss: &str) -> R<()> {
    let interval = fields(value(plan, "IC Time")?);
    let (start, end) = parse_dates(plan)?;
    let seconds = (end - start).num_seconds();
    if interval.as_slice() != ["", "", ""]
        || flag(value(plan, "Write IC File")?)? != "T"
        || flag(value(plan, "Write IC File at Sim End")?)? != "T"
        || value(plan, "Write IC File at Fixed DateTime")? != "0"
        || !value(plan, "Write IC File Reoccurance")?.is_empty()
        || seconds <= 0
        || seconds % 3600 != 0
    {
        return Err(invalid("invalid end-of-run restart output schedule").into());
    }
    let hours = u32::try_from(seconds / 3600)?;
    job_control_settings(output, plan, dss, "0", Some(hours), true)
}

fn job_control_settings(
    output: &mut String,
    plan: &str,
    dss: &str,
    warmup_interval: &str,
    restart_hours: Option<u32>,
    end_restart_output: bool,
) -> R<()> {
    writeln!(output, "Job Control Information")?;
    for (label, field) in [
        ("Computation Interval  ", "Computation Interval"),
        ("Warmup Interval       ", "UNET DtIC"),
        ("Instantaneous Profile ", "Instantaneous Interval"),
        ("Hydrograph Interval   ", "Output Interval"),
    ] {
        let raw = value(plan, field)?;
        if field == "UNET DtIC" {
            if raw != warmup_interval {
                return Err(invalid("unexpected 1D job-control warmup interval").into());
            }
            writeln!(output, "  {label}=  {raw} ")?;
        } else {
            writeln!(output, "  {label}= {raw}")?;
        }
    }
    for (label, field) in [
        ("Theta Simulation      ", "UNET Theta"),
        ("Theta Warmup          ", "UNET Theta Warmup"),
        ("Friction Slope Method ", "Unsteady Friction Slope Method"),
        ("Maximum Iterations    ", "UNET MxIter"),
        ("Max Iter WOImprovement", "UNET Max Iter WO Improvement"),
        ("Number Warmup Steps   ", "UNET MaxInSteps"),
        ("Abort DZ Tolerance    ", "UNET DZMax Abort"),
        ("DZ Tolerance          ", "UNET ZTol"),
        ("DZSA Tolerance        ", "UNET ZSATol"),
        ("DQ Tolerance          ", "UNET QTol"),
        ("Weir Flow Stability   ", "UNET WFStab"),
        ("Spillway Stability    ", "UNET SFStab"),
    ] {
        let text = match records(plan, field).next() {
            None if field == "UNET Max Iter WO Improvement" => "0",
            Some("") if field == "UNET QTol" => UNSET_TOLERANCE,
            _ => number(value(plan, field)?)?,
        };
        write!(output, "  {label}= ")?;
        column(output, text)?;
        output.push('\n');
    }
    let restart = flag(value(plan, "Write IC File")?)?;
    let end_restart = flag(value(plan, "Write IC File at Sim End")?)?;
    match (restart, end_restart, restart_hours) {
        ("F", "F", None) | ("T", "F", Some(_)) => {}
        ("T", "T", Some(_)) if end_restart_output => {}
        (_, _, None) => {
            return Err(invalid("junction sidecar does not support writing restart files").into());
        }
        _ => return Err(invalid("unsupported 1D timed restart output flags").into()),
    }
    writeln!(
        output,
        "  Write Restart File    = {restart:>8}{end_restart:>8}"
    )?;
    if let Some(hours) = restart_hours {
        let time = format!("{hours}.");
        writeln!(output, "  Time to write IC      = {time:>8}       0")?;
    }
    for (label, field) in [
        ("Echo Input TS         ", "Echo Input"),
        ("Echo Parameters       ", "Echo Parameters"),
        ("Echo Output TS        ", "Echo Output"),
    ] {
        let enabled = flag(value(plan, field)?)?;
        writeln!(output, "  {label}= {enabled:>8}")?;
    }
    let dss_level = number(value(plan, "UNET DSS MLevel")?)?;
    writeln!(
        output,
        "  DSS Message Level     = {dss_level:>8}\n  Write HDF5 File       =        T\n  Write DSS File        =        T\n{dss}"
    )?;
    Ok(())
}

fn boundary_blocks(flow: &str) -> R<HashMap<Location<'_>, &str>> {
    let mut boundaries = HashMap::new();
    for block in flow.split("\nBoundary Location=").skip(1) {
        let (header, data) = block
            .split_once('\n')
            .ok_or_else(|| invalid("missing junction boundary data"))?;
        let &[river, reach, station, internal, area, connection] = fields(header).as_slice() else {
            return Err(invalid("invalid junction boundary location").into());
        };
        if !internal.trim_matches('\0').is_empty()
            || !area.is_empty()
            || !connection.is_empty()
            || boundaries.insert((river, reach, station), data).is_some()
        {
            return Err(invalid("expected distinct external junction boundaries").into());
        }
    }
    Ok(boundaries)
}

pub(crate) fn compile(sources: &ProjectSources, banner: &str) -> R<Vec<u8>> {
    let project = fs::read_to_string(&sources.project)?;
    let plan = fs::read_to_string(&sources.plan)?;
    let flow = fs::read_to_string(&sources.unsteady)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let reaches = split_reaches(&geometry)?;
    let inlet = &reaches[0];

    let mut initial = HashMap::new();
    for record in records(&flow, "Initial Flow Loc") {
        let &[river, reach, station, discharge] = fields(record).as_slice() else {
            return Err(invalid("invalid junction initial flow location").into());
        };
        if initial
            .insert((river, reach, station), number(discharge)?)
            .is_some()
        {
            return Err(invalid("duplicate junction initial flow location").into());
        }
    }
    let mut boundaries = boundary_blocks(&flow)?;
    let (river, reach) = inlet.key;
    let station = inlet.stations[0];
    let upstream = boundaries
        .remove(&(river, reach, station))
        .ok_or_else(|| invalid("missing upstream junction hydrograph"))?;
    let slopes: Vec<_> = reaches[1..]
        .iter()
        .map(|outlet| {
            let (river, reach) = outlet.key;
            let station = *outlet.stations.last().unwrap();
            let block = boundaries
                .remove(&(river, reach, station))
                .ok_or_else(|| invalid("missing junction outlet boundary"))?;
            number(value(block, "Friction Slope")?)
        })
        .collect::<R<_>>()?;
    if !boundaries.is_empty()
        || initial.len() != reaches.len()
        || value(upstream, "Interval")? != "1HOUR"
        || flag(value(upstream, "Use DSS")?)? != "F"
        || flag(value(upstream, "Use Fixed Start Time")?)? != "F"
        || flag(value(upstream, "Is Critical Boundary")?)? != "F"
        || flag(value(&flow, "Use Restart")?)? != "F"
    {
        return Err(invalid("unsupported junction initial or boundary conditions").into());
    }

    // The stock plan has only stale requests from another geometry. The
    // supported fallback emits both endpoints of every reach in solver order.
    for record in records(&plan, "Stage Flow Hydrograph") {
        let &[river, reach, station] = fields(record).as_slice() else {
            return Err(invalid("invalid junction hydrograph request").into());
        };
        if reaches
            .iter()
            .any(|r| r.key == (river, reach) && r.stations.contains(&station))
        {
            return Err(invalid("explicit junction hydrograph locations are unsupported").into());
        }
    }

    let (start, end) = parse_dates(&plan)?;
    let duration = (end - start).num_seconds();
    if duration < 0 || duration % 3600 != 0 {
        return Err(invalid("junction hydrograph requires an hour-aligned window").into());
    }
    let count = usize::try_from(duration / 3600)? + 1;
    let inflow = read_series(upstream, "Flow Hydrograph")?;
    let inflow = inflow
        .get(..count)
        .ok_or_else(|| invalid("short junction upstream flow hydrograph"))?;
    let short = value(&plan, "Short Identifier")?;
    if !short.is_ascii() || short.len() > 64 {
        return Err(invalid("junction plan short identifier exceeds 64 ASCII bytes").into());
    }
    let stem = sources
        .project
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or_else(|| invalid("missing junction project stem"))?;
    if value(&plan, "DSS File")? != "dss" {
        return Err(invalid("junction sidecar requires the project-local DSS file").into());
    }
    let hydrograph_interval = value(&plan, "Output Interval")?;
    let slicing = fields(value(&plan, "UNET Time Slicing")?);
    if !matches!(slicing.as_slice(), ["0", _, _]) {
        return Err(invalid("junction sidecar requires time slicing disabled").into());
    }

    let reach_count = reaches.len();
    // Fixed positional records for the qualified split-flow profiles. Absent features
    // include roughness factors, storage areas, gates, breaches and rules.
    let counts = format!("       1{reach_count:>8}       0       0\n       0       0\n       F\n");
    let mut output = format!(
        "{banner}\n{counts}       1\nInitial Conditions Flow Information\n{reach_count:>8}        Initial Profile\n"
    );
    for reach in &reaches {
        let discharge = initial
            .get(&(reach.key.0, reach.key.1, reach.stations[0]))
            .ok_or_else(|| invalid("initial flow must be at the start of each junction reach"))?;
        column(&mut output, discharge)?;
        column(&mut output, &reach.first.to_string())?;
    }
    output.push_str(
        "\nFlow and Seasonal Roughness Flag (plan)\n       F       F\n       2       0       0\n",
    );
    for slope in &slopes {
        output.push_str("       3       0");
        column(&mut output, slope)?;
        output.push('\n');
    }
    writeln!(
        output,
        "{counts}Project Title, Plan Title and Plan ShortID\n{}\n{}\n{short:<64}",
        value(&project, "Proj Title")?,
        value(&plan, "Plan Title")?,
    )?;
    job_control(&mut output, &plan, &format!("{stem}.dss"))?;
    writeln!(
        output,
        "Computational Time Window\n  Start Date/Time       = {}\n  End Date/Time         = {}",
        event_date(start),
        event_date(end),
    )?;
    output.push_str(concat!(
        "Initial Conditions (use restart file?)\n       F\n",
        "Log File Information\n       T-3.4E+38 3.4E+38\n",
        "Computation Level Output\n",
    ));
    write!(
        output,
        "{:>8}-3.4E+38 3.4E+38       F       F       F       F       F       F       F       F       F",
        flag(value(&plan, "Write Detailed")?)?
    )?;
    column(&mut output, hydrograph_interval)?;
    output.push_str("\nMixed Flow - Acceleration term reduction based on Froude number\n");
    for field in [
        flag(value(&plan, "UNET Froude Reduction")?)?,
        number(value(&plan, "UNET Froude Power")?)?,
        number(value(&plan, "UNET Froude Limit")?)?,
        "1",
    ] {
        column(&mut output, field)?;
    }
    output.push_str(concat!(
        "\nNumber of Gate Groups and Internal Boundaries with Gates\n       0       0       0       0\n",
        "Breach Data\n       0\nHydrograph Data\n       1\n",
        "       F       F       T       F       F               F\n",
    ));
    writeln!(
        output,
        "Upstream Flow Hydrograph - River: {river}  Reach: {reach}  RS: {station}"
    )?;
    writeln!(output, "{count:>8}")?;
    for (row, values) in inflow.chunks(5).enumerate() {
        for (index, &discharge) in values.iter().enumerate() {
            // The legacy inline hydrograph is emitted in hours and to two
            // decimal places with fractional trailing zeros removed.
            let text = format!("{discharge:.2}");
            let text = text.trim_end_matches('0').trim_end_matches('.');
            column(&mut output, &(row * 5 + index).to_string())?;
            column(&mut output, number(text)?)?;
        }
        output.push('\n');
    }
    output.push_str(" 3.4E+38\n");
    for slope in slopes {
        output.push_str("       F       F       F       T       F\nDownstream Normal Depth\n");
        column(&mut output, slope)?;
        output.push('\n');
    }
    output.push_str(concat!(
        "Internal Observed Stage/Flow Boundaries\n       0\n",
        "Ground Water Interflows\n       0\n",
        "Old River Diversions\n       F\n",
        "Lateral Inflows, Ungaged Lateral Inflows, Outlet TS, and Observed DSS\n       0       0       0       0\n",
        "Stage and Flow Boundary and Ungaged Areas\n       0       0\n",
        "Time Slicing Parameters\n       F\nHYDROGRAPH LOCATIONS\n",
    ));
    writeln!(output, " {} ", 2 * reach_count)?;
    for reach in &reaches {
        column(&mut output, &reach.first.to_string())?;
        column(&mut output, &reach.last().to_string())?;
    }
    output.push_str(concat!(
        "\nRules (number of rule sets, number of lookbacks, number of tables)\n       0       0       0\n",
        "Extra Commands\n       0\n",
    ));
    Ok(output.replace('\n', "\r\n").into_bytes())
}

#[cfg(test)]
mod end_restart_tests {
    use super::*;

    const PLAN: &str = "Simulation Date=15AUG1998,0000,16AUG1998,1800
Computation Interval=15SEC
UNET DtIC= 0
Instantaneous Interval=6MIN
Output Interval=6MIN
UNET Theta= 1
UNET Theta Warmup= 1
Unsteady Friction Slope Method= 2
UNET MxIter= 20
UNET MaxInSteps= 0
UNET DZMax Abort= 100
UNET ZTol= 0.02
UNET ZSATol= 0.05
UNET QTol=
UNET WFStab= 2
UNET SFStab= 1
Write IC File= 1
Write IC File at Fixed DateTime=0
IC Time=,,
Write IC File Reoccurance=
Write IC File at Sim End=-1
Echo Input=False
Echo Parameters=False
Echo Output=False
UNET DSS MLevel= 4
";

    #[test]
    fn end_of_run_restart_lists_the_whole_duration() {
        let mut out = String::new();
        job_control_with_end_restart(&mut out, PLAN, "P.dss").unwrap();
        assert!(out.contains("  Write Restart File    =        T       T\n"));
        // 15AUG1998 0000 to 16AUG1998 1800 is 42 hours.
        assert!(out.contains("  Time to write IC      =      42.       0\n"));
        assert!(out.contains("  DQ Tolerance          =  3.1E+38\n"));
        assert!(out.ends_with("P.dss\n"));
    }

    #[test]
    fn end_of_run_restart_refuses_other_schedules() {
        for (from, to) in [
            ("IC Time=,,", "IC Time=6,,"),
            ("Write IC File at Sim End=-1", "Write IC File at Sim End=0"),
            ("Write IC File= 1", "Write IC File= 0"),
            (
                "Write IC File at Fixed DateTime=0",
                "Write IC File at Fixed DateTime=1",
            ),
            (
                "Write IC File Reoccurance=",
                "Write IC File Reoccurance=1HOUR",
            ),
        ] {
            let mut out = String::new();
            let plan = PLAN.replace(from, to);
            assert!(
                job_control_with_end_restart(&mut out, &plan, "P.dss").is_err(),
                "{from}"
            );
        }
        // The ordinary and timed routes still refuse an end-of-run restart.
        let mut out = String::new();
        assert!(job_control(&mut out, PLAN, "P.dss").is_err());
        let mut out = String::new();
        assert!(job_control_with_timed_restart(&mut out, PLAN, "P.dss").is_err());
    }
}
