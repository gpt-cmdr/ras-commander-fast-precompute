//! Finite-difference boundary records for the coupled p15 plan.

use super::{Conditions, NODES, parts, records, storage};
use crate::{
    R, event_date,
    geometry_source::{compound, trim_field},
    invalid, junction_boundary, muncie_sidecars, parse_dates,
    stock_1d_execution::{columns, fixed_fields, numeric},
    value,
};
use hdf5_reader::{Dataset, Hdf5File};
use std::{
    collections::{BTreeSet, HashMap},
    fmt::Write,
};

fn samples<'a>(text: &'a str, field: &str) -> R<Vec<&'a str>> {
    let count: usize = value(text, field)?.parse()?;
    fixed_fields(text.trim_end_matches(['\r', '\n']), field, count, 10, 8)
        .map_err(|e| invalid(&format!("{field}: {e}")).into())
}

fn pair_rows(out: &mut String, values: &[&str], count: usize, step_quarters: usize) -> R<()> {
    let values = values
        .get(..count)
        .ok_or_else(|| invalid("p15 series does not cover the event"))?;
    for (row, block) in values.chunks(5).enumerate() {
        let times = (0..block.len())
            .map(|column| {
                let quarters = (row * 5 + column) * step_quarters;
                let whole = quarters / 4;
                let fraction = ["", ".25", ".5", ".75"][quarters % 4];
                if whole == 0 && !fraction.is_empty() {
                    fraction.to_owned()
                } else {
                    format!("{whole}{fraction}")
                }
            })
            .collect::<Vec<_>>();
        let fields = times
            .iter()
            .zip(block)
            .flat_map(|(time, ordinate)| [time.as_str(), numeric(ordinate)])
            .collect::<Vec<_>>();
        columns(out, &fields)?;
    }
    Ok(())
}

fn gate(out: &mut String, conditions: &Conditions<'_>, id: usize, hours: usize) -> R<()> {
    let body = conditions.gate_body;
    if value(body, "Gate Time Interval")? != "1HOUR"
        || value(body, "Gate Use DSS")? != "False"
        || value(body, "Gate Use Fixed Start Time")? != "False"
    {
        return Err(invalid("unsupported p15 gate boundary settings").into());
    }
    let count = (hours + 1).to_string();
    let id = id.to_string();
    let [river, reach, station] = conditions.gate;
    let name = value(body, "Gate Name")?;
    writeln!(
        out,
        "Number of Gate Groups and Internal Boundaries with Gates"
    )?;
    columns(out, &["1", &count, "1", "0"])?;
    writeln!(
        out,
        "Time Series of Gate Opening Data for:{river:<16}{reach:<16}{station:<8}"
    )?;
    columns(out, &[&id, "1", "T", "F", "F"])?;
    writeln!(out, "Gate:{name:<12}")?;
    columns(out, &[&count])?;
    pair_rows(out, &samples(body, "Gate Openings")?, hours + 1, 4)
}

fn reach_nodes<'a>(
    data: &'a [u8],
    nodes: &Dataset,
    reach: [&str; 2],
) -> R<(HashMap<&'a str, usize>, BTreeSet<usize>)> {
    let (stride, river, river_len) = compound(nodes, "River")?;
    let (_, reach_at, reach_len) = compound(nodes, "Reach")?;
    let (_, station, station_len) = compound(nodes, "Station")?;
    let (_, kind, kind_len) = compound(nodes, "Type")?;
    if stride == 0 || !data.len().is_multiple_of(stride) {
        return Err(invalid("invalid p15 node records").into());
    }
    let mut map = HashMap::new();
    let mut outputs = BTreeSet::new();
    for (index, row) in data.chunks_exact(stride).enumerate() {
        if [
            trim_field(&row[river..river + river_len])?,
            trim_field(&row[reach_at..reach_at + reach_len])?,
        ] != reach
        {
            continue;
        }
        let station = trim_field(&row[station..station + station_len])?;
        if station.is_empty() || map.insert(station, index + 1).is_some() {
            return Err(invalid("ambiguous p15 node record").into());
        }
        if matches!(
            trim_field(&row[kind..kind + kind_len])?,
            "Bridge" | "Inline Weir"
        ) {
            outputs.extend([index, index + 2]);
        }
    }
    Ok((map, outputs))
}

