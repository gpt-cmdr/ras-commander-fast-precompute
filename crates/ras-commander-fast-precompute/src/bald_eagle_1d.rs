//! Plan and event assembly for the stock 7.0.2 one-dimensional dam breach study.

#[path = "bald_eagle_1d_boundary.rs"]
pub(crate) mod boundary;

use crate::{
    CONDITIONS, Encoder, R, dataset, event_date,
    geometry_source::schema_fingerprint_with_fill_values,
    group, invalid, invoke_writer, junction_hdf, muncie_event, parse_dates, read_series,
    series_rows,
    source::{ProjectSources, assessment, read_ras_text},
    stage_publication, value,
};
use chrono::NaiveDateTime;
use hdf5_reader::Hdf5File;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

const PROFILES: &str = include_str!("bald_eagle_1d_profiles.json");
pub(crate) const PROFILE: &str = "bald-eagle-7.0.2-1d-dam-breach";
const DSS_NAME: &str = "Bald_Eagle_Creek.dss";
const NODE_TABLE: &str = "/Geometry/GeomPreprocess/Node Info/Node Attributes";
const INITIAL: &str = "/Event Conditions/Unsteady/Initial Conditions";
pub(crate) type Station<'a> = [&'a str; 3];

pub(crate) fn records<'a>(text: &'a str, key: &'a str) -> impl Iterator<Item = &'a str> {
    text.lines().filter_map(move |line| {
        let (name, value) = line.split_once('=')?;
        (name == key).then_some(value)
    })
}

pub(crate) fn fields<const N: usize>(text: &str) -> R<[&str; N]> {
    text.split(',')
        .map(str::trim)
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| invalid("invalid Bald Eagle field count").into())
}

pub(crate) fn matches(sources: &ProjectSources) -> bool {
    sources.project.file_name().and_then(|name| name.to_str()) == Some("BaldEagleDamBrk.prj")
        && sources.projection.is_none()
        && sources.mapper.is_none()
        && sources.english
        && !sources.sediment_active
        && sources.gridded_dss.is_none()
        && matches!(
            sources.plan_number.as_str(),
            "02" | "03" | "04" | "05" | "06" | "07" | "08" | "09" | "10" | "11"
        )
}

fn profile(sources: &ProjectSources) -> R<Value> {
    let data: Value = serde_json::from_str(PROFILES)?;
    let entry = &data[&sources.plan_number];
    if !matches(sources) || !entry.is_object() {
        return Err(invalid("unsupported 1D Bald Eagle plan").into());
    }
    Ok(entry.clone())
}

pub(crate) fn require_profile(sources: &ProjectSources, manifest: &Value) -> R<()> {
    let profile = profile(sources)?;
    for role in ["project", "plan", "geometry", "unsteady"] {
        if manifest["inputs"][role]["sha256"] != profile["inputs"][role] {
            return Err(invalid(&format!("unqualified 1D Bald Eagle {role} revision")).into());
        }
    }
    Ok(())
}

pub(crate) fn require_geometry(
    schema: &Value,
    directory: &Path,
    sources: &ProjectSources,
) -> R<()> {
    let expected = profile(sources)?;
    if schema_fingerprint_with_fill_values(schema, directory)? != expected["geometry_hdf"] {
        return Err(invalid("1D Bald Eagle requires its qualified refreshed geometry").into());
    }
    Ok(())
}

pub(crate) fn dss_input(sources: &ProjectSources) -> R<Option<(PathBuf, Value)>> {
    let flow = read_ras_text(&sources.unsteady)?;
    if !records(&flow, "Use DSS").any(|item| item.trim() == "True") {
        return Ok(None);
    }
    let signed = profile(sources)?;
    let digest = signed["dss_sha256"]
        .as_str()
        .ok_or_else(|| invalid("missing Bald Eagle DSS digest"))?;
    Ok(Some(signed_dss(sources, digest)?))
}

