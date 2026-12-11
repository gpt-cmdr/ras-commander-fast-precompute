//! Authored HEC-RAS 7.0.2 groundwater boundary handoff for GroundwaterInterac.

use crate::{
    Encoder, R, dataset, event_date,
    geometry_source::schema_fingerprint_with_fill_values,
    group, invalid, junction_boundary, junction_hdf,
    muncie_event::cross_section_coordinates,
    parse_dates, read_series, series_rows,
    source::ProjectSources,
    stock_1d::{BANNER, append_storage_initial, decimal, render_hourly_series, storage_node},
    stock_1d_execution::{columns, numeric},
    value,
};
use chrono::NaiveDateTime;
use hdf5_reader::{Dataset, Hdf5File};
use serde_json::Value;
use std::{fmt::Write, fs, path::Path};

pub(crate) const PROFILE: &str = "groundwater-interaction-7.0.2-1d";
const BOUNDARIES: &str = "/Event Conditions/Unsteady/Boundary Conditions";
const NODES: &str = "/Geometry/GeomPreprocess/Node Info/Node Attributes";
type Location<'a> = [&'a str; 3];

pub(crate) fn require_profile(sources: &ProjectSources, manifest: &Value) -> R<()> {
    let (plan_hash, geometry_hash) = match (
        sources.plan_number.as_str(),
        sources.geometry_number.as_str(),
    ) {
        ("01", "01") => (
            "1c38fc93eecdbf182ad99247bf5e98587f4a4e7fc8f4da19a44d3d44e4ef4622",
            "f05fc5c153c8af7874855c74ede05e5f735723763c171b4e8f38a0915da5f6e1",
        ),
        ("02", "02") => (
            "362a2fe00b647b28b32ea4dcf42e533309233a8a5febdef760b213d83ec16024",
            "2a2c5263176ea647a37a608bcbad806e955884f6a0ad629e43957419233dcb2b",
        ),
        _ => return Err(invalid("unsupported stock GroundwaterInterac plan").into()),
    };
    if sources.project.file_name().and_then(|name| name.to_str()) != Some("GroundwaterInterac.prj")
        || !sources.english
        || sources.sediment_active
        || sources.mapper.is_some()
        || sources.projection.is_some()
        || sources.gridded_dss.is_some()
    {
        return Err(invalid("unsupported stock GroundwaterInterac profile").into());
    }
    for (role, hash) in [
        (
            "project",
            "3170d3367e2a73c92011dd9b9a619dd6e6d530bb03ae4e0706fe4d31800b987d",
        ),
        ("plan", plan_hash),
        ("geometry", geometry_hash),
        (
            "unsteady",
            "87ac4df5ceb3db8d842df8cb2806e0d37ebbf6c885fbeeb87cc8e22d6c73c461",
        ),
    ] {
        if manifest["inputs"][role]["sha256"] != hash {
            return Err(invalid(&format!("unqualified GroundwaterInterac {role} revision")).into());
        }
    }
    Ok(())
}

pub(crate) fn require_geometry(
    schema: &Value,
    directory: &Path,
    sources: &ProjectSources,
) -> R<()> {
    let expected = match sources.geometry_number.as_str() {
        "01" => "01b8a230e9161ab05b778f920e206f8abb15b7efde704c36a6b43bb8e72c4f32",
        "02" => "8fb0ebf9fc6001ebb35ac446896e2b9578367417a36ee9b9fb75bc3066b7781b",
        _ => return Err(invalid("unsupported GroundwaterInterac geometry").into()),
    };
    if schema_fingerprint_with_fill_values(schema, directory)? != expected {
        return Err(
            invalid("GroundwaterInterac requires the qualified 7.0.2 geometry cache").into(),
        );
    }
    Ok(())
}

fn fields<const N: usize>(record: &str) -> R<[&str; N]> {
    record
        .split(',')
        .map(str::trim)
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| invalid("invalid GroundwaterInterac record").into())
}

fn records<'a>(text: &'a str, prefix: &'a str) -> impl Iterator<Item = &'a str> {
    text.lines()
        .filter_map(move |line| line.strip_prefix(prefix))
}

