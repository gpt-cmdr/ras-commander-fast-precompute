//! HEC-RAS 7.0.2 event and boundary records for the stock pump examples.

use crate::{
    CONDITIONS, Encoder, R, dataset, event_date, geometry_source, group, invalid,
    junction_boundary, junction_hdf, parse_dates, pumps_rules, read_series, series_rows,
    source::{ProjectSources, read_ras_text},
    stock_1d::{BANNER, coordinates, decimal},
    stock_1d_execution::{columns, fixed_fields, numeric},
    value,
};
use chrono::NaiveDateTime;
use hdf5_reader::Hdf5File;
use serde_json::Value;
use std::{fmt::Write, path::Path};

pub(crate) const PROFILE: &str = "stock-pump-stations-7.0.2-1d";
const INITIAL: &str = "/Event Conditions/Unsteady/Initial Conditions";
const NODE_ATTRIBUTES: &str = "/Geometry/GeomPreprocess/Node Info/Node Attributes";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Variant {
    Plain,
    PumpRules,
    InlineRules,
}

const PUMP_PROJECT: &str = "a9ee338df3d6527efce9306b61a9b7d6a1c5b9f45a57a40892698268edcbec1a";
const AUTHORED: [([&str; 4], &str, Variant); 3] = [
    (
        [
            PUMP_PROJECT,
            "ae185ba17974b6c9b1c6d3c2916a01f1cfe16cb9eb5da96b3048c0180d4239fd",
            "d1fdf8f81ca719b9249d6d2e2ebffa3e514e91eb7c9027c5657d1dbb9c57b713",
            "98bddd08b2e10c6dab12ccc9faf8a44a1d5da78410346456356202b85621cf33",
        ],
        "060840c7432b14e42258fe26df39930f2dc6a37a07522f4b96d67940515f7252",
        Variant::Plain,
    ),
    (
        [
            PUMP_PROJECT,
            "4003f75b97c50b70bcc2a780a70f6171702b40f1ff3a69a55cd6da0356258aba",
            "134100fe67aeb182faae26e1930cb5af22d5f8ad29ec0e64b9502f4c4df5ab7b",
            "99a06f2878c210ce1c00a0295a9f5333f762d8bdf25aa095582eb2a051b69b4a",
        ],
        "3c9573eea89fb527e4ddab3bfd24d629a40028906d93d8e391e43bfd0a84b449",
        Variant::PumpRules,
    ),
    (
        [
            "6c0eec7d3975cc5263c5818413991ff75a8e6be5e96ab115133a348bbfbb6721",
            "c20bce98827ee64ce8b912d90d5aae1b69b59ce2e2e191ebb3e6da7de8ccb681",
            "7d16062994120189967bd19b5a41123bef2af80e2f3f0f68ff1f04a7ade7b6d8",
            "aed27c7260691badbbf2f1a071ba94cd8225c75f098e5d77e05bf3f9e4af137f",
        ],
        "1732458dcd0d399fbfe19c45c4529fa9230ceedbb70279de140ba529ab3ec055",
        Variant::InlineRules,
    ),
];

pub(crate) fn require_profile(sources: &ProjectSources, manifest: &Value) -> R<()> {
    let stem = sources.project.file_name().and_then(|name| name.to_str());
    if !matches!(
        (stem, sources.plan_number.as_str()),
        (Some("Pumps.prj"), "01") | (Some("PumpRule.prj"), "03")
    ) || sources.geometry_number != "01"
        || !sources.english
        || sources.sediment_active
        || sources.projection.is_some()
        || sources.gridded_dss.is_some()
    {
        return Err(invalid("unsupported stock pump plan").into());
    }
    let roles = ["project", "plan", "geometry", "unsteady"];
    if !AUTHORED.iter().any(|(hashes, _, _)| {
        roles
            .iter()
            .zip(hashes)
            .all(|(role, hash)| manifest["inputs"][role]["sha256"] == *hash)
    }) {
        return Err(
            invalid("unqualified pump project, plan, geometry, or unsteady revision").into(),
        );
    }
    Ok(())
}

