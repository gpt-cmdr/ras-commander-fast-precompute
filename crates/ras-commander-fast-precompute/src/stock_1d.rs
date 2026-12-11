//! Stock Beaver storage-area connection event and boundary handoff for HEC-RAS 7.0.2.

use crate::{
    CONDITIONS, Encoder, R, dataset, event_date, geometry_source, group, invalid,
    junction_boundary, junction_hdf, parse_dates, read_series, series_rows, source::ProjectSources,
    stock_1d_execution::numeric, value,
};
use chrono::NaiveDateTime;
use hdf5_reader::Hdf5File;
use serde_json::Value;
use std::{fmt::Write, fs, path::Path};

pub(crate) const PROFILE: &str = "beaver-storage-connection-7.0.2-1d";
pub(crate) const BANNER: &str = "HEC-RAS 7.0.2 October 2026";
const INITIAL: &str = "/Event Conditions/Unsteady/Initial Conditions";
const XS: &str = "/Geometry/Cross Sections";
const NODES: &str = "/Geometry/GeomPreprocess/Node Info/Node Attributes";

pub(crate) fn require_profile(sources: &ProjectSources, manifest: &Value) -> R<()> {
    if sources.plan_number != "01"
        || sources.geometry_number != "01"
        || !sources.english
        || sources.sediment_active
        || sources.projection.is_some()
        || sources.gridded_dss.is_some()
        || sources.project.file_name().and_then(|name| name.to_str())
            != Some("Beaver_LS_SAConn.prj")
    {
        return Err(invalid("unsupported Beaver storage-area connection profile").into());
    }
    for (role, hash) in [
        (
            "project",
            "fa85dfaea2631b5b4d32c3a9a0e4349c4a346b85c65a5ff693efb1870b715462",
        ),
        (
            "plan",
            "9d0db19d8e651f51747297ffbda8eaf3f7c130fbd9d230da3b6c81ac21724923",
        ),
        (
            "geometry",
            "a63892ddf8b681876b0785f0d80b1889eb7056689ea4d253ec383e5578fb6f39",
        ),
        (
            "unsteady",
            "6ea74836fd86467cd1a5184516854e2b9f4882f9e2ffda94b092c0e815565006",
        ),
        (
            "mapper",
            "ae67da420c13e9e80e29d6281536009068c6a6b81f3c8a826715733524586203",
        ),
    ] {
        if manifest["inputs"][role]["sha256"] != hash {
            return Err(invalid(&format!("unqualified Beaver p01 {role} revision")).into());
        }
    }
    Ok(())
}

pub(crate) fn require_geometry(schema: &Value, directory: &Path) -> R<()> {
    let digest = geometry_source::schema_fingerprint(schema, directory)?;
    if digest != "dd9c4728eb3aabdb4e6abbf787d0affe32c1302f178fe76bf9996b4c78899601" {
        return Err(
            invalid("Beaver p01 requires qualified 7.0.2 refreshed g01.hdf geometry").into(),
        );
    }
    Ok(())
}

fn records<'a>(text: &'a str, key: &'a str) -> impl Iterator<Item = &'a str> {
    text.lines()
        .filter_map(|line| line.split_once('='))
        .filter_map(move |(name, data)| (name.trim() == key).then_some(data.trim()))
}

fn fields(text: &str) -> Vec<&str> {
    text.split(',').map(str::trim).collect()
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct Location<'a> {
    river: &'a str,
    reach: &'a str,
    station: &'a str,
}