fn label([river, reach, station]: Location<'_>) -> String {
    format!("River: {river}  Reach: {reach}  RS: {station}")
}

fn hourly(body: &str, kind: &str, duration: i64) -> R<Vec<f32>> {
    if value(body, "Interval")? != "1HOUR" {
        return Err(invalid("expected an hourly GroundwaterInterac time series").into());
    }
    for key in ["Use DSS", "Use Fixed Start Time", "Is Critical Boundary"] {
        if value(body, key)? != "False" {
            return Err(invalid("expected inline GroundwaterInterac time series").into());
        }
    }
    let values = read_series(body, kind)?;
    if values.iter().any(|value| !value.is_finite()) {
        return Err(invalid("nonfinite GroundwaterInterac time series").into());
    }
    series_rows(&values, 60, duration)
}

fn positive(value: &str) -> R<f32> {
    let number: f32 = value.parse()?;
    if !number.is_finite() || number <= 0.0 {
        return Err(invalid("expected a positive GroundwaterInterac parameter").into());
    }
    Ok(number)
}

enum GroundwaterLocation<'a> {
    Reach(Location<'a>, &'a str),
    Storage(&'a str),
}

impl GroundwaterLocation<'_> {
    fn nodes(&self, nodes: &Dataset, raw: &[u8]) -> R<(i32, i32)> {
        match *self {
            Self::Reach(from, to) => {
                let upstream = junction_hdf::node_index(nodes, from)?;
                let downstream = junction_hdf::node_index(nodes, [from[0], from[1], to])?;
                if upstream >= downstream {
                    return Err(invalid("reversed GroundwaterInterac river station range").into());
                }
                Ok((upstream, downstream))
            }
            Self::Storage(area) => Ok((storage_node(nodes, raw, area)?, 0)),
        }
    }
}

struct Groundwater<'a> {
    location: GroundwaterLocation<'a>,
    permeability_hourly: f32,
    permeability_daily: f32,
    distance: f32,
    stages: Vec<f32>,
}