pub(crate) fn signed_dss(sources: &ProjectSources, digest: &str) -> R<(PathBuf, Value)> {
    let directory = sources
        .unsteady
        .parent()
        .ok_or_else(|| invalid("missing Bald Eagle source directory"))?
        .canonicalize()?;
    let dss = directory.join(DSS_NAME).canonicalize()?;
    if !dss.starts_with(&directory) || !dss.is_file() {
        return Err(invalid("invalid project-relative Bald Eagle DSS input").into());
    }
    let identity = assessment(&dss)?;
    if identity["sha256"] != digest {
        return Err(invalid("unqualified Bald Eagle DSS revision").into());
    }
    Ok((dss, identity))
}

pub(crate) struct Boundaries<'a> {
    pub(crate) inflow: Option<(Station<'a>, &'a str)>,
    pub(crate) outlet: (Station<'a>, &'a str),
    pub(crate) gate: Option<(Station<'a>, &'a str)>,
    pub(crate) lateral: Vec<(Station<'a>, &'a str, &'a str, &'a str)>,
}

pub(crate) fn boundaries(flow: &str) -> R<Boundaries<'_>> {
    let mut inflow = None;
    let mut outlet = None;
    let mut gate = None;
    let mut lateral = Vec::new();
    for block in flow.split("\nBoundary Location=").skip(1) {
        let (line, body) = block
            .split_once('\n')
            .ok_or_else(|| invalid("missing Bald Eagle boundary settings"))?;
        let fields = line.split(',').map(str::trim).collect::<Vec<_>>();
        let (river, reach, station, end_station, area) = match fields.as_slice() {
            &[river, reach, station, end_station, "", area]
            | &[river, reach, station, end_station, "", area, "", ""] => {
                (river, reach, station, end_station, area)
            }
            _ => return Err(invalid("unsupported Bald Eagle boundary location").into()),
        };
        let key = [river, reach, station];
        if value(body, "Flow Hydrograph").is_ok() {
            if inflow.replace((key, body)).is_some() {
                return Err(invalid("multiple Bald Eagle upstream hydrographs").into());
            }
        } else if let Ok(slope) = value(body, "Friction Slope") {
            if outlet.replace((key, slope)).is_some() {
                return Err(invalid("multiple Bald Eagle normal-depth boundaries").into());
            }
        } else if value(body, "Gate Name").is_ok() {
            if gate.replace((key, body)).is_some() {
                return Err(invalid("multiple Bald Eagle gate boundaries").into());
            }
        } else if value(body, "Lateral Inflow Hydrograph").is_ok()
            || value(body, "Uniform Lateral Inflow Hydrograph").is_ok()
        {
            lateral.push((key, end_station, area, body));
        } else {
            return Err(invalid("unsupported Bald Eagle boundary type").into());
        }
    }
    Ok(Boundaries {
        inflow,
        outlet: outlet.ok_or_else(|| invalid("missing Bald Eagle normal-depth boundary"))?,
        gate,
        lateral,
    })
}

#[cfg(feature = "dss")]
fn read_dss(path: &Path, pathname: &str, start: NaiveDateTime, end: NaiveDateTime) -> R<Vec<f32>> {
    use dss_core::{
        TsKind,
        dss6::{DatasetOptions, Dss6File},
        is_missing,
    };
    let mut parts = pathname.split('/').collect::<Vec<_>>();
    if !matches!(parts.as_slice(), ["", _, _, "FLOW", _, "15MIN", _, ""]) {
        return Err(invalid("unsupported Bald Eagle DSS6 pathname").into());
    }
    // A regular time-series window selects its own dated DSS block(s).
    parts[4] = "";
    let request = parts.join("/").to_ascii_uppercase();
    let epoch = chrono::NaiveDate::from_ymd_opt(1899, 12, 31)
        .and_then(|date| date.and_hms_opt(0, 0, 0))
        .ok_or_else(|| invalid("invalid DSS6 epoch"))?;
    let start = (start - epoch).num_seconds();
    let end = (end - epoch).num_seconds();
    let seconds = 900;
    if end < start || start % seconds != 0 || end % seconds != 0 {
        return Err(invalid("Bald Eagle event does not align with the DSS6 grid").into());
    }
    let file = Dss6File::open(path)?;
    let result = file.read_ts_dataset(request.as_bytes(), &DatasetOptions::window(start, end))?;
    let s = result.series;
    let count = usize::try_from((end - start) / seconds + 1)?;
    if s.kind
        != (TsKind::Regular {
            interval_seconds: seconds,
        })
        || s.units != "CFS"
        || s.data_type != "INST-VAL"
        || s.quality.is_some()
        || s.time_zone.is_some()
        || result.report.time_offset_minutes != Some(0)
        || result.report.filled_no_data != 0
        || !result.report.warnings.is_empty()
        || s.times.len() != count
        || s.values.len() != count
    {
        return Err(invalid(&format!(
            "unsupported or incomplete Bald Eagle DSS6 series {pathname}"
        ))
        .into());
    }
    s.times
        .into_iter()
        .zip(s.values.to_f64())
        .enumerate()
        .map(|(index, (time, ordinate))| {
            let value = ordinate as f32;
            if time != start + i64::try_from(index)? * seconds
                || is_missing(ordinate)
                || !value.is_finite()
            {
                return Err(invalid(&format!(
                    "invalid Bald Eagle DSS6 ordinate {index}: {pathname}"
                ))
                .into());
            }
            Ok(value)
        })
        .collect()
}