pub(crate) fn require_geometry(
    schema: &Value,
    directory: &Path,
    sources: &ProjectSources,
) -> R<()> {
    let flow = read_ras_text(&sources.unsteady)?;
    let selected = variant(&flow);
    let digest = geometry_source::schema_fingerprint_with_fill_values(schema, directory)?;
    if !AUTHORED
        .iter()
        .any(|(_, expected, candidate)| *candidate == selected && *expected == digest)
    {
        return Err(
            invalid("pump plan requires its qualified, refreshed 7.0.2 geometry cache").into(),
        );
    }
    Ok(())
}

pub(crate) fn variant(flow: &str) -> Variant {
    if records(flow, "Rule Gate Data").next().is_some() {
        Variant::InlineRules
    } else if records(flow, "Rule Operation").next().is_some() {
        Variant::PumpRules
    } else {
        Variant::Plain
    }
}

pub(crate) fn records<'a>(text: &'a str, key: &'a str) -> impl Iterator<Item = &'a str> {
    text.lines()
        .filter_map(|line| line.split_once('='))
        .filter_map(move |(name, data)| (name.trim() == key).then_some(data.trim()))
}

pub(crate) fn fields(text: &str) -> Vec<&str> {
    text.split(',').map(str::trim).collect()
}

#[derive(Clone, Copy)]
pub(crate) struct Location<'a> {
    pub(crate) river: &'a str,
    pub(crate) reach: &'a str,
    pub(crate) station: &'a str,
}

