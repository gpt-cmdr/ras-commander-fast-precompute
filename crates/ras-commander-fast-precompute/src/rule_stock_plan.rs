//! Event HDF and finite-difference boundary records for stock rule operations.

use crate::{
    CONDITIONS, Encoder, R, dataset, event_date, geometry_source, group, invalid,
    junction_boundary, junction_hdf, parse_dates,
    pumps_plan::{Location, Nodes, fields, records},
    pumps_rules, series_rows,
    source::{ProjectSources, read_ras_text},
    stock_1d::{BANNER, coordinates, decimal},
    stock_1d_execution::{columns, numeric},
    value,
};
use chrono::NaiveDateTime;
use hdf5_reader::Hdf5File;
use serde_json::Value;
use std::{fmt::Write, path::Path};

pub(crate) const PROFILE: &str = "stock-rule-operations-7.0.2-1d";

const AUTHORED: &[(&str, [&str; 4], &str)] = &[
    (
        "RuleTimeofDay.prj",
        [
            "942d10badb2e601c9294458ccf7bfd20a4979bdb54cdfcc35dfcbbe8cb26231b",
            "5ae93f07778aaed8ed5f91b1fd655caad79c8a039b0e894e977c1d49defe30df",
            "dec8424e8aad4ec071d5cd411215d0f9c3aaf287394680647b2e4ca70478dba0",
            "025ba3f46945f926276846c9946e1ff1040da8ca18c93c7af297a5a905681cba",
        ],
        "4ff17c4b49c406a7b006e322c86f033cc643b61c2d021ea90540ac1da81f8ee5",
    ),
    (
        "RuleAndTimeSeries.prj",
        [
            "279c7e64c2c1a05f277a4366e4f0143b175eb1fac7667f20fc4a36ba17ac1e15",
            "475bdf2024df12dd921d20b79cdcca76f1225d73ae1a1a06e0dd259c204980f4",
            "f39cd811119b16c4cf34bfb9010afa2b13e55faab713f4847c65c6eb919b0096",
            "0c19deef8727701ab9a847cb2b395b3f2750c435edbc9a4e227e316694df6d7c",
        ],
        "5602e617cc93ce1f1f3b861d67d149b14bddd5422b5fb983e4576f9560b1c28c",
    ),
    (
        "RulePoolAndLat.prj",
        [
            "0c0f694f4c28dc706aaf1ffcc90169e452a419413720939cd7ba6c0a11297d09",
            "2355b0815af5fb0bbd554c9f0260ad2c3bb6f90df1c415c355b4db809cf862f0",
            "3614d16840994c2cb4c7277f1c952b3b256661067a1799f528ca529d5b9c99f3",
            "ce918af76bb10e2a3ed8a7445cfaf6bde9e1d7509ad5b627d074af0fba0a80ce",
        ],
        "60bd2d048c76ffc13ee7aeb79fc615121b31f9669d826b0e51cc1b7a1bf56a4e",
    ),
    (
        "Canal.prj",
        [
            "a9edc588aba47a724e9c9f2eb68a51d43f978056ce6deab5421bcda32e8e2bf7",
            "df6696d15a870de21437f9deb0bcc6bbe7c90072f51cec916aa9bcf7c6494946",
            "0bc33cbd43694115b596f601a9992fba3dd48d7cdbf0d92bd953af02663e7465",
            "9d11a2fa0383ce407cb762f604b4656c5a028d2c4ca0eeb154e74a94715831df",
        ],
        "a6c9645f0436e9ead24df3060d2390fe77785f7cc4c03af82468afcf64f1eac6",
    ),
];

pub(crate) fn require_profile(sources: &ProjectSources, manifest: &Value) -> R<()> {
    let model = sources.project.file_name().and_then(|name| name.to_str());
    let roles = ["project", "plan", "geometry", "unsteady"];
    if sources.plan_number != "01"
        || sources.geometry_number != "01"
        || !sources.english
        || sources.sediment_active
        || sources.projection.is_some()
        || sources.gridded_dss.is_some()
        || !AUTHORED.iter().any(|(name, hashes, _)| {
            model == Some(*name)
                && roles
                    .iter()
                    .zip(hashes)
                    .all(|(role, hash)| manifest["inputs"][role]["sha256"] == *hash)
        })
    {
        return Err(invalid("unqualified stock rule operations model").into());
    }
    Ok(())
}

pub(crate) fn require_geometry(
    schema: &Value,
    directory: &Path,
    sources: &ProjectSources,
) -> R<()> {
    let model = sources.project.file_name().and_then(|name| name.to_str());
    let digest = geometry_source::schema_fingerprint_with_fill_values(schema, directory)?;
    if !AUTHORED
        .iter()
        .any(|(name, _, hash)| model == Some(*name) && digest == *hash)
    {
        return Err(invalid("stock rule plan requires its refreshed 7.0.2 geometry cache").into());
    }
    Ok(())
}

