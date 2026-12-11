//! Source-built events for the standalone Bald Eagle Creek and physical breach examples.

use crate::{
    Encoder, R, dataset, event_date, geometry_source, group, invalid, junction_boundary,
    junction_hdf,
    muncie_event::cross_section_coordinates,
    parse_dates, read_series, series_rows,
    source::{ProjectSources, read_ras_text},
    stock_1d::BANNER,
    stock_1d_execution::{columns, fixed_fields, numeric, series_field},
    value,
};
use chrono::NaiveDateTime;
use hdf5_reader::{Dataset, Hdf5File};
use serde_json::Value;
use std::{fmt::Write, path::Path};

pub(crate) const PROFILE: &str = "bald-eagle-legacy-7.0.2-1d";
const NODES: &str = "/Geometry/GeomPreprocess/Node Info/Node Attributes";
const BOUNDARIES: &str = "/Event Conditions/Unsteady/Boundary Conditions";
const BREACH: &str = "/Plan Data/Breach Data";
type Location<'a> = [&'a str; 3];

struct Revision {
    inputs: [&'static str; 4],
    cache: &'static str,
    physical: bool,
}

fn revision(sources: &ProjectSources) -> R<Revision> {
    match (
        sources.project.file_name().and_then(|name| name.to_str()),
        sources.plan_number.as_str(),
        sources.geometry_number.as_str(),
    ) {
        (Some("BaldEagle.prj"), "01", "01") => Ok(Revision {
            inputs: [
                "9e7d327fa2d0c041143c55ef02e79fc4d446bcdc665910c0f5a652c8a4dad9d5",
                "2dd200dc4b4d42a73d15408d9337a1778aaea42332ff61b8bb641027dfe004ad",
                "76c5265a3aa25e7fc51a0091b340426776f2dab688baca5983dc90dd1638c8e2",
                "20244f759342bf8029ce11b68f4d5c46d2de4dc791f5d47ba080c5acb006fb5c",
            ],
            cache: "99e9fae4261dda4ae3dc7ead754398bd4e12bcffb01ca3a2d2e3f79439be4ed8",
            physical: false,
        }),
        (Some("BaldEDmbrk.prj"), "01", "02") => Ok(Revision {
            inputs: [
                "2fbc2d737232f0339cebcc7c84fa3bfaf221015bcd4b1bcfe3f98e63630c1557",
                "4878fd227fd5a81f42db329fdaf6dcd7f64b9c759686c87527961cdb7fd85555",
                "3a42802ab07658ff19a25018af1fe1f2be952291928347216e52238b182f5f0a",
                "b601389d65d6eafc9167ae5cf195c413661111a2a14d6458cb6a4ff1c5926101",
            ],
            cache: "38517707db0dd754bfa8bb3140d79a54247cff607087b77749fc0a9b70790221",
            physical: true,
        }),
        _ => Err(invalid("unsupported legacy Bald Eagle plan and geometry pair").into()),
    }
}

pub(crate) fn require_profile(sources: &ProjectSources, receipt: &Value) -> R<()> {
    if !sources.english
        || sources.sediment_active
        || sources.mapper.is_some()
        || sources.projection.is_some()
        || sources.gridded_dss.is_some()
    {
        return Err(invalid("unsupported legacy Bald Eagle settings").into());
    }
    for (role, hash) in ["project", "plan", "geometry", "unsteady"]
        .into_iter()
        .zip(revision(sources)?.inputs)
    {
        if receipt["inputs"][role]["sha256"] != hash {
            return Err(invalid(&format!("unqualified legacy Bald Eagle {role} revision")).into());
        }
    }
    Ok(())
}

pub(crate) fn require_geometry(schema: &Value, dir: &Path, sources: &ProjectSources) -> R<()> {
    if geometry_source::schema_fingerprint_with_fill_values(schema, dir)?
        != revision(sources)?.cache
    {
        return Err(
            invalid("legacy Bald Eagle requires the qualified 7.0.2 geometry cache").into(),
        );
    }
    Ok(())
}

fn fields(record: &str) -> Vec<&str> {
    record.split(',').map(str::trim).collect()
}

fn label([river, reach, station]: Location<'_>) -> String {
    format!("River: {river}  Reach: {reach}  RS: {station}")
}

fn inline(body: &str) -> R<()> {
    for key in ["Use DSS", "Use Fixed Start Time", "Is Critical Boundary"] {
        if value(body, key)? != "False" {
            return Err(invalid("expected an inline legacy Bald Eagle boundary").into());
        }
    }
    Ok(())
}

enum Outlet<'a> {
    Rating(Vec<f32>),
    Normal(&'a str),
}

struct Event<'a> {
    start: NaiveDateTime,
    end: NaiveDateTime,
    upstream: Location<'a>,
    inflow: Vec<f32>,
    downstream: Location<'a>,
    outlet: Outlet<'a>,
    gate: Location<'a>,
    schedule: &'a str,
    initial_flow: &'a str,
}