impl<'a> Location<'a> {
    fn parse(record: &'a str) -> R<Self> {
        let location_fields = fields(record);
        let &[river, reach, station, ref tail @ ..] = location_fields.as_slice() else {
            return Err(invalid("missing 1D cross-section location").into());
        };
        if [river, reach, station].iter().any(|value| value.is_empty())
            || tail.iter().any(|value| !value.is_empty())
        {
            return Err(invalid("invalid 1D cross-section location").into());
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

struct Nodes<'a> {
    locations: Vec<(Location<'a>, usize, i32)>,
}

impl<'a> Nodes<'a> {
    fn read(file: &Hdf5File, raw: &'a [u8]) -> R<Self> {
        let nodes = file.dataset(NODES)?;
        let size = nodes.raw_element_size()?;
        let columns = ["River", "Reach", "Station", "Type"]
            .map(|field| geometry_source::compound(&nodes, field))
            .into_iter()
            .collect::<R<Vec<_>>>()?;
        if size == 0 || !raw.len().is_multiple_of(size) {
            return Err(invalid("invalid stock solver nodes").into());
        }
        let mut locations = Vec::new();
        for (index, row) in raw.chunks_exact(size).enumerate() {
            let [river, reach, station, kind] = std::array::from_fn(|i| {
                let (_, offset, width) = columns[i];
                geometry_source::trim_field(&row[offset..offset + width])
            });
            if kind? == "Cross Section" {
                locations.push((
                    Location {
                        river: river?,
                        reach: reach?,
                        station: station?,
                    },
                    locations.len(),
                    i32::try_from(index + 1)?,
                ));
            }
        }
        Ok(Self { locations })
    }

    fn find(&self, loc: Location<'_>) -> R<Option<(usize, i32)>> {
        let mut candidates = self.locations.iter().filter(|(key, _, _)| *key == loc);
        match (candidates.next(), candidates.next()) {
            (Some((_, index, node)), None) => Ok(Some((*index, *node))),
            (None, None) => Ok(None),
            _ => Err(invalid("missing or ambiguous stock cross-section solver node").into()),
        }
    }

    fn lookup(&self, loc: Location<'_>) -> R<(usize, i32)> {
        self.find(loc)?
            .ok_or_else(|| invalid("missing or ambiguous stock cross-section solver node").into())
    }
}

fn interior_section_request(
    location: Location<'_>,
    upstream: Location<'_>,
    downstream: Location<'_>,
) -> bool {
    if (location.river, location.reach) != (upstream.river, upstream.reach)
        || (downstream.river, downstream.reach) != (upstream.river, upstream.reach)
    {
        return false;
    }
    let [Ok(station), Ok(first), Ok(last)] =
        [location.station, upstream.station, downstream.station].map(str::parse::<f64>)
    else {
        return false;
    };
    station > first.min(last) && station < first.max(last)
}

struct Event<'a> {
    start: NaiveDateTime,
    end: NaiveDateTime,
    upstream: Location<'a>,
    downstream: Location<'a>,
    inflow_rows: Vec<f32>,
    outlet: Outlet,
    initial_flow: &'a str,
    storage: Vec<(&'a str, f32)>,
    groundwater: Option<Groundwater<'a>>,
}

struct Groundwater<'a> {
    area: &'a str,
    distance: f32,
    permeability: f32,
    series: Vec<f32>,
}

impl<'a> Groundwater<'a> {
    fn read(block: &'a str, duration: i64) -> R<Self> {
        let (location, body) = block
            .split_once('\n')
            .ok_or_else(|| invalid("missing groundwater boundary data"))?;
        let location = fields(location);
        let &["", "", "", retired, "", area] = location.as_slice() else {
            return Err(invalid("invalid groundwater storage location").into());
        };
        if area.is_empty()
            || !(retired.len() == 8 && retired.bytes().all(|byte| byte == 0))
            || value(body, "Use DSS")? != "False"
            || value(body, "Use Fixed Start Time")? != "False"
            || value(body, "Is Critical Boundary")? != "False"
            || value(body, "Interval")? != "1HOUR"
        {
            return Err(invalid("unsupported groundwater boundary settings").into());
        }
        let distance: f32 = value(body, "Ground Water Darcy Distance")?.parse()?;
        let permeability: f32 = value(body, "Ground Water Darcy K")?.parse()?;
        let stages = read_series(body, "Ground Water Interflow")?;
        if [distance, permeability]
            .iter()
            .any(|&v| v <= 0.0 || !v.is_finite())
            || stages.iter().any(|stage| !stage.is_finite())
        {
            return Err(invalid("invalid groundwater distance, permeability or stages").into());
        }
        Ok(Self {
            area,
            distance,
            permeability,
            series: series_rows(&stages, 60, duration)?,
        })
    }

    fn node(&self, file: &Hdf5File, raw: &[u8]) -> R<i32> {
        storage_node(&file.dataset(NODES)?, raw, self.area)
    }
}

pub(crate) fn storage_node(nodes: &hdf5_reader::Dataset, raw: &[u8], area: &str) -> R<i32> {
    let (stride, name, width) = geometry_source::compound(nodes, "Name")?;
    let (_, kind, kind_width) = geometry_source::compound(nodes, "Type")?;
    if stride == 0 || !raw.len().is_multiple_of(stride) {
        return Err(invalid("invalid stock groundwater solver nodes").into());
    }
    let mut found = None;
    for (index, row) in raw.chunks_exact(stride).enumerate() {
        if geometry_source::trim_field(&row[kind..kind + kind_width])? == "Storage Area"
            && geometry_source::trim_field(&row[name..name + width])? == area
            && found.replace(i32::try_from(index + 1)?).is_some()
        {
            return Err(invalid("ambiguous groundwater storage node").into());
        }
    }
    found.ok_or_else(|| invalid("missing groundwater storage node").into())
}

enum Outlet {
    Rating(Vec<f32>),
    NormalDepth(f32),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum StorageRatingProfile {
    Beaver,
    Bridge,
    Culvert,
    CulvertFlap,
    Encroachment,
    GroundwaterLeak,
    LateralCulvert,
    LateralGate,
    LateralLevee,
    LateralSpan,
    ModPuls,
    SedimentRules,
    TwoGates,
}

impl StorageRatingProfile {
    fn output_interval(self) -> &'static str {
        if matches!(self, Self::Bridge | Self::LateralLevee) {
            "Mapping Interval"
        } else {
            "Output Interval"
        }
    }
}

fn read_event<'a>(
    plan: &str,
    flow: &'a str,
    geometry: &'a str,
    profile: StorageRatingProfile,
) -> R<Event<'a>> {
    if value(flow, "Use Restart")? != "0" {
        return Err(invalid("Beaver p01 requires computed initial conditions").into());
    }
    let (start, end) = parse_dates(plan)?;
    let mut blocks = flow.split("\nBoundary Location=").skip(1);
    let (up_location, upstream) = blocks
        .next()
        .and_then(|item| item.split_once('\n'))
        .ok_or_else(|| invalid("missing upstream boundary"))?;
    if matches!(
        profile,
        StorageRatingProfile::TwoGates | StorageRatingProfile::LateralGate
    ) {
        let gate = blocks
            .next()
            .ok_or_else(|| invalid("missing lateral gates"))?;
        let expected = if profile == StorageRatingProfile::TwoGates {
            2
        } else {
            1
        };
        if records(gate, "Gate Name").count() != expected {
            return Err(invalid("unexpected number of lateral gate groups").into());
        }
    }
    if profile == StorageRatingProfile::SedimentRules {
        let lateral = blocks
            .next()
            .ok_or_else(|| invalid("missing sediment concentration rule"))?;
        if records(lateral, "Rule Operation").next().is_none()
            || records(lateral, "Rule Gate Data").count() != 1
        {
            return Err(invalid("expected one authored sediment gate rule").into());
        }
    }
    let (down_location, downstream) = blocks
        .next()
        .and_then(|item| item.split_once('\n'))
        .ok_or_else(|| invalid("missing downstream boundary"))?;
    let groundwater = if profile == StorageRatingProfile::GroundwaterLeak {
        let block = blocks
            .next()
            .ok_or_else(|| invalid("missing storage groundwater boundary"))?;
        Some(Groundwater::read(block, (end - start).num_seconds())?)
    } else {
        None
    };
    if blocks.next().is_some() {
        return Err(invalid("extra Beaver p01 boundary").into());
    }
    for block in std::iter::once(upstream)
        .chain((profile != StorageRatingProfile::Bridge).then_some(downstream))
    {
        for key in ["Use DSS", "Use Fixed Start Time", "Is Critical Boundary"] {
            if value(block, key)? != "False" {
                return Err(invalid("expected an inline Beaver boundary").into());
            }
        }
    }
    if value(upstream, "Interval")? != "1HOUR"
        || (!matches!(
            profile,
            StorageRatingProfile::ModPuls
                | StorageRatingProfile::Culvert
                | StorageRatingProfile::Bridge
                | StorageRatingProfile::LateralGate
        ) && value(downstream, "Interval")? != "1HOUR")
    {
        return Err(invalid("expected an hourly flow and rating profile").into());
    }