struct Event<'a> {
    begin: NaiveDateTime,
    end: NaiveDateTime,
    head: Location<'a>,
    tail: Location<'a>,
    inflow: Vec<f32>,
    slope: &'a str,
    initial_flow: &'a str,
    initial_stage: (Location<'a>, &'a str),
    initial_storage: Vec<(&'a str, &'a str)>,
    controlled: Vec<(Location<'a>, Vec<&'a str>)>,
    connection_gate: Option<(&'a str, &'a str, Vec<f32>)>,
    lateral_storage: Option<(&'a str, Vec<f32>)>,
}

fn location_value(text: &str) -> R<(Location<'_>, &str)> {
    let location = Location::parse(text)?;
    let columns = fields(text);
    let [_, _, _, value] = columns.as_slice() else {
        return Err(invalid("malformed stock rule initial condition").into());
    };
    Ok((location, value))
}

pub(crate) fn inline_series(body: &str, record: &str, duration: i64) -> R<Vec<f32>> {
    for flag in [
        "Use DSS",
        "Use Fixed Start Time",
        "Is Critical Boundary",
        "Gate Use DSS",
        "Gate Use Fixed Start Time",
    ] {
        if records(body, flag)
            .next()
            .is_some_and(|setting| setting != "False")
        {
            return Err(invalid("unsupported external or fixed-time stock rule series").into());
        }
    }
    let interval = value(
        body,
        if record == "Gate Openings" {
            "Gate Time Interval"
        } else {
            "Interval"
        },
    )?;
    let minutes = match interval {
        "1HOUR" => 60,
        "6HOUR" => 360,
        "1DAY" => 1440,
        "1YEAR" => 365 * 1440,
        _ => return Err(invalid("unsupported stock rule series interval").into()),
    };
    let count = value(body, record)?.parse::<usize>()?;
    let rows = body
        .lines()
        .skip_while(|line| {
            !line
                .split_once('=')
                .is_some_and(|(key, _)| key.trim() == record)
        })
        .skip(1);
    let mut values = Vec::with_capacity(count);
    for row in rows.take(count.div_ceil(10)) {
        for field in row.as_bytes().chunks(8).take(count - values.len()) {
            let token = std::str::from_utf8(field)?.trim();
            let value = token.parse::<f32>().map_err(|error| {
                invalid(&format!(
                    "{record} value {} ({token:?}, source row {row:?}): {error}",
                    values.len() + 1
                ))
            })?;
            values.push(value);
        }
    }
    if values.len() != count {
        return Err(invalid(&format!(
            "{record} expected {count} values, found {}",
            values.len()
        ))
        .into());
    }
    if let Some(multiplier) = records(body, "Flow Hydrograph QMult").next() {
        let multiplier = multiplier.parse::<f32>()?;
        values.iter_mut().for_each(|value| *value *= multiplier);
    }
    let duration = if interval == "1YEAR" && (1..365 * 86400).contains(&duration) {
        365 * 86400
    } else {
        duration
    };
    series_rows(&values, minutes, duration)
}