fn event<'a>(plan: &str, flow: &'a str, physical: bool) -> R<Event<'a>> {
    if value(flow, "Use Restart")? != "0" {
        return Err(invalid("expected computed legacy Bald Eagle startup").into());
    }
    let (start, end) = parse_dates(plan)?;
    let mut inflow = None;
    let mut outlet = None;
    let mut gate = None;
    for block in flow.split("\nBoundary Location=").skip(1) {
        let (line, body) = block
            .split_once('\n')
            .ok_or_else(|| invalid("missing legacy Bald Eagle boundary body"))?;
        let parts = fields(line);
        let &[river, reach, station, ref rest @ ..] = parts.as_slice() else {
            return Err(invalid("invalid legacy Bald Eagle boundary location").into());
        };
        if !matches!(rest.len(), 4 | 6)
            || rest.iter().any(|value| !value.is_empty())
            || [river, reach, station].iter().any(|value| value.is_empty())
        {
            return Err(invalid("unsupported legacy Bald Eagle boundary routing").into());
        }
        let location = [river, reach, station];
        if value(body, "Flow Hydrograph").is_ok() {
            inline(body)?;
            if value(body, "Interval")? != "1HOUR" || value(body, "Flow Hydrograph QMult").is_ok() {
                return Err(invalid("expected an unscaled hourly legacy Bald Eagle inflow").into());
            }
            if inflow
                .replace((location, read_series(body, "Flow Hydrograph")?))
                .is_some()
            {
                return Err(invalid("duplicate legacy Bald Eagle upstream boundary").into());
            }
        } else if value(body, "Gate Name").is_ok() {
            if gate.replace((location, body)).is_some() {
                return Err(invalid("duplicate legacy Bald Eagle gated structure").into());
            }
        } else {
            let data = if physical {
                let slope = value(body, "Friction Slope")?;
                if !slope.parse::<f32>().is_ok_and(|n| n.is_finite() && n > 0.0) {
                    return Err(invalid("invalid legacy Bald Eagle normal depth slope").into());
                }
                Outlet::Normal(slope)
            } else {
                inline(body)?;
                let count: usize = value(body, "Rating Curve")?.parse()?;
                let values = fixed_fields(body, "Rating Curve", count * 2, 10, 8)?
                    .into_iter()
                    .map(str::parse::<f32>)
                    .collect::<Result<Vec<_>, _>>()?;
                if count < 2 || values.iter().any(|n| !n.is_finite()) {
                    return Err(invalid("invalid legacy Bald Eagle rating curve").into());
                }
                Outlet::Rating(values)
            };
            if outlet.replace((location, data)).is_some() {
                return Err(invalid("duplicate legacy Bald Eagle downstream boundary").into());
            }
        }
    }
    let (upstream, inflow) = inflow.ok_or_else(|| invalid("missing legacy Bald Eagle inflow"))?;
    let (downstream, outlet) = outlet.ok_or_else(|| invalid("missing legacy Bald Eagle outlet"))?;
    let (gate, schedule) = gate.ok_or_else(|| invalid("missing legacy Bald Eagle gate data"))?;
    let initial = fields(value(flow, "Initial Flow Loc")?);
    let &[river, reach, station, initial_flow] = initial.as_slice() else {
        return Err(invalid("invalid legacy Bald Eagle initial reach location").into());
    };
    if [river, reach, station] != upstream
        || !initial_flow.parse::<f32>().is_ok_and(f32::is_finite)
        || inflow.iter().any(|v| !v.is_finite())
    {
        return Err(invalid("invalid legacy Bald Eagle initial flow").into());
    }
    Ok(Event {
        start,
        end,
        upstream,
        inflow,
        downstream,
        outlet,
        gate,
        schedule,
        initial_flow,
    })
}

