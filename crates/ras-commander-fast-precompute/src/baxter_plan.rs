//! Stock unsteady Baxter p02 event and boundary records.

use crate::{
    CONDITIONS, Encoder, R,
    bald_eagle_1d::{self, Station, fields, records, series},
    dataset, event_date, group, invalid, junction_boundary, junction_hdf, parse_dates, series_rows,
    source::{ProjectSources, read_ras_text},
    stock_1d::BANNER,
    stock_1d_execution::{columns, numeric},
    value,
};
use hdf5_reader::Hdf5File;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
};

pub(crate) const PROFILE: &str = "baxter-7.0.2-1d-p02";
const NODES: &str = "/Geometry/GeomPreprocess/Node Info/Node Attributes";

pub(crate) fn require_geometry(schema: &Value, directory: &std::path::Path) -> R<()> {
    if crate::geometry_source::schema_fingerprint_with_fill_values(schema, directory)?
        != "57734bea2eb5d6e9740d9cfbbc5e8a429e1e9d9e6fd3576492d8c153994f2e20"
        && !crate::provenance_pin::admits(crate::provenance_pin::BAXTER_P02, schema, directory)?
    {
        return Err(invalid("Baxter requires its qualified refreshed 7.0.2 geometry cache").into());
    }
    Ok(())
}

pub(crate) fn require_profile(sources: &ProjectSources, manifest: &Value) -> R<()> {
    if sources.plan_number != "02"
        || sources.geometry_number != "02"
        || !sources.english
        || sources.sediment_active
        || sources.projection.is_some()
        || sources.gridded_dss.is_some()
    {
        return Err(invalid("unsupported stock Baxter plan").into());
    }
    for (role, digest) in [
        (
            "project",
            "c2c76e6f1970fcc87b2b521459fee6cd542b290465f40312d2ce61a08b2603a4",
        ),
        (
            "plan",
            "7188a00e38a9dcc58ccc247a34b6eadaf8828492f979e7fb3a21d0ff2afe46d0",
        ),
        (
            "geometry",
            "2566fa787a1a93c768a0de80b814e397b49613e10282150a4997a04cba62a395",
        ),
        (
            "unsteady",
            "7cadfee76e88a57155c2fac8af2851e93f9c69d5ddd3f2ddafe730f682b88eef",
        ),
    ] {
        if !crate::project_revision::role_matches(sources, manifest, role, digest) {
            return Err(invalid(&format!("unqualified Baxter {role} revision")).into());
        }
    }
    Ok(())
}

struct Boundaries<'a> {
    inflows: Vec<(Station<'a>, &'a str)>,
    outlet: (Station<'a>, &'a str),
}

fn boundaries(flow: &str) -> R<Boundaries<'_>> {
    let mut inflows = Vec::new();
    let mut outlet = None;
    for record in flow.split("\nBoundary Location=").skip(1) {
        let (header, control) = record
            .split_once('\n')
            .ok_or_else(|| invalid("missing Baxter boundary settings"))?;
        let fields = header.split(',').map(str::trim).collect::<Vec<_>>();
        let [river, reach, station, tail @ ..] = fields.as_slice() else {
            return Err(invalid("incomplete Baxter boundary location").into());
        };
        if tail.iter().any(|entry| !entry.is_empty()) {
            return Err(invalid("unsupported Baxter boundary location").into());
        }
        let binding = [*river, *reach, *station];
        if value(control, "Flow Hydrograph").is_ok() {
            inflows.push((binding, control));
        } else {
            let [slope, flag] = crate::bald_eagle_1d::fields(value(control, "Friction Slope")?)?;
            if flag != "0" || outlet.replace((binding, slope)).is_some() {
                return Err(invalid("unsupported Baxter downstream condition").into());
            }
        }
    }
    if inflows.len() != 2 {
        return Err(invalid("Baxter requires two upstream flow boundaries").into());
    }
    Ok(Boundaries {
        inflows,
        outlet: outlet.ok_or_else(|| invalid("missing Baxter normal-depth outlet"))?,
    })
}