#[cfg(not(feature = "dss"))]
fn read_dss(_: &Path, _: &str, _: NaiveDateTime, _: NaiveDateTime) -> R<Vec<f32>> {
    Err(invalid(crate::DSS_BUILD_REQUIRED).into())
}

pub(crate) fn series(
    body: &str,
    key: &str,
    dss: Option<&Path>,
    start: NaiveDateTime,
    end: NaiveDateTime,
) -> R<(usize, Vec<f32>)> {
    if value(body, "Use Fixed Start Time")? != "False"
        || value(body, "Is Critical Boundary")? != "False"
    {
        return Err(invalid("unsupported Bald Eagle boundary window or critical flow").into());
    }
    let interval = match value(body, "Use DSS")? {
        "True" if value(body, "DSS File")? == DSS_NAME => 15,
        "False" => match value(body, "Interval")? {
            "1HOUR" => 60,
            "3HOUR" => 180,
            _ => return Err(invalid("unsupported inline flow source interval").into()),
        },
        _ => return Err(invalid("unsupported Bald Eagle flow source interval").into()),
    };
    let mut data = if interval == 15 {
        let path = dss.ok_or_else(|| invalid("missing signed Bald Eagle DSS6 input"))?;
        read_dss(path, value(body, "DSS Path")?, start, end)?
    } else {
        read_series(body, key)?
    };
    let setting = |suffix: &str| -> R<Option<f32>> {
        Ok(value(body, &format!("{key} {suffix}"))
            .ok()
            .filter(|item| !item.is_empty())
            .map(str::parse)
            .transpose()?)
    };
    let multiplier = setting("QMult")?.unwrap_or(1.0);
    let minimum = setting("QMin")?;
    if !multiplier.is_finite() || minimum.is_some_and(|v| !v.is_finite()) {
        return Err(invalid("nonfinite Bald Eagle flow adjustment").into());
    }
    for ordinate in &mut data {
        let adjusted = *ordinate * multiplier;
        if !adjusted.is_finite() {
            return Err(invalid("nonfinite Bald Eagle flow ordinate").into());
        }
        *ordinate = minimum.map_or(adjusted, |floor| adjusted.max(floor));
    }
    Ok((interval, data))
}

fn storage<'a>(flow: &'a str, geometry: &'a str) -> R<Vec<(&'a str, &'a str)>> {
    let mut authored = BTreeMap::new();
    for entry in records(flow, "Initial Storage Elev") {
        let [name, elevation] = fields(entry)?;
        if name.is_empty()
            || !name.is_ascii()
            || name.len() > 16
            || !elevation.parse::<f32>()?.is_finite()
            || authored.insert(name, elevation).is_some()
        {
            return Err(invalid("invalid Bald Eagle storage elevation").into());
        }
    }
    let output = records(geometry, "Storage Area")
        .map(|entry| {
            let [name, _, _] = fields(entry)?;
            Ok((
                name,
                authored
                    .remove(name)
                    .ok_or_else(|| invalid("missing Bald Eagle storage elevation"))?,
            ))
        })
        .collect::<R<Vec<_>>>()?;
    if output.len() != 7 || !authored.is_empty() {
        return Err(invalid("unexpected Bald Eagle storage area count").into());
    }
    Ok(output)
}