    let upstream_location = Location::parse(up_location)?;
    let downstream_location = Location::parse(down_location)?;
    let initial = fields(value(flow, "Initial Flow Loc")?);
    let &[river, reach, station, initial_flow] = initial.as_slice() else {
        return Err(invalid("invalid stock initial flow location").into());
    };
    if (Location {
        river,
        reach,
        station,
    }) != upstream_location
        || !initial_flow.parse::<f32>()?.is_finite()
    {
        return Err(invalid("invalid Beaver start-of-reach flow").into());
    }

    let mut inflow = read_series(upstream, "Flow Hydrograph")?;
    if profile == StorageRatingProfile::SedimentRules {
        let multiplier: f32 = value(upstream, "Flow Hydrograph QMult")?.parse()?;
        if !multiplier.is_finite() || multiplier <= 0.0 {
            return Err(invalid("invalid SedRuleLat discharge multiplier").into());
        }
        for discharge in &mut inflow {
            *discharge *= multiplier;
        }
    }
    let inflow_rows = series_rows(&inflow, 60, (end - start).num_seconds())?;
    if inflow.iter().any(|number| !number.is_finite()) {
        return Err(invalid("invalid Beaver inflow ordinates").into());
    }
    let outlet = if profile == StorageRatingProfile::Bridge {
        let slope: f32 = value(downstream, "Friction Slope")?.parse()?;
        if !slope.is_finite() || slope <= 0.0 {
            return Err(invalid("invalid Beaver downstream normal-depth slope").into());
        }
        Outlet::NormalDepth(slope)
    } else {
        let rating_count: usize = value(downstream, "Rating Curve")?.parse()?;
        let rating = downstream
            .lines()
            .skip_while(|line| !line.starts_with("Rating Curve="))
            .skip(1)
            .take(rating_count.div_ceil(5))
            .flat_map(|line| line.as_bytes().chunks(8))
            .map(|field| Ok(std::str::from_utf8(field)?.trim().parse::<f32>()?))
            .collect::<R<Vec<_>>>()?;
        if rating.len() != 2 * rating_count
            || rating_count < 2
            || rating.iter().any(|number| !number.is_finite())
            || rating
                .windows(4)
                .step_by(2)
                .any(|pair| pair[0] >= pair[2] || pair[1] >= pair[3])
        {
            return Err(invalid("invalid Beaver rating-curve ordinates").into());
        }
        Outlet::Rating(rating)
    };