pub(super) fn compile(
    banner: &str,
    project: &str,
    plan: &str,
    flow: &str,
    file: &Hdf5File,
    conditions: &Conditions<'_>,
    dss: &str,
) -> R<Vec<u8>> {
    let [river, reach, upstream] = conditions.upstream;
    let nodes = file.dataset(NODES)?;
    let data = nodes.read_raw_bytes()?;
    let (node_ids, mut output_nodes) = reach_nodes(&data, &nodes, [river, reach])?;
    let lookup = |station| {
        node_ids
            .get(station)
            .copied()
            .ok_or_else(|| invalid("unresolved p15 station"))
    };
    let title = value(project, "Proj Title")?;
    let plan_title = value(plan, "Plan Title")?;
    let short = value(plan, "Short Identifier")?;
    let (start, end) = parse_dates(plan)?;
    let duration = (end - start).num_seconds();
    if duration <= 0 || duration % 3600 != 0 {
        return Err(invalid("p15 requires a whole-hour event window").into());
    }
    let hours = usize::try_from(duration / 3600)?;
    let mut text = format!(
        "{banner}\n       1       2       0       1\n       0       0\n       F\n       1\nInitial Conditions Flow Information\n"
    );
    let initial = records(flow, "Initial Flow Loc").collect::<Vec<_>>();
    writeln!(text, "{:>8}        Initial Profile", initial.len())?;
    let mut values = Vec::new();
    for record in initial {
        let &[r, n, station, discharge] = parts(record).as_slice() else {
            return Err(invalid("invalid p15 initial flow record").into());
        };
        if (r, n) != (river, reach) || !discharge.parse::<f32>()?.is_finite() {
            return Err(invalid("invalid p15 initial flow binding").into());
        }
        values.extend([numeric(discharge).to_owned(), lookup(station)?.to_string()]);
    }
    columns(
        &mut text,
        &values.iter().map(String::as_str).collect::<Vec<_>>(),
    )?;
    text.push_str("Flow and Seasonal Roughness Flag (plan)\n       F       F\nSet WS Elevations\n");
    let &[r, n, station, level] = parts(value(flow, "Initial RRR Elev")?).as_slice() else {
        return Err(invalid("missing p15 reservoir elevation record").into());
    };
    if (r, n) != (river, reach) {
        return Err(invalid("unknown p15 reservoir elevation reach").into());
    }
    columns(&mut text, &[&lookup(station)?.to_string()])?;
    columns(&mut text, &["3", numeric(level)])?;
    let (_, elevation) = storage(flow)?;
    text.push_str("       2       0       0\n");
    columns(&mut text, &[numeric(elevation)])?;
    writeln!(
        text,
        " 3.1E+38\n       1       2       0       1\n       0       0\n       F\nProject Title, Plan Title and Plan ShortID\n{title}\n{plan_title}\n{short:<64}"
    )?;
    junction_boundary::job_control_with_warmup(&mut text, plan, dss, "3.402823E+38")?;
    let output = value(plan, "Output Interval")?;
    writeln!(
        text,
        "Computational Time Window\n  Start Date/Time       = {}\n  End Date/Time         = {}\nInitial Conditions (use restart file?)\n       F\nLog File Information\n       T-3.4E+38 3.4E+38\nComputation Level Output\n       F-3.4E+38 3.4E+38       F       F       F       F       F       F       F       F       F{output:>8}",
        event_date(start),
        event_date(end)
    )?;
    text.push_str("Mixed Flow - Acceleration term reduction based on Froude number\n");
    if value(plan, "UNET Froude Reduction")? != "False" {
        return Err(invalid("unsupported p15 Froude reduction").into());
    }
    columns(
        &mut text,
        &[
            "F",
            value(plan, "UNET Froude Power")?,
            value(plan, "UNET Froude Limit")?,
            "1",
        ],
    )?;
    gate(&mut text, conditions, lookup(conditions.gate[2])?, hours)?;
    muncie_sidecars::write_breach(&mut text, plan, &node_ids, river, reach)?;
    writeln!(
        text,
        "Hydrograph Data\n       1\n       F       F       T       F       F               F\nUpstream Flow Hydrograph - River: {river}  Reach: {reach}  RS: {upstream}"
    )?;
    let count = hours * 4 + 1;
    columns(&mut text, &[&count.to_string()])?;
    pair_rows(&mut text, &samples(flow, "Flow Hydrograph")?, count, 1)?;
    text.push_str(concat!(
        " 3.4E+38\nInternal Observed Stage/Flow Boundaries\n       0\n",
        "Ground Water Interflows\n       0\nOld River Diversions\n       F\n",
        "Lateral Inflows, Ungaged Lateral Inflows, Outlet TS, and Observed DSS\n       0       0       0       0\n",
        "Stage and Flow Boundary and Ungaged Areas\n       0       0\nTime Slicing Parameters\n       F\nHYDROGRAPH LOCATIONS\n",
    ));
    output_nodes.insert(lookup(upstream)?);
    output_nodes.insert(
        *node_ids
            .values()
            .max()
            .ok_or_else(|| invalid("empty p15 reach"))?,
    );
    for entry in records(plan, "Stage Flow Hydrograph") {
        let &[r, n, entry] = parts(entry).as_slice() else {
            return Err(invalid("invalid p15 hydrograph output binding").into());
        };
        let station = entry
            .split_whitespace()
            .next()
            .ok_or_else(|| invalid("missing p15 output station"))?;
        // Legacy plan requests can reference stations outside the retained 1D reach.
        if (r, n) == (river, reach)
            && let Some(&node) = node_ids.get(station)
        {
            output_nodes.insert(node);
        }
    }
    writeln!(text, " {} ", output_nodes.len())?;
    let ids = output_nodes
        .into_iter()
        .map(|id| id.to_string())
        .collect::<Vec<_>>();
    for row in ids.chunks(10) {
        columns(
            &mut text,
            &row.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    let commands = records(plan, "Extra Computation Commands")
        .map(str::trim)
        .collect::<Vec<_>>();
    text.push_str("Rules (number of rule sets, number of lookbacks, number of tables)\n       0       0       0\nExtra Commands\n");
    columns(&mut text, &[&commands.len().to_string()])?;
    for command in commands {
        writeln!(text, "{command}")?;
    }
    Ok(text.replace('\n', "\r\n").into_bytes())
}
