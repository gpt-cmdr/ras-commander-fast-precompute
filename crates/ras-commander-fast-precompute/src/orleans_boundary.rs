//! Bounded positional boundary records for Orleans Parish p02.

use crate::{
    R,
    bald_eagle_1d::boundary::{node_records, time_rows},
    event_date, invalid, junction_boundary,
    orleans_plan::{blocks, event_hours, hydrograph, storage_initial},
    parse_dates,
    pumps_plan::{fields, records},
    read_series,
    source::ProjectSources,
    stock_1d::{BANNER, decimal},
    stock_1d_execution::{columns, fixed_fields, numeric},
    value,
};
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use hdf5_reader::Hdf5File;
use std::{
    collections::{BTreeSet, HashMap},
    fmt::Write,
    fs,
};

fn solver_node(nodes: &[[&str; 5]], location: &[&str], kind: &str) -> R<usize> {
    let mut found = nodes
        .iter()
        .enumerate()
        .filter(|(_, node)| node[..3] == *location && node[3] == kind);
    match (found.next(), found.next()) {
        (Some((i, _)), None) => Ok(i + 1),
        _ => Err(invalid("Orleans boundary did not resolve to one solver node").into()),
    }
}

fn breach(out: &mut String, plan: &str, nodes: &[[&str; 5]]) -> R<()> {
    let mut active = Vec::new();
    for block in plan.split("\nBreach Loc=").skip(1) {
        let (location, settings) = block
            .split_once('\n')
            .ok_or_else(|| invalid("missing Orleans breach settings"))?;
        let parts = fields(location);
        let &[river, reach, station, enabled, ""] = parts.as_slice() else {
            return Err(invalid("invalid Orleans breach location").into());
        };
        if enabled == "True" {
            active.push((
                solver_node(nodes, &[river, reach, station], "Lateral Struct")?,
                settings,
            ));
        } else if enabled != "False" {
            return Err(invalid("invalid Orleans breach enabled flag").into());
        }
    }
    let [(node, settings)] = active.as_slice() else {
        return Err(invalid("Orleans p02 requires one active lateral breach").into());
    };
    let dimensions = fields(value(settings, "Breach Geom")?);
    let &[
        center,
        width,
        bed,
        left,
        right,
        "True",
        coef,
        flag,
        hours,
        weir,
    ] = dimensions.as_slice()
    else {
        return Err(invalid("unsupported Orleans breach geometry").into());
    };
    let refill = fields(value(settings, "Breach Refill")?);
    let &[loss, drain, step] = refill.as_slice() else {
        return Err(invalid("invalid Orleans breach refill controls").into());
    };
    let opening = fields(value(settings, "Breach Start")?);
    let &["True", stage, "", "", "False", "", ""] = opening.as_slice() else {
        return Err(invalid("unsupported Orleans breach trigger").into());
    };
    out.push_str("Breach Data\n       1\n");
    columns(
        out,
        &[
            &node.to_string(),
            center,
            numeric(coef),
            "T",
            "T",
            loss,
            drain,
            step,
            weir,
            value(settings, "Breach Method")?,
            "T",
            "T",
            "",
            value(settings, "Mass Wasting Options")?,
        ],
    )?;
    columns(
        out,
        &[
            width,
            bed,
            "",
            left,
            right,
            "T",
            "F",
            value(settings, "Breach User Defined Growth Ratio")?,
        ],
    )?;
    columns(
        out,
        &[stage, "0.", hours, flag, "T", "F", "F", "", "", "F", "F"],
    )?;
    let progression: usize = value(settings, "Breach Progression")?.parse()?;
    columns(out, &[&progression.to_string()])?;
    for row in fixed_fields(settings, "Breach Progression", progression * 2, 10, 8)?.chunks(10) {
        columns(out, row)?;
    }
    Ok(())
}

fn write_gate(out: &mut String, loc: &[&str], settings: &str, node: usize, time: i64) -> R<()> {
    let &[river, reach, station, ..] = loc else {
        return Err(invalid("missing Orleans gate location").into());
    };
    if value(settings, "Gate Use DSS")? != "False"
        || value(settings, "Gate Use Fixed Start Time")? != "False"
        || value(settings, "Gate Time Interval")? != "1HOUR"
    {
        return Err(invalid("unsupported Orleans gate time settings").into());
    }
    out.push_str("Number of Gate Groups and Internal Boundaries with Gates\n");
    columns(out, &["1", &(time / 3600 + 1).to_string(), "1", "0"])?;
    writeln!(
        out,
        "Time Series of Gate Opening Data for:{river:<16}{reach:<16}{station:<8}"
    )?;
    columns(out, &[&node.to_string(), "1", "T", "F", "F"])?;
    writeln!(out, "Gate:{:<12}", value(settings, "Gate Name")?)?;
    let gate = read_series(settings.trim_end_matches('\r'), "Gate Openings")
        .map_err(|error| invalid(&format!("Orleans gate openings: {error}")))?;
    time_rows(out, &gate, 60, time)
}