    let mut storage = Vec::new();
    for area in records(geometry, "Storage Area") {
        let (name, _) = area
            .split_once(',')
            .ok_or_else(|| invalid("invalid storage-area record"))?;
        let mut matches = records(flow, "Initial Storage Elev")
            .filter_map(|entry| entry.split_once(','))
            .filter(|(key, _)| key.trim() == name.trim());
        let (_, raw) = matches
            .next()
            .ok_or_else(|| invalid("missing initial storage elevation"))?;
        let elevation: f32 = raw.trim().parse()?;
        if matches.next().is_some() || !elevation.is_finite() || !name.is_ascii() || name.len() > 16
        {
            return Err(invalid("invalid Beaver storage-area initial conditions").into());
        }
        storage.push((name.trim(), elevation));
    }
    let expected_storage = match profile {
        StorageRatingProfile::Beaver | StorageRatingProfile::GroundwaterLeak => 2,
        StorageRatingProfile::Bridge
        | StorageRatingProfile::Culvert
        | StorageRatingProfile::Encroachment
        | StorageRatingProfile::ModPuls => 0,
        StorageRatingProfile::CulvertFlap
        | StorageRatingProfile::LateralCulvert
        | StorageRatingProfile::LateralGate
        | StorageRatingProfile::LateralLevee
        | StorageRatingProfile::LateralSpan
        | StorageRatingProfile::SedimentRules
        | StorageRatingProfile::TwoGates => 1,
    };
    if storage.len() != expected_storage
        || records(flow, "Initial Storage Elev").count() != storage.len()
        || groundwater
            .as_ref()
            .is_some_and(|data| !storage.iter().any(|(area, _)| *area == data.area))
    {
        return Err(invalid("unexpected storage-area initial conditions").into());
    }
    Ok(Event {
        start,
        end,
        upstream: upstream_location,
        downstream: downstream_location,
        inflow_rows,
        outlet,
        initial_flow,
        storage,
        groundwater,
    })
}