impl<'a> Event<'a> {
    fn read(plan: &str, flow: &'a str) -> R<Self> {
        if value(flow, "Use Restart")? != "0" {
            return Err(invalid("stock rule plans require computed initial conditions").into());
        }
        let (begin, end) = parse_dates(plan)?;
        let duration = (end - begin).num_seconds();
        let mut head = None;
        let mut tail = None;
        let mut controlled = Vec::new();
        let mut connection_gate = None;
        let mut lateral_storage = None;
        for block in flow.split("\nBoundary Location=").skip(1) {
            let (location, body) = block
                .split_once('\n')
                .ok_or_else(|| invalid("missing stock rule boundary details"))?;
            let controls = records(body, "Rule Gate Data").collect::<Vec<_>>();
            if records(body, "Flow Hydrograph").next().is_some() && head.is_none() {
                head = Some((
                    Location::parse(location)?,
                    inline_series(body, "Flow Hydrograph", duration)?,
                ));
            } else if let Some(slope) = records(body, "Friction Slope").next()
                && tail.is_none()
            {
                tail = Some((Location::parse(location)?, slope));
            } else if !controls.is_empty() {
                controlled.push((Location::parse(location)?, controls));
            } else if let Some(gate) = records(body, "Gate Name").next()
                && connection_gate.is_none()
            {
                let location = fields(location);
                let name = location
                    .get(4)
                    .filter(|name| !name.is_empty())
                    .ok_or_else(|| invalid("missing stock rule storage connection"))?;
                connection_gate =
                    Some((*name, gate, inline_series(body, "Gate Openings", duration)?));
            } else if records(body, "Lateral Inflow Hydrograph").next().is_some()
                && lateral_storage.is_none()
            {
                let location = fields(location);
                let name = location
                    .get(5)
                    .filter(|name| !name.is_empty())
                    .ok_or_else(|| invalid("missing stock rule lateral storage inflow"))?;
                lateral_storage = Some((
                    *name,
                    inline_series(body, "Lateral Inflow Hydrograph", duration)?,
                ));
            } else if records(body, "Rule Operation").next().is_none() {
                return Err(invalid("unsupported stock rule boundary").into());
            }
        }
        let (head, inflow) = head.ok_or_else(|| invalid("missing stock rule headwater"))?;
        let (tail, slope) = tail.ok_or_else(|| invalid("missing stock rule outlet"))?;
        let initial_stage = location_value(value(flow, "Initial RRR Elev")?)?;
        let initial_flow = if let Some(initial) = records(flow, "Initial Flow Loc").next() {
            let (location, discharge) = location_value(initial)?;
            if (location.river, location.reach, location.station)
                != (head.river, head.reach, head.station)
            {
                return Err(invalid("stock rule initial flow must bind to headwater").into());
            }
            discharge
        } else {
            "3.1E+38"
        };
        let initial_storage = records(flow, "Initial Storage Elev")
            .map(|record| {
                let parts = fields(record);
                let [name, stage] = parts.as_slice() else {
                    return Err(invalid("invalid stock rule storage level").into());
                };
                Ok((*name, *stage))
            })
            .collect::<R<Vec<_>>>()?;
        Ok(Self {
            begin,
            end,
            head,
            tail,
            inflow,
            slope,
            initial_flow,
            initial_stage,
            initial_storage,
            controlled,
            connection_gate,
            lateral_storage,
        })
    }
}

fn label(place: Location<'_>) -> String {
    format!(
        "River: {}  Reach: {}  RS: {}",
        place.river, place.reach, place.station
    )
}

pub(crate) fn append(enc: &mut Encoder<'_>, schema: &mut Value, sources: &ProjectSources) -> R<()> {
    let plan = read_ras_text(&sources.plan)?;
    let flow = read_ras_text(&sources.unsteady)?;
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    if sources
        .project
        .file_stem()
        .is_some_and(|name| name == "Canal")
    {
        return append_canal(enc, schema, sources, &plan, &flow, &file);
    }
    let event = Event::read(&plan, &flow)?;
    let nodes = Nodes::read(&file)?;
    junction_hdf::append_plan_with_output_interval(enc, schema, sources, "Mapping Interval")?;
    let groups = schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing rule HDF groups"))?;
    groups.extend([
        group(&format!("{CONDITIONS}/Flow Hydrographs"), vec![]),
        group(&format!("{CONDITIONS}/Normal Depths"), vec![]),
    ]);
    let datasets = schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing rule HDF datasets"))?;
    let start = event_date(event.begin);
    let end = event_date(event.end);
    for (category, place, data, shape) in [
        (
            "Flow Hydrographs",
            event.head,
            event.inflow.as_slice(),
            vec![event.inflow.len() / 2, 2],
        ),
        (
            "Normal Depths",
            event.tail,
            &[event.slope.parse::<f32>()?] as &[f32],
            vec![1],
        ),
    ] {
        let node = nodes.lookup(place, "Cross Section")?;
        let mut attrs = vec![
            enc.i32s("Node Index", &[i32::try_from(node)?], false)?,
            enc.string("River", &[place.river], false)?,
            enc.string("Reach", &[place.reach], false)?,
            enc.string("RS", &[place.station], false)?,
        ];
        if category == "Flow Hydrographs" {
            attrs.extend([
                enc.string("Data Type", &["INST-VAL"], false)?,
                enc.string("Interval", &["Days"], false)?,
                enc.string("Start Date", &[&start], false)?,
                enc.string("End Date", &[&end], false)?,
            ]);
        }
        datasets.push(dataset(
            enc.f32s(
                &format!("{CONDITIONS}/{category}/{}", label(place)),
                data,
                Some(shape),
            )?,
            attrs,
        ));
    }
    let count = event.initial_storage.len();
    if count > 0 {
        const INITIAL: &str = "/Event Conditions/Unsteady/Initial Conditions";
        let levels = event
            .initial_storage
            .iter()
            .map(|(_, stage)| stage.parse())
            .collect::<Result<Vec<f32>, _>>()?;
        let names = event
            .initial_storage
            .iter()
            .map(|(name, _)| format!("{name:<16}"))
            .collect::<Vec<_>>();
        let names = names.iter().map(String::as_str).collect::<Vec<_>>();
        datasets.extend([
            dataset(
                enc.f32s(
                    &format!("{INITIAL}/Storage Area Elevations"),
                    &levels,
                    Some(vec![count]),
                )?,
                vec![],
            ),
            dataset(
                enc.data(
                    &format!("{INITIAL}/Storage Area Fixed"),
                    Some(vec![count]),
                    "0300100000000100000000000800",
                    1,
                    &vec![0; count],
                )?,
                vec![],
            ),
            dataset(
                enc.string(&format!("{INITIAL}/Storage Area Names"), &names, true)?,
                vec![],
            ),
        ]);
    }
    Ok(())
}