struct Breach<'a> {
    geom: [&'a str; 10],
    stage: &'a str,
}

fn breach<'a>(plan: &'a str, gate: Location<'_>) -> R<Breach<'a>> {
    let loc = fields(value(plan, "Breach Loc")?);
    let geom: [&str; 10] = fields(value(plan, "Breach Geom")?)
        .try_into()
        .map_err(|_| invalid("invalid legacy Bald Eagle breach geometry"))?;
    let start = fields(value(plan, "Breach Start")?);
    let &["True", stage, "", "", "False", "", ""] = start.as_slice() else {
        return Err(invalid("expected a legacy Bald Eagle stage trigger").into());
    };
    if loc != [gate[0], gate[1], gate[2], "True", ""]
        || geom[5] != "True"
        || value(plan, "Breach Method")? != "1"
        || value(plan, "Breach Use User Defined Growth Ratio")? != "0"
    {
        return Err(invalid("unsupported legacy Bald Eagle breach settings").into());
    }
    Ok(Breach { geom, stage })
}

fn bind_section(
    enc: &mut Encoder<'_>,
    file: &Hdf5File,
    ids: &Dataset,
    key: Location<'_>,
) -> R<Vec<Value>> {
    Ok(vec![
        enc.i32s("Node Index", &[junction_hdf::node_index(ids, key)?], false)?,
        enc.string("River", &[key[0]], false)?,
        enc.string("Reach", &[key[1]], false)?,
        enc.string("RS", &[key[2]], false)?,
        cross_section_coordinates(file, enc, key)?,
    ])
}