fn active_breach(plan: &str) -> R<Option<Station<'_>>> {
    let mut active = None;
    for record in records(plan, "Breach Loc") {
        let parts: Vec<_> = record.split(',').map(str::trim).collect();
        let [river, reach, station, flag, rest @ ..] = parts.as_slice() else {
            return Err(invalid("invalid Bald Eagle breach location").into());
        };
        if rest.iter().any(|value| !value.is_empty()) {
            return Err(invalid("unexpected Bald Eagle connection breach").into());
        }
        match *flag {
            "True" if active.is_none() => active = Some([*river, *reach, *station]),
            "False" => {}
            _ => {
                return Err(
                    invalid("multiple active or malformed Bald Eagle breach locations").into(),
                );
            }
        }
    }
    Ok(active)
}

pub(crate) fn binding(
    enc: &mut Encoder<'_>,
    file: &Hdf5File,
    station: Station<'_>,
) -> R<Vec<Value>> {
    let [river, reach, rs] = station;
    let node = junction_hdf::node_index(&file.dataset(NODE_TABLE)?, station)?;
    Ok(vec![
        enc.string("River", &[river], false)?,
        enc.string("Reach", &[reach], false)?,
        enc.string("RS", &[rs], false)?,
        enc.i32s("Node Index", &[node], false)?,
        muncie_event::cross_section_coordinates(file, enc, station)?,
    ])
}

fn append_breach(
    enc: &mut Encoder<'_>,
    schema: &mut Value,
    plan: &str,
    gate: Station<'_>,
) -> R<()> {
    let Some([river, reach, station]) = active_breach(plan)? else {
        return Ok(());
    };
    if [river, reach, station] != gate {
        return Err(invalid("Bald Eagle breach does not resolve to its inline dam").into());
    }
    let [_, width, _, left, right, _, _, _, _, _] = fields(value(plan, "Breach Geom")?)?;
    let path = "/Plan Data/Breach Data";
    let name = format!("Inline Structure|{river}|{reach}|{station}");
    schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing geometry groups"))?
        .push(group(path, vec![]));
    schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing geometry datasets"))?
        .extend([
            dataset(
                enc.string(&format!("{path}/Names"), &[&name], true)?,
                vec![],
            ),
            dataset(
                enc.f32s(
                    &format!("{path}/Bottom Widths"),
                    &[width.parse()?],
                    Some(vec![1]),
                )?,
                vec![],
            ),
            dataset(
                enc.f32s(
                    &format!("{path}/Side Slopes"),
                    &[left.parse()?, right.parse()?],
                    Some(vec![1, 2]),
                )?,
                vec![],
            ),
        ]);
    Ok(())
}

fn fixed_text(bytes: &mut Vec<u8>, text: &str, width: usize) -> R<()> {
    if text.len() > width || !text.is_ascii() {
        return Err(invalid("invalid Bald Eagle observed location width").into());
    }
    bytes.extend_from_slice(text.as_bytes());
    bytes.resize(bytes.len() + width - text.len(), 0);
    Ok(())
}

fn chunked_observation(mut item: Value, chunk: usize) -> Value {
    item["chunks"] = json!([chunk]);
    item["max_shape"] = json!([u64::MAX]);
    item["deflate"] = json!(1);
    item["shuffle"] = json!(false);
    item
}