struct Series<'a> {
    place: Location<'a>,
    values: Vec<f32>,
}

struct CanalEvent<'a> {
    begin: NaiveDateTime,
    end: NaiveDateTime,
    headwater: Series<'a>,
    stages: Vec<Series<'a>>,
    laterals: Vec<Series<'a>>,
    controlled: (Location<'a>, Vec<&'a str>),
    navigation: (Location<'a>, &'a str),
}

impl<'a> CanalEvent<'a> {
    fn read(plan: &str, flow: &'a str) -> R<Self> {
        if value(flow, "Use Restart")? != "0" {
            return Err(invalid("stock Canal requires computed initial conditions").into());
        }
        let (begin, end) = parse_dates(plan)?;
        let duration = (end - begin).num_seconds();
        let mut headwater = None;
        let mut controlled = None;
        let mut navigation = None;
        let mut stages = Vec::new();
        let mut laterals = Vec::new();
        for block in flow.split("\nBoundary Location=").skip(1) {
            let (record, body) = block
                .split_once('\n')
                .ok_or_else(|| invalid("missing stock Canal boundary details"))?;
            let place = Location::parse(record)?;
            let data = |name| -> R<Series<'a>> {
                Ok(Series {
                    place,
                    values: inline_series(body, name, duration)?,
                })
            };
            if records(body, "Flow Hydrograph").next().is_some() && headwater.is_none() {
                headwater = Some(data("Flow Hydrograph")?);
            } else if records(body, "Stage Hydrograph").next().is_some() {
                stages.push(data("Stage Hydrograph")?);
            } else if records(body, "Lateral Inflow Hydrograph").next().is_some() {
                laterals.push(data("Lateral Inflow Hydrograph")?);
            } else if records(body, "Rule Gate Data").next().is_some() && controlled.is_none() {
                controlled = Some((place, records(body, "Rule Gate Data").collect()));
            } else if records(body, "Navigation Dam").next().is_some() && navigation.is_none() {
                navigation = Some((place, body));
            } else {
                return Err(invalid("unsupported stock Canal boundary").into());
            }
        }
        if stages.len() != 2 || laterals.is_empty() {
            return Err(invalid("invalid stock Canal flow and stage boundaries").into());
        }
        Ok(Self {
            begin,
            end,
            stages,
            laterals,
            headwater: headwater.ok_or_else(|| invalid("missing stock Canal headwater"))?,
            controlled: controlled.ok_or_else(|| invalid("missing stock Canal rule gates"))?,
            navigation: navigation.ok_or_else(|| invalid("missing stock Canal navigation dam"))?,
        })
    }
}

fn section_index(file: &Hdf5File, place: Location<'_>) -> R<usize> {
    let dataset = file.dataset("/Geometry/Cross Sections/Attributes")?;
    let element_size = dataset.raw_element_size()?;
    if element_size == 0 {
        return Err(invalid("invalid stock Canal cross-section attributes").into());
    }
    let columns = ["River", "Reach", "RS"]
        .map(|name| geometry_source::compound(&dataset, name))
        .into_iter()
        .collect::<R<Vec<_>>>()?;
    let raw = dataset.read_raw_bytes()?;
    let mut found = None;
    for (index, row) in raw.chunks_exact(element_size).enumerate() {
        let mut actual = Vec::new();
        for (_, offset, width) in &columns {
            actual.push(geometry_source::trim_field(
                &row[*offset..*offset + *width],
            )?);
        }
        if actual == [place.river, place.reach, place.station] && found.replace(index).is_some() {
            return Err(invalid("ambiguous stock Canal cross section").into());
        }
    }
    found.ok_or_else(|| invalid("missing stock Canal cross section").into())
}