fn storage_initials(flow: &str) -> R<Vec<(&str, &str)>> {
    records(flow, "Initial Storage Elev")
        .map(|row| fields(row).map(|[name, elevation]| (name, elevation)))
        .collect()
}

pub(crate) fn append(enc: &mut Encoder<'_>, schema: &mut Value, sources: &ProjectSources) -> R<()> {
    junction_hdf::append_plan_with_output_interval(enc, schema, sources, "Mapping Interval")?;
    let flow = read_ras_text(&sources.unsteady)?;
    let plan = read_ras_text(&sources.plan)?;
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let (start, end) = parse_dates(&plan)?;
    let bc = boundaries(&flow)?;
    let mut entries = Vec::new();
    let flow_group = format!("{CONDITIONS}/Flow Hydrographs");
    for (station, body) in bc.inflows {
        let [river, reach, rs] = station;
        let (step, data) = series(body, "Flow Hydrograph", None, start, end)?;
        let rows = series_rows(&data, step, (end - start).num_seconds())?;
        let mut attrs = bald_eagle_1d::binding(enc, &file, station)?;
        for (name, text) in [
            ("Data Type", "INST-VAL"),
            ("Interval", "Days"),
            ("Start Date", &event_date(start)),
            ("End Date", &event_date(end)),
        ] {
            attrs.push(enc.string(name, &[text], false)?);
        }
        let path = format!("{flow_group}/River: {river}  Reach: {reach}  RS: {rs}");
        entries.push(dataset(
            enc.f32s(&path, &rows, Some(vec![rows.len() / 2, 2]))?,
            attrs,
        ));
    }
    let (station, slope) = bc.outlet;
    let [river, reach, rs] = station;
    let normal_group = format!("{CONDITIONS}/Normal Depths");
    let path = format!("{normal_group}/River: {river}  Reach: {reach}  RS: {rs}");
    let attrs = bald_eagle_1d::binding(enc, &file, station)?;
    entries.push(dataset(
        enc.f32s(&path, &[slope.parse()?], Some(vec![1]))?,
        attrs,
    ));
    entries.extend(bald_eagle_1d::computed_storage_data(
        enc,
        &storage_initials(&flow)?,
    )?);
    schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing Baxter groups"))?
        .extend([group(&flow_group, vec![]), group(&normal_group, vec![])]);
    schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing Baxter datasets"))?
        .extend(entries);
    Ok(())
}

fn hydrograph_locations(nodes: &[[&str; 5]]) -> R<BTreeSet<usize>> {
    let mut reaches = BTreeMap::new();
    let mut bridges = Vec::new();
    for (index, [river, reach, _, kind, _]) in nodes.iter().enumerate() {
        if *kind == "Cross Section" {
            let pair = reaches
                .entry((*river, *reach))
                .or_insert((index + 1, index + 1));
            pair.1 = index + 1;
        } else if *kind == "Bridge" {
            bridges.push(index);
        }
    }
    let mut output = reaches
        .values()
        .flat_map(|(first, last)| [*first, *last])
        .collect::<BTreeSet<_>>();
    if reaches.len() != 3 || bridges.len() != 5 {
        return Err(invalid("unexpected Baxter bridge and reach counts").into());
    }
    for index in bridges {
        if index == 0
            || index + 1 == nodes.len()
            || nodes[index - 1][3] != "Cross Section"
            || nodes[index + 1][3] != "Cross Section"
        {
            return Err(invalid("missing Baxter bridge approach cross sections").into());
        }
        output.extend([index, index + 2]);
    }
    Ok(output)
}