fn append_observations(
    enc: &mut Encoder<'_>,
    schema: &mut Value,
    flow: &str,
    file: &Hdf5File,
) -> R<()> {
    let observed: Vec<_> = flow.split("\nObserved DSS Loc=").skip(1).collect();
    if observed.is_empty() {
        return Ok(());
    }
    const BASE: &str = "/Event Conditions/Observed Data";
    const INDEX: &str = "0300160300005e0000005479706500000000000000000000000000000000000000000000000000000000000000000000000013000000100000004e616d650000000010000000000000000000000000000000000000000000000000000000000000001300000027000000446174617365740037000000000000000000000000000000000000000000000000000000000000001300000027000000";
    const SAMPLES: &str = "0300160300002200000044617465000000000000000000000000000000000000000000000000000000000000000000000000130000001600000053696d756c6174696f6e2054696d6500160000000000000000000000000000000000000000000000000000000000000011203f000800000000004000340b0034ff03000056616c75650000001e0000000000000000000000000000000000000000000000000000000000000011201f000400000000002000170800177f000000";
    const HIGH_WATER_MARK: &str = "0300160300004a0000005479706500000000000000000000000000000000000000000000000000000000000000000000000013000000230000004e616d65000000002300000000000000000000000000000000000000000000000000000000000000130000002300000056616c7565000000460000000000000000000000000000000000000000000000000000000000000011201f000400000000002000170800177f000000";

    let locations = file.dataset(NODE_TABLE)?;
    let flow_group = format!("{BASE}/Flow");
    let high_water = format!("{BASE}/High Water Mark");
    let mut datasets = Vec::new();
    let mut flow_index = Vec::new();
    for block in &observed {
        let (where_, body) = block
            .split_once('\n')
            .ok_or_else(|| invalid("invalid Bald Eagle observed discharge location"))?;
        let [river, reach, rs] = fields(where_)?;
        junction_hdf::node_index(&locations, [river, reach, rs])?;
        let path = value(body, "Observed DSS Filename")?;
        if Path::new(path).is_file() {
            return Err(invalid(
                "observed Bald Eagle DSS file exists and requires independent qualification",
            )
            .into());
        }
        let pathname = value(body, "Observed DSS Pathname")?;
        let parts = pathname.split('/').collect::<Vec<_>>();
        let ["", a, b, "FLOW", _, "1HOUR", f, ""] = parts.as_slice() else {
            return Err(invalid("invalid Bald Eagle observed discharge DSS pathname").into());
        };
        let pathname = format!("/{a}/{b}/FLOW//1HOUR/{f}/");
        let location = format!("{river}, {reach} ({rs})");
        let label = format!("XS: {location}");
        fixed_text(&mut flow_index, "XS", 16)?;
        fixed_text(&mut flow_index, &location, 39)?;
        fixed_text(&mut flow_index, &label, 39)?;
        let item = dataset(
            enc.data(
                &format!("{flow_group}/{label}"),
                Some(vec![0]),
                SAMPLES,
                34,
                &[],
            )?,
            vec![
                enc.string("Source", &["DSS"], false)?,
                enc.string("DSS Filename", &[path], false)?,
                enc.string("DSS Pathname", &[&pathname], false)?,
            ],
        );
        datasets.push(chunked_observation(item, 100));
    }
    datasets.push(chunked_observation(
        dataset(
            enc.data(
                &format!("{flow_group}/Attributes"),
                Some(vec![observed.len()]),
                INDEX,
                94,
                &flow_index,
            )?,
            vec![],
        ),
        observed.len(),
    ));
    let marks: Vec<_> = records(flow, "Observed HWM").collect();
    let mut mark_records = Vec::new();
    for row in &marks {
        let [river, reach, rs, "", elevation] = fields(row)? else {
            return Err(invalid("unexpected Bald Eagle high-water mark location").into());
        };
        junction_hdf::node_index(&locations, [river, reach, rs])?;
        let value: f32 = elevation.parse()?;
        if !value.is_finite() {
            return Err(invalid("invalid Bald Eagle high-water mark elevation").into());
        }
        fixed_text(&mut mark_records, "XS", 35)?;
        fixed_text(&mut mark_records, &format!("{river}, {reach} ({rs})"), 35)?;
        mark_records.extend_from_slice(&value.to_le_bytes());
    }
    if marks.len() != 2 || observed.len() != 3 {
        return Err(invalid("unexpected Bald Eagle calibration observation counts").into());
    }
    datasets.push(chunked_observation(
        dataset(
            enc.data(
                &format!("{high_water}/Attributes"),
                Some(vec![marks.len()]),
                HIGH_WATER_MARK,
                74,
                &mark_records,
            )?,
            vec![],
        ),
        marks.len(),
    ));
    schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing geometry groups"))?
        .extend([
            group(BASE, vec![]),
            group(
                &flow_group,
                vec![enc.string("Data Type", &["Time Series"], false)?],
            ),
            group(
                &high_water,
                vec![enc.string("Data Type", &["Constant"], false)?],
            ),
        ]);
    schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing geometry datasets"))?
        .extend(datasets);
    Ok(())
}

