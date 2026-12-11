//! Finite-difference boundary sidecars for the stock calibration family.

use super::{
    mannings_calibration_event::{Event, Series},
    mannings_calibration_execution::network,
};
use crate::{
    R, event_date, invalid, junction_boundary, parse_dates,
    pumps_plan::{Location, Nodes, fields, records},
    source::{ProjectSources, read_ras_text},
    stock_1d::BANNER,
    stock_1d_execution::{columns, numeric, series_field},
    value,
};
use hdf5_reader::Hdf5File;
use std::fmt::Write;

fn format_fields(out: &mut String, values: &[f32], count: usize) -> R<()> {
    for row in values.chunks(count) {
        for &value in row {
            out.push_str(&series_field(value)?);
        }
        out.push('\n');
    }
    Ok(())
}

fn render_series(out: &mut String, series: &Series<'_>) -> R<()> {
    columns(out, &[&(series.rows.len() / 2).to_string()])?;
    for row in series.rows.chunks(10) {
        for sample in row.chunks_exact(2) {
            let hours = (f64::from(sample[0]) * 24.0).round();
            write!(out, "{hours:>8}{}", series_field(sample[1])?)?;
        }
        out.push('\n');
    }
    Ok(())
}

fn label(place: Location<'_>) -> String {
    format!(
        "River: {}  Reach: {}  RS: {}",
        place.river, place.reach, place.station
    )
}

fn bindings(flow: &str) -> impl Iterator<Item = R<(Location<'_>, &str)>> {
    flow.split("\nBoundary Location=").skip(1).map(|block| {
        let (record, body) = block
            .split_once('\n')
            .ok_or_else(|| invalid("missing Manning calibration boundary record"))?;
        Ok((Location::parse(record)?, body))
    })
}

fn place<'a>(river: &'a str, reach: &'a str, station: &'a str) -> Location<'a> {
    Location {
        river,
        reach,
        station,
    }
}

fn write_sensitivity(out: &mut String, flow: &str, plan: &str, nodes: &Nodes) -> R<()> {
    let mut fields_by_node = records(flow, "Initial Flow Loc")
        .map(|row| {
            let terms = fields(row);
            let [river, reach, station, value] = terms.as_slice() else {
                return Err(invalid("invalid Manning calibration initial flow").into());
            };
            let node = nodes.lookup(place(river, reach, station), "Cross Section")?;
            Ok((node, *value))
        })
        .collect::<R<Vec<_>>>()?;
    fields_by_node.sort_unstable_by_key(|&(node, _)| node);
    let count = fields_by_node.len().to_string();
    writeln!(out, "{count:>8}        Initial Profile")?;
    let terms = fields_by_node
        .iter()
        .flat_map(|(node, value)| [numeric(value).to_owned(), node.to_string()])
        .collect::<Vec<_>>();
    columns(out, &terms.iter().map(String::as_str).collect::<Vec<_>>())?;
    writeln!(
        out,
        "Flow and Seasonal Roughness Flag (plan)\n       T       F"
    )?;
    if records(plan, "Seasonal Roughness Change").next().is_some() {
        return Err(invalid("unsupported Manning calibration seasonal roughness table").into());
    }
    Ok(())
}

fn write_roughness(out: &mut String, plan: &str, nodes: &Nodes) -> R<()> {
    out.push_str("Flow and Seasonal Roughness Factors (plan)\n");
    for block in plan.split("\nRoughness Change=").skip(1) {
        let (header, _) = block
            .split_once('\n')
            .ok_or_else(|| invalid("missing Manning calibration roughness rows"))?;
        let parts = fields(header);
        let [river, reach, first, last, count] = parts.as_slice() else {
            return Err(invalid("invalid Manning calibration roughness binding").into());
        };
        let first = nodes
            .lookup(place(river, reach, first), "Cross Section")?
            .to_string();
        let last = nodes
            .lookup(place(river, reach, last), "Cross Section")?
            .to_string();
        columns(out, &[&first, &last, count])?;
        let count = count.parse::<usize>()? * 2;
        let table = block
            .lines()
            .skip(1)
            .take(count.div_ceil(10))
            .flat_map(|row| row.trim_end_matches('\r').as_bytes().chunks(8))
            .take(count)
            .map(|field| std::str::from_utf8(field).map(str::trim))
            .collect::<Result<Vec<_>, _>>()?;
        if table.len() != count || table.iter().any(|val| val.parse::<f32>().is_err()) {
            return Err(invalid("invalid Manning calibration roughness values").into());
        }
        for row in table.chunks(10) {
            columns(
                out,
                &row.iter().map(|term| numeric(term)).collect::<Vec<_>>(),
            )?;
        }
    }
    Ok(())
}