impl<'a> Location<'a> {
    pub(crate) fn parse(text: &'a str) -> R<Self> {
        let parts = fields(text);
        let [river, reach, station, ..] = parts.as_slice() else {
            return Err(invalid("missing pump reach location").into());
        };
        if [river, reach, station].iter().any(|part| part.is_empty()) {
            return Err(invalid("empty pump reach location").into());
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

struct Node {
    river: String,
    reach: String,
    station: String,
    name: String,
    kind: String,
    xs_index: Option<usize>,
}

pub(crate) struct Nodes(Vec<Node>);

impl Nodes {
    pub(crate) fn read(file: &Hdf5File) -> R<Self> {
        let data = file.dataset(NODE_ATTRIBUTES)?;
        let raw = data.read_raw_bytes()?;
        let size = data.raw_element_size()?;
        let mut columns = Vec::new();
        for name in ["River", "Reach", "Station", "Name", "Type"] {
            columns.push(geometry_source::compound(&data, name)?);
        }
        if size == 0 || !raw.len().is_multiple_of(size) {
            return Err(invalid("invalid pump solver node records").into());
        }
        let mut nodes = Vec::new();
        let mut xs_index = 0;
        for row in raw.chunks_exact(size) {
            let mut names = Vec::new();
            for (_, offset, width) in &columns {
                names.push(geometry_source::trim_field(&row[*offset..offset + width])?.to_owned());
            }
            let [river, reach, station, name, kind] = names.try_into().expect("five node fields");
            let index = (kind == "Cross Section").then(|| {
                let index = xs_index;
                xs_index += 1;
                index
            });
            nodes.push(Node {
                river,
                reach,
                station,
                name,
                kind,
                xs_index: index,
            });
        }
        Ok(Self(nodes))
    }

    pub(crate) fn lookup(&self, place: Location<'_>, kind: &str) -> R<usize> {
        self.unique(|node| {
            node.river == place.river
                && node.reach == place.reach
                && node.station == place.station
                && node.kind == kind
        })
    }

    pub(crate) fn named(&self, name: &str, kind: &str) -> R<usize> {
        self.unique(|node| node.name == name && node.kind == kind)
    }

    fn unique(&self, predicate: impl Fn(&Node) -> bool) -> R<usize> {
        let mut matches = self
            .0
            .iter()
            .enumerate()
            .filter(|(_, node)| predicate(node));
        match (matches.next(), matches.next()) {
            (Some((index, _)), None) => Ok(index + 1),
            _ => Err(invalid("missing or ambiguous pump solver node").into()),
        }
    }
}

struct Boundary<'a> {
    place: Location<'a>,
    data: Vec<f32>,
}

struct Event<'a> {
    start: NaiveDateTime,
    end: NaiveDateTime,
    inflow: Boundary<'a>,
    downstream: Boundary<'a>,
    lateral: Vec<f32>,
    lateral_storage: Option<&'a str>,
    lateral_reach: Option<Location<'a>>,
    gate: Option<(Location<'a>, &'a str)>,
    storage_level: Option<f32>,
    initial_flow: &'a str,
    variant: Variant,
}

fn require_hourly_inline(text: &str) -> R<()> {
    for flag in ["Use DSS", "Use Fixed Start Time", "Is Critical Boundary"] {
        if value(text, flag)? != "False" {
            return Err(invalid("pump boundary must be an inline series").into());
        }
    }
    if value(text, "Interval")? != "1HOUR" {
        return Err(invalid("invalid pump boundary interval").into());
    }
    Ok(())
}

impl<'a> Event<'a> {
    fn read(plan: &str, flow: &'a str) -> R<Self> {
        if value(flow, "Use Restart")? != "0" {
            return Err(invalid("stock pump plan requires computed initial conditions").into());
        }
        let variant = variant(flow);
        let (start, end) = parse_dates(plan)?;
        let boundary = |name: &str, body: &str| -> R<Vec<f32>> {
            require_hourly_inline(body)?;
            series_rows(&read_series(body, name)?, 60, (end - start).num_seconds())
        };
        let mut blocks = flow.split("\nBoundary Location=").skip(1).map(|block| {
            block
                .split_once('\n')
                .ok_or_else(|| invalid("invalid pump boundary record"))
        });
        let mut next = || -> R<(&'a str, &'a str)> {
            Ok(blocks
                .next()
                .ok_or_else(|| invalid("missing pump boundary"))??)
        };
        let (up, up_body) = next()?;
        let (tail, tail_body) = next()?;
        let inflow = Boundary {
            place: Location::parse(up)?,
            data: boundary("Flow Hydrograph", up_body)?,
        };
        let downstream = Boundary {
            place: Location::parse(tail)?,
            data: if variant == Variant::InlineRules {
                boundary("Stage Hydrograph", tail_body)?
            } else {
                require_hourly_inline(tail_body)?;
                let rating = value(tail_body, "Rating Curve")?.parse::<usize>()?;
                fixed_fields(tail_body, "Rating Curve", rating * 2, 10, 8)?
                    .into_iter()
                    .map(|field| Ok(field.parse()?))
                    .collect::<R<Vec<_>>>()?
            },
        };
        let gate = if variant == Variant::InlineRules {
            let _pump_rules = next()?;
            let (gate_location, gate_body) = next()?;
            Some((
                Location::parse(gate_location)?,
                value(gate_body, "Rule Gate Data")?,
            ))
        } else {
            None
        };
        let (side, side_body) = next()?;
        let (lateral_storage, lateral_reach, storage_level, initial_flow) = if variant
            == Variant::InlineRules
        {
            let initial = fields(value(flow, "Initial Flow Loc")?);
            let [river, reach, station, q] = initial.as_slice() else {
                return Err(invalid("invalid pump initial flow").into());
            };
            if (*river, *reach, *station)
                != (inflow.place.river, inflow.place.reach, inflow.place.station)
            {
                return Err(invalid("initial pump flow must bind to the upstream boundary").into());
            }
            (None, Some(Location::parse(side)?), None, *q)
        } else {
            let parts = fields(side);
            let storage = parts
                .get(5)
                .copied()
                .ok_or_else(|| invalid("missing pump storage inflow location"))?;
            let initial = fields(value(flow, "Initial Storage Elev")?);
            let [area, elevation] = initial.as_slice() else {
                return Err(invalid("invalid pump storage elevation").into());
            };
            if storage.is_empty() || storage != *area {
                return Err(
                    invalid("pump storage inflow and initial elevation are inconsistent").into(),
                );
            }
            if variant == Variant::PumpRules {
                let _pump_rules = next()?;
            }
            (Some(storage), None, Some(elevation.parse()?), "3.1E+38")
        };
        if blocks.next().is_some() {
            return Err(invalid("extra stock pump boundary").into());
        }
        let lateral = boundary("Lateral Inflow Hydrograph", side_body)?;
        Ok(Self {
            start,
            end,
            inflow,
            downstream,
            lateral,
            lateral_storage,
            lateral_reach,
            gate,
            storage_level,
            initial_flow,
            variant,
        })
    }
}

pub(crate) fn append(enc: &mut Encoder<'_>, schema: &mut Value, sources: &ProjectSources) -> R<()> {
    let plan = read_ras_text(&sources.plan)?;
    let flow = read_ras_text(&sources.unsteady)?;
    let event = Event::read(&plan, &flow)?;
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let nodes = Nodes::read(&file)?;
    junction_hdf::append_plan_with_output_interval(enc, schema, sources, "Mapping Interval")?;
    let geometry = read_ras_text(&sources.geometry)?;
    let title = geometry
        .lines()
        .find_map(|line| line.strip_prefix("Geom Title="))
        .ok_or_else(|| invalid("missing pump geometry title"))?;
    let info = schema["groups"]
        .as_array_mut()
        .and_then(|groups| {
            groups
                .iter_mut()
                .find(|group| group["name"] == "/Plan Data/Plan Information")
        })
        .and_then(|group| group["attrs"].as_array_mut())
        .ok_or_else(|| invalid("missing pump plan information"))?;
    let title_attr = info
        .iter_mut()
        .find(|attribute| attribute["name"] == "Geometry Title")
        .ok_or_else(|| invalid("missing pump geometry title attribute"))?;
    *title_attr = enc.string("Geometry Title", &[title], false)?;
    let downstream = if event.variant == Variant::InlineRules {
        "Stage Hydrographs"
    } else {
        "Rating Curves"
    };
    let groups = schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing HDF groups"))?;
    let mut datasets = Vec::new();
    for (category, boundary) in [
        ("Flow Hydrographs", &event.inflow),
        (downstream, &event.downstream),
    ] {
        let path = format!("{CONDITIONS}/{category}");
        groups.push(group(&path, vec![]));
        let place = boundary.place;
        let node = nodes.lookup(place, "Cross Section")?;
        let mut attrs = vec![
            enc.i32s("Node Index", &[i32::try_from(node)?], false)?,
            enc.string("River", &[place.river], false)?,
            enc.string("Reach", &[place.reach], false)?,
            enc.string("RS", &[place.station], false)?,
        ];
        if event.variant == Variant::Plain {
            let xs = nodes.0[node - 1]
                .xs_index
                .ok_or_else(|| invalid("missing pump cross section index"))?;
            attrs.push(coordinates(enc, &file, xs)?);
        }
        if category != "Rating Curves" {
            attrs.extend([
                enc.string("Data Type", &["INST-VAL"], false)?,
                enc.string("Interval", &["Days"], false)?,
                enc.string("Start Date", &[&event_date(event.start)], false)?,
                enc.string("End Date", &[&event_date(event.end)], false)?,
            ]);
        }
        datasets.push(dataset(
            enc.f32s(
                &format!("{path}/{}", place.label()),
                &boundary.data,
                Some(vec![boundary.data.len() / 2, 2]),
            )?,
            attrs,
        ));
    }
    if let Some((name, level)) = event.lateral_storage.zip(event.storage_level) {
        let name = format!("{name:<16}");
        datasets.extend([
            dataset(
                enc.f32s(
                    &format!("{INITIAL}/Storage Area Elevations"),
                    &[level],
                    Some(vec![1]),
                )?,
                vec![],
            ),
            dataset(
                enc.data(
                    &format!("{INITIAL}/Storage Area Fixed"),
                    Some(vec![1]),
                    "0300100000000100000000000800",
                    1,
                    &[0],
                )?,
                vec![],
            ),
            dataset(
                enc.string(&format!("{INITIAL}/Storage Area Names"), &[&name], true)?,
                vec![],
            ),
        ]);
    }
    schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing HDF datasets"))?
        .extend(datasets);
    Ok(())
}

fn render_values(out: &mut String, numbers: impl Iterator<Item = f32>) -> R<()> {
    let values = numbers.map(decimal).collect::<Vec<_>>();
    for row in values.chunks(10) {
        columns(out, &row.iter().map(String::as_str).collect::<Vec<_>>())?;
    }
    Ok(())
}

fn render_series(out: &mut String, rows: &[f32]) -> R<()> {
    writeln!(out, "{:>8}", rows.len() / 2)?;
    for (row, chunk) in rows.chunks(10).enumerate() {
        let values = chunk
            .chunks_exact(2)
            .enumerate()
            .flat_map(|(i, pair)| [(row * 5 + i).to_string(), decimal(pair[1])])
            .collect::<Vec<_>>();
        columns(out, &values.iter().map(String::as_str).collect::<Vec<_>>())?;
    }
    Ok(())
}

pub(crate) fn boundary(sources: &ProjectSources) -> R<Vec<u8>> {
    let project = read_ras_text(&sources.project)?;
    let plan = read_ras_text(&sources.plan)?;
    let flow = read_ras_text(&sources.unsteady)?;
    let geometry = read_ras_text(&sources.geometry)?;
    let event = Event::read(&plan, &flow)?;
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let nodes = Nodes::read(&file)?;
    let up = nodes.lookup(event.inflow.place, "Cross Section")?;
    let down = nodes.lookup(event.downstream.place, "Cross Section")?;
    let storage_count = usize::from(event.storage_level.is_some());
    let mut counts = String::new();
    columns(&mut counts, &["1", "1", &storage_count.to_string(), "0"])?;
    counts.push_str("       0       0\n       F\n");
    let mut out = format!(
        "{BANNER}\n{counts}       1\nInitial Conditions Flow Information\n       1        Initial Profile\n"
    );
    columns(&mut out, &[event.initial_flow, &up.to_string()])?;
    out.push_str(
        "Flow and Seasonal Roughness Flag (plan)\n       F       F\n       2       0       0\n",
    );
    if let Some(level) = event.storage_level {
        out.push_str("       4\n");
        writeln!(out, "{:>8}", event.downstream.data.len() / 2)?;
        render_values(
            &mut out,
            event.downstream.data.iter().skip(1).step_by(2).copied(),
        )?;
        render_values(&mut out, event.downstream.data.iter().step_by(2).copied())?;
        columns(&mut out, &[&decimal(level)])?;
    } else {
        columns(&mut out, &["1", &decimal(event.downstream.data[1]), "0"])?;
    }
    let short = value(&plan, "Short Identifier")?;
    let stem = sources
        .project
        .file_stem()
        .and_then(|name| name.to_str())
        .ok_or_else(|| invalid("missing pump project stem"))?;
    if short.len() > 64 || !short.is_ascii() || value(&plan, "DSS File")? != "dss" {
        return Err(invalid("unsupported pump plan title or DSS file").into());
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
    out.push_str(concat!("Initial Conditions (use restart file?)\n       F\nLog File Information\n       T-3.4E+38 3.4E+38\n",
        "Computation Level Output\n       F-3.4E+38 3.4E+38       F       F       F       F       F       F       F       F       F   1HOUR\n",
        "Mixed Flow - Acceleration term reduction based on Froude number\n"));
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
    out.push_str("Number of Gate Groups and Internal Boundaries with Gates\n");
    let gate_node = if let Some((place, data)) = event.gate {
        let node = nodes.lookup(place, "Inline Weir")?;
        let fields = fields(data);
        let [gate, controls @ ..] = fields.as_slice() else {
            return Err(invalid("invalid stock pump inline gate").into());
        };
        if controls.len() != 5 || gate.len() > 12 {
            return Err(invalid("invalid stock pump inline gate controls").into());
        }
        columns(&mut out, &["1", "0", "1", "0"])?;
        writeln!(
            out,
            "Rule Based Controlled Gate Data for:{:<16}{:<16}{:<8}",
            place.river, place.reach, place.station
        )?;
        columns(&mut out, &[&node.to_string(), "1", "F", "F", "T"])?;
        writeln!(out, "Gate:{gate:<12}")?;
        columns(
            &mut out,
            &controls.iter().map(|v| numeric(v)).collect::<Vec<_>>(),
        )?;
        Some(node)
    } else {
        columns(&mut out, &["0", "0", "0", "0"])?;
        None
    };
    out.push_str("Breach Data\n       0\nHydrograph Data\n");
    columns(&mut out, &[if gate_node.is_some() { "2" } else { "1" }])?;
    writeln!(
        out,
        "       F       F       T       F       F               F\nUpstream Flow Hydrograph - {}",
        event.inflow.place.label()
    )?;
    render_series(&mut out, &event.inflow.data)?;
    out.push_str(" 3.4E+38\n");
    if gate_node.is_some() {
        writeln!(
            out,
            "       F       T       F       F       F\nDownstream Stage Hydrograph - {}",
            event.downstream.place.label()
        )?;
        render_series(&mut out, &event.downstream.data)?;
    } else {
        out.push_str("       F       F       F       F       T\nDownstream Rating Curve\n");
        writeln!(out, "{:>8}", event.downstream.data.len() / 2)?;
        render_values(&mut out, event.downstream.data.iter().copied())?;
    }
    out.push_str(concat!("Internal Observed Stage/Flow Boundaries\n       0\nGround Water Interflows\n       0\nOld River Diversions\n       F\n",
        "Lateral Inflows, Ungaged Lateral Inflows, Outlet TS, and Observed DSS\n       1       0       0       0\n"));
    let (lateral_node, kind, label) = if let Some(name) = event.lateral_storage {
        (
            nodes.named(name, "Storage Area")?,
            "0",
            format!("SA: {name}"),
        )
    } else {
        let place = event
            .lateral_reach
            .ok_or_else(|| invalid("missing pump lateral reach"))?;
        let node = nodes.lookup(place, "Cross Section")?;
        let next = nodes
            .0
            .get(node)
            .ok_or_else(|| invalid("lateral inflow missing adjacent cross section"))?;
        if next.kind != "Cross Section" || next.river != place.river || next.reach != place.reach {
            return Err(invalid("lateral inflow requires adjacent cross sections").into());
        }
        (node, "1", format!("{} to {}", place.label(), next.station))
    };
    writeln!(
        out,
        "{lateral_node:>8}{kind:>8}       F       F                       F\nLateral Inflow Time Series - {label}"
    )?;
    render_series(&mut out, &event.lateral)?;
    out.push_str(" 3.4E+38\nStage and Flow Boundary and Ungaged Areas\n       0       0\nTime Slicing Parameters\n       F\nHYDROGRAPH LOCATIONS\n");
    let mut requests = vec![up, down];
    if let Some(index) = gate_node {
        requests.extend([index - 1, index + 1]);
    }
    for request in records(&plan, "Stage Flow Hydrograph") {
        requests.push(nodes.lookup(Location::parse(request)?, "Cross Section")?);
    }
    requests.sort_unstable();
    requests.dedup();
    writeln!(out, " {} ", requests.len())?;
    for chunk in requests.chunks(10) {
        let values = chunk.iter().map(usize::to_string).collect::<Vec<_>>();
        columns(
            &mut out,
            &values.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    pumps_rules::append(&mut out, &flow, &geometry, &nodes)?;
    out.push_str("Extra Commands\n       0\n");
    Ok(out.replace('\n', "\r\n").into_bytes())
}