pub(crate) fn append(
    enc: &mut Encoder<'_>,
    schema: &mut Value,
    sources: &ProjectSources,
    dss: Option<&Path>,
) -> R<()> {
    let plan = read_ras_text(&sources.plan)?;
    let flow = read_ras_text(&sources.unsteady)?;
    let geom = read_ras_text(&sources.geometry)?;
    if value(&flow, "Use Restart")? != "0" {
        return Err(invalid("unsupported Bald Eagle startup mode").into());
    }
    let (start, end) = parse_dates(&plan)?;
    let bcs = boundaries(&flow)?;
    let areas = storage(&flow, &geom)?;
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    junction_hdf::append_plan_with_output_interval(enc, schema, sources, "Instantaneous Interval")?;
    let attrs = schema["groups"]
        .as_array_mut()
        .and_then(|groups| {
            groups
                .iter_mut()
                .find(|group| group["name"] == "/Plan Data/Plan Parameters")
        })
        .and_then(|group| group["attrs"].as_array_mut())
        .ok_or_else(|| invalid("missing Bald Eagle plan parameters"))?;
    if let Ok(number) = value(&plan, "UNET Max Iter WO Improvement") {
        let attr = attrs
            .iter_mut()
            .find(|item| item["name"] == "1D Maximum Iterations Without Improvement")
            .ok_or_else(|| invalid("missing implicit iteration count parameter"))?;
        *attr = enc.i32s(
            "1D Maximum Iterations Without Improvement",
            &[number.parse()?],
            false,
        )?;
    }
    if let Ok(flag) = value(&plan, "UNET D2 Coriolis") {
        let attr = attrs
            .iter_mut()
            .find(|item| item["name"] == "2D Coriolis")
            .ok_or_else(|| invalid("missing implicit Coriolis parameter"))?;
        let text = match flag {
            "-1" | "1" => "True",
            "0" => "False",
            _ => return Err(invalid("invalid Coriolis flag").into()),
        };
        *attr = enc.string("2D Coriolis", &[text], false)?;
    }
    let (station, _) = bcs
        .gate
        .ok_or_else(|| invalid("missing Bald Eagle gate schedule"))?;
    append_breach(enc, schema, &plan, station)?;
    append_observations(enc, schema, &flow, &file)?;
    append_river_event(enc, schema, &file, &flow, &areas, dss, start, end)
}

pub(crate) fn append_river_event(
    enc: &mut Encoder<'_>,
    schema: &mut Value,
    file: &Hdf5File,
    flow: &str,
    areas: &[(&str, &str)],
    dss: Option<&Path>,
    start: NaiveDateTime,
    end: NaiveDateTime,
) -> R<()> {
    let bcs = boundaries(flow)?;
    let mut groups = Vec::new();
    let mut datasets = Vec::new();
    let (station, slope) = bcs.outlet;
    let [river, reach, rs] = station;
    let attrs = binding(enc, file, station)?;
    groups.push(group(&format!("{CONDITIONS}/Normal Depths"), vec![]));
    let path = format!("{CONDITIONS}/Normal Depths/River: {river}  Reach: {reach}  RS: {rs}");
    datasets.push(dataset(
        enc.f32s(&path, &[slope.parse()?], Some(vec![1]))?,
        attrs,
    ));
    if let Some((station, body)) = bcs.inflow {
        let (interval, data) = series(body, "Flow Hydrograph", dss, start, end)?;
        let rows = series_rows(&data, interval, (end - start).num_seconds())?;
        let mut attrs = binding(enc, file, station)?;
        for (name, value) in [
            ("Data Type", "INST-VAL"),
            ("Interval", "Days"),
            ("Start Date", &event_date(start)),
            ("End Date", &event_date(end)),
        ] {
            attrs.push(enc.string(name, &[value], false)?);
        }
        let [river, reach, rs] = station;
        groups.push(group(&format!("{CONDITIONS}/Flow Hydrographs"), vec![]));
        let path =
            format!("{CONDITIONS}/Flow Hydrographs/River: {river}  Reach: {reach}  RS: {rs}");
        datasets.push(dataset(
            enc.f32s(&path, &rows, Some(vec![rows.len() / 2, 2]))?,
            attrs,
        ));
    }
    datasets.extend(computed_storage_data(enc, areas)?);
    schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing geometry groups"))?
        .extend(groups);
    schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing geometry datasets"))?
        .extend(datasets);
    Ok(())
}

