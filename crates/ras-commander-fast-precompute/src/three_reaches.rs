//! Source-derived plan and boundary components for stock 3Reach_with_Lat p01.
use crate::{
    CONDITIONS, Encoder, R, dataset, event_date, geometry_source, group, invalid,
    junction_boundary, junction_hdf, parse_dates, read_series, series_rows,
    source::ProjectSources,
    stock_1d::{BANNER, decimal},
    stock_1d_execution::{columns, numeric},
    value,
};
use chrono::NaiveDateTime;
use hdf5_reader::Hdf5File;
use serde_json::Value;
use std::{collections::HashMap, fmt::Write, fs, path::Path};

pub(crate) const PROFILE: &str = "three-reaches-lateral-7.0.2-1d";
const NODES: &str = "/Geometry/GeomPreprocess/Node Info/Node Attributes";

pub(crate) fn require_profile(sources: &ProjectSources, manifest: &Value) -> R<()> {
    if sources.project.file_name().and_then(|name| name.to_str()) != Some("3Reach_with_Lat.prj")
        || sources.plan_number != "01"
        || sources.geometry_number != "01"
        || !sources.english
        || sources.sediment_active
        || sources.projection.is_some()
        || sources.gridded_dss.is_some()
    {
        return Err(invalid("unsupported 3Reach_with_Lat p01 profile").into());
    }
    for (role, hash) in [
        (
            "project",
            "11437a1ffd6f097ae6918b4303b0ba618213705118b6618eacd8150f9819fa1b",
        ),
        (
            "plan",
            "fd703168e607b2dd44b93bd53ce1a6bdd3363e22dbf28f5802425fe2682c8141",
        ),
        (
            "geometry",
            "592123fd2f77dd7d04ee89bd4935c46c330d38ac963ae258eb9eb9e3e367d00d",
        ),
        (
            "unsteady",
            "4cfd0a20b2bd3214c0921755484bad0c7773942f8d1ee6552c6c9ad99508cb8b",
        ),
        (
            "mapper",
            "de4b835185c998f166d8eaa9c3cd2a676ff08022b7dacd0ef4dca6159559ad74",
        ),
    ] {
        if manifest["inputs"][role]["sha256"] != hash {
            return Err(
                invalid(&format!("unqualified 3Reach_with_Lat p01 {role} revision")).into(),
            );
        }
    }
    Ok(())
}

pub(crate) fn require_geometry(schema: &Value, directory: &Path) -> R<()> {
    if geometry_source::schema_fingerprint(schema, directory)?
        != "52b3e15ea1cd1f0ecb55dcb49694ac4093cfd88ed18a88cc58dae6e41338fb29"
    {
        return Err(
            invalid("3Reach_with_Lat p01 requires qualified 7.0.2 refreshed geometry").into(),
        );
    }
    Ok(())
}

fn records<'a>(text: &'a str, label: &'a str) -> impl Iterator<Item = &'a str> {
    text.lines().filter_map(move |line| {
        let (name, record) = line.split_once('=')?;
        (name == label).then_some(record)
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Location<'a> {
    river: &'a str,
    reach: &'a str,
    station: &'a str,
}

impl<'a> Location<'a> {
    fn parse(text: &'a str) -> R<Self> {
        let fields = text.split(',').map(str::trim).collect::<Vec<_>>();
        let &[river, reach, station, ref remaining @ ..] = fields.as_slice() else {
            return Err(invalid("invalid 3Reach_with_Lat node location").into());
        };
        if [river, reach, station].iter().any(|field| field.is_empty())
            || remaining.iter().any(|field| !field.is_empty())
        {
            return Err(invalid("invalid 3Reach_with_Lat cross-section location").into());
        }
        Ok(Self {
            river,
            reach,
            station,
        })
    }

    fn label(self) -> String {
        format!(
            "River: {}  Reach: {}  RS: {}",
            self.river, self.reach, self.station
        )
    }
}

fn nodes<'a>(file: &Hdf5File, raw: &'a [u8]) -> R<HashMap<Location<'a>, i32>> {
    let table = file.dataset(NODES)?;
    let size = table.raw_element_size()?;
    let fields = ["River", "Reach", "Station", "Type"]
        .map(|name| geometry_source::compound(&table, name))
        .into_iter()
        .collect::<R<Vec<_>>>()?;
    if size == 0 || !raw.len().is_multiple_of(size) {
        return Err(invalid("invalid 3Reach_with_Lat node record width").into());
    }
    let mut result = HashMap::new();
    for (index, row) in raw.chunks_exact(size).enumerate() {
        let [river, reach, station, kind]: [_; 4] = std::array::from_fn(|i| {
            let (_, start, width) = fields[i];
            geometry_source::trim_field(&row[start..start + width])
        });
        if kind? == "Cross Section"
            && result
                .insert(
                    Location {
                        river: river?,
                        reach: reach?,
                        station: station?,
                    },
                    i32::try_from(index + 1)?,
                )
                .is_some()
        {
            return Err(invalid("duplicate 3Reach_with_Lat cross-section location").into());
        }
    }
    Ok(result)
}