pub(crate) fn coordinates(enc: &mut Encoder<'_>, file: &Hdf5File, index: usize) -> R<Value> {
    let info = file
        .dataset(&format!("{XS}/Polyline Info"))?
        .read_array::<i32>()?;
    let points = file
        .dataset(&format!("{XS}/Polyline Points"))?
        .read_array::<f64>()?;
    if !matches!(info.shape(), [count, 4] if index < *count)
        || !matches!(points.shape(), [_, 2])
        || info[[index, 3]] != 1
    {
        return Err(invalid("invalid Beaver cross-section cut line").into());
    }
    let start = usize::try_from(info[[index, 0]])?;
    let length = usize::try_from(info[[index, 1]])?;
    let end = start
        .checked_add(length)
        .filter(|end| *end <= points.shape()[0])
        .ok_or_else(|| invalid("invalid Beaver cross-section coordinate range"))?;
    if length < 2 {
        return Err(invalid("missing Beaver cut-line coordinates").into());
    }
    let mut raw = Vec::with_capacity(length * 16);
    for row in start..end {
        raw.extend(points[[row, 0]].to_le_bytes());
        raw.extend(points[[row, 1]].to_le_bytes());
    }
    enc.data(
        "Coordinates",
        Some(vec![length, 2]),
        "030011203f000800000000004000340b0034ff030000",
        8,
        &raw,
    )
}

pub(crate) fn append(enc: &mut Encoder<'_>, schema: &mut Value, sources: &ProjectSources) -> R<()> {
    append_for(enc, schema, sources, StorageRatingProfile::Beaver)
}

pub(crate) fn append_for(
    enc: &mut Encoder<'_>,
    schema: &mut Value,
    sources: &ProjectSources,
    profile: StorageRatingProfile,
) -> R<()> {
    let plan = fs::read_to_string(&sources.plan)?;
    let flow = fs::read_to_string(&sources.unsteady)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let event = read_event(&plan, &flow, &geometry, profile)?;
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let raw_nodes = file.dataset(NODES)?.read_raw_bytes()?;
    let nodes = Nodes::read(&file, &raw_nodes)?;
    junction_hdf::append_plan_with_output_interval(
        enc,
        schema,
        sources,
        profile.output_interval(),
    )?;

    let (outlet_group, outlet_data, outlet_shape) = match &event.outlet {
        Outlet::Rating(rows) => ("Rating Curves", rows.as_slice(), vec![rows.len() / 2, 2]),
        Outlet::NormalDepth(slope) => ("Normal Depths", std::slice::from_ref(slope), vec![1]),
    };

    let groups = schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing HDF groups"))?;
    groups.extend([
        group(&format!("{CONDITIONS}/Flow Hydrographs"), vec![]),
        group(&format!("{CONDITIONS}/{outlet_group}"), vec![]),
    ]);
    let groundwater_group = format!("{CONDITIONS}/Ground Water Inflows");
    if event.groundwater.is_some() {
        groups.push(group(&groundwater_group, vec![]));
    }
    let datasets = schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing HDF datasets"))?;
    for (loc, category, series, shape) in [
        (
            event.upstream,
            "Flow Hydrographs",
            event.inflow_rows.as_slice(),
            vec![event.inflow_rows.len() / 2, 2],
        ),
        (event.downstream, outlet_group, outlet_data, outlet_shape),
    ] {
        let (xs, node) = nodes.lookup(loc)?;
        let mut attrs = vec![
            enc.i32s("Node Index", &[node], false)?,
            enc.string("River", &[loc.river], false)?,
            enc.string("Reach", &[loc.reach], false)?,
            enc.string("RS", &[loc.station], false)?,
        ];
        if matches!(
            profile,
            StorageRatingProfile::Beaver
                | StorageRatingProfile::Culvert
                | StorageRatingProfile::LateralSpan
                | StorageRatingProfile::LateralLevee
                | StorageRatingProfile::ModPuls
        ) {
            attrs.push(coordinates(enc, &file, xs)?);
        }
        if loc == event.upstream {
            attrs.extend([
                enc.string("Data Type", &["INST-VAL"], false)?,
                enc.string("Interval", &["Days"], false)?,
                enc.string("Start Date", &[&event_date(event.start)], false)?,
                enc.string("End Date", &[&event_date(event.end)], false)?,
            ]);
        }
        let path = format!("{CONDITIONS}/{category}/{}", loc.label());
        datasets.push(dataset(enc.f32s(&path, series, Some(shape))?, attrs));
    }
    if let Some(groundwater) = &event.groundwater {
        let path = format!("{groundwater_group}/SA: {}", groundwater.area);
        datasets.push(dataset(
            enc.f32s(
                &path,
                &groundwater.series,
                Some(vec![groundwater.series.len() / 2, 2]),
            )?,
            vec![
                enc.i32s("Node Index", &[groundwater.node(&file, &raw_nodes)?], false)?,
                enc.string("Storage Area", &[groundwater.area], false)?,
                enc.string("Data Type", &["INST-VAL"], false)?,
                enc.string("Interval", &["Days"], false)?,
                enc.string("Start Date", &[&event_date(event.start)], false)?,
                enc.string("End Date", &[&event_date(event.end)], false)?,
                // The event HDF stores daily conductivity and the .b record stores the
                // authored hourly value.
                enc.f32s(
                    "Ground Water Darcy K",
                    &[groundwater.permeability * 24.0],
                    None,
                )?,
                enc.f32s("Ground Water Distance", &[groundwater.distance], None)?,
            ],
        ));
    }
    append_storage_initial(enc, datasets, &event.storage)
}