pub(crate) fn computed_storage_data(
    enc: &mut Encoder<'_>,
    areas: &[(&str, &str)],
) -> R<[Value; 3]> {
    let names: Vec<_> = areas
        .iter()
        .map(|(name, _)| format!("{name:<16}"))
        .collect();
    let names: Vec<_> = names.iter().map(String::as_str).collect();
    let elevations = areas
        .iter()
        .map(|(_, level)| level.parse::<f32>())
        .collect::<Result<Vec<_>, _>>()?;
    Ok([
        dataset(
            enc.string(&format!("{INITIAL}/Storage Area Names"), &names, true)?,
            vec![],
        ),
        dataset(
            enc.f32s(
                &format!("{INITIAL}/Storage Area Elevations"),
                &elevations,
                Some(vec![areas.len()]),
            )?,
            vec![],
        ),
        dataset(
            enc.data(
                &format!("{INITIAL}/Storage Area Fixed"),
                Some(vec![areas.len()]),
                "0300100000000100000000000800",
                1,
                &vec![0; areas.len()],
            )?,
            vec![],
        ),
    ])
}

pub(crate) fn build_components(
    sources: &ProjectSources,
    writer: &Path,
    destination: &Path,
) -> R<()> {
    let manifest = sources.manifest()?;
    require_profile(sources, &manifest)?;
    let dss = dss_input(sources)?;
    let dss_path = dss.as_ref().map(|(path, _)| path.as_path());
    let (_gate, stage) = stage_publication(destination)?;
    let schema_dir = stage.path().join("schema");
    invoke_writer(
        writer,
        &[Path::new("export"), &sources.geometry_hdf, &schema_dir],
    )?;
    let mut schema: Value = serde_json::from_slice(&fs::read(schema_dir.join("schema.json"))?)?;
    require_geometry(&schema, &schema_dir, sources)?;
    append(
        &mut Encoder {
            dir: &schema_dir,
            next: 0,
        },
        &mut schema,
        sources,
        dss_path,
    )?;
    let prepared = stage.path().join("components");
    fs::create_dir(&prepared)?;
    let names = sources.solver_names()?;
    let hdf = prepared.join(&names[0]);
    let schema_path = schema_dir.join("plan.json");
    fs::write(&schema_path, serde_json::to_vec_pretty(&schema)?)?;
    invoke_writer(writer, &[&schema_path, &hdf])?;
    fs::write(
        prepared.join(&names[1]),
        boundary::compile(sources, dss_path)?,
    )?;
    if sources.manifest()? != manifest || dss_input(sources)? != dss {
        return Err(invalid("Bald Eagle plan or DSS inputs changed during compilation").into());
    }
    fs::write(
        prepared.join("receipt.json"),
        serde_json::to_vec_pretty(&json!({
            "profile": PROFILE,
            "scope": "source-built temporary HDF and boundary sidecar",
            "source": manifest,
            "dss": dss.as_ref().map(|(_, identity)| identity),
        }))?,
    )?;
    fs::rename(prepared, destination)?;
    Ok(())
}

pub(crate) fn compile(
    enc: &mut Encoder<'_>,
    schema: &mut Value,
    sources: &ProjectSources,
    dss: Option<&Path>,
) -> R<crate::sidecar::Sidecars> {
    append(enc, schema, sources, dss)?;
    Ok(crate::sidecar::Sidecars {
        boundary: boundary::compile(sources, dss)?,
        execution: crate::bald_eagle_1d_execution::compile(sources)?,
    })
}