enum Boundary {
    Flow(Vec<f32>),
    NormalDepth(f32),
}

struct Event<'a> {
    start: NaiveDateTime,
    end: NaiveDateTime,
    initial: Vec<(i32, &'a str)>,
    boundaries: Vec<(i32, Location<'a>, Boundary)>,
    requests: Vec<i32>,
}

fn read_event<'a>(plan: &str, flow: &'a str, sources: &ProjectSources) -> R<Event<'a>> {
    let (start, end) = parse_dates(plan)?;
    let duration = (end - start).num_seconds();
    if duration < 0 || duration % 3600 != 0 || value(flow, "Use Restart")? != "0" {
        return Err(invalid("expected a computed hourly 3Reach_with_Lat event").into());
    }
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let raw = file.dataset(NODES)?.read_raw_bytes()?;
    let nodes = nodes(&file, &raw)?;
    let node_at = |location| {
        nodes
            .get(&location)
            .copied()
            .ok_or_else(|| invalid("missing 3Reach_with_Lat cross section"))
    };
    let mut initial = Vec::new();
    for record in records(flow, "Initial Flow Loc") {
        let (location, discharge) = record
            .rsplit_once(',')
            .ok_or_else(|| invalid("invalid 3Reach_with_Lat initial flow"))?;
        let discharge = discharge.trim();
        if !discharge.parse::<f32>()?.is_finite() {
            return Err(invalid("non-finite 3Reach_with_Lat initial flow").into());
        }
        initial.push((node_at(Location::parse(location)?)?, discharge));
    }
    initial.sort_by_key(|entry| entry.0);
    if initial.len() != 3
        || initial
            .windows(2)
            .any(|entries| entries[0].0 == entries[1].0)
    {
        return Err(invalid("expected three 3Reach_with_Lat initial flows").into());
    }
    let mut boundaries = Vec::new();
    for record in flow.split("\nBoundary Location=").skip(1) {
        let (location, block) = record
            .split_once('\n')
            .ok_or_else(|| invalid("missing 3Reach_with_Lat boundary settings"))?;
        let location = Location::parse(location)?;
        let boundary = if block
            .lines()
            .any(|line| line.starts_with("Flow Hydrograph="))
        {
            for (name, expected) in [
                ("Interval", "1HOUR"),
                ("Use DSS", "False"),
                ("Use Fixed Start Time", "False"),
                ("Is Critical Boundary", "False"),
            ] {
                if value(block, name)? != expected {
                    return Err(invalid(
                        "expected an hourly authored 3Reach_with_Lat flow boundary",
                    )
                    .into());
                }
            }
            let input = read_series(block, "Flow Hydrograph")?;
            if input.len() != usize::try_from(duration / 3600)? + 1
                || input.iter().any(|item| !item.is_finite())
            {
                return Err(invalid("3Reach_with_Lat flow boundary must span the event").into());
            }
            Boundary::Flow(input)
        } else {
            let slope: f32 = value(block, "Friction Slope")?.parse()?;
            if !slope.is_finite() || slope <= 0.0 {
                return Err(invalid("invalid 3Reach_with_Lat normal-depth slope").into());
            }
            Boundary::NormalDepth(slope)
        };
        boundaries.push((node_at(location)?, location, boundary));
    }
    boundaries.sort_by_key(|entry| entry.0);
    if !matches!(boundaries.as_slice(), [(a, _, Boundary::Flow(_)), (b, _, Boundary::Flow(_)), (c, _, Boundary::NormalDepth(_))] if a < b && b < c)
    {
        return Err(
            invalid("expected two inflows and one normal-depth boundary in solver order").into(),
        );
    }
    let mut requests = records(plan, "Stage Flow Hydrograph")
        .map(|record| Ok(node_at(Location::parse(record)?)?))
        .collect::<R<Vec<_>>>()?;
    requests.sort_unstable();
    requests.dedup();
    Ok(Event {
        start,
        end,
        initial,
        boundaries,
        requests,
    })
}