fn parse_log_start(plan: &str, start: NaiveDateTime) -> R<i64> {
    let settings = fields(value(plan, "Detailed Time")?);
    let &[date, time, "", ""] = settings.as_slice() else {
        return Err(invalid("invalid Orleans detailed output time").into());
    };
    let date = NaiveDate::parse_from_str(date, "%d%b%Y")?;
    let time = NaiveTime::parse_from_str(time, "%H%M")?;
    Ok((date.and_time(time) - start).num_hours())
}

pub(crate) fn compile(sources: &ProjectSources) -> R<Vec<u8>> {
    let project = fs::read_to_string(&sources.project)?;
    let plan = fs::read_to_string(&sources.plan)?;
    let flow = fs::read_to_string(&sources.unsteady)?;
    let cache = Hdf5File::open(&sources.geometry_hdf)?;
    let table = cache.dataset("/Geometry/GeomPreprocess/Node Info/Node Attributes")?;
    let raw = table.read_raw_bytes()?;
    let nodes = node_records(&table, &raw)?;
    let (start, end) = parse_dates(&plan)?;
    let duration = (end - start).num_seconds();
    let hours = event_hours(&plan)?;
    let storage = storage_initial(&flow)
        .map_err(|error| invalid(&format!("Orleans initial storage: {error}")))?;
    let mut initial = Vec::new();
    for record in records(&flow, "Initial Flow Loc") {
        let parts = fields(record);
        let &[river, reach, station, discharge] = parts.as_slice() else {
            return Err(invalid("invalid Orleans initial flow").into());
        };
        initial.push((
            solver_node(&nodes, &[river, reach, station], "Cross Section")?,
            discharge,
        ));
    }
    initial.sort_by_key(|(node, _)| *node);
    let mut reach_bounds = HashMap::new();
    for (i, row) in nodes
        .iter()
        .enumerate()
        .filter(|(_, row)| row[3] == "Cross Section")
    {
        let bound = reach_bounds
            .entry([row[0], row[1]])
            .or_insert([i + 1, i + 1]);
        bound[1] = i + 1;
    }
    if reach_bounds.len() != 11 || initial.len() != 11 || value(&flow, "Use Restart")? != "0" {
        return Err(invalid("unqualified Orleans initial reach data").into());
    }
    let mut xs_locations = reach_bounds
        .values()
        .flat_map(|bounds| bounds.iter().copied())
        .collect::<BTreeSet<_>>();
    let header = "       1      11       0       1\n       0       0\n       F\n";
    let mut out = format!(
        "{BANNER}\n{header}       1\nInitial Conditions Flow Information\n      11        Initial Profile\n"
    );
    for pairs in initial.chunks(5) {
        let values = pairs
            .iter()
            .flat_map(|(node, q)| [numeric(q).to_owned(), node.to_string()])
            .collect::<Vec<_>>();
        columns(
            &mut out,
            &values.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    let position = fields(value(&flow, "Initial RRR Elev")?);
    let &[river, reach, station, elevation] = position.as_slice() else {
        return Err(invalid("invalid Orleans initial WS entry").into());
    };
    let node = solver_node(&nodes, &[river, reach, station], "Cross Section")?;
    writeln!(
        out,
        "Flow and Seasonal Roughness Flag (plan)\n       F       F\nSet WS Elevations\n{node:>8}"
    )?;
    columns(&mut out, &["3", elevation])?;
    out.push_str("       2       0       0\n       2       0       0\n       2       0       0\n       2       0       0\n       2       0       0\n       1       2       0\n");
    for (_, elevation) in &storage {
        columns(&mut out, &[&decimal(*elevation)])?;
    }
    writeln!(
        out,
        "{header}Project Title, Plan Title and Plan ShortID\n{}\n{}\n{:<64}",
        value(&project, "Proj Title")?,
        value(&plan, "Plan Title")?,
        value(&plan, "Short Identifier")?
    )?;
    junction_boundary::job_control(&mut out, &plan, "OrleansEx.dss")
        .map_err(|error| invalid(&format!("Orleans job control: {error}")))?;
    writeln!(
        out,
        "Computational Time Window\n  Start Date/Time       = {}\n  End Date/Time         = {}\nInitial Conditions (use restart file?)\n       F\nLog File Information",
        event_date(start),
        event_date(end)
    )?;
    columns(
        &mut out,
        &[
            "T",
            &parse_log_start(&plan, start)?.to_string(),
            &hours.to_string(),
        ],
    )?;
    writeln!(
        out,
        "Computation Level Output\n       F-3.4E+38 3.4E+38       F       F       F       F       F       F       F       F       F{:>8}",
        value(&plan, "Mapping Interval")?
    )?;
    out.push_str("Mixed Flow - Acceleration term reduction based on Froude number\n");
    columns(
        &mut out,
        &[
            "F",
            value(&plan, "UNET Froude Power")?,
            value(&plan, "UNET Froude Limit")?,
            "1",
        ],
    )?;
    let mut hydrographs = Vec::new();
    let mut lateral = Vec::new();
    let mut gate = None;
    for (loc, body) in blocks(&flow)? {
        let parts = fields(loc);
        let &[river, reach, station, "", "", area, "", ""] = parts.as_slice() else {
            return Err(invalid("invalid Orleans boundary location").into());
        };
        if !area.is_empty() {
            let index = storage
                .iter()
                .position(|(name, _)| *name == area)
                .ok_or_else(|| invalid("unknown Orleans lateral storage area"))?;
            lateral.push((
                index + 1,
                area,
                hydrograph(body, "Lateral Inflow Hydrograph", hours).map_err(|error| {
                    invalid(&format!("Orleans lateral inflow for {area}: {error}"))
                })?,
            ));
        } else if body.lines().any(|row| row.starts_with("Gate Openings=")) {
            gate = Some((
                [river, reach, station],
                body,
                solver_node(&nodes, &[river, reach, station], "Inline Weir")?,
            ));
        } else {
            let upstream = body.lines().any(|row| row.starts_with("Flow Hydrograph="));
            let name = if upstream {
                "Flow Hydrograph"
            } else {
                "Stage Hydrograph"
            };
            hydrographs.push((
                !upstream,
                solver_node(&nodes, &[river, reach, station], "Cross Section")?,
                river,
                reach,
                station,
                hydrograph(body, name, hours)
                    .map_err(|error| invalid(&format!("Orleans {name} at {station}: {error}")))?,
            ));
        }
    }
    let (loc, body, gate_node) = gate.ok_or_else(|| invalid("missing Orleans gate schedule"))?;
    write_gate(&mut out, &loc, body, gate_node, duration)?;
    xs_locations.extend([gate_node - 1, gate_node + 1]);
    breach(&mut out, &plan, &nodes)?;
    out.push_str("Hydrograph Data\n");
    columns(&mut out, &[&hydrographs.len().to_string()])?;
    hydrographs.sort_by_key(|(outlet, index, ..)| (*outlet, *index));
    for (outlet, _, river, reach, station, series) in hydrographs {
        if outlet {
            out.push_str("       F       T       F       F       F\n");
        } else {
            out.push_str("       F       F       T       F       F               F\n");
        }
        let kind = if outlet {
            "Downstream Stage Hydrograph"
        } else {
            "Upstream Flow Hydrograph"
        };
        writeln!(
            out,
            "{kind} - River: {river}  Reach: {reach}  RS: {station}"
        )?;
        time_rows(&mut out, &series, 60, duration)?;
        if !outlet {
            out.push_str(" 3.4E+38\n");
        }
    }
    out.push_str("Internal Observed Stage/Flow Boundaries\n       0\nGround Water Interflows\n       0\nOld River Diversions\n       F\nLateral Inflows, Ungaged Lateral Inflows, Outlet TS, and Observed DSS\n");
    columns(&mut out, &[&lateral.len().to_string(), "0", "0", "0"])?;
    for (index, name, series) in lateral {
        columns(&mut out, &[&index.to_string(), "0", "F", "F", "", "", "F"])?;
        writeln!(out, "Lateral Inflow Time Series - SA: {name}")?;
        time_rows(&mut out, &series, 60, duration)?;
        out.push_str(" 3.4E+38\n");
    }
    out.push_str("Stage and Flow Boundary and Ungaged Areas\n       0       0\nTime Slicing Parameters\n       F\nHYDROGRAPH LOCATIONS\n");
    writeln!(out, " {:<3}", xs_locations.len())?;
    let fields = xs_locations
        .into_iter()
        .map(|node| node.to_string())
        .collect::<Vec<_>>();
    for row in fields.chunks(10) {
        columns(
            &mut out,
            &row.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    out.push_str("Rules (number of rule sets, number of lookbacks, number of tables)\n       0       0       0\nExtra Commands\n       0\n");
    Ok(out.replace('\n', "\r\n").into_bytes())
}
