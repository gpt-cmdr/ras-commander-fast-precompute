//! Authored plan and flow hydrographs for stock MixedFlow p02 on HEC-RAS 7.0.2.
use crate::{
    CONDITIONS, Encoder, R, dataset, event_date, geometry_source, group, invalid,
    junction_boundary, junction_hdf,
    mixed_flow_execution::Reach,
    parse_dates, read_series, series_rows,
    source::ProjectSources,
    stock_1d::BANNER,
    stock_1d_execution::{columns, numeric},
    value,
};
use chrono::NaiveDateTime;
use serde_json::Value;
use std::{fmt::Write, fs, path::Path};

pub(crate) const PROFILE: &str = "mixed-flow-7.0.2-1d";

pub(crate) fn require_profile(sources: &ProjectSources, manifest: &Value) -> R<()> {
    if !sources.english
        || sources.sediment_active
        || sources.projection.is_some()
        || sources.gridded_dss.is_some()
        || sources.project.file_name().and_then(|name| name.to_str()) != Some("MixedFlow.prj")
        || sources.plan_number != "02"
        || sources.geometry_number != "01"
    {
        return Err(invalid("unsupported MixedFlow source settings").into());
    }
    for (role, hash) in [
        (
            "project",
            "3132721c1887c4ff4fd145965d94d99dee5616770ad4a9d69e039fd3429351d4",
        ),
        (
            "plan",
            "46d755bc85a89a474b6da3a5f989c3cb1e961b211bbe6da043be55835b7c0ac9",
        ),
        (
            "geometry",
            "47551b56bc89f7e891bbbf9882a5c189be20175c2859178e6a789d17e418b189",
        ),
        (
            "unsteady",
            "4d590f41612a628c11d4e2244f0cf4447a67b3484e42ddc6aaa40f2dd2fdd07c",
        ),
    ] {
        if !crate::project_revision::role_matches(sources, manifest, role, hash) {
            return Err(invalid(&format!("unqualified MixedFlow p02 {role} revision")).into());
        }
    }
    Ok(())
}

pub(crate) fn require_geometry(schema: &Value, directory: &Path) -> R<()> {
    if geometry_source::schema_fingerprint_with_fill_values(schema, directory)?
        != "50cdd1f2e95b9d0afd36674932509c8c609b6fde58326cc49c4b0731704ae33b"
    {
        return Err(
            invalid("MixedFlow requires its qualified HEC-RAS 7.0.2 geometry cache").into(),
        );
    }
    Ok(())
}

struct Event {
    start: NaiveDateTime,
    end: NaiveDateTime,
    initial_flow: f32,
    inflow: Vec<f32>,
    stage: Vec<f32>,
}

