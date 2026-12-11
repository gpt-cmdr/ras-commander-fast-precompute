//! Positional boundary records for the stock 1D Bald Eagle dam break plans.

use super::{NODE_TABLE, Station, active_breach, boundaries, fields, records, series, storage};
use crate::{
    R, event_date,
    geometry_source::{compound, trim_field},
    invalid, junction_boundary, muncie_sidecars, parse_dates,
    source::{ProjectSources, read_ras_text},
    stock_1d::BANNER,
    stock_1d_execution::{columns, fixed_fields, numeric, series_field},
    value,
};
use hdf5_reader::{Dataset, Hdf5File};
use std::{
    collections::{BTreeSet, HashMap},
    fmt::Write,
    path::Path,
};

pub(crate) fn node_records<'a>(node_table: &Dataset, data: &'a [u8]) -> R<Vec<[&'a str; 5]>> {
    let names = ["River", "Reach", "Station", "Type", "Name"];
    let fields = names
        .map(|name| compound(node_table, name))
        .into_iter()
        .collect::<R<Vec<_>>>()?;
    let width = node_table.raw_element_size()?;
    if width == 0 || !data.len().is_multiple_of(width) {
        return Err(invalid("invalid Bald Eagle solver node table").into());
    }
    data.chunks_exact(width)
        .map(|row| {
            let mut parts = [""; 5];
            for (value, &(_, start, size)) in parts.iter_mut().zip(&fields) {
                *value = trim_field(&row[start..start + size])?;
            }
            Ok(parts)
        })
        .collect()
}

pub(crate) fn time_rows(out: &mut String, data: &[f32], minutes: usize, duration: i64) -> R<()> {
    let step = i64::try_from(minutes)? * 60;
    let count = usize::try_from(duration / step + 1)?;
    let data = data
        .get(..count)
        .ok_or_else(|| invalid("incomplete Bald Eagle event input"))?;
    columns(out, &[&count.to_string()])?;
    for (index, value) in data.iter().enumerate() {
        let time = (index * minutes) as f32 / 60.0;
        write!(out, "{}{}", series_field(time)?, series_field(*value)?)?;
        if index % 5 == 4 || index + 1 == data.len() {
            out.push('\n');
        }
    }
    Ok(())
}

fn gate(out: &mut String, station: Station<'_>, body: &str, id: usize, duration: i64) -> R<()> {
    if value(body, "Gate Time Interval")? != "1HOUR"
        || value(body, "Gate Use DSS")? != "False"
        || value(body, "Gate Use Fixed Start Time")? != "False"
    {
        return Err(invalid("unsupported Bald Eagle gate schedule").into());
    }
    let count = usize::try_from(duration / 3600 + 1)?;
    let [river, reach, rs] = station;
    let gate = value(body, "Gate Name")?;
    out.push_str("Number of Gate Groups and Internal Boundaries with Gates\n");
    columns(out, &["1", &count.to_string(), "1", "0"])?;
    writeln!(
        out,
        "Time Series of Gate Opening Data for:{river:<16}{reach:<16}{rs:<8}"
    )?;
    columns(out, &[&id.to_string(), "1", "T", "F", "F"])?;
    writeln!(out, "Gate:{gate:<12}")?;
    let authored: usize = value(body, "Gate Openings")?.parse()?;
    let values = fixed_fields(
        body.trim_end_matches(['\r', '\n']),
        "Gate Openings",
        authored,
        10,
        8,
    )?
    .iter()
    .map(|value| value.parse::<f32>())
    .collect::<Result<Vec<_>, _>>()?;
    time_rows(out, &values, 60, duration)
}

