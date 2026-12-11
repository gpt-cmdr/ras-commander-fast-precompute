//! Source-driven event and breach handoff for the stock L40 levee plan.

use crate::{
    Encoder, R, dataset, event_date, geometry_source, group, invalid, junction_boundary,
    junction_hdf,
    muncie_event::cross_section_coordinates,
    parse_dates, read_series, series_rows,
    source::ProjectSources,
    stock_1d::{BANNER, append_storage_initial, decimal},
    stock_1d_execution::{columns, fixed_fields, numeric},
    value,
};
use chrono::NaiveDateTime;
use hdf5_reader::{Dataset, Hdf5File};
use serde_json::Value;
use std::{fmt::Write, fs, path::Path};

pub(crate) const PROFILE: &str = "stock-l40-levee-7.0.2-1d";
const NODES: &str = "/Geometry/GeomPreprocess/Node Info/Node Attributes";
const BOUNDARIES: &str = "/Event Conditions/Unsteady/Boundary Conditions";
const BREACH: &str = "/Plan Data/Breach Data";
type Location<'a> = [&'a str; 3];

pub(crate) fn require_profile(sources: &ProjectSources, receipt: &Value) -> R<()> {
    if sources.project.file_name().and_then(|name| name.to_str()) != Some("L40_Levee_Outflow_H.prj")
        || sources.plan_number != "06"
        || sources.geometry_number != "02"
        || !sources.english
        || sources.sediment_active
        || sources.mapper.is_some()
        || sources.projection.is_some()
        || sources.gridded_dss.is_some()
    {
        return Err(invalid("unsupported stock L40 levee configuration").into());
    }
    for (role, hash) in [
        (
            "project",
            "5b5e9404c44b245f5c7d445904b395fd3834bd996105e24e16987f014a777b43",
        ),
        (
            "plan",
            "3c30c020cd61abd27b7548709f4fa96327ddc0ec6766c95d88c9cfc5947ea108",
        ),
        (
            "geometry",
            "87d5b92ddefbf8614d374d36fc049847d226a242a096059d30cc0cfa700a4dbe",
        ),
        (
            "unsteady",
            "22321fc29a877f70df0173f898bfb18c3d997d3554d9bd68f0ff5e64fcdd732e",
        ),
    ] {
        if receipt["inputs"][role]["sha256"] != hash {
            return Err(invalid(&format!("unqualified L40 {role} revision")).into());
        }
    }
    Ok(())
}

pub(crate) fn require_geometry(schema: &Value, directory: &Path) -> R<()> {
    if geometry_source::schema_fingerprint_with_fill_values(schema, directory)?
        != "c9eb2c3e2d9657b0d497ae0b8d0385f7e131c75149a31b95ac233f5e59ec57fb"
    {
        return Err(invalid("L40 requires the qualified 7.0.2 geometry cache").into());
    }
    Ok(())
}

pub(super) fn fields<const N: usize>(text: &str) -> R<[&str; N]> {
    text.split(',')
        .map(str::trim)
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| invalid("invalid L40 positional record").into())
}

pub(super) fn records<'a>(text: &'a str, prefix: &'a str) -> impl Iterator<Item = &'a str> {
    text.lines()
        .filter_map(move |line| line.strip_prefix(prefix))
}

fn label([river, reach, station]: Location<'_>) -> String {
    format!("River: {river}  Reach: {reach}  RS: {station}")
}

struct Event<'a> {
    start: NaiveDateTime,
    end: NaiveDateTime,
    upstream: Location<'a>,
    downstream: Location<'a>,
    slope: &'a str,
    inflow: Vec<f32>,
    initial_flow: &'a str,
    storage: Vec<(&'a str, f32)>,
}