impl Event {
    fn read(plan: &str, flow: &str, reach: &Reach<'_>) -> R<Self> {
        let (start, end) = parse_dates(plan)?;
        let seconds = (end - start).num_seconds();
        if seconds < 0 || seconds % 3600 != 0 || value(flow, "Use Restart")? != "0" {
            return Err(invalid("expected a computed hourly MixedFlow event").into());
        }
        let count = usize::try_from(seconds / 3600)? + 1;
        let (location, initial) = value(flow, "Initial Flow Loc")?
            .rsplit_once(',')
            .ok_or_else(|| invalid("missing MixedFlow initial flow"))?;
        let initial_flow = initial.trim().parse::<f32>()?;
        if reach.node(location)? != 1 || !initial_flow.is_finite() {
            return Err(invalid("invalid MixedFlow initial flow").into());
        }
        let blocks = flow
            .split("\nBoundary Location=")
            .skip(1)
            .map(|block| {
                block
                    .split_once('\n')
                    .ok_or_else(|| invalid("incomplete MixedFlow boundary"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let &[(upstream, inflow), (downstream, stage)] = blocks.as_slice() else {
            return Err(invalid("expected MixedFlow inflow and stage boundaries").into());
        };
        if reach.node(upstream)? != 1 || reach.node(downstream)? != reach.sections.len() {
            return Err(invalid("unexpected MixedFlow boundary locations").into());
        }
        for settings in [inflow, stage] {
            for (key, expected) in [
                ("Interval", "1HOUR"),
                ("Use DSS", "False"),
                ("Use Fixed Start Time", "False"),
                ("Is Critical Boundary", "False"),
            ] {
                if value(settings, key)? != expected {
                    return Err(invalid(&format!("unsupported MixedFlow boundary {key}")).into());
                }
            }
        }
        let mut inflow = read_series(inflow, "Flow Hydrograph")?;
        let mut stage = read_series(stage, "Stage Hydrograph")?;
        for series in [&mut inflow, &mut stage] {
            if series.len() < count || series.iter().any(|value| !value.is_finite()) {
                return Err(invalid("invalid MixedFlow hydrograph").into());
            }
            series.truncate(count);
        }
        Ok(Self {
            start,
            end,
            initial_flow,
            inflow,
            stage,
        })
    }
}

pub(crate) fn append(enc: &mut Encoder<'_>, schema: &mut Value, sources: &ProjectSources) -> R<()> {
    let plan = fs::read_to_string(&sources.plan)?;
    let flow = fs::read_to_string(&sources.unsteady)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let reach = Reach::read(&geometry)?;
    let event = Event::read(&plan, &flow, &reach)?;
    junction_hdf::append_plan(enc, schema, sources)?;
    let groups = schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing plan groups"))?;
    let parameters = groups
        .iter_mut()
        .find(|item| item["name"] == "/Plan Data/Plan Parameters")
        .and_then(|item| item["attrs"].as_array_mut())
        .ok_or_else(|| invalid("missing MixedFlow plan parameters"))?;
    for (attr, key) in [
        ("1D Partial Inertia Limit", "UNET Froude Limit"),
        ("1D Partial Inertia Power", "UNET Froude Power"),
    ] {
        parameters.push(enc.f32s(attr, &[value(&plan, key)?.parse()?], None)?);
    }
    for category in ["Flow Hydrographs", "Stage Hydrographs"] {
        groups.push(group(&format!("{CONDITIONS}/{category}"), vec![]));
    }
    let datasets = schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing geometry datasets"))?;
    for (category, index, series) in [
        ("Flow Hydrographs", 1, &event.inflow),
        ("Stage Hydrographs", reach.sections.len(), &event.stage),
    ] {
        let path = format!("{CONDITIONS}/{category}");
        let rows = series_rows(series, 60, (event.end - event.start).num_seconds())?;
        let attrs = vec![
            enc.i32s("Node Index", &[i32::try_from(index)?], false)?,
            enc.string("River", &[reach.river], false)?,
            enc.string("Reach", &[reach.name], false)?,
            enc.string("RS", &[reach.sections[index - 1].station], false)?,
            enc.string("Data Type", &["INST-VAL"], false)?,
            enc.string("Interval", &["Days"], false)?,
            enc.string("Start Date", &[&event_date(event.start)], false)?,
            enc.string("End Date", &[&event_date(event.end)], false)?,
        ];
        datasets.push(dataset(
            enc.f32s(
                &format!("{path}/{}", reach.label(index)),
                &rows,
                Some(vec![series.len(), 2]),
            )?,
            attrs,
        ));
    }
    Ok(())
}

fn decimal(value: f32) -> String {
    let text = format!("{value:.2}");
    numeric(text.trim_end_matches('0').trim_end_matches('.')).to_owned()
}

fn write_series(output: &mut String, values: &[f32]) -> R<()> {
    writeln!(output, "{:>8}", values.len())?;
    for (row, values) in values.chunks(5).enumerate() {
        let fields = values
            .iter()
            .enumerate()
            .flat_map(|(index, value)| [(row * 5 + index).to_string(), decimal(*value)])
            .collect::<Vec<_>>();
        columns(
            output,
            &fields.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    Ok(())
}

pub(crate) fn boundary(sources: &ProjectSources) -> R<Vec<u8>> {
    let project = fs::read_to_string(&sources.project)?;
    let plan = fs::read_to_string(&sources.plan)?;
    let flow = fs::read_to_string(&sources.unsteady)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let reach = Reach::read(&geometry)?;
    let event = Event::read(&plan, &flow, &reach)?;
    let short = value(&plan, "Short Identifier")?;
    if short.len() > 64
        || !short.is_ascii()
        || value(&plan, "DSS File")? != "dss"
        || value(&plan, "UNET Froude Reduction")? != "True"
    {
        return Err(invalid("unsupported MixedFlow job identifiers or flow settings").into());
    }
    let counts = "       1       1       0       0\n       0       0\n       T\n";
    let mut out = format!(
        "{BANNER}\n{counts}       1\nInitial Conditions Flow Information\n       1        Initial Profile\n"
    );
    columns(&mut out, &[&decimal(event.initial_flow), "1"])?;
    out.push_str(
        "Flow and Seasonal Roughness Flag (plan)\n       F       F\n       2       0       0\n",
    );
    columns(&mut out, &["1", &decimal(event.stage[0]), "0"])?;
    writeln!(
        out,
        "{counts}Project Title, Plan Title and Plan ShortID\n{}\n{}\n{short:<64}",
        value(&project, "Proj Title")?,
        value(&plan, "Plan Title")?,
    )?;
    let dss = sources.project.with_extension("dss");
    let dss = dss
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| invalid("invalid MixedFlow DSS output filename"))?;
    junction_boundary::job_control(&mut out, &plan, dss)?;
    writeln!(
        out,
        "Computational Time Window\n  Start Date/Time       = {}\n  End Date/Time         = {}",
        event_date(event.start),
        event_date(event.end),
    )?;
    out.push_str(concat!(
        "Initial Conditions (use restart file?)\n       F\n",
        "Log File Information\n       T-3.4E+38 3.4E+38\n",
        "Computation Level Output\n",
        "       F-3.4E+38 3.4E+38       F       F       F       F       F       F       F       F       F"
    ));
    columns(&mut out, &[value(&plan, "Mapping Interval")?])?;
    out.push_str("Mixed Flow - Acceleration term reduction based on Froude number\n");
    columns(
        &mut out,
        &[
            "T",
            value(&plan, "UNET Froude Power")?,
            value(&plan, "UNET Froude Limit")?,
            "1",
        ],
    )?;
    out.push_str(concat!(
        "Number of Gate Groups and Internal Boundaries with Gates\n       0       0       0       0\n",
        "Breach Data\n       0\nHydrograph Data\n       2\n",
        "       F       F       T       F       F               F\n",
    ));
    writeln!(out, "Upstream Flow Hydrograph - {}", reach.label(1))?;
    write_series(&mut out, &event.inflow)?;
    out.push_str(" 3.4E+38\n       F       T       F       F       F\n");
    writeln!(
        out,
        "Downstream Stage Hydrograph - {}",
        reach.label(reach.sections.len())
    )?;
    write_series(&mut out, &event.stage)?;
    out.push_str(concat!(
        "Internal Observed Stage/Flow Boundaries\n       0\n",
        "Ground Water Interflows\n       0\nOld River Diversions\n       F\n",
        "Lateral Inflows, Ungaged Lateral Inflows, Outlet TS, and Observed DSS\n       0       0       0       0\n",
        "Stage and Flow Boundary and Ungaged Areas\n       0       0\n",
        "Time Slicing Parameters\n       F\nHYDROGRAPH LOCATIONS\n",
    ));
    let mut nodes = plan
        .lines()
        .filter_map(|line| line.trim_end().strip_prefix("Stage Flow Hydrograph="))
        .map(|location| reach.node(location))
        .collect::<R<Vec<_>>>()?;
    nodes.sort_unstable();
    nodes.dedup();
    writeln!(out, " {} ", nodes.len())?;
    for row in nodes.chunks(10) {
        let fields = row.iter().map(ToString::to_string).collect::<Vec<_>>();
        columns(
            &mut out,
            &fields.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    out.push_str("Rules (number of rule sets, number of lookbacks, number of tables)\n       0       0       0\nExtra Commands\n       0\n");
    Ok(out.replace('\n', "\r\n").into_bytes())
}