pub(crate) fn compile(sources: &ProjectSources, dss: Option<&Path>) -> R<Vec<u8>> {
    let coupled = sources.plan_number == "13";
    let project = read_ras_text(&sources.project)?;
    let plan = read_ras_text(&sources.plan)?;
    let flow = read_ras_text(&sources.unsteady)?;
    let geometry = read_ras_text(&sources.geometry)?;
    let (start, end) = parse_dates(&plan)?;
    let duration = (end - start).num_seconds();
    if duration <= 0 || duration % 3600 != 0 || value(&plan, "DSS File")? != "dss" {
        return Err(invalid("unsupported Bald Eagle boundary event window or output path").into());
    }
    let bc = boundaries(&flow)?;
    let (outlet, slope) = bc.outlet;
    let [river, reach, _] = outlet;
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let table = file.dataset(NODE_TABLE)?;
    let raw = table.read_raw_bytes()?;
    let nodes = node_records(&table, &raw)?;
    let first_section = nodes
        .iter()
        .position(|row| row[..2] == [river, reach] && row[3] == "Cross Section")
        .ok_or_else(|| invalid("missing upstream Bald Eagle section"))?;
    let node_ids = nodes
        .iter()
        .enumerate()
        .filter_map(|(index, &[r, n, rs, _, _])| {
            ([r, n] == [river, reach]).then_some((rs, index + 1))
        })
        .collect::<HashMap<_, _>>();
    if node_ids.len()
        != nodes
            .iter()
            .filter(|row| row[..2] == [river, reach])
            .count()
    {
        return Err(invalid("ambiguous Bald Eagle solver node station").into());
    }
    let lookup = |station| {
        node_ids
            .get(station)
            .copied()
            .ok_or_else(|| invalid("missing Bald Eagle solver node"))
    };
    let initials = records(&flow, "Initial Flow Loc").collect::<Vec<_>>();
    let count = initials.len();
    let header = format!("       1{count:>8}       0       1\n       0       0\n       F\n");
    let mut out = format!(
        "{BANNER}\n{header}       1\nInitial Conditions Flow Information\n{count:>8}        Initial Profile\n"
    );
    let initial_fields = initials
        .into_iter()
        .map(|record| {
            let [r, n, station, discharge] = fields(record)?;
            if [r, n] != [river, reach] {
                return Err(invalid("Bald Eagle initial flow is outside the reach").into());
            }
            Ok([numeric(discharge).to_owned(), lookup(station)?.to_string()])
        })
        .collect::<R<Vec<_>>>()?;
    for row in initial_fields.chunks(5) {
        let fields = row
            .iter()
            .flat_map(|pair| pair.iter().map(String::as_str))
            .collect::<Vec<_>>();
        columns(&mut out, &fields)?;
    }
    out.push_str("Flow and Seasonal Roughness Flag (plan)\n       F       F\nSet WS Elevations\n");
    let [r, n, reservoir, level] = fields(value(&flow, "Initial RRR Elev")?)?;
    if [r, n] != [river, reach] {
        return Err(invalid("invalid Bald Eagle reservoir start elevation binding").into());
    }
    columns(&mut out, &[&lookup(reservoir)?.to_string()])?;
    columns(&mut out, &["3", numeric(level)])?;
    if bc.inflow.is_some() {
        columns(&mut out, &["2", "0", "0"])?;
    }
    columns(&mut out, &["3", "0", numeric(slope)])?;
    if coupled {
        let initials = records(&flow, "Initial Storage Elev")
            .map(fields::<2>)
            .collect::<R<Vec<_>>>()?;
        for area in nodes
            .iter()
            .filter(|row| matches!(row[3], "Storage Area" | "2D Area"))
        {
            let level = initials
                .iter()
                .find_map(|[name, level]| (*name == area[4]).then_some(*level))
                .unwrap_or("3.1E+38");
            columns(&mut out, &[numeric(level)])?;
        }
    } else {
        for (_, level) in storage(&flow, &geometry)? {
            columns(&mut out, &[numeric(level)])?;
        }
    }
    let short = value(&plan, "Short Identifier")?;
    writeln!(
        out,
        "{header}Project Title, Plan Title and Plan ShortID\n{}\n{}\n{short:<64}",
        value(&project, "Proj Title")?,
        value(&plan, "Plan Title")?
    )?;
    let mut controls = plan.clone();
    for (field, default) in [
        ("Echo Parameters", "False"),
        ("Write IC File at Sim End", "0"),
    ] {
        if records(&plan, field).next().is_none() {
            writeln!(controls, "\n{field}={default}")?;
        }
    }
    junction_boundary::job_control(&mut out, &controls, "BaldEagleDamBrk.dss")?;
    let interval = value(
        &plan,
        if coupled {
            "Mapping Interval"
        } else {
            "Instantaneous Interval"
        },
    )?;
    writeln!(
        out,
        "Computational Time Window\n  Start Date/Time       = {}\n  End Date/Time         = {}\nInitial Conditions (use restart file?)\n       F\nLog File Information\n       T-3.4E+38 3.4E+38\nComputation Level Output",
        event_date(start),
        event_date(end)
    )?;
    out.push_str("       F-3.4E+38 3.4E+38");
    let enabled = |name| {
        if value(&plan, name).is_ok_and(|flag| flag == "True") {
            "T"
        } else {
            "F"
        }
    };
    columns(
        &mut out,
        &[
            enabled("Computation Level Output WSErr"),
            enabled("Computation Level Output FlowErr"),
            "F",
            "F",
            enabled("Computation Level Output Vel Ch"),
            enabled("Computation Level Output Vel Total"),
            enabled("Computation Level Output Courant Ch"),
            enabled("Computation Level Output Courant Total"),
            "F",
            interval,
        ],
    )?;
    out.push_str("Mixed Flow - Acceleration term reduction based on Froude number\n");
    if value(&plan, "UNET Froude Reduction")? != "False" {
        return Err(invalid("unsupported Bald Eagle Froude reduction").into());
    }
    columns(
        &mut out,
        &[
            "F",
            value(&plan, "UNET Froude Power")?,
            value(&plan, "UNET Froude Limit")?,
            "1",
        ],
    )?;
    let (location, gating) = bc
        .gate
        .ok_or_else(|| invalid("missing Bald Eagle gate schedule"))?;
    gate(&mut out, location, gating, lookup(location[2])?, duration)?;
    if coupled {
        crate::bald_eagle_p13::write_breaches(&mut out, &plan, &nodes)?;
    } else if active_breach(&plan)?.is_some() {
        muncie_sidecars::write_breach(&mut out, &plan, &node_ids, river, reach)?;
    } else {
        out.push_str("Breach Data\n       0\n");
    }
    out.push_str("Hydrograph Data\n");
    if let Some(([r, n, station], body)) = bc.inflow {
        out.push_str("       1\n       F       F       T       F       F               F\n");
        writeln!(
            out,
            "Upstream Flow Hydrograph - River: {r}  Reach: {n}  RS: {station}"
        )?;
        let (step, values) = series(body, "Flow Hydrograph", dss, start, end)?;
        time_rows(&mut out, &values, step, duration)?;
        out.push_str(" 3.4E+38\n");
    } else {
        out.push_str("       0\n");
    }
    writeln!(
        out,
        "       F       F       F       T       F\nDownstream Normal Depth\n{:>8}",
        numeric(slope)
    )?;
    out.push_str(concat!(
        "Internal Observed Stage/Flow Boundaries\n       0\n",
        "Ground Water Interflows\n       0\nOld River Diversions\n       F\n",
        "Lateral Inflows, Ungaged Lateral Inflows, Outlet TS, and Observed DSS\n",
    ));
    columns(&mut out, &[&bc.lateral.len().to_string(), "0", "0", "0"])?;
    for ([r, n, station], last, area, body) in bc.lateral {
        let native_flags = ["F", "", "", "F"];
        let (start_index, target, spread, label, key) = if !area.is_empty() {
            let index = nodes
                .iter()
                .position(|row| row[3] == "Storage Area" && row[4] == area)
                .ok_or_else(|| invalid("unresolved Bald Eagle storage lateral inflow"))?;
            (
                index + 1,
                0,
                "F",
                format!("Lateral Inflow Time Series - SA: {area}"),
                "Lateral Inflow Hydrograph",
            )
        } else if !last.is_empty() {
            (
                lookup(station)?,
                lookup(last)?,
                "T",
                format!(
                    "Uniform Lateral Inflow Time Series - River: {r}  Reach: {n}  RS: {station} to {last}"
                ),
                "Uniform Lateral Inflow Hydrograph",
            )
        } else {
            let first = lookup(station)?;
            let next = nodes[first..]
                .iter()
                .find(|row| row[..2] == [r, n] && row[3] == "Cross Section")
                .ok_or_else(|| invalid("no downstream section for Bald Eagle point inflow"))?;
            (
                first,
                first_section,
                "F",
                format!(
                    "Lateral Inflow Time Series - River: {r}  Reach: {n}  RS: {station} to {}",
                    next[2]
                ),
                "Lateral Inflow Hydrograph",
            )
        };
        let at = start_index.to_string();
        let target = target.to_string();
        columns(
            &mut out,
            &[
                &at,
                &target,
                spread,
                native_flags[0],
                native_flags[1],
                native_flags[2],
                native_flags[3],
            ],
        )?;
        writeln!(out, "{label}")?;
        let (step, values) = series(body, key, dss, start, end)?;
        time_rows(&mut out, &values, step, duration)?;
        out.push_str(" 3.4E+38\n");
    }
    out.push_str(concat!(
        "Stage and Flow Boundary and Ungaged Areas\n       0       0\n",
        "Time Slicing Parameters\n       F\nHYDROGRAPH LOCATIONS\n",
    ));
    let mut outputs = BTreeSet::new();
    outputs.insert(first_section + 1);
    for (index, &[r, n, _, kind, _]) in nodes.iter().enumerate() {
        if [r, n] == [river, reach] && matches!(kind, "Bridge" | "Inline Weir") {
            outputs.extend([index, index + 2]);
        }
    }
    if let Some((upstream, _)) = bc.inflow {
        outputs.insert(lookup(upstream[2])?);
    }
    outputs.insert(lookup(outlet[2])?);
    for record in records(&plan, "Stage Flow Hydrograph") {
        let [r, n, station_label] = fields(record)?;
        let station = station_label.split_whitespace().next().unwrap_or_default();
        if [r, n] == [river, reach]
            && let Some(index) = node_ids.get(station)
        {
            outputs.insert(*index);
        }
    }
    writeln!(out, " {} ", outputs.len())?;
    let outputs = outputs.iter().map(usize::to_string).collect::<Vec<_>>();
    for row in outputs.chunks(10) {
        let fields = row.iter().map(String::as_str).collect::<Vec<_>>();
        columns(&mut out, &fields)?;
    }
    out.push_str(concat!(
        "Rules (number of rule sets, number of lookbacks, number of tables)\n       0       0       0\n",
        "Extra Commands\n       0\n",
    ));
    Ok(out.replace('\n', "\r\n").into_bytes())
}