fn event<'a>(plan: &str, flow: &'a str, geometry: &'a str) -> R<Event<'a>> {
    if value(flow, "Use Restart")? != "0" {
        return Err(invalid("expected computed L40 startup").into());
    }
    let (start, end) = parse_dates(plan)?;
    let mut inflow = None;
    let mut normal_depth = None;
    for block in flow.split("\nBoundary Location=").skip(1) {
        let (loc, data) = block
            .split_once('\n')
            .ok_or_else(|| invalid("missing L40 boundary body"))?;
        let [river, reach, station, "", "", "", ""] = fields(loc)? else {
            return Err(invalid("invalid L40 cross-section boundary").into());
        };
        let location = [river, reach, station];
        if let Ok(slope) = value(data, "Friction Slope") {
            if !slope.parse::<f32>().is_ok_and(|n| n.is_finite() && n > 0.0)
                || normal_depth.replace((location, slope)).is_some()
            {
                return Err(invalid("invalid L40 normal-depth boundary").into());
            }
        } else {
            if value(data, "Interval")? != "1DAY" {
                return Err(invalid("expected a daily L40 flow series").into());
            }
            for key in ["Use DSS", "Use Fixed Start Time", "Is Critical Boundary"] {
                if value(data, key)? != "False" {
                    return Err(invalid("expected an inline L40 flow series").into());
                }
            }
            let multiplier: f32 = value(data, "Flow Hydrograph QMult")?.parse()?;
            let flows = read_series(data, "Flow Hydrograph")?
                .into_iter()
                .map(|sample| sample * multiplier)
                .collect::<Vec<_>>();
            if !multiplier.is_finite() || multiplier <= 0.0 || flows.iter().any(|v| !v.is_finite())
            {
                return Err(invalid("invalid L40 daily flow series").into());
            }
            let rows = series_rows(&flows, 1440, (end - start).num_seconds())?;
            if inflow.replace((location, rows)).is_some() {
                return Err(invalid("duplicate L40 inflow").into());
            }
        }
    }
    let (upstream, inflow) = inflow.ok_or_else(|| invalid("missing L40 inflow"))?;
    let (downstream, slope) = normal_depth.ok_or_else(|| invalid("missing L40 outlet"))?;
    let [river, reach, station, initial_flow] = fields(value(flow, "Initial Flow Loc")?)?;
    if [river, reach, station] != upstream || !initial_flow.parse::<f32>().is_ok_and(f32::is_finite)
    {
        return Err(invalid("invalid L40 initial flow").into());
    }
    let storage = records(geometry, "Storage Area=")
        .map(|record| {
            let (area, _) = record
                .split_once(',')
                .ok_or_else(|| invalid("invalid L40 storage area"))?;
            let area = area.trim();
            let mut rows = records(flow, "Initial Storage Elev=")
                .filter_map(|entry| entry.split_once(','))
                .filter(|(name, _)| name.trim() == area);
            let (_, elevation) = rows
                .next()
                .ok_or_else(|| invalid("missing L40 storage elevation"))?;
            let elevation: f32 = elevation.trim().parse()?;
            if area.is_empty()
                || area.len() > 16
                || !area.is_ascii()
                || !elevation.is_finite()
                || rows.next().is_some()
            {
                return Err(invalid("invalid L40 initial storage elevation").into());
            }
            Ok((area, elevation))
        })
        .collect::<R<Vec<_>>>()?;
    if storage.len() != 2 || records(flow, "Initial Storage Elev=").count() != storage.len() {
        return Err(invalid("expected two L40 storage elevations").into());
    }
    Ok(Event {
        start,
        end,
        upstream,
        downstream,
        slope,
        inflow,
        initial_flow,
        storage,
    })
}