pub(crate) fn boundary(sources: &ProjectSources) -> R<Vec<u8>> {
    let project = read_ras_text(&sources.project)?;
    let plan = read_ras_text(&sources.plan)?;
    let flow = read_ras_text(&sources.unsteady)?;
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let table = file.dataset(NODES)?;
    let raw = table.read_raw_bytes()?;
    let nodes = bald_eagle_1d::boundary::node_records(&table, &raw)?;
    let bc = boundaries(&flow)?;
    let (_, slope) = bc.outlet;
    let (start, end) = parse_dates(&plan)?;
    let mut initials = records(&flow, "Initial Flow Loc")
        .map(|row| {
            let [river, reach, station, flow] = fields(row)?;
            Ok((
                junction_hdf::node_index(&table, [river, reach, station])?,
                numeric(flow),
            ))
        })
        .collect::<R<Vec<_>>>()?;
    initials.sort_unstable_by_key(|(node, _)| *node);
    let n = initials.len();
    let header = format!("       1{n:>8}       0       0\n       0       0\n       F\n");
    let mut out = format!(
        "{BANNER}\n{header}       1\nInitial Conditions Flow Information\n{n:>8}        Initial Profile\n"
    );
    let fields = initials
        .iter()
        .flat_map(|(node, flow)| [flow.to_string(), node.to_string()])
        .collect::<Vec<_>>();
    columns(
        &mut out,
        &fields.iter().map(String::as_str).collect::<Vec<_>>(),
    )?;
    out.push_str("Flow and Seasonal Roughness Flag (plan)\n       F       F\n");
    for _ in &bc.inflows {
        columns(&mut out, &["2", "0", "0"])?;
    }
    columns(&mut out, &["3", "0", numeric(slope)])?;
    for (_, elevation) in storage_initials(&flow)? {
        columns(&mut out, &[numeric(elevation)])?;
    }
    let short = value(&plan, "Short Identifier")?;
    writeln!(
        out,
        "{header}Project Title, Plan Title and Plan ShortID\n{}\n{}\n{short:<64}",
        value(&project, "Proj Title")?,
        value(&plan, "Plan Title")?,
    )?;
    junction_boundary::job_control(&mut out, &plan, "Baxter.dss")?;
    writeln!(
        out,
        concat!(
            "Computational Time Window\n  Start Date/Time       = {}\n  End Date/Time         = {}\n",
            "Initial Conditions (use restart file?)\n       F\nLog File Information\n",
            "       T-3.4E+38 3.4E+38\nComputation Level Output\n",
            "       F-3.4E+38 3.4E+38       F       F       F       F       F       F       F       F       F{:>8}",
        ),
        event_date(start),
        event_date(end),
        value(&plan, "Mapping Interval")?,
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
    out.push_str(concat!(
        "Number of Gate Groups and Internal Boundaries with Gates\n       0       0       0       0\n",
        "Breach Data\n       0\nHydrograph Data\n",
    ));
    columns(&mut out, &[&bc.inflows.len().to_string()])?;
    for ([river, reach, station], body) in bc.inflows {
        writeln!(
            out,
            "       F       F       T       F       F               F\nUpstream Flow Hydrograph - River: {river}  Reach: {reach}  RS: {station}",
        )?;
        let (step, data) = series(body, "Flow Hydrograph", None, start, end)?;
        bald_eagle_1d::boundary::time_rows(&mut out, &data, step, (end - start).num_seconds())?;
        out.push_str(" 3.4E+38\n");
    }
    writeln!(
        out,
        "       F       F       F       T       F\nDownstream Normal Depth\n{:>8}",
        numeric(slope)
    )?;
    out.push_str(concat!(
        "Internal Observed Stage/Flow Boundaries\n       0\nGround Water Interflows\n       0\n",
        "Old River Diversions\n       F\nLateral Inflows, Ungaged Lateral Inflows, Outlet TS, and Observed DSS\n",
        "       0       0       0       0\nStage and Flow Boundary and Ungaged Areas\n       0       0\n",
        "Time Slicing Parameters\n       F\nHYDROGRAPH LOCATIONS\n",
    ));
    let outputs = hydrograph_locations(&nodes)?
        .into_iter()
        .map(|node| node.to_string())
        .collect::<Vec<_>>();
    writeln!(out, " {} ", outputs.len())?;
    for row in outputs.chunks(10) {
        columns(
            &mut out,
            &row.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    out.push_str("Rules (number of rule sets, number of lookbacks, number of tables)\n       0       0       0\nExtra Commands\n       0\n");
    Ok(out.replace('\n', "\r\n").into_bytes())
}