fn append_canal(
    enc: &mut Encoder<'_>,
    schema: &mut Value,
    sources: &ProjectSources,
    plan: &str,
    flow: &str,
    file: &Hdf5File,
) -> R<()> {
    let event = CanalEvent::read(plan, flow)?;
    let nodes = Nodes::read(file)?;
    junction_hdf::append_plan_with_output_interval(enc, schema, sources, "Mapping Interval")?;
    let groups = schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("stock Canal HDF groups"))?;
    groups.extend([
        group(&format!("{CONDITIONS}/Flow Hydrographs"), vec![]),
        group(&format!("{CONDITIONS}/Stage Hydrographs"), vec![]),
    ]);
    let datasets = schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("stock Canal HDF datasets"))?;
    let elevation = event
        .stages
        .iter()
        .map(|series| ("Stage Hydrographs", series));
    let start = event_date(event.begin);
    let end = event_date(event.end);
    for (category, series) in
        std::iter::once(("Flow Hydrographs", &event.headwater)).chain(elevation)
    {
        let place = series.place;
        let node = nodes.lookup(place, "Cross Section")?;
        let attrs = vec![
            enc.i32s("Node Index", &[i32::try_from(node)?], false)?,
            enc.string("River", &[place.river], false)?,
            enc.string("Reach", &[place.reach], false)?,
            enc.string("RS", &[place.station], false)?,
            enc.string("Data Type", &["INST-VAL"], false)?,
            enc.string("Interval", &["Days"], false)?,
            enc.string("Start Date", &[&start], false)?,
            enc.string("End Date", &[&end], false)?,
            coordinates(enc, file, section_index(file, place)?)?,
        ];
        datasets.push(dataset(
            enc.f32s(
                &format!("{CONDITIONS}/{category}/{}", label(place)),
                &series.values,
                Some(vec![series.values.len() / 2, 2]),
            )?,
            attrs,
        ));
    }
    Ok(())
}

fn render_series(out: &mut String, data: &[f32]) -> R<()> {
    writeln!(out, "{:>8}", data.len() / 2)?;
    for values in data.chunks(10) {
        let fields = values
            .chunks_exact(2)
            .flat_map(|sample| {
                [
                    (f64::from(sample[0]) * 24.0).round().to_string(),
                    decimal(sample[1]),
                ]
            })
            .collect::<Vec<_>>();
        columns(out, &fields.iter().map(String::as_str).collect::<Vec<_>>())?;
    }
    Ok(())
}