struct Breach<'a> {
    name: &'a str,
    geom: [&'a str; 10],
    start_hour: i64,
    overtopping: [&'a str; 2],
}

fn breach<'a>(plan: &'a str, event: &Event<'_>) -> R<Breach<'a>> {
    let ["", "", "", "True", name] = fields(value(plan, "Breach Loc")?)? else {
        return Err(invalid("expected an active L40 storage connection breach").into());
    };
    let geom = fields(value(plan, "Breach Geom")?)?;
    let ["False", "", date, time, "False", stage, duration] = fields(value(plan, "Breach Start")?)?
    else {
        return Err(invalid("expected a timed L40 breach trigger").into());
    };
    if geom[5] != "True"
        || name.is_empty()
        || name.contains('|')
        || value(plan, "Breach Method")? != "1"
        || value(plan, "Breach Use User Defined Growth Ratio")? != "-1"
    {
        return Err(invalid("unsupported L40 breach method").into());
    }
    let (trigger, _) = parse_dates(&format!("Simulation Date={date},{time},{date},{time}"))?;
    let offset = (trigger - event.start).num_seconds();
    if offset < 0 || offset % 3600 != 0 || trigger >= event.end {
        return Err(invalid("invalid L40 breach trigger offset").into());
    }
    Ok(Breach {
        name,
        geom,
        start_hour: offset / 3600,
        overtopping: [stage, duration],
    })
}

fn connection_node(nodes: &Dataset, connection: &str) -> R<i32> {
    let (size, name, name_width) = geometry_source::compound(nodes, "Name")?;
    let (_, kind, kind_width) = geometry_source::compound(nodes, "Type")?;
    let raw = nodes.read_raw_bytes()?;
    if size == 0 || !raw.len().is_multiple_of(size) {
        return Err(invalid("invalid L40 solver nodes").into());
    }
    let mut found = None;
    for (index, row) in raw.chunks_exact(size).enumerate() {
        if geometry_source::trim_field(&row[kind..kind + kind_width])? == "SA Connection"
            && geometry_source::trim_field(&row[name..name + name_width])? == connection
            && found.replace(i32::try_from(index + 1)?).is_some()
        {
            return Err(invalid("ambiguous L40 breach connection node").into());
        }
    }
    found.ok_or_else(|| invalid("missing L40 breach connection node").into())
}

pub(crate) fn append(enc: &mut Encoder<'_>, schema: &mut Value, sources: &ProjectSources) -> R<()> {
    let plan = fs::read_to_string(&sources.plan)?;
    let flow = fs::read_to_string(&sources.unsteady)?;
    let geom = fs::read_to_string(&sources.geometry)?;
    let event = event(&plan, &flow, &geom)?;
    let breach = breach(&plan, &event)?;
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let nodes = file.dataset(NODES)?;
    connection_node(&nodes, breach.name)?;
    junction_hdf::append_plan(enc, schema, sources)?;
    let groups = schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing HDF groups"))?;
    groups.extend([
        group(&format!("{BOUNDARIES}/Flow Hydrographs"), vec![]),
        group(&format!("{BOUNDARIES}/Normal Depths"), vec![]),
        group(BREACH, vec![]),
    ]);
    let datasets = schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing HDF datasets"))?;
    let stage = [event.slope.parse::<f32>()?];
    for (location, category, rows, shape) in [
        (
            event.upstream,
            "Flow Hydrographs",
            event.inflow.as_slice(),
            vec![event.inflow.len() / 2, 2],
        ),
        (event.downstream, "Normal Depths", stage.as_slice(), vec![1]),
    ] {
        let mut attrs = vec![
            enc.i32s(
                "Node Index",
                &[junction_hdf::node_index(&nodes, location)?],
                false,
            )?,
            enc.string("River", &[location[0]], false)?,
            enc.string("Reach", &[location[1]], false)?,
            enc.string("RS", &[location[2]], false)?,
            cross_section_coordinates(&file, enc, location)?,
        ];
        if location == event.upstream {
            attrs.extend([
                enc.string("Data Type", &["INST-VAL"], false)?,
                enc.string("Interval", &["Days"], false)?,
                enc.string("Start Date", &[&event_date(event.start)], false)?,
                enc.string("End Date", &[&event_date(event.end)], false)?,
            ]);
        }
        let path = format!("{BOUNDARIES}/{category}/{}", label(location));
        datasets.push(dataset(enc.f32s(&path, rows, Some(shape))?, attrs));
    }
    append_storage_initial(enc, datasets, &event.storage)?;
    let [_, width, _, left, right, ..] = breach.geom;
    let records = [
        enc.string(
            &format!("{BREACH}/Names"),
            &[&format!("Connection|{}", breach.name)],
            true,
        )?,
        enc.f32s(
            &format!("{BREACH}/Bottom Widths"),
            &[width.parse()?],
            Some(vec![1]),
        )?,
        enc.f32s(
            &format!("{BREACH}/Side Slopes"),
            &[left.parse()?, right.parse()?],
            Some(vec![1, 2]),
        )?,
    ];
    datasets.extend(records.into_iter().map(|item| dataset(item, vec![])));
    Ok(())
}

fn breach_records(out: &mut String, plan: &str, nodes: &Dataset, breach: &Breach<'_>) -> R<()> {
    let node = connection_node(nodes, breach.name)?.to_string();
    let [
        center,
        width,
        bottom,
        left,
        right,
        _,
        coefficient,
        pipe_elev,
        duration,
        weir,
    ] = breach.geom;
    columns(out, &["1"])?;
    columns(
        out,
        &[
            &node,
            center,
            numeric(coefficient),
            "T",
            "F",
            "",
            "",
            "",
            weir,
            value(plan, "Breach Method")?,
            "T",
            "T",
            numeric(value(plan, "Initial Piping Diameter")?),
            value(plan, "Mass Wasting Options")?,
        ],
    )?;
    columns(
        out,
        &[
            width,
            bottom,
            "",
            left,
            right,
            "T",
            "T",
            value(plan, "Breach User Defined Growth Ratio")?,
        ],
    )?;
    columns(
        out,
        &[
            "",
            &format!("{}.", breach.start_hour),
            duration,
            pipe_elev,
            "F",
            "F",
            "T",
            breach.overtopping[0],
            breach.overtopping[1],
            "T",
            "F",
        ],
    )?;
    for key in [
        "Simplified Physical Breach Downcutting",
        "Simplified Physical Breach Widening",
    ] {
        let count: usize = value(plan, key)?.parse()?;
        let table = fixed_fields(plan, key, count * 2, 10, 8)?;
        columns(out, &[&count.to_string()])?;
        for row in table.chunks(10) {
            columns(out, row)?;
        }
    }
    Ok(())
}

pub(crate) fn boundary(sources: &ProjectSources) -> R<Vec<u8>> {
    let project = fs::read_to_string(&sources.project)?;
    let plan = fs::read_to_string(&sources.plan)?;
    let flow = fs::read_to_string(&sources.unsteady)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let event = event(&plan, &flow, &geometry)?;
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let nodes = file.dataset(NODES)?;
    let upstream = junction_hdf::node_index(&nodes, event.upstream)?.to_string();
    let downstream = junction_hdf::node_index(&nodes, event.downstream)?.to_string();
    let short = value(&plan, "Short Identifier")?;
    let stem = sources
        .project
        .file_stem()
        .and_then(|f| f.to_str())
        .ok_or_else(|| invalid("missing L40 filename"))?;
    if !short.is_ascii()
        || short.len() > 64
        || value(&plan, "DSS File")? != "dss"
        || value(&plan, "Write Detailed")? != "0"
        || value(&plan, "UNET Froude Reduction")? != "False"
    {
        return Err(invalid("unsupported L40 plan output flags").into());
    }
    let counts = "       1       1       0       0\n       0       0\n       F\n";
    let mut out = format!(
        "{BANNER}\n{counts}       1\nInitial Conditions Flow Information\n       1        Initial Profile\n"
    );
    columns(&mut out, &[event.initial_flow, &upstream])?;
    out.push_str(
        "Flow and Seasonal Roughness Flag (plan)\n       F       F\n       2       0       0\n",
    );
    let slope = numeric(event.slope);
    columns(&mut out, &["3", "0", slope])?;
    for (_, stage) in &event.storage {
        columns(&mut out, &[&decimal(*stage)])?;
    }
    writeln!(
        out,
        "{counts}Project Title, Plan Title and Plan ShortID\n{}\n{}\n{short:<64}",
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
        "Computation Level Output\n",
        "       F-3.4E+38 3.4E+38       F       F       F       F       F       F       F       F       F",
    ));
    columns(&mut out, &[value(&plan, "Output Interval")?])?;
    out.push_str("Mixed Flow - Acceleration term reduction based on Froude number\n");
    columns(
        &mut out,
        &[
            "F",
            value(&plan, "UNET Froude Power")?,
            numeric(value(&plan, "UNET Froude Limit")?),
            "1",
        ],
    )?;
    out.push_str("Number of Gate Groups and Internal Boundaries with Gates\n       0       0       0       0\nBreach Data\n");
    breach_records(&mut out, &plan, &nodes, &breach(&plan, &event)?)?;
    out.push_str(
        "Hydrograph Data\n       1\n       F       F       T       F       F               F\n",
    );
    writeln!(out, "Upstream Flow Hydrograph - {}", label(event.upstream))?;
    columns(&mut out, &[&(event.inflow.len() / 2).to_string()])?;
    let rows = event
        .inflow
        .chunks_exact(2)
        .enumerate()
        .flat_map(|(day, row)| [(day * 24).to_string(), decimal(row[1])])
        .collect::<Vec<_>>();
    for row in rows.chunks(10) {
        columns(
            &mut out,
            &row.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    out.push_str(" 3.4E+38\n       F       F       F       T       F\nDownstream Normal Depth\n");
    columns(&mut out, &[slope])?;
    out.push_str(concat!(
        "Internal Observed Stage/Flow Boundaries\n       0\nGround Water Interflows\n       0\n",
        "Old River Diversions\n       F\n",
        "Lateral Inflows, Ungaged Lateral Inflows, Outlet TS, and Observed DSS\n       0       0       0       0\n",
        "Stage and Flow Boundary and Ungaged Areas\n       0       0\n",
        "Time Slicing Parameters\n       F\nHYDROGRAPH LOCATIONS\n 2 \n",
    ));
    columns(&mut out, &[&upstream, &downstream])?;
    out.push_str(concat!(
        "Rules (number of rule sets, number of lookbacks, number of tables)\n       0       0       0\n",
        "Extra Commands\n       0\n",
    ));
    Ok(out.replace('\n', "\r\n").into_bytes())
}