pub(crate) fn append_storage_initial(
    enc: &mut Encoder<'_>,
    datasets: &mut Vec<Value>,
    storage: &[(&str, f32)],
) -> R<()> {
    if storage.is_empty() {
        return Ok(());
    }
    let elevations: Vec<_> = storage.iter().map(|(_, elevation)| *elevation).collect();
    let names: Vec<_> = storage
        .iter()
        .map(|(name, _)| format!("{name:<16}"))
        .collect();
    let names: Vec<_> = names.iter().map(String::as_str).collect();
    let count = names.len();
    datasets.extend([
        dataset(
            enc.f32s(
                &format!("{INITIAL}/Storage Area Elevations"),
                &elevations,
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
    Ok(())
}

fn columns(out: &mut String, entries: &[&str]) -> R<()> {
    for entry in entries {
        if entry.len() > 8 || !entry.is_ascii() {
            return Err(invalid("invalid 8-column Beaver execution value").into());
        }
        write!(out, "{entry:>8}")?;
    }
    writeln!(out)?;
    Ok(())
}

pub(crate) fn decimal(value: f32) -> String {
    let text = format!("{value:.2}");
    let compact = text.trim_end_matches('0').trim_end_matches('.');
    if let Some(fraction) = compact.strip_prefix("0.") {
        format!(".{fraction}")
    } else if let Some(fraction) = compact.strip_prefix("-0.") {
        format!("-.{fraction}")
    } else {
        compact.to_owned()
    }
}

fn render_values(out: &mut String, numbers: impl Iterator<Item = f32>) -> R<()> {
    let values = numbers.map(decimal).collect::<Vec<_>>();
    for row in values.chunks(10) {
        columns(out, &row.iter().map(String::as_str).collect::<Vec<_>>())?;
    }
    Ok(())
}

pub(crate) fn render_hourly_series(out: &mut String, values: &[f32]) -> R<()> {
    columns(out, &[&(values.len() / 2).to_string()])?;
    for (row, chunk) in values.chunks(10).enumerate() {
        let values: Vec<_> = chunk
            .chunks_exact(2)
            .enumerate()
            .flat_map(|(i, pair)| [(row * 5 + i).to_string(), decimal(pair[1])])
            .collect();
        columns(out, &values.iter().map(String::as_str).collect::<Vec<_>>())?;
    }
    Ok(())
}

pub(crate) fn boundary(sources: &ProjectSources) -> R<Vec<u8>> {
    boundary_for(
        sources,
        StorageRatingProfile::Beaver,
        "       0       0       0       0\n",
    )
}

pub(crate) fn boundary_for(
    sources: &ProjectSources,
    profile: StorageRatingProfile,
    gate_records: &str,
) -> R<Vec<u8>> {
    boundary_with_breaches(sources, profile, gate_records, "       0\n")
}

pub(crate) fn boundary_with_breaches(
    sources: &ProjectSources,
    profile: StorageRatingProfile,
    gate_records: &str,
    breach_records: &str,
) -> R<Vec<u8>> {
    let project = fs::read_to_string(&sources.project)?;
    let plan = fs::read_to_string(&sources.plan)?;
    let flow = fs::read_to_string(&sources.unsteady)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let event = read_event(&plan, &flow, &geometry, profile)?;
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let raw_nodes = file.dataset(NODES)?.read_raw_bytes()?;
    let nodes = Nodes::read(&file, &raw_nodes)?;
    let (_, upstream_index) = nodes.lookup(event.upstream)?;
    let short = value(&plan, "Short Identifier")?;
    if short.len() > 64 || !short.is_ascii() {
        return Err(invalid("invalid Beaver plan identifiers").into());
    }
    let stem = sources
        .project
        .file_stem()
        .and_then(|item| item.to_str())
        .ok_or_else(|| invalid("missing Beaver project filename"))?;
    let dss = match value(&plan, "DSS File")? {
        "dss" => format!("{stem}.dss"),
        "beaver.dss" if profile == StorageRatingProfile::Culvert => "beaver.dss".to_owned(),
        "a.dss" if profile == StorageRatingProfile::LateralGate => "a.dss".to_owned(),
        _ => return Err(invalid("invalid Beaver plan DSS output name").into()),
    };

    let has_rating = usize::from(matches!(&event.outlet, Outlet::Rating(_)));
    let counts = format!("       1       1{has_rating:>8}       0\n       0       0\n       F\n");
    let mut out = format!(
        "{BANNER}\n{counts}       1\nInitial Conditions Flow Information\n       1        Initial Profile\n"
    );
    columns(&mut out, &[event.initial_flow, &upstream_index.to_string()])?;
    out.push_str(
        "Flow and Seasonal Roughness Flag (plan)\n       F       F\n       2       0       0\n",
    );
    match &event.outlet {
        Outlet::Rating(rating) => {
            columns(&mut out, &["4"])?;
            columns(&mut out, &[&(rating.len() / 2).to_string()])?;
            render_values(&mut out, rating.iter().skip(1).step_by(2).copied())?;
            render_values(&mut out, rating.iter().step_by(2).copied())?;
        }
        Outlet::NormalDepth(slope) => columns(&mut out, &["3", "0", numeric(&slope.to_string())])?,
    }
    for (_, elevation) in &event.storage {
        columns(&mut out, &[&decimal(*elevation)])?;
    }
    writeln!(
        out,
        "{counts}Project Title, Plan Title and Plan ShortID\n{}\n{}\n{short:<64}",
        value(&project, "Proj Title")?,
        value(&plan, "Plan Title")?,
    )?;
    if profile == StorageRatingProfile::GroundwaterLeak {
        junction_boundary::job_control_with_timed_restart(&mut out, &plan, &dss)?;
    } else {
        junction_boundary::job_control(&mut out, &plan, &dss)?;
    }
    writeln!(
        out,
        "Computational Time Window\n  Start Date/Time       = {}\n  End Date/Time         = {}",
        event_date(event.start),
        event_date(event.end),
    )?;
    out.push_str("Initial Conditions (use restart file?)\n       F\nLog File Information\n");
    if profile == StorageRatingProfile::CulvertFlap && value(&plan, "Write Detailed")? == "1" {
        let (start, end) = parse_dates(&format!(
            "Simulation Date={}",
            value(&plan, "Detailed Time")?
        ))?;
        let elapsed = [start, end].map(|time| (time - event.start).num_seconds());
        if start < event.start
            || end < start
            || end > event.end
            || elapsed.iter().any(|seconds| seconds % 3600 != 0)
        {
            return Err(invalid("invalid hourly flap-gate log window").into());
        }
        let hours = elapsed.map(|seconds| (seconds / 3600).to_string());
        columns(&mut out, &["T", &hours[0], &hours[1]])?;
    } else {
        out.push_str("       T-3.4E+38 3.4E+38\n");
    }
    out.push_str(concat!(
        "Computation Level Output\n",
        "       F-3.4E+38 3.4E+38       F       F       F       F       F       F       F       F       F",
    ));
    columns(&mut out, &[value(&plan, profile.output_interval())?])?;
    writeln!(
        out,
        "Mixed Flow - Acceleration term reduction based on Froude number"
    )?;
    columns(
        &mut out,
        &[
            if value(&plan, "UNET Froude Reduction")? == "False" {
                "F"
            } else {
                "T"
            },
            value(&plan, "UNET Froude Power")?,
            if profile == StorageRatingProfile::TwoGates {
                numeric(value(&plan, "UNET Froude Limit")?)
            } else {
                value(&plan, "UNET Froude Limit")?
            },
            "1",
        ],
    )?;
    out.push_str("Number of Gate Groups and Internal Boundaries with Gates\n");
    out.push_str(gate_records);
    out.push_str("Breach Data\n");
    out.push_str(breach_records);
    out.push_str(concat!(
        "Hydrograph Data\n       1\n",
        "       F       F       T       F       F               F\n",
    ));
    writeln!(out, "Upstream Flow Hydrograph - {}", event.upstream.label())?;
    render_hourly_series(&mut out, &event.inflow_rows)?;
    out.push_str(" 3.4E+38\n");
    match &event.outlet {
        Outlet::Rating(rating) => {
            out.push_str("       F       F       F       F       T\nDownstream Rating Curve\n");
            columns(&mut out, &[&(rating.len() / 2).to_string()])?;
            render_values(&mut out, rating.iter().copied())?;
        }
        Outlet::NormalDepth(slope) => {
            out.push_str("       F       F       F       T       F\nDownstream Normal Depth\n");
            columns(&mut out, &[numeric(&slope.to_string())])?;
        }
    }
    out.push_str("Internal Observed Stage/Flow Boundaries\n       0\nGround Water Interflows\n");
    if let Some(groundwater) = &event.groundwater {
        columns(&mut out, &["1"])?;
        columns(
            &mut out,
            &[
                &groundwater.node(&file, &raw_nodes)?.to_string(),
                "0",
                &decimal(groundwater.distance),
                &decimal(groundwater.permeability),
            ],
        )?;
        out.push_str("Ground Water Stage Time Series\n");
        render_hourly_series(&mut out, &groundwater.series)?;
    } else {
        columns(&mut out, &["0"])?;
    }
    out.push_str(concat!(
        "Old River Diversions\n       F\n",
        "Lateral Inflows, Ungaged Lateral Inflows, Outlet TS, and Observed DSS\n       0       0       0       0\n",
        "Stage and Flow Boundary and Ungaged Areas\n       0       0\n",
        "Time Slicing Parameters\n       F\nHYDROGRAPH LOCATIONS\n",
    ));
    let mut requests = Vec::new();
    for request in records(&plan, "Stage Flow Hydrograph") {
        let location = Location::parse(request)?;
        // HEC-RAS omits output requests for removed interior sections in this
        // single-reach layout. Requests at the boundaries still require a node.
        match nodes.find(location)? {
            Some((_, index)) => requests.push(index),
            None if profile == StorageRatingProfile::ModPuls
                && interior_section_request(location, event.upstream, event.downstream) => {}
            None => {
                return Err(invalid("missing or ambiguous stock cross-section solver node").into());
            }
        }
    }
    if matches!(
        profile,
        StorageRatingProfile::TwoGates
            | StorageRatingProfile::CulvertFlap
            | StorageRatingProfile::LateralCulvert
            | StorageRatingProfile::LateralGate
            | StorageRatingProfile::LateralLevee
            | StorageRatingProfile::LateralSpan
    ) {
        requests.extend([upstream_index, nodes.lookup(event.downstream)?.1]);
        requests.sort_unstable();
        requests.dedup();
    }
    let requests: Vec<_> = requests.into_iter().map(|node| node.to_string()).collect();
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