pub(crate) fn append(enc: &mut Encoder<'_>, schema: &mut Value, sources: &ProjectSources) -> R<()> {
    let plan = fs::read_to_string(&sources.plan)?;
    let flow = fs::read_to_string(&sources.unsteady)?;
    let event = read_event(&plan, &flow, sources)?;
    junction_hdf::append_plan(enc, schema, sources)?;
    schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing geometry groups"))?
        .extend(
            ["Flow Hydrographs", "Normal Depths"]
                .map(|name| group(&format!("{CONDITIONS}/{name}"), vec![])),
        );
    let datasets = schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing geometry datasets"))?;
    for (node, location, boundary) in event.boundaries {
        let mut attrs = vec![
            enc.i32s("Node Index", &[node], false)?,
            enc.string("RS", &[location.station], false)?,
            enc.string("Reach", &[location.reach], false)?,
            enc.string("River", &[location.river], false)?,
        ];
        let (name, values, shape) = match boundary {
            Boundary::Flow(input) => {
                attrs.extend([
                    enc.string("Data Type", &["INST-VAL"], false)?,
                    enc.string("Interval", &["Days"], false)?,
                    enc.string("Start Date", &[&event_date(event.start)], false)?,
                    enc.string("End Date", &[&event_date(event.end)], false)?,
                ]);
                let rows = series_rows(&input, 60, (event.end - event.start).num_seconds())?;
                ("Flow Hydrographs", rows, vec![input.len(), 2])
            }
            Boundary::NormalDepth(slope) => ("Normal Depths", vec![slope], vec![1]),
        };
        datasets.push(dataset(
            enc.f32s(
                &format!("{CONDITIONS}/{name}/{}", location.label()),
                &values,
                Some(shape),
            )?,
            attrs,
        ));
    }
    Ok(())
}