struct Event<'a> {
    start: NaiveDateTime,
    end: NaiveDateTime,
    flows: Vec<(Location<'a>, Vec<f32>)>,
    normal_depth: (Location<'a>, f32),
    groundwater: Vec<Groundwater<'a>>,
    initial_flow: Vec<(Location<'a>, &'a str)>,
    storage: Vec<(&'a str, f32)>,
}

fn read_event<'a>(plan: &str, flow: &'a str, geometry: &'a str) -> R<Event<'a>> {
    if value(flow, "Use Restart")? != "0" {
        return Err(invalid("expected computed GroundwaterInterac startup").into());
    }
    let (start, end) = parse_dates(plan)?;
    let duration = (end - start).num_seconds();
    let mut flows = Vec::new();
    let mut normal_depth = None;
    let mut groundwater = Vec::new();
    for block in flow.split("\nBoundary Location=").skip(1) {
        let (header, body) = block
            .split_once('\n')
            .ok_or_else(|| invalid("missing GroundwaterInterac boundary body"))?;
        let parts = fields(header)?;
        if value(body, "Ground Water Interflow").is_ok() {
            let location = match parts {
                ["", "", "", "", "", area, ""] if !area.is_empty() => {
                    GroundwaterLocation::Storage(area)
                }
                [river, reach, from, to, "", "", ""]
                    if [river, reach, from, to].iter().all(|s| !s.is_empty()) =>
                {
                    GroundwaterLocation::Reach([river, reach, from], to)
                }
                _ => {
                    return Err(
                        invalid("unsupported GroundwaterInterac groundwater location").into(),
                    );
                }
            };
            groundwater.push(Groundwater {
                location,
                permeability_hourly: positive(value(body, "Ground Water Darcy K")?)?,
                // Read the authored daily value directly. Widening the stored
                // hourly float and multiplying would round some records differently.
                permeability_daily: positive(value(body, "Ground Water Darcy K/day")?)?,
                distance: positive(value(body, "Ground Water Darcy Distance")?)?,
                stages: hourly(body, "Ground Water Interflow", duration)?,
            });
        } else {
            let [river, reach, station, "", "", "", ""] = parts else {
                return Err(invalid("invalid GroundwaterInterac cross-section boundary").into());
            };
            let location = [river, reach, station];
            if location.iter().any(|value| value.is_empty()) {
                return Err(invalid("missing GroundwaterInterac cross-section location").into());
            }
            if let Ok(slope) = value(body, "Friction Slope") {
                if normal_depth.replace((location, positive(slope)?)).is_some() {
                    return Err(invalid("duplicate GroundwaterInterac downstream boundary").into());
                }
            } else {
                flows.push((location, hourly(body, "Flow Hydrograph", duration)?));
            }
        }
    }
    let normal_depth = normal_depth.ok_or_else(|| invalid("missing GroundwaterInterac outlet"))?;
    let initial_flow = records(flow, "Initial Flow Loc=")
        .map(|record| {
            let [river, reach, station, discharge] = fields(record)?;
            positive(discharge)?;
            Ok(([river, reach, station], discharge))
        })
        .collect::<R<Vec<_>>>()?;
    let storage = records(geometry, "Storage Area=")
        .map(|record| {
            let (name, _) = record
                .split_once(',')
                .ok_or_else(|| invalid("invalid storage area"))?;
            let name = name.trim();
            if name.is_empty() || !name.is_ascii() || name.len() > 16 {
                return Err(invalid("invalid GroundwaterInterac storage-area name").into());
            }
            let mut rows = records(flow, "Initial Storage Elev=")
                .filter_map(|entry| entry.split_once(','))
                .filter(|(key, _)| key.trim() == name);
            let (_, initial) = rows
                .next()
                .ok_or_else(|| invalid("missing initial storage elevation"))?;
            if rows.next().is_some() {
                return Err(invalid("duplicate GroundwaterInterac initial stage").into());
            }
            Ok((name, positive(initial.trim())?))
        })
        .collect::<R<Vec<_>>>()?;
    // The two plans share u01. Apply storage boundaries only where the
    // selected geometry contains their storage areas.
    groundwater.retain(|boundary| match boundary.location {
        GroundwaterLocation::Reach(..) => true,
        GroundwaterLocation::Storage(name) => storage.iter().any(|(area, _)| *area == name),
    });
    let reach_boundaries = groundwater
        .iter()
        .filter(|boundary| matches!(boundary.location, GroundwaterLocation::Reach(..)))
        .count();
    if flows.len() != 2
        || initial_flow.len() != 3
        || reach_boundaries != 2
        || groundwater.len() != reach_boundaries + storage.len()
    {
        return Err(invalid("unexpected GroundwaterInterac boundary layout").into());
    }
    Ok(Event {
        start,
        end,
        flows,
        normal_depth,
        groundwater,
        initial_flow,
        storage,
    })
}

fn series_attributes(
    enc: &mut Encoder<'_>,
    start: NaiveDateTime,
    end: NaiveDateTime,
) -> R<Vec<Value>> {
    Ok(vec![
        enc.string("Data Type", &["INST-VAL"], false)?,
        enc.string("Interval", &["Days"], false)?,
        enc.string("Start Date", &[&event_date(start)], false)?,
        enc.string("End Date", &[&event_date(end)], false)?,
    ])
}

fn bind_section(
    enc: &mut Encoder<'_>,
    coordinates: Option<&Hdf5File>,
    index: i32,
    loc: Location<'_>,
) -> R<Vec<Value>> {
    let mut attributes = vec![
        enc.i32s("Node Index", &[index], false)?,
        enc.string("River", &[loc[0]], false)?,
        enc.string("Reach", &[loc[1]], false)?,
        enc.string("RS", &[loc[2]], false)?,
    ];
    if let Some(file) = coordinates {
        attributes.push(cross_section_coordinates(file, enc, loc)?);
    }
    Ok(attributes)
}

pub(crate) fn append(enc: &mut Encoder<'_>, schema: &mut Value, sources: &ProjectSources) -> R<()> {
    let plan = fs::read_to_string(&sources.plan)?;
    let flow = fs::read_to_string(&sources.unsteady)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let event = read_event(&plan, &flow, &geometry)?;
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let coordinates = (sources.geometry_number == "01").then_some(&file);
    let nodes = file.dataset(NODES)?;
    let raw = nodes.read_raw_bytes()?;
    junction_hdf::append_plan_with_output_interval(
        enc,
        schema,
        sources,
        if value(&plan, "Mapping Interval").is_ok() {
            "Mapping Interval"
        } else {
            "Output Interval"
        },
    )?;
    let groups = schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing GroundwaterInterac HDF groups"))?;
    for key in ["Flow Hydrographs", "Normal Depths", "Ground Water Inflows"] {
        groups.push(group(&format!("{BOUNDARIES}/{key}"), vec![]));
    }
    let datasets = schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing GroundwaterInterac HDF datasets"))?;
    for (location, rows) in &event.flows {
        let mut attrs = bind_section(
            enc,
            coordinates,
            junction_hdf::node_index(&nodes, *location)?,
            *location,
        )?;
        attrs.extend(series_attributes(enc, event.start, event.end)?);
        let path = format!("{BOUNDARIES}/Flow Hydrographs/{}", label(*location));
        datasets.push(dataset(
            enc.f32s(&path, rows, Some(vec![rows.len() / 2, 2]))?,
            attrs,
        ));
    }
    let (location, slope) = event.normal_depth;
    let attrs = bind_section(
        enc,
        coordinates,
        junction_hdf::node_index(&nodes, location)?,
        location,
    )?;
    let path = format!("{BOUNDARIES}/Normal Depths/{}", label(location));
    datasets.push(dataset(enc.f32s(&path, &[slope], Some(vec![1]))?, attrs));
    for boundary in &event.groundwater {
        let (from, _) = boundary.location.nodes(&nodes, &raw)?;
        let (name, mut attrs) = match boundary.location {
            GroundwaterLocation::Reach(location, lower) => {
                let mut attrs = bind_section(enc, coordinates, from, location)?;
                attrs.push(enc.string("Lower RS", &[lower], false)?);
                (format!("{} to {lower}", label(location)), attrs)
            }
            GroundwaterLocation::Storage(area) => (
                format!("SA: {area}"),
                vec![
                    enc.i32s("Node Index", &[from], false)?,
                    enc.string("Storage Area", &[area], false)?,
                ],
            ),
        };
        attrs.extend(series_attributes(enc, event.start, event.end)?);
        attrs.push(enc.f32s("Ground Water Darcy K", &[boundary.permeability_daily], None)?);
        attrs.push(enc.f32s("Ground Water Distance", &[boundary.distance], None)?);
        let path = format!("{BOUNDARIES}/Ground Water Inflows/{name}");
        let rows = &boundary.stages;
        datasets.push(dataset(
            enc.f32s(&path, rows, Some(vec![rows.len() / 2, 2]))?,
            attrs,
        ));
    }
    if !event.storage.is_empty() {
        append_storage_initial(enc, datasets, &event.storage)?;
    }
    Ok(())
}

pub(crate) fn boundary(sources: &ProjectSources) -> R<Vec<u8>> {
    let project = fs::read_to_string(&sources.project)?;
    let plan = fs::read_to_string(&sources.plan)?;
    let flow = fs::read_to_string(&sources.unsteady)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let event = read_event(&plan, &flow, &geometry)?;
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let nodes = file.dataset(NODES)?;
    let raw = nodes.read_raw_bytes()?;
    let name = sources
        .project
        .file_stem()
        .and_then(|f| f.to_str())
        .ok_or_else(|| invalid("missing GroundwaterInterac project basename"))?;
    let short = value(&plan, "Short Identifier")?;
    if !short.is_ascii() || short.len() > 64 || value(&plan, "DSS File")? != "dss" {
        return Err(invalid("invalid GroundwaterInterac plan identifiers").into());
    }
    let counts = format!(
        "       1{:>8}       0       0\n       0       0\n       F\n",
        event.initial_flow.len()
    );
    let mut out = format!(
        "{BANNER}\n{counts}       1\nInitial Conditions Flow Information\n{:>8}        Initial Profile\n",
        event.initial_flow.len(),
    );
    let mut initials = Vec::new();
    for (location, discharge) in &event.initial_flow {
        initials.extend([
            (*discharge).to_owned(),
            junction_hdf::node_index(&nodes, *location)?.to_string(),
        ]);
    }
    columns(
        &mut out,
        &initials.iter().map(String::as_str).collect::<Vec<_>>(),
    )?;
    out.push_str("Flow and Seasonal Roughness Flag (plan)\n       F       F\n");
    for _ in &event.flows {
        columns(&mut out, &["2", "0", "0"])?;
    }
    let slope = event.normal_depth.1.to_string();
    let slope = numeric(&slope);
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
    junction_boundary::job_control(&mut out, &plan, &format!("{name}.dss"))?;
    writeln!(
        out,
        "Computational Time Window\n  Start Date/Time       = {}\n  End Date/Time         = {}",
        event_date(event.start),
        event_date(event.end)
    )?;
    out.push_str(concat!(
        "Initial Conditions (use restart file?)\n       F\nLog File Information\n",
        "       T-3.4E+38 3.4E+38\nComputation Level Output\n",
        "       F-3.4E+38 3.4E+38       F       F       F       F       F       F       F       F       F",
    ));
    columns(&mut out, &[value(&plan, "Output Interval")?])?;
    out.push_str("Mixed Flow - Acceleration term reduction based on Froude number\n");
    if value(&plan, "UNET Froude Reduction")? != "False" || value(&plan, "Write Detailed")? != "0" {
        return Err(invalid("unexpected GroundwaterInterac detailed-output flags").into());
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
    out.push_str(concat!(
        "Number of Gate Groups and Internal Boundaries with Gates\n       0       0       0       0\n",
        "Breach Data\n       0\nHydrograph Data\n",
    ));
    columns(&mut out, &[&event.flows.len().to_string()])?;
    for (location, rows) in &event.flows {
        out.push_str("       F       F       T       F       F               F\n");
        writeln!(out, "Upstream Flow Hydrograph - {}", label(*location))?;
        render_hourly_series(&mut out, rows)?;
        out.push_str(" 3.4E+38\n");
    }
    out.push_str("       F       F       F       T       F\nDownstream Normal Depth\n");
    columns(&mut out, &[slope])?;
    out.push_str("Internal Observed Stage/Flow Boundaries\n       0\nGround Water Interflows\n");
    columns(&mut out, &[&event.groundwater.len().to_string()])?;
    for groundwater in &event.groundwater {
        let (from, to) = groundwater.location.nodes(&nodes, &raw)?;
        columns(
            &mut out,
            &[
                &from.to_string(),
                &to.to_string(),
                &decimal(groundwater.distance),
                &decimal(groundwater.permeability_hourly),
            ],
        )?;
        out.push_str("Ground Water Stage Time Series\n");
        render_hourly_series(&mut out, &groundwater.stages)?;
    }
    out.push_str(concat!(
        "Old River Diversions\n       F\n",
        "Lateral Inflows, Ungaged Lateral Inflows, Outlet TS, and Observed DSS\n       0       0       0       0\n",
        "Stage and Flow Boundary and Ungaged Areas\n       0       0\n",
        "Time Slicing Parameters\n       F\nHYDROGRAPH LOCATIONS\n",
    ));
    let mut requests = records(&plan, "Stage Flow Hydrograph=")
        .map(|record| junction_hdf::node_index(&nodes, fields(record)?))
        .collect::<R<Vec<_>>>()?;
    requests.sort_unstable();
    requests.dedup();
    writeln!(out, " {} ", requests.len())?;
    let requests = requests.iter().map(i32::to_string).collect::<Vec<_>>();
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