pub(crate) fn boundary(sources: &ProjectSources) -> R<Vec<u8>> {
    let project = read_ras_text(&sources.project)?;
    let plan = read_ras_text(&sources.plan)?;
    let flow = read_ras_text(&sources.unsteady)?;
    let geometry = read_ras_text(&sources.geometry)?;
    if sources
        .project
        .file_stem()
        .is_some_and(|name| name == "Canal")
    {
        return canal_boundary(sources, &project, &plan, &flow, &geometry);
    }
    let event = Event::read(&plan, &flow)?;
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let nodes = Nodes::read(&file)?;
    let head = nodes.lookup(event.head, "Cross Section")?;
    let tail = nodes.lookup(event.tail, "Cross Section")?;
    let initial = nodes.lookup(event.initial_stage.0, "Cross Section")?;
    let short = value(&plan, "Short Identifier")?;
    let stem = sources
        .project
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or_else(|| invalid("missing stock rule project stem"))?;
    if short.len() > 64 || !short.is_ascii() || value(&plan, "DSS File")? != "dss" {
        return Err(invalid("invalid stock rule plan identifier or DSS file").into());
    }
    const COUNTS: &str = "       1       1       0       1\n       0       0\n       F\n";
    let mut out = format!(
        "{BANNER}\n{COUNTS}       1\nInitial Conditions Flow Information\n       1        Initial Profile\n"
    );
    columns(&mut out, &[event.initial_flow, &head.to_string()])?;
    out.push_str("Flow and Seasonal Roughness Flag (plan)\n       F       F\nSet WS Elevations\n");
    columns(&mut out, &[&initial.to_string()])?;
    columns(&mut out, &["3", numeric(event.initial_stage.1)])?;
    out.push_str("       2       0       0\n");
    columns(&mut out, &["3", "0", numeric(event.slope)])?;
    for (_, stage) in &event.initial_storage {
        columns(&mut out, &[numeric(stage)])?;
    }
    writeln!(
        out,
        "{COUNTS}Project Title, Plan Title and Plan ShortID\n{}\n{}\n{short:<64}",
        value(&project, "Proj Title")?,
        value(&plan, "Plan Title")?
    )?;
    junction_boundary::job_control(&mut out, &plan, &format!("{stem}.dss"))?;
    writeln!(
        out,
        "Computational Time Window\n  Start Date/Time       = {}\n  End Date/Time         = {}",
        event_date(event.begin),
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
    out.push_str("Number of Gate Groups and Internal Boundaries with Gates\n");
    let storage_controls = usize::from(event.connection_gate.is_some());
    let gate_groups = event
        .controlled
        .iter()
        .map(|(_, cards)| cards.len())
        .sum::<usize>()
        + storage_controls;
    let gates = event.controlled.len() + storage_controls;
    let samples = event
        .connection_gate
        .as_ref()
        .map_or(0, |(_, _, values)| values.len() / 2);
    columns(
        &mut out,
        &[
            &gate_groups.to_string(),
            &samples.to_string(),
            &gates.to_string(),
            "0",
        ],
    )?;
    for (place, cards) in &event.controlled {
        let node = nodes.lookup(*place, "Inline Weir")?;
        writeln!(
            out,
            "Rule Based Controlled Gate Data for:{:<16}{:<16}{:<8}",
            place.river, place.reach, place.station
        )?;
        columns(
            &mut out,
            &[&node.to_string(), &cards.len().to_string(), "F", "F", "T"],
        )?;
        for card in cards {
            let fields = fields(card);
            let [name, terms @ ..] = fields.as_slice() else {
                return Err(invalid("malformed stock rule gate card").into());
            };
            if terms.len() != 5 || name.len() > 12 {
                return Err(invalid("invalid stock rule gate data").into());
            }
            writeln!(out, "Gate:{name:<12}")?;
            columns(
                &mut out,
                &terms.iter().map(|value| numeric(value)).collect::<Vec<_>>(),
            )?;
        }
    }
    if let Some((name, gate, data)) = &event.connection_gate {
        let node = nodes.named(name, "SA Connection")?;
        writeln!(out, "Time Series of Gate Opening Data for:{name}")?;
        columns(&mut out, &[&node.to_string(), "1", "T", "F", "F"])?;
        writeln!(out, "Gate:{gate:<12}")?;
        render_series(&mut out, data)?;
    }
    out.push_str("Breach Data\n       0\nHydrograph Data\n       1\n");
    writeln!(
        out,
        "       F       F       T       F       F               F\nUpstream Flow Hydrograph - {}",
        label(event.head)
    )?;
    render_series(&mut out, &event.inflow)?;
    out.push_str(" 3.4E+38\n       F       F       F       T       F\nDownstream Normal Depth\n");
    columns(&mut out, &[numeric(event.slope)])?;
    out.push_str(concat!("Internal Observed Stage/Flow Boundaries\n       0\nGround Water Interflows\n       0\nOld River Diversions\n       F\n",
        "Lateral Inflows, Ungaged Lateral Inflows, Outlet TS, and Observed DSS\n"));
    columns(
        &mut out,
        &[
            if event.lateral_storage.is_some() {
                "1"
            } else {
                "0"
            },
            "0",
            "0",
            "0",
        ],
    )?;
    if let Some((name, data)) = &event.lateral_storage {
        let node = nodes.named(name, "Storage Area")?;
        writeln!(
            out,
            "{node:>8}       0       F       F                       F\nLateral Inflow Time Series - SA: {name}"
        )?;
        render_series(&mut out, data)?;
        out.push_str(" 3.4E+38\n");
    }
    out.push_str("Stage and Flow Boundary and Ungaged Areas\n       0       0\nTime Slicing Parameters\n       F\nHYDROGRAPH LOCATIONS\n");
    let mut requests = vec![head, tail, initial];
    for (place, _) in &event.controlled {
        let node = nodes.lookup(*place, "Inline Weir")?;
        requests.extend([node - 1, node + 1]);
    }
    for request in records(&plan, "Stage Flow Hydrograph") {
        requests.push(nodes.lookup(Location::parse(request)?, "Cross Section")?);
    }
    requests.sort_unstable();
    requests.dedup();
    writeln!(out, " {} ", requests.len())?;
    for row in requests.chunks(10) {
        let values = row.iter().map(usize::to_string).collect::<Vec<_>>();
        columns(
            &mut out,
            &values.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    pumps_rules::append(&mut out, &flow, &geometry, &nodes)?;
    out.push_str("Extra Commands\n       0\n");
    Ok(out.replace('\n', "\r\n").into_bytes())
}

fn canal_boundary(
    sources: &ProjectSources,
    project: &str,
    plan: &str,
    flow: &str,
    geometry: &str,
) -> R<Vec<u8>> {
    let event = CanalEvent::read(plan, flow)?;
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let nodes = Nodes::read(&file)?;
    let sections = file.dataset("/Geometry/GeomPreprocess/Node Info/Node Attributes")?;
    let fields_for_node = ["River", "Reach", "Station", "Type"]
        .map(|name| geometry_source::compound(&sections, name))
        .into_iter()
        .collect::<R<Vec<_>>>()?;
    let size = sections.raw_element_size()?;
    if size == 0 {
        return Err(invalid("invalid stock Canal solver nodes").into());
    }
    let raw_nodes = sections.read_raw_bytes()?;
    let all_nodes = raw_nodes
        .chunks_exact(size)
        .map(|record| {
            let parts = fields_for_node
                .iter()
                .map(|(_, offset, width)| {
                    geometry_source::trim_field(&record[*offset..*offset + *width])
                })
                .collect::<Result<Vec<_>, _>>()?;
            Ok([parts[0], parts[1], parts[2], parts[3]])
        })
        .collect::<R<Vec<_>>>()?;

    let initial_flows = records(flow, "Initial Flow Loc")
        .map(|row| {
            let (place, value) = location_value(row)?;
            Ok((nodes.lookup(place, "Cross Section")?, value))
        })
        .collect::<R<Vec<_>>>()?;
    let mut initial_flows = initial_flows;
    initial_flows.sort_unstable_by_key(|(index, _)| *index);
    let mut counts = String::new();
    columns(
        &mut counts,
        &[
            "1",
            &initial_flows.len().to_string(),
            "0",
            &event.stages.len().to_string(),
        ],
    )?;
    counts.push_str("       0       0\n       F\n");
    let mut out = format!(
        "{BANNER}\n{counts}       1\nInitial Conditions Flow Information\n{:>8}        Initial Profile\n",
        initial_flows.len()
    );
    for row in initial_flows.chunks(5) {
        let terms = row
            .iter()
            .flat_map(|(index, value)| [numeric(value).to_owned(), index.to_string()])
            .collect::<Vec<_>>();
        columns(
            &mut out,
            &terms.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    out.push_str("Flow and Seasonal Roughness Flag (plan)\n       F       F\nSet WS Elevations\n");
    for row in records(flow, "Initial RRR Elev") {
        let (place, value) = location_value(row)?;
        columns(
            &mut out,
            &[&nodes.lookup(place, "Cross Section")?.to_string()],
        )?;
        columns(&mut out, &["3", numeric(value)])?;
    }
    out.push_str("       2       0       0\n");
    for stage in &event.stages {
        columns(&mut out, &["1", &decimal(stage.values[1]), "0"])?;
    }
    let short = value(plan, "Short Identifier")?;
    let stem = sources
        .project
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or_else(|| invalid("missing stock Canal project stem"))?;
    if short.len() > 64 || !short.is_ascii() || value(plan, "DSS File")? != "dss" {
        return Err(invalid("invalid stock Canal plan identifier or DSS file").into());
    }
    writeln!(
        out,
        "{counts}Project Title, Plan Title and Plan ShortID\n{}\n{}\n{short:<64}",
        value(project, "Proj Title")?,
        value(plan, "Plan Title")?
    )?;
    junction_boundary::job_control(&mut out, plan, &format!("{stem}.dss"))?;
    writeln!(
        out,
        "Computational Time Window\n  Start Date/Time       = {}\n  End Date/Time         = {}",
        event_date(event.begin),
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
            if value(plan, "UNET Froude Reduction")? == "False" {
                "F"
            } else {
                "T"
            },
            value(plan, "UNET Froude Power")?,
            value(plan, "UNET Froude Limit")?,
            "1",
        ],
    )?;
    out.push_str("Number of Gate Groups and Internal Boundaries with Gates\n");
    let (control, gates) = &event.controlled;
    let control_node = nodes.lookup(*control, "Inline Weir")?;
    columns(&mut out, &[&gates.len().to_string(), "0", "1", "1"])?;
    writeln!(
        out,
        "Rule Based Controlled Gate Data for:{:<16}{:<16}{:<8}",
        control.river, control.reach, control.station
    )?;
    columns(
        &mut out,
        &[
            &control_node.to_string(),
            &gates.len().to_string(),
            "F",
            "F",
            "T",
        ],
    )?;
    for row in gates {
        let terms = fields(row);
        let [name, controls @ ..] = terms.as_slice() else {
            return Err(invalid("malformed stock Canal gate card").into());
        };
        if name.len() > 12 || controls.len() != 5 {
            return Err(invalid("invalid stock Canal gate card").into());
        }
        writeln!(out, "Gate:{name:<12}")?;
        columns(
            &mut out,
            &controls
                .iter()
                .map(|term| numeric(term))
                .collect::<Vec<_>>(),
        )?;
    }
    let (navigation, definition) = event.navigation;
    let navigation_node = nodes.lookup(navigation, "Inline Weir")?;
    writeln!(
        out,
        "Navigation Dam Data for: {:<16}{:<16}{:<8}",
        navigation.river, navigation.reach, navigation.station
    )?;
    let navigation_options = fields(value(definition, "Navigation Dam")?);
    let [
        max_opening,
        control_type,
        maximum_flow,
        tolerance,
        opening,
        closing,
        method,
        depth,
    ] = navigation_options.as_slice()
    else {
        return Err(invalid("unsupported stock Canal navigation dam settings").into());
    };
    if *method != "0"
        || !fields(value(definition, "Navigation Dam CP Max Pool")?)
            .iter()
            .all(|term| term.is_empty())
    {
        return Err(invalid("unsupported stock Canal navigation pool setting").into());
    }
    let monitor = nodes.lookup(
        Location::parse(value(definition, "Navigation Dam Flow Monitor RRR")?)?,
        "Cross Section",
    )?;
    columns(&mut out, &[&navigation_node.to_string(), "1"])?;
    columns(
        &mut out,
        &[
            "1",
            value(definition, "Navigation Dam SFT")?,
            numeric(maximum_flow),
            numeric(max_opening),
            numeric(control_type),
            "T",
            "T",
            numeric(tolerance),
            numeric(depth),
            &monitor.to_string(),
            "",
            "",
            "",
            "",
        ],
    )?;
    columns(&mut out, &["1"])?;
    columns(&mut out, &[numeric(opening), numeric(closing)])?;
    columns(&mut out, &[&(navigation_node - 1).to_string()])?;
    let pool = fields(value(definition, "Navigation Dam CP Min Pool")?);
    if pool.len() != 15 {
        return Err(invalid("invalid stock Canal minimum pool table").into());
    }
    for row in pool.chunks(9) {
        columns(
            &mut out,
            &row.iter().map(|term| numeric(term)).collect::<Vec<_>>(),
        )?;
    }
    out.push_str("Breach Data\n       0\nHydrograph Data\n");
    columns(&mut out, &[&(1 + event.stages.len()).to_string()])?;
    writeln!(
        out,
        "       F       F       T       F       F               F\nUpstream Flow Hydrograph - {}",
        label(event.headwater.place)
    )?;
    render_series(&mut out, &event.headwater.values)?;
    out.push_str(" 3.4E+38\n");
    for stage in &event.stages {
        writeln!(
            out,
            "       F       T       F       F       F\nDownstream Stage Hydrograph - {}",
            label(stage.place)
        )?;
        render_series(&mut out, &stage.values)?;
    }
    out.push_str(concat!("Internal Observed Stage/Flow Boundaries\n       0\nGround Water Interflows\n       0\nOld River Diversions\n       F\n",
        "Lateral Inflows, Ungaged Lateral Inflows, Outlet TS, and Observed DSS\n"));
    columns(
        &mut out,
        &[&event.laterals.len().to_string(), "0", "0", "0"],
    )?;
    for series in &event.laterals {
        let place = series.place;
        let index = nodes.lookup(place, "Cross Section")?;
        let [river, reach, station, kind] = all_nodes
            .get(index)
            .ok_or_else(|| invalid("stock Canal lateral out of reach"))?;
        if (*river, *reach, *kind) != (place.river, place.reach, "Cross Section") {
            return Err(invalid("stock Canal lateral requires adjacent cross sections").into());
        }
        writeln!(
            out,
            "{index:>8}       0       F       F                       F\nLateral Inflow Time Series - {} to {station}",
            label(place)
        )?;
        render_series(&mut out, &series.values)?;
        out.push_str(" 3.4E+38\n");
    }
    out.push_str("Stage and Flow Boundary and Ungaged Areas\n       0       0\nTime Slicing Parameters\n       F\nHYDROGRAPH LOCATIONS\n");
    let mut requests = Vec::new();
    for (index, &[river, reach, _, kind]) in all_nodes.iter().enumerate() {
        if kind != "Cross Section" {
            continue;
        }
        let matches_reach_xs =
            |row: &[&str; 4]| row[0] == river && row[1] == reach && row[3] == "Cross Section";
        if index
            .checked_sub(1)
            .and_then(|i| all_nodes.get(i))
            .is_none_or(|row| !matches_reach_xs(row))
            || all_nodes
                .get(index + 1)
                .is_none_or(|row| !matches_reach_xs(row))
        {
            requests.push(index + 1);
        }
    }
    writeln!(out, " {} ", requests.len())?;
    for row in requests.chunks(10) {
        let values = row.iter().map(usize::to_string).collect::<Vec<_>>();
        columns(
            &mut out,
            &values.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    pumps_rules::append(&mut out, flow, geometry, &nodes)?;
    out.push_str("Extra Commands\n       0\n");
    Ok(out.replace('\n', "\r\n").into_bytes())
}
