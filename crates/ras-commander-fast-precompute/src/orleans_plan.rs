//! HEC-RAS 7.0.2 plan and event data for the Orleans Parish unsteady example.

use crate::{
    CONDITIONS, Encoder, R, dataset, event_date, geometry_source, group, invalid, junction_hdf,
    parse_dates,
    pumps_plan::{self, fields},
    read_series, series_rows,
    source::ProjectSources,
    stock_1d, value,
};
use hdf5_reader::Hdf5File;
use serde_json::Value;
use std::{fs, path::Path};

pub(crate) const PROFILE: &str = "orleans-7.0.2-1d-p02";
const NODES: &str = "/Geometry/GeomPreprocess/Node Info/Node Attributes";

pub(crate) fn require_profile(sources: &ProjectSources, manifest: &Value) -> R<()> {
    if !sources.english
        || sources.sediment_active
        || sources.projection.is_some()
        || sources.gridded_dss.is_some()
        || sources.project.file_name().and_then(|name| name.to_str()) != Some("OrleansEx.prj")
        || sources.plan_number != "02"
        || sources.geometry_number != "04"
    {
        return Err(invalid("unsupported Orleans p02 source settings").into());
    }
    for (role, hash) in [
        (
            "project",
            "fc3db1e3f94bb1a54dfdcbffeb81207db84b54a9368a46af4ffc387229fcbee0",
        ),
        (
            "plan",
            "9d000172fbbdad9141b61c75eda18d2fd5d38c9096bc9fceb4e694335316d576",
        ),
        (
            "geometry",
            "03e67da6642b9320f329ff17fd38bd227692b1fc3913229b897b6baaea52dffb",
        ),
        (
            "unsteady",
            "9e9668f0e5ad8c8b1ae68da68425a69be52133111554a6754a2beaf593dcad1f",
        ),
    ] {
        if manifest["inputs"][role]["sha256"] != hash {
            return Err(invalid(&format!("unqualified Orleans p02 {role} revision")).into());
        }
    }
    Ok(())
}

pub(crate) fn require_geometry(schema: &Value, dir: &Path) -> R<()> {
    if geometry_source::schema_fingerprint_with_fill_values(schema, dir)?
        != "f1697b27d5836e7e1be841287d63f44947bc30dd01fed37bceb546a01c4beb7c"
    {
        return Err(
            invalid("Orleans p02 requires its qualified HEC-RAS 7.0.2 geometry cache").into(),
        );
    }
    Ok(())
}

pub(crate) fn blocks(flow: &str) -> R<Vec<(&str, &str)>> {
    flow.split("\nBoundary Location=")
        .skip(1)
        .map(|block| {
            block
                .split_once('\n')
                .ok_or_else(|| invalid("missing Orleans boundary settings").into())
        })
        .collect()
}

pub(crate) fn storage_initial(flow: &str) -> R<Vec<(&str, f32)>> {
    let mut values = pumps_plan::records(flow, "Initial Storage Elev")
        .map(|record| {
            let parts = fields(record);
            let &[name, elevation] = parts.as_slice() else {
                return Err(invalid("invalid Orleans storage initial conditions").into());
            };
            Ok((name, elevation.parse()?))
        })
        .collect::<R<Vec<_>>>()?;
    values.sort_by_key(|&(name, _)| name);
    if values.len() != 8 || values.windows(2).any(|pair| pair[0].0 == pair[1].0) {
        return Err(invalid("invalid Orleans storage initial dataset count").into());
    }
    Ok(values)
}

pub(crate) fn event_hours(plan: &str) -> R<usize> {
    let (start, end) = parse_dates(plan)?;
    let event = end - start;
    if start >= end || event.num_seconds() % 3600 != 0 {
        return Err(invalid("Orleans requires an hour-aligned event window").into());
    }
    Ok(usize::try_from(event.num_hours())?)
}

pub(crate) fn hydrograph(settings: &str, name: &str, hours: usize) -> R<Vec<f32>> {
    if value(settings, "Use DSS")? != "False"
        || value(settings, "Use Fixed Start Time")? != "False"
        || value(settings, "Is Critical Boundary")? != "False"
        || value(settings, "Interval")? != "1HOUR"
    {
        return Err(invalid("unsupported Orleans hydrograph time or source settings").into());
    }
    let input = read_series(settings, name)?;
    let series = input
        .get(..=hours)
        .ok_or_else(|| invalid("short Orleans hydrograph"))?;
    if series.iter().any(|value| !value.is_finite()) {
        return Err(invalid("nonfinite Orleans hydrograph ordinate").into());
    }
    Ok(series.to_vec())
}