pub(crate) fn boundary(sources: &ProjectSources) -> R<Vec<u8>> {
    let project = fs::read_to_string(&sources.project)?;
    let plan = fs::read_to_string(&sources.plan)?;
    let flow = fs::read_to_string(&sources.unsteady)?;
    let event = read_event(&plan, &flow, sources)?;
    let short = value(&plan, "Short Identifier")?;
    let dss = sources.project.with_extension("dss");
    let dss = dss
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| invalid("invalid project DSS filename"))?;
    if !short.is_ascii() || short.len() > 64 || value(&plan, "DSS File")? != "dss" {
        return Err(invalid("invalid 3Reach_with_Lat plan identifiers").into());
    }
    let count = event.initial.len();
    let counts = format!("       1{count:>8}       0       0\n       0       0\n       F\n");
    let mut out = format!(
        "{BANNER}\n{counts}       1\nInitial Conditions Flow Information\n{count:>8}        Initial Profile\n"
    );
    let nodes = event
        .initial
        .iter()
        .map(|(node, _)| node.to_string())
        .collect::<Vec<_>>();
    let initial = event
        .initial
        .iter()
        .zip(&nodes)
        .flat_map(|((_, flow), node)| [*flow, node.as_str()])
        .collect::<Vec<_>>();
    columns(&mut out, &initial)?;
    out.push_str("Flow and Seasonal Roughness Flag (plan)\n       F       F\n");
    for (_, _, boundary) in &event.boundaries {
        match boundary {
            Boundary::Flow(_) => columns(&mut out, &["2", "0", "0"])?,
            Boundary::NormalDepth(slope) => columns(&mut out, &["3", "0", &render_slope(*slope)])?,
        }
    }
    writeln!(
        out,
        "{counts}Project Title, Plan Title and Plan ShortID\n{}\n{}\n{short:<64}",
        value(&project, "Proj Title")?,
        value(&plan, "Plan Title")?
    )?;
    junction_boundary::job_control(&mut out, &plan, dss)?;
    writeln!(
        out,
        "Computational Time Window\n  Start Date/Time       = {}\n  End Date/Time         = {}",
        event_date(event.start),
        event_date(event.end)
    )?;
    out.push_str(concat!(
        "Initial Conditions (use restart file?)\n       F\n",
        "Log File Information\n       T-3.4E+38 3.4E+38\n",
        "Computation Level Output\n",
        "       F-3.4E+38 3.4E+38       F       F       F       F       F       F       F       F       F",
    ));
    columns(&mut out, &[value(&plan, "Output Interval")?])?;
    out.push_str("Mixed Flow - Acceleration term reduction based on Froude number\n");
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
    out.push_str("Number of Gate Groups and Internal Boundaries with Gates\n       0       0       0       0\nBreach Data\n       0\nHydrograph Data\n");
    let inflow_count = event
        .boundaries
        .iter()
        .filter(|entry| matches!(entry.2, Boundary::Flow(_)))
        .count();
    columns(&mut out, &[&inflow_count.to_string()])?;
    for (_, location, boundary) in &event.boundaries {
        match boundary {
            Boundary::Flow(values) => {
                out.push_str("       F       F       T       F       F               F\n");
                writeln!(out, "Upstream Flow Hydrograph - {}", location.label())?;
                columns(&mut out, &[&values.len().to_string()])?;
                for (row, inputs) in values.chunks(5).enumerate() {
                    let fields = inputs
                        .iter()
                        .enumerate()
                        .flat_map(|(column, flow)| [(row * 5 + column).to_string(), decimal(*flow)])
                        .collect::<Vec<_>>();
                    columns(
                        &mut out,
                        &fields.iter().map(String::as_str).collect::<Vec<_>>(),
                    )?;
                }
                out.push_str(" 3.4E+38\n");
            }
            Boundary::NormalDepth(slope) => {
                out.push_str("       F       F       F       T       F\nDownstream Normal Depth\n");
                columns(&mut out, &[&render_slope(*slope)])?;
            }
        }
    }
    out.push_str(concat!(
        "Internal Observed Stage/Flow Boundaries\n       0\n",
        "Ground Water Interflows\n       0\n",
        "Old River Diversions\n       F\n",
        "Lateral Inflows, Ungaged Lateral Inflows, Outlet TS, and Observed DSS\n       0       0       0       0\n",
        "Stage and Flow Boundary and Ungaged Areas\n       0       0\n",
        "Time Slicing Parameters\n       F\nHYDROGRAPH LOCATIONS\n",
    ));
    writeln!(out, " {} ", event.requests.len())?;
    for row in event.requests.chunks(10) {
        let fields = row.iter().map(i32::to_string).collect::<Vec<_>>();
        columns(
            &mut out,
            &fields.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    out.push_str("Rules (number of rule sets, number of lookbacks, number of tables)\n       0       0       0\nExtra Commands\n       0\n");
    Ok(out.replace('\n', "\r\n").into_bytes())
}

fn render_slope(slope: f32) -> String {
    numeric(&slope.to_string()).to_owned()
}