fn elevation_control(out: &mut String, nodes: &Nodes, place: Location<'_>, body: &str) -> R<usize> {
    let gates = records(body, "Elev Controlled Gate").collect::<Vec<_>>();
    let node = nodes.lookup(place, "Inline Weir")?;
    let count = gates.len().to_string();
    let all_empty =
        |key| records(body, key).all(|record| fields(record).iter().all(|term| term.is_empty()));
    if !all_empty("Elev Controlled Gate Ref") || !all_empty("Elev Controlled Gate Stage Diff") {
        return Err(invalid("unsupported Manning calibration elevation gate bindings").into());
    }
    writeln!(
        out,
        "Elevation Controlled Gate Data for:{:<16}{:<16}{:<8}",
        place.river, place.reach, place.station
    )?;
    columns(out, &[&node.to_string(), &count, "F", "T", "F"])?;
    for gate in gates {
        let terms = fields(gate);
        let [name, demand @ .., "0"] = terms.as_slice() else {
            return Err(invalid("invalid Manning calibration elevation gate card").into());
        };
        if demand.len() != 7 {
            return Err(invalid("invalid Manning calibration elevation gate thresholds").into());
        }
        writeln!(out, "Gate:{name:<12}")?;
        columns(
            out,
            &demand.iter().map(|term| numeric(term)).collect::<Vec<_>>(),
        )?;
        columns(out, &["F", "F", "0", "0", "", "", "F", "F", "F", "F"])?;
        writeln!(out, "{:192}", "")?;
    }
    Ok(node)
}

fn adjacent(file: &Hdf5File, one_based: usize) -> R<String> {
    let data = file.dataset("/Geometry/GeomPreprocess/Node Info/Node Attributes")?;
    let row_size = data.raw_element_size()?;
    let raw = data.read_raw_bytes()?;
    let (_, station, width) = crate::geometry_source::compound(&data, "Station")?;
    let (_, kind, kind_width) = crate::geometry_source::compound(&data, "Type")?;
    if row_size == 0 || one_based >= raw.len() / row_size {
        return Err(invalid("Manning calibration lateral is missing downstream section").into());
    }
    for row in raw.chunks_exact(row_size).skip(one_based) {
        if crate::geometry_source::trim_field(&row[kind..kind + kind_width])? == "Cross Section" {
            return Ok(
                crate::geometry_source::trim_field(&row[station..station + width])?.to_owned(),
            );
        }
    }
    Err(invalid("Manning calibration lateral is missing downstream section").into())
}

struct Calibration<'a> {
    observation: usize,
    location: Location<'a>,
}

fn active_regions(plan: &str) -> R<Vec<Calibration<'_>>> {
    let mut active = Vec::new();
    for (index, raw) in records(plan, "Calibration Mann").enumerate() {
        let fields = fields(raw);
        let [_, _, _, _, selected @ ("0" | "-1"), river, reach, station] = fields.as_slice() else {
            return Err(invalid("unsupported Manning calibration region definition").into());
        };
        if *selected == "-1" {
            active.push(Calibration {
                observation: index + 1,
                location: place(river, reach, station),
            });
        }
    }
    Ok(active)
}