fn append_breach(enc: &mut Encoder<'_>, schema: &mut Value, plan: &str) -> R<()> {
    let mut breaches = Vec::new();
    for block in plan.split("\nBreach Loc=").skip(1) {
        let (location, parameters) = block
            .split_once('\n')
            .ok_or_else(|| invalid("missing Orleans breach settings"))?;
        let parts = fields(location);
        let &[river, reach, station, active, ""] = parts.as_slice() else {
            return Err(invalid("invalid Orleans breach location").into());
        };
        if active == "False" {
            continue;
        }
        if active != "True" || value(parameters, "Breach Method")? != "0" {
            return Err(invalid("unsupported Orleans breach method").into());
        }
        let part = fields(value(parameters, "Breach Geom")?);
        let &[_, width, _, left, right, ..] = part.as_slice() else {
            return Err(invalid("missing Orleans breach dimensions").into());
        };
        breaches.push((
            format!("Lateral Structure|{river}|{reach}|{station}"),
            width.parse::<f32>()?,
            [left.parse::<f32>()?, right.parse::<f32>()?],
        ));
    }
    let [(name, width, slopes)] = breaches.as_slice() else {
        return Err(invalid("Orleans p02 expects one active lateral breach").into());
    };
    let path = "/Plan Data/Breach Data";
    schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing Orleans geometry groups"))?
        .push(group(path, vec![]));
    schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing Orleans geometry datasets"))?
        .extend([
            dataset(
                enc.f32s(&format!("{path}/Bottom Widths"), &[*width], Some(vec![1]))?,
                vec![],
            ),
            dataset(enc.string(&format!("{path}/Names"), &[name], true)?, vec![]),
            dataset(
                enc.f32s(&format!("{path}/Side Slopes"), slopes, Some(vec![1, 2]))?,
                vec![],
            ),
        ]);
    Ok(())
}

pub(crate) fn append(enc: &mut Encoder<'_>, schema: &mut Value, sources: &ProjectSources) -> R<()> {
    let plan = fs::read_to_string(&sources.plan)?;
    let flow = fs::read_to_string(&sources.unsteady)?;
    let cache = Hdf5File::open(&sources.geometry_hdf)?;
    let nodes = cache.dataset(NODES)?;
    if value(&flow, "Use Restart")? != "0" {
        return Err(invalid("Orleans p02 requires computed initial conditions").into());
    }
    junction_hdf::append_plan_with_output_interval(enc, schema, sources, "Mapping Interval")?;
    append_breach(enc, schema, &plan)?;
    let groups = schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing Orleans geometry groups"))?;
    groups.extend([
        group(&format!("{CONDITIONS}/Flow Hydrographs"), vec![]),
        group(&format!("{CONDITIONS}/Stage Hydrographs"), vec![]),
    ]);
    let datasets = schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing Orleans geometry datasets"))?;
    stock_1d::append_storage_initial(enc, datasets, &storage_initial(&flow)?)?;
    let hours = event_hours(&plan)?;
    let (start, end) = parse_dates(&plan)?;
    let mut counts = [0, 0];
    for (location, settings) in blocks(&flow)? {
        let record = fields(location);
        let [river, reach, station, "", "", "", "", ""] = record.as_slice() else {
            continue;
        };
        let mode = if settings
            .lines()
            .any(|line| line.starts_with("Flow Hydrograph="))
        {
            0
        } else if settings
            .lines()
            .any(|line| line.starts_with("Stage Hydrograph="))
        {
            1
        } else {
            continue;
        };
        let [series, group] = [
            ["Flow Hydrograph", "Flow Hydrographs"],
            ["Stage Hydrograph", "Stage Hydrographs"],
        ][mode];
        let input = hydrograph(settings, series, hours)?;
        let rows = series_rows(&input, 60, (end - start).num_seconds())?;
        let path = format!("{CONDITIONS}/{group}/River: {river}  Reach: {reach}  RS: {station}");
        let attrs = [
            ("River", *river),
            ("Reach", *reach),
            ("RS", *station),
            ("Data Type", "INST-VAL"),
            ("Interval", "Days"),
            ("Start Date", &event_date(start)),
            ("End Date", &event_date(end)),
        ];
        let mut attrs = attrs
            .into_iter()
            .map(|(name, data)| enc.string(name, &[data], false))
            .collect::<R<Vec<_>>>()?;
        attrs.push(enc.i32s(
            "Node Index",
            &[junction_hdf::node_index(&nodes, [river, reach, station])?],
            false,
        )?);
        datasets.push(dataset(
            enc.f32s(&path, &rows, Some(vec![input.len(), 2]))?,
            attrs,
        ));
        counts[mode] += 1;
    }
    if counts != [5, 1] {
        return Err(invalid("unexpected Orleans p02 boundary counts").into());
    }
    Ok(())
}

pub(crate) fn compile(
    enc: &mut Encoder<'_>,
    schema: &mut Value,
    sources: &ProjectSources,
) -> R<crate::sidecar::Sidecars> {
    append(enc, schema, sources)?;
    Ok(crate::sidecar::Sidecars {
        boundary: crate::orleans_boundary::compile(sources)?,
        execution: crate::orleans_execution::compile(sources)?,
    })
}