pub(crate) fn append(enc: &mut Encoder<'_>, schema: &mut Value, sources: &ProjectSources) -> R<()> {
    let physical = revision(sources)?.physical;
    let plan = read_ras_text(&sources.plan)?;
    let flow = read_ras_text(&sources.unsteady)?;
    let event = event(&plan, &flow, physical)?;
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let ids = file.dataset(NODES)?;
    junction_hdf::append_plan_with_output_interval(enc, schema, sources, "Mapping Interval")?;
    let group_name = match event.outlet {
        Outlet::Rating(_) => "Rating Curves",
        Outlet::Normal(_) => "Normal Depths",
    };
    let groups = schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing HDF groups"))?;
    groups.extend([
        group(&format!("{BOUNDARIES}/Flow Hydrographs"), vec![]),
        group(&format!("{BOUNDARIES}/{group_name}"), vec![]),
    ]);
    if physical {
        groups.push(group(BREACH, vec![]));
    }
    let datasets = schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing HDF datasets"))?;
    let rows = series_rows(&event.inflow, 60, (event.end - event.start).num_seconds())?;
    let mut attrs = bind_section(enc, &file, &ids, event.upstream)?;
    attrs.extend([
        enc.string("Data Type", &["INST-VAL"], false)?,
        enc.string("Interval", &["Days"], false)?,
        enc.string("Start Date", &[&event_date(event.start)], false)?,
        enc.string("End Date", &[&event_date(event.end)], false)?,
    ]);
    let path = format!("{BOUNDARIES}/Flow Hydrographs/{}", label(event.upstream));
    datasets.push(dataset(
        enc.f32s(&path, &rows, Some(vec![rows.len() / 2, 2]))?,
        attrs,
    ));
    let path = format!("{BOUNDARIES}/{group_name}/{}", label(event.downstream));
    let values = match &event.outlet {
        Outlet::Rating(values) => enc.f32s(&path, values, Some(vec![values.len() / 2, 2]))?,
        Outlet::Normal(slope) => enc.f32s(&path, &[slope.parse()?], Some(vec![1]))?,
    };
    datasets.push(dataset(
        values,
        bind_section(enc, &file, &ids, event.downstream)?,
    ));
    if physical {
        let [_, width, _, left, right, ..] = breach(&plan, event.gate)?.geom;
        let name = format!("Inline Structure|{}", event.gate.join("|"));
        let records = [
            enc.string(&format!("{BREACH}/Names"), &[&name], true)?,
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
        datasets.extend(records.into_iter().map(|value| dataset(value, vec![])));
    }
    Ok(())
}

fn structure_node(ids: &Dataset, gate: Location<'_>) -> R<usize> {
    let axes = ["River", "Reach", "Station", "Type"]
        .map(|key| geometry_source::compound(ids, key))
        .into_iter()
        .collect::<R<Vec<_>>>()?;
    let size = ids.raw_element_size()?;
    let raw = ids.read_raw_bytes()?;
    if size == 0 || !raw.len().is_multiple_of(size) {
        return Err(invalid("invalid legacy Bald Eagle node table").into());
    }
    let mut found = None;
    for (ix, record) in raw.chunks_exact(size).enumerate() {
        let values = axes
            .iter()
            .map(|&(_, offset, width)| geometry_source::trim_field(&record[offset..offset + width]))
            .collect::<R<Vec<_>>>()?;
        if values == [gate[0], gate[1], gate[2], "Inline Weir"] && found.replace(ix + 1).is_some() {
            return Err(invalid("ambiguous legacy Bald Eagle inline structure").into());
        }
    }
    found.ok_or_else(|| invalid("missing legacy Bald Eagle inline structure").into())
}

fn time_rows(out: &mut String, data: &[f32], count: usize) -> R<()> {
    let series = data
        .get(..count)
        .ok_or_else(|| invalid("legacy Bald Eagle series is too short"))?;
    columns(out, &[&count.to_string()])?;
    for (i, value) in series.iter().enumerate() {
        write!(out, "{}{}", series_field(i as f32)?, series_field(*value)?)?;
        if i % 5 == 4 || i + 1 == count {
            out.push('\n');
        }
    }
    Ok(())
}

fn rating_values(out: &mut String, values: impl Iterator<Item = f32>) -> R<()> {
    let tokens = values.map(series_field).collect::<R<Vec<_>>>()?;
    for line in tokens.chunks(10) {
        for token in line {
            out.push_str(token);
        }
        out.push('\n');
    }
    Ok(())
}

fn gate_records(
    out: &mut String,
    event: &Event<'_>,
    geometry: &str,
    id: usize,
    count: usize,
    physical: bool,
) -> R<()> {
    let gate_header =
        "IW Gate Name Wd,H,Inv,GCoef,Exp_T,Exp_O,Exp_H,Type,WCoef,Is_Ogee,SpillHt,DesHd,#Openings";
    let authored_gate = geometry
        .lines()
        .skip_while(|line| line.trim() != gate_header)
        .nth(1)
        .and_then(|line| line.split_once(','))
        .map(|(name, _)| name.trim())
        .ok_or_else(|| invalid("missing legacy Bald Eagle gate geometry"))?;
    let schedules: Vec<_> = event.schedule.split("Gate Name=").skip(1).collect();
    let declared = if physical { 2 } else { 1 };
    if schedules.len() != declared {
        return Err(invalid("unsupported legacy Bald Eagle gate schedule count").into());
    }
    out.push_str("Number of Gate Groups and Internal Boundaries with Gates\n");
    columns(out, &["1", &(count * declared).to_string(), "1", "0"])?;
    let [river, reach, station] = event.gate;
    writeln!(
        out,
        "Time Series of Gate Opening Data for:{river:<16}{reach:<16}{station:<8}"
    )?;
    columns(out, &[&id.to_string(), "1", "T", "F", "F"])?;
    let body = schedules
        .iter()
        .find(|body| {
            body.lines()
                .next()
                .is_some_and(|name| name.trim() == authored_gate)
        })
        .ok_or_else(|| invalid("legacy Bald Eagle has no schedule for its geometry gate"))?;
    if value(body, "Gate Use DSS")? != "False"
        || value(body, "Gate Use Fixed Start Time")? != "False"
        || value(body, "Gate Time Interval")? != "1HOUR"
    {
        return Err(invalid("unsupported legacy Bald Eagle active gate settings").into());
    }
    let samples: usize = value(body, "Gate Openings")?.parse()?;
    let rows = fixed_fields(
        body.trim_end_matches(['\r', '\n']),
        "Gate Openings",
        samples,
        10,
        8,
    )?
    .into_iter()
    .map(str::parse::<f32>)
    .collect::<Result<Vec<_>, _>>()?;
    writeln!(out, "Gate:{authored_gate:<12}")?;
    time_rows(out, &rows, count)
}

fn breach_records(out: &mut String, plan: &str, event: &Event<'_>, id: usize) -> R<()> {
    let Breach {
        geom:
            [
                center,
                width,
                bottom,
                left,
                right,
                _,
                coefficient,
                pipe,
                period,
                weir,
            ],
        stage,
    } = breach(plan, event.gate)?;
    columns(out, &["1"])?;
    columns(
        out,
        &[
            &id.to_string(),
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
            "F",
            value(plan, "Breach User Defined Growth Ratio")?,
        ],
    )?;
    columns(
        out,
        &[stage, "0.", period, pipe, "T", "F", "F", "", "", "T", "F"],
    )?;
    for key in [
        "Simplified Physical Breach Downcutting",
        "Simplified Physical Breach Widening",
    ] {
        let count: usize = value(plan, key)?.parse()?;
        columns(out, &[&count.to_string()])?;
        let rows = fixed_fields(plan, key, count * 2, 10, 8)?;
        for line in rows.chunks(10) {
            columns(out, line)?;
        }
    }
    Ok(())
}

pub(crate) fn boundary(sources: &ProjectSources) -> R<Vec<u8>> {
    let physical = revision(sources)?.physical;
    let plan = read_ras_text(&sources.plan)?;
    let flow = read_ras_text(&sources.unsteady)?;
    let geometry = read_ras_text(&sources.geometry)?;
    let project = read_ras_text(&sources.project)?;
    let event = event(&plan, &flow, physical)?;
    let seconds = (event.end - event.start).num_seconds();
    if seconds <= 0
        || seconds % 3600 != 0
        || value(&plan, "DSS File")? != "dss"
        || value(&plan, "UNET Froude Reduction")? != "False"
    {
        return Err(invalid("unsupported legacy Bald Eagle event timing or settings").into());
    }
    let count = usize::try_from(seconds / 3600 + 1)?;
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let ids = file.dataset(NODES)?;
    let upstream = junction_hdf::node_index(&ids, event.upstream)?;
    let gate_id = structure_node(&ids, event.gate)?;
    let rating = usize::from(matches!(event.outlet, Outlet::Rating(_)));
    let head = format!("       1       1{rating:>8}       0\n       0       0\n       F\n");
    let mut out = format!(
        "{BANNER}\n{head}       1\nInitial Conditions Flow Information\n       1        Initial Profile\n"
    );
    columns(&mut out, &[event.initial_flow, &upstream.to_string()])?;
    out.push_str(
        "Flow and Seasonal Roughness Flag (plan)\n       F       F\n       2       0       0\n",
    );
    match &event.outlet {
        Outlet::Rating(values) => {
            columns(&mut out, &["4"])?;
            columns(&mut out, &[&(values.len() / 2).to_string()])?;
            rating_values(&mut out, values.iter().skip(1).step_by(2).copied())?;
            rating_values(&mut out, values.iter().step_by(2).copied())?;
        }
        Outlet::Normal(slope) => columns(&mut out, &["3", "0", numeric(slope)])?,
    }
    let short = value(&plan, "Short Identifier")?;
    writeln!(
        out,
        "{head}Project Title, Plan Title and Plan ShortID\n{}\n{}\n{short:<64}",
        value(&project, "Proj Title")?,
        value(&plan, "Plan Title")?
    )?;
    let name = sources
        .project
        .file_stem()
        .and_then(|path| path.to_str())
        .ok_or_else(|| invalid("missing legacy Bald Eagle file stem"))?;
    junction_boundary::job_control(&mut out, &plan, &format!("{name}.dss"))?;
    writeln!(
        out,
        "Computational Time Window\n  Start Date/Time       = {}\n  End Date/Time         = {}",
        event_date(event.start),
        event_date(event.end)
    )?;
    out.push_str("Initial Conditions (use restart file?)\n       F\nLog File Information\n");
    if let Ok(detail) = value(&plan, "Detailed Time") {
        let (start, end) = parse_dates(&format!("Simulation Date={detail}"))?;
        let span = [start, end].map(|time| (time - event.start).num_seconds());
        if !physical
            || start < event.start
            || end < start
            || end > event.end
            || span.iter().any(|n| n % 3600 != 0)
        {
            return Err(invalid("unsupported legacy Bald Eagle detail window").into());
        }
        let hours = span.map(|n| (n / 3600).to_string());
        columns(&mut out, &["T", &hours[0], &hours[1]])?;
    } else {
        out.push_str("       T-3.4E+38 3.4E+38\n");
    }
    out.push_str(concat!(
        "Computation Level Output\n",
        "       F-3.4E+38 3.4E+38       F       F       F       F       F       F       F       F       F",
    ));
    columns(&mut out, &[value(&plan, "Mapping Interval")?])?;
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
    gate_records(&mut out, &event, &geometry, gate_id, count, physical)?;
    out.push_str("Breach Data\n");
    if physical {
        breach_records(&mut out, &plan, &event, gate_id)?;
    } else {
        columns(&mut out, &["0"])?;
    }
    out.push_str(
        "Hydrograph Data\n       1\n       F       F       T       F       F               F\n",
    );
    writeln!(out, "Upstream Flow Hydrograph - {}", label(event.upstream))?;
    time_rows(&mut out, &event.inflow, count)?;
    out.push_str(" 3.4E+38\n");
    match &event.outlet {
        Outlet::Rating(values) => {
            out.push_str("       F       F       F       F       T\nDownstream Rating Curve\n");
            columns(&mut out, &[&(values.len() / 2).to_string()])?;
            rating_values(&mut out, values.iter().copied())?;
        }
        Outlet::Normal(slope) => {
            out.push_str("       F       F       F       T       F\nDownstream Normal Depth\n");
            columns(&mut out, &[numeric(slope)])?;
        }
    }
    out.push_str(concat!(
        "Internal Observed Stage/Flow Boundaries\n       0\nGround Water Interflows\n       0\n",
        "Old River Diversions\n       F\n",
        "Lateral Inflows, Ungaged Lateral Inflows, Outlet TS, and Observed DSS\n       0       0       0       0\n",
        "Stage and Flow Boundary and Ungaged Areas\n       0       0\n",
        "Time Slicing Parameters\n       F\nHYDROGRAPH LOCATIONS\n",
    ));
    let requests = plan
        .lines()
        .filter_map(|line| line.strip_prefix("Stage Flow Hydrograph="))
        .map(|row| {
            let key: Location<'_> = fields(row)
                .try_into()
                .map_err(|_| invalid("invalid legacy Bald Eagle requested output station"))?;
            Ok(junction_hdf::node_index(&ids, key)?.to_string())
        })
        .collect::<R<Vec<_>>>()?;
    writeln!(out, " {} ", requests.len())?;
    for row in requests.chunks(10) {
        columns(
            &mut out,
            &row.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    out.push_str(concat!(
        "Rules (number of rule sets, number of lookbacks, number of tables)\n       0       0       0\n",
        "Extra Commands\n       0\n",
    ));
    Ok(out.replace('\n', "\r\n").into_bytes())
}