fn observed_records(
    out: &mut String,
    calibration: &[Calibration<'_>],
    event: &Event<'_>,
    nodes: &Nodes,
) -> R<()> {
    for region in calibration {
        let location = region.location;
        let node = nodes.lookup(location, "Cross Section")?;
        let observation = event
            .observed
            .iter()
            .find(|record| {
                let place = record.place;
                (place.river, place.reach, place.station)
                    == (location.river, location.reach, location.station)
            })
            .ok_or_else(|| invalid("missing observed Manning calibration region"))?;
        writeln!(
            out,
            "{node:>8}       0       F       F                       T       0\nObserved DSS stage data for Calibration"
        )?;
        let rows = observation
            .raw_samples
            .iter()
            .filter(|(date, _)| *date >= event.start && *date <= event.end)
            .skip_while(|(_, stage)| *stage == -9999.0)
            .collect::<Vec<_>>();
        columns(out, &[&rows.len().to_string()])?;
        for row in rows.chunks(5) {
            for (time, stage) in row {
                let hours = (*time - event.start).num_hours();
                if *stage == -9999.0 {
                    write!(out, "{hours:>8} 3.1E+38")?;
                } else {
                    write!(out, "{hours:>8}{}", series_field(*stage)?)?;
                }
            }
            out.push('\n');
        }
    }
    Ok(())
}

pub(super) fn zqb_nodes(file: &Hdf5File) -> R<Vec<usize>> {
    let d = file.dataset("/Geometry/GeomPreprocess/Node Info/Node Attributes")?;
    let (_, offset, width) = crate::geometry_source::compound(&d, "Type")?;
    let raw = d.read_raw_bytes()?;
    let size = d.raw_element_size()?;
    if size == 0 {
        return Err(invalid("invalid Manning calibration node table").into());
    }
    let mut result = Vec::new();
    for (index, row) in raw.chunks_exact(size).enumerate() {
        if crate::geometry_source::trim_field(&row[offset..offset + width])? == "Z Q Bound" {
            result.push(index + 2);
        }
    }
    Ok(result)
}

fn calibration_controls(
    out: &mut String,
    plan: &str,
    event: &Event<'_>,
    regions: &[Calibration<'_>],
) -> R<()> {
    if regions.is_empty() {
        return Ok(());
    }
    let difference = match value(plan, "Calibration Method")? {
        "0" => ["T", "F"],
        "1" => ["F", "T"],
        _ => return Err(invalid("unsupported Manning calibration error objective").into()),
    };
    let sequential = match value(plan, "Calibration Optimization Method")? {
        "0" => "T",
        "1" => "F",
        _ => return Err(invalid("unsupported Manning calibration optimization").into()),
    };
    let window = value(plan, "Calibration Window")?;
    let (begin, end) = if window == ",,," {
        (event.start, event.end)
    } else {
        parse_dates(&format!("Simulation Date={window}"))?
    };
    let duration = [begin, end].map(|time| (time - event.start).num_hours().to_string());
    out.push_str("Manning's n Calibration\n");
    columns(
        out,
        &[
            value(plan, "Calibration Iterations")?,
            numeric(value(plan, "Calibration Max Change")?),
            numeric(value(plan, "Calibration Maximum")?),
            numeric(value(plan, "Calibration Minimum")?),
            numeric(value(plan, "Calibration Tolerance")?),
            difference[0],
            difference[1],
            sequential,
            &duration[0],
            &duration[1],
        ],
    )?;
    for (index, row) in regions.iter().enumerate() {
        columns(
            out,
            &[&row.observation.to_string(), &(index + 1).to_string(), "T"],
        )?;
    }
    Ok(())
}

pub(crate) fn compile(sources: &ProjectSources) -> R<Vec<u8>> {
    let project = read_ras_text(&sources.project)?;
    let plan = read_ras_text(&sources.plan)?;
    let flow = read_ras_text(&sources.unsteady)?;
    let geometry = read_ras_text(&sources.geometry)?;
    let event = Event::read(sources, &plan, &flow)?;
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let nodes = Nodes::read(&file)?;
    let stage_count = records(&flow, "Initial RRR Elev").count();
    if stage_count != 0 {
        return Err(
            invalid("unsupported Manning calibration initial cross section elevations").into(),
        );
    }
    let count = records(&flow, "Initial Flow Loc").count().to_string();
    let roughness = records(&plan, "Roughness Change").count().to_string();
    let mut header = String::new();
    columns(&mut header, &["1", &count, "1", "0"])?;
    columns(&mut header, &[&roughness, "0"])?;
    columns(&mut header, &["F"])?;
    let mut out = format!("{BANNER}\n{header}       1\nInitial Conditions Flow Information\n");
    write_sensitivity(&mut out, &flow, &plan, &nodes)?;
    for _ in &event.upstream {
        columns(&mut out, &["2", "0", "0"])?;
    }
    columns(&mut out, &["4"])?;
    columns(&mut out, &[&(event.outlet.rows.len() / 2).to_string()])?;
    for column in [1, 0] {
        let values = event
            .outlet
            .rows
            .iter()
            .skip(column)
            .step_by(2)
            .copied()
            .collect::<Vec<_>>();
        format_fields(&mut out, &values, 10)?;
    }
    write_roughness(&mut out, &plan, &nodes)?;
    for (_, level) in &event.initial_storage {
        columns(&mut out, &[numeric(level)])?;
    }
    let short = value(&plan, "Short Identifier")?;
    let stem = sources
        .project
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or_else(|| invalid("missing Manning calibration project stem"))?;
    if short.len() > 64 || !short.is_ascii() || value(&plan, "DSS File")? != "dss" {
        return Err(
            invalid("invalid Manning calibration DSS output filename or plan identifier").into(),
        );
    }
    writeln!(
        out,
        "{header}Project Title, Plan Title and Plan ShortID\n{}\n{}\n{short:<64}",
        value(&project, "Proj Title")?,
        value(&plan, "Plan Title")?
    )?;
    junction_boundary::job_control(&mut out, &plan, &format!("{stem}.dss"))?;
    writeln!(
        out,
        "Computational Time Window\n  Start Date/Time       = {}\n  End Date/Time         = {}",
        event_date(event.start),
        event_date(event.end)
    )?;
    out.push_str(concat!(
        "Initial Conditions (use restart file?)\n       F\nLog File Information\n       T-3.4E+38 3.4E+38\n",
        "Computation Level Output\n       F-3.4E+38 3.4E+38       F       F       F       F       F       F       F       F       F   1HOUR\n",
        "Mixed Flow - Acceleration term reduction based on Froude number\n",
    ));
    columns(
        &mut out,
        &[
            if value(&plan, "UNET Froude Reduction")? == "False" {
                "F"
            } else {
                "T"
            },
            value(&plan, "UNET Froude Power")?,
            value(&plan, "UNET Froude Limit")?,
            "1",
        ],
    )?;
    let all = bindings(&flow).collect::<R<Vec<_>>>()?;
    let elevation = all
        .iter()
        .filter(|(_, content)| records(content, "Elev Controlled Gate").next().is_some())
        .collect::<Vec<_>>();
    let dams = all
        .iter()
        .filter(|(_, content)| records(content, "Navigation Dam").next().is_some())
        .collect::<Vec<_>>();
    let gates = elevation
        .iter()
        .map(|(_, content)| records(content, "Elev Controlled Gate").count())
        .sum::<usize>();
    out.push_str("Number of Gate Groups and Internal Boundaries with Gates\n");
    columns(
        &mut out,
        &[
            &gates.to_string(),
            "0",
            &elevation.len().to_string(),
            &dams.len().to_string(),
        ],
    )?;
    let mut requested = Vec::new();
    for (place, body) in elevation {
        let node = elevation_control(&mut out, &nodes, *place, body)?;
        requested.extend([node - 1, node + 1]);
    }
    for (place, body) in dams {
        let node = crate::navigation_dam_plan::write_control(&mut out, &nodes, *place, body)?;
        requested.extend([node - 1, node + 1]);
    }
    out.push_str("Breach Data\n       0\nHydrograph Data\n");
    columns(&mut out, &[&event.upstream.len().to_string()])?;
    for series in &event.upstream {
        writeln!(
            out,
            "       F       F       T       F       F               F\nUpstream Flow Hydrograph - {}",
            label(series.place)
        )?;
        render_series(&mut out, series)?;
        out.push_str(" 3.4E+38\n");
    }
    out.push_str("       F       F       F       F       T\nDownstream Rating Curve\n");
    columns(&mut out, &[&(event.outlet.rows.len() / 2).to_string()])?;
    format_fields(&mut out, &event.outlet.rows, 10)?;
    out.push_str(concat!(
        "Internal Observed Stage/Flow Boundaries\n       0\nGround Water Interflows\n       0\nOld River Diversions\n       F\n",
        "Lateral Inflows, Ungaged Lateral Inflows, Outlet TS, and Observed DSS\n",
    ));
    let calibration = active_regions(&plan)?;
    columns(
        &mut out,
        &[
            &event.laterals.len().to_string(),
            "0",
            "0",
            &calibration.len().to_string(),
        ],
    )?;
    let reaches = network(&geometry)?;
    for series in &event.laterals {
        let node = nodes.lookup(series.place, "Cross Section")?;
        let tail = adjacent(&file, node)?;
        let reach = reaches
            .iter()
            .find(|reach| reach.key == [series.place.river, series.place.reach])
            .ok_or_else(|| invalid("missing Manning calibration lateral reach"))?;
        let first = reach
            .nodes
            .first()
            .ok_or_else(|| invalid("empty Manning calibration lateral reach"))?;
        let start = nodes.lookup(
            place(reach.key[0], reach.key[1], first.section.station),
            "Cross Section",
        )? - 1;
        writeln!(
            out,
            "{node:>8}{start:>8}       F       F                       F\nLateral Inflow Time Series - {} to {tail}",
            label(series.place)
        )?;
        render_series(&mut out, series)?;
        out.push_str(" 3.4E+38\n");
    }
    observed_records(&mut out, &calibration, &event, &nodes)?;
    let ungaged = zqb_nodes(&file)?;
    out.push_str("Stage and Flow Boundary and Ungaged Areas\n");
    columns(&mut out, &[&ungaged.len().to_string(), "0"])?;
    for node in ungaged {
        out.push_str("ZQB boundary information\n");
        columns(&mut out, &[&node.to_string(), "F", "T"])?;
    }
    calibration_controls(&mut out, &plan, &event, &calibration)?;
    out.push_str("Time Slicing Parameters\n       F\nHYDROGRAPH LOCATIONS\n");
    // Include external and junction endpoints, active structures, and authored requests.
    for reach in reaches {
        let mut stations = reach
            .nodes
            .iter()
            .filter(|node| node.kind == "1")
            .map(|node| node.section.station);
        let first = stations
            .next()
            .ok_or_else(|| invalid("empty Manning calibration reach"))?;
        let last = stations.last().unwrap_or(first);
        for marker in [first, last] {
            requested
                .push(nodes.lookup(place(reach.key[0], reach.key[1], marker), "Cross Section")?);
        }
    }
    for request in records(&plan, "Stage Flow Hydrograph") {
        requested.push(nodes.lookup(Location::parse(request)?, "Cross Section")?);
    }
    for observation in &event.observed {
        requested.push(nodes.lookup(observation.place, "Cross Section")?);
    }
    requested.sort_unstable();
    requested.dedup();
    writeln!(out, " {} ", requested.len())?;
    for row in requested.chunks(10) {
        let positions = row.iter().map(usize::to_string).collect::<Vec<_>>();
        columns(
            &mut out,
            &positions.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    out.push_str("Rules (number of rule sets, number of lookbacks, number of tables)\n       0       0       0\nExtra Commands\n       0\n");
    Ok(out.replace('\n', "\r\n").into_bytes())
}
