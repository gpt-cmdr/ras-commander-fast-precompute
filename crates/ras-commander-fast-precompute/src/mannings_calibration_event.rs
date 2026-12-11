//! Event time series and prepared HDF data for stock Manning's n Calibration.

use crate::{
    CONDITIONS, Encoder, R, dataset, event_date, geometry_source, group, invalid, junction_hdf,
    parse_dates,
    pumps_plan::{Location, Nodes, fields, records},
    rule_stock_plan::inline_series,
    source::{ProjectSources, read_ras_text},
    stock_1d::coordinates,
    stock_1d_execution::fixed_fields,
    value,
};
use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, Timelike};
use dss_core::{
    TsKind,
    dss6::{DatasetIndex, DatasetOptions, Dss6File, FileSource},
    is_missing,
};
use hdf5_reader::Hdf5File;
use serde_json::{Value, json};

const SAMPLE_STEP: i64 = 6 * 3600;
const DATATYPE: &str = "INST-VAL";
const OBSERVED_TYPE: &str = "0300160300001e00000044617465000000000000000000000000000000000000000000000000000000000000000000000000130000001200000053696d756c6174696f6e2054696d6500120000000000000000000000000000000000000000000000000000000000000011203f000800000000004000340b0034ff03000056616c75650000001a0000000000000000000000000000000000000000000000000000000000000011201f000400000000002000170800177f000000";
const OBSERVED_NAME: &str = "030016030000580000005479706500000000000000000000000000000000000000000000000000000000000000000000000013000000100000004e616d650000000010000000000000000000000000000000000000000000000000000000000000001300000024000000446174617365740034000000000000000000000000000000000000000000000000000000000000001300000024000000";

pub(super) struct Series<'a> {
    pub(super) place: Location<'a>,
    pub(super) rows: Vec<f32>,
}

pub(super) struct Observation<'a> {
    pub(super) place: Location<'a>,
    filename: &'a str,
    path: String,
    pub(super) samples: Vec<(NaiveDateTime, f32)>,
    pub(super) raw_samples: Vec<(NaiveDateTime, f32)>,
}

pub(super) struct Event<'a> {
    pub(super) start: NaiveDateTime,
    pub(super) end: NaiveDateTime,
    pub(super) upstream: Vec<Series<'a>>,
    pub(super) laterals: Vec<Series<'a>>,
    pub(super) outlet: Series<'a>,
    pub(super) observed: Vec<Observation<'a>>,
    pub(super) initial_storage: Vec<(&'a str, &'a str)>,
}

fn dss_path(path: &str, is_flow: bool) -> R<(String, bool)> {
    let mut parts = path.split('/').collect::<Vec<_>>();
    let &["", _, _, parameter, _, "6HOUR", _, ""] = parts.as_slice() else {
        return Err(invalid("unsupported Manning calibration DSS pathname").into());
    };
    let monitoring = matches!(parameter, "STAGE" | "ELEV");
    if (is_flow && parameter != "FLOW") || (!is_flow && !monitoring) {
        return Err(invalid("unsupported Manning calibration DSS parameter").into());
    }
    parts[4] = "";
    Ok((parts.join("/"), parameter == "ELEV"))
}

fn timeseries(
    file: &Dss6File<FileSource>,
    index: &DatasetIndex,
    path: &str,
    start: NaiveDateTime,
    end: NaiveDateTime,
    units: &str,
) -> R<Vec<Option<f32>>> {
    let epoch = NaiveDate::from_ymd_opt(1899, 12, 31)
        .and_then(|value| value.and_hms_opt(0, 0, 0))
        .expect("DSS6 epoch");
    let begin = (start - epoch).num_seconds();
    let end = (end - epoch).num_seconds();
    let options = DatasetOptions::window(begin, end);
    let result = file.read_ts_dataset_indexed(index, path.as_bytes(), &options)?;
    let count = usize::try_from((end - begin) / SAMPLE_STEP + 1)?;
    // The stock lateral records are CFS period-cumulative series. The native
    // boundary projects the stored six-hour ordinates directly.
    let data_type = if units == "CFS" { "PER-CUM" } else { DATATYPE };
    let series = result.series;
    if series.kind
        != (TsKind::Regular {
            interval_seconds: SAMPLE_STEP,
        })
        || series.values.len() != count
        || series.times.len() != count
        || series.units.trim() != units
        || series.data_type != data_type
        || series.time_zone.is_some()
        || (units == "CFS" && series.quality.is_some())
        || result.report.time_offset_minutes != Some(0)
        || result.report.filled_no_data != 0
        || !result.report.warnings.is_empty()
    {
        return Err(invalid(&format!(
            "unsupported Manning calibration DSS6 window {path}: len {} of {count}, type {:?} {:?}, units {:?}, zone {:?}, quality {}, report {:?}",
            series.times.len(), series.kind, series.data_type, series.units, series.time_zone,
            series.quality.is_some(), result.report
        ))
        .into());
    }
    let mut out = Vec::with_capacity(count);
    for (record, (timestamp, value)) in series
        .times
        .into_iter()
        .zip(series.values.to_f64())
        .enumerate()
    {
        if timestamp != begin + i64::try_from(record)? * SAMPLE_STEP
            || (!value.is_finite() && !is_missing(value))
        {
            return Err(invalid("invalid Manning calibration DSS6 timestamp or sample").into());
        }
        out.push((!is_missing(value)).then_some(value as f32));
    }
    Ok(out)
}

fn observation<T>(
    block: &str,
    start: NaiveDateTime,
    end: NaiveDateTime,
    mut read: T,
) -> R<Observation<'_>>
where
    T: FnMut(&str, NaiveDateTime, NaiveDateTime) -> R<Vec<Option<f32>>>,
{
    let (row, body) = block
        .split_once('\n')
        .ok_or_else(|| invalid("missing Manning calibration observed-stage location"))?;
    let place = Location::parse(row)?;
    let filename = value(body, "Observed DSS Filename")?;
    let (path, elevation) = dss_path(value(body, "Observed DSS Pathname")?, false)?;
    if filename != "LMRFC.dss" || !value(body, "Observed DSS Dn Dist")?.is_empty() {
        return Err(invalid("unsupported Manning calibration observed stage settings").into());
    }
    let first = start - Duration::seconds(SAMPLE_STEP);
    let last = end + Duration::seconds(SAMPLE_STEP);
    let values = read(&path, first, last)?;
    let first_new_month = (first
        .date()
        .with_day(1)
        .ok_or_else(|| invalid("invalid DSS observation month"))?)
    .checked_add_months(chrono::Months::new(1))
    .ok_or_else(|| invalid("DSS observation date overflow"))?;
    let mut samples = Vec::new();
    let mut raw_samples = Vec::new();
    for (offset, value) in values.into_iter().enumerate() {
        let date = first + Duration::seconds(i64::try_from(offset)? * SAMPLE_STEP);
        // The pinned historical ELEV series keep missing ordinates but omit
        // samples at monthly block transitions. The first new month omits all
        // daytime samples on its first day.
        let month_transition = date.day() == 1
            && date.date() >= first_new_month
            && date.hour() != 0
            && (date.date() == first_new_month || date.hour() == 6);
        let sample = (date, value.unwrap_or(-9999.0));
        raw_samples.push(sample);
        if !elevation || !month_transition {
            samples.push(sample);
        }
    }
    Ok(Observation {
        place,
        filename,
        path,
        samples,
        raw_samples,
    })
}

impl<'a> Event<'a> {
    pub(super) fn read(sources: &ProjectSources, plan: &str, flow: &'a str) -> R<Self> {
        if value(flow, "Use Restart")? != "0" {
            return Err(invalid("Manning calibration requires computed initial conditions").into());
        }
        let (start, end) = parse_dates(plan)?;
        let duration = (end - start).num_seconds();
        if duration < 0 || duration % SAMPLE_STEP != 0 {
            return Err(invalid("unsupported Manning calibration event window").into());
        }
        let dss_pathname = sources
            .project
            .parent()
            .ok_or_else(|| invalid("missing Manning calibration project directory"))?
            .join("LMRFC.dss");
        let file = Dss6File::open(dss_pathname)?;
        let index = DatasetIndex::build(&file)?;
        let mut upstream = Vec::new();
        let mut laterals = Vec::new();
        let mut outlet = None;
        let (boundaries, observed) = flow
            .split_once("\nObserved DSS Loc=")
            .ok_or_else(|| invalid("missing Manning calibration observations"))?;
        for block in boundaries.split("\nBoundary Location=").skip(1) {
            let (row, body) = block
                .split_once('\n')
                .ok_or_else(|| invalid("missing Manning calibration boundary data"))?;
            let place = Location::parse(row)?;
            if records(body, "Flow Hydrograph").next().is_some() {
                upstream.push(Series {
                    place,
                    rows: inline_series(body, "Flow Hydrograph", duration)?,
                });
            } else if records(body, "Lateral Inflow Hydrograph").next().is_some() {
                if value(body, "Use DSS")? != "True"
                    || value(body, "DSS File")? != "LMRFC.dss"
                    || value(body, "Use Fixed Start Time")? != "False"
                {
                    return Err(
                        invalid("unsupported Manning calibration DSS lateral settings").into(),
                    );
                }
                let (path, _) = dss_path(value(body, "DSS Path")?, true)?;
                let values = timeseries(&file, &index, &path, start, end, "CFS")?;
                let rows = values
                    .into_iter()
                    .enumerate()
                    .map(|(offset, value)| {
                        let value = value.ok_or_else(|| {
                            invalid("missing Manning calibration DSS flow sample")
                        })?;
                        Ok([offset as f32 / 4.0, value])
                    })
                    .collect::<R<Vec<_>>>()?
                    .into_iter()
                    .flatten()
                    .collect();
                laterals.push(Series { place, rows });
            } else if let Some(count) = records(body, "Rating Curve").next()
                && outlet.is_none()
            {
                if value(body, "Use DSS")? != "False" {
                    return Err(invalid("unsupported Manning calibration rating source").into());
                }
                let count = count.parse::<usize>()?;
                let rows = fixed_fields(body, "Rating Curve", count * 2, 10, 8)?
                    .into_iter()
                    .map(str::parse)
                    .collect::<Result<Vec<_>, _>>()?;
                outlet = Some(Series { place, rows });
            } else if [
                "Observed Stage and Flow Hydrograph",
                "Ungaged Area Lateral Inflow",
                "Navigation Dam",
                "Elev Controlled Gate",
            ]
            .iter()
            .all(|key| records(body, key).next().is_none())
            {
                return Err(invalid(&format!(
                    "unsupported Manning calibration boundary at {}",
                    label(place)
                ))
                .into());
            }
        }
        let observations = observed
            .split("\nObserved DSS Loc=")
            .map(|block| {
                observation(block, start, end, |path, start, end| {
                    timeseries(&file, &index, path, start, end, "FEET")
                })
            })
            .collect::<R<Vec<_>>>()?;
        let initial_storage = records(flow, "Initial Storage Elev")
            .map(|row| {
                let terms = fields(row);
                let [name, stage] = terms.as_slice() else {
                    return Err(invalid(
                        "unsupported initial Manning calibration storage elevation",
                    )
                    .into());
                };
                Ok((*name, *stage))
            })
            .collect::<R<Vec<_>>>()?;
        if upstream.len() != 2
            || laterals.len() != 5
            || initial_storage.len() != 27
            || observations.len() != 11
        {
            return Err(
                invalid("unsupported Manning calibration boundary or storage count").into(),
            );
        }
        Ok(Self {
            start,
            end,
            upstream,
            laterals,
            outlet: outlet.ok_or_else(|| invalid("missing Manning calibration rating curve"))?,
            observed: observations,
            initial_storage,
        })
    }
}

fn section_index(file: &Hdf5File, place: Location<'_>) -> R<usize> {
    let d = file.dataset("/Geometry/Cross Sections/Attributes")?;
    let offsets = ["River", "Reach", "RS"]
        .map(|name| geometry_source::compound(&d, name))
        .into_iter()
        .collect::<R<Vec<_>>>()?;
    let bytes = d.read_raw_bytes()?;
    let size = d.raw_element_size()?;
    if size == 0 {
        return Err(invalid("invalid Manning calibration cross section rows").into());
    }
    for (index, row) in bytes.chunks_exact(size).enumerate() {
        let tokens = offsets
            .iter()
            .map(|(_, offset, width)| geometry_source::trim_field(&row[*offset..*offset + *width]))
            .collect::<R<Vec<_>>>()?;
        if tokens == [place.river, place.reach, place.station] {
            return Ok(index);
        }
    }
    Err(invalid("unresolved Manning calibration cross section").into())
}

fn label(place: Location<'_>) -> String {
    format!(
        "River: {}  Reach: {}  RS: {}",
        place.river, place.reach, place.station
    )
}

fn observed_layout(item: &mut Value, count: usize) {
    item["chunks"] = json!([count]);
    item["max_shape"] = json!([u64::MAX]);
    item["deflate"] = json!(1);
    item["shuffle"] = json!(false);
}

fn pad(out: &mut Vec<u8>, value: &str, width: usize) -> R<()> {
    if value.len() > width || !value.is_ascii() {
        return Err(invalid("invalid Manning calibration observed field width").into());
    }
    out.extend(value.as_bytes());
    out.resize(out.len() + width - value.len(), 0);
    Ok(())
}

pub(crate) fn append(enc: &mut Encoder<'_>, schema: &mut Value, sources: &ProjectSources) -> R<()> {
    let plan = read_ras_text(&sources.plan)?;
    let flow = read_ras_text(&sources.unsteady)?;
    let event = Event::read(sources, &plan, &flow)?;
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let nodes = Nodes::read(&file)?;
    let split_nodes = super::mannings_calibration_boundary::zqb_nodes(&file)?;
    let explicit_mapping = value(&plan, "Mapping Interval").ok();
    junction_hdf::append_plan_with_output_interval(
        enc,
        schema,
        sources,
        if explicit_mapping.is_some() {
            "Mapping Interval"
        } else {
            "Output Interval"
        },
    )?;
    let groups = schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing Manning calibration HDF groups"))?;
    if explicit_mapping.is_none() {
        let info = groups
            .iter_mut()
            .find(|group| group["name"] == "/Plan Data/Plan Information")
            .and_then(|group| group["attrs"].as_array_mut())
            .ok_or_else(|| invalid("missing Manning calibration HDF plan information"))?;
        let interval = info
            .iter_mut()
            .find(|attr| attr["name"] == "Base Output Interval")
            .ok_or_else(|| invalid("missing Manning calibration HDF output interval"))?;
        *interval = enc.string("Base Output Interval", &["1HOUR"], false)?;
    }
    const OBSERVED: &str = "/Event Conditions/Observed Data";
    const STAGE: &str = "/Event Conditions/Observed Data/Stage";
    groups.extend([
        group(OBSERVED, vec![]),
        group(
            STAGE,
            vec![enc.string("Data Type", &["Time Series"], false)?],
        ),
        group(&format!("{CONDITIONS}/Flow Hydrographs"), vec![]),
        group(&format!("{CONDITIONS}/Rating Curves"), vec![]),
    ]);
    let datasets = schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing Manning calibration HDF datasets"))?;
    let mut locations = Vec::new();
    for row in &event.observed {
        let name = format!(
            "{}, {} ({})",
            row.place.river, row.place.reach, row.place.station
        );
        let label = format!("XS: {name}");
        nodes.lookup(row.place, "Cross Section")?;
        for (value, width) in [("XS", 16), (name.as_str(), 36), (label.as_str(), 36)] {
            pad(&mut locations, value, width)?;
        }
        let mut data = Vec::new();
        for (date, stage) in &row.samples {
            let stamp = event_date(*date).to_uppercase();
            let (date_text, hhmm) = stamp
                .split_once(' ')
                .ok_or_else(|| invalid("invalid Manning calibration observed date"))?;
            pad(
                &mut data,
                &format!("{date_text} {}:{}:00", &hhmm[..2], &hhmm[2..]),
                18,
            )?;
            data.extend(
                ((date.signed_duration_since(event.start)).num_seconds() as f64 / 86400.0)
                    .to_le_bytes(),
            );
            data.extend(stage.to_le_bytes());
        }
        let attrs = vec![
            enc.string("Source", &["DSS"], false)?,
            enc.string("DSS Filename", &[row.filename], false)?,
            enc.string("DSS Pathname", &[&row.path], false)?,
            enc.string("Data Units", &["   FEET"], false)?,
            enc.string("Data Type", &[DATATYPE], false)?,
        ];
        let mut item = dataset(
            enc.data(
                &format!("{STAGE}/{label}"),
                Some(vec![row.samples.len()]),
                OBSERVED_TYPE,
                30,
                &data,
            )?,
            attrs,
        );
        observed_layout(&mut item, row.samples.len());
        datasets.push(item);
    }
    let count = event.observed.len();
    let mut item = dataset(
        enc.data(
            &format!("{STAGE}/Attributes"),
            Some(vec![count]),
            OBSERVED_NAME,
            88,
            &locations,
        )?,
        vec![],
    );
    observed_layout(&mut item, count);
    datasets.push(item);
    for (category, series) in event
        .upstream
        .iter()
        .map(|series| ("Flow Hydrographs", series))
        .chain(std::iter::once(("Rating Curves", &event.outlet)))
    {
        let place = series.place;
        let node = nodes.lookup(place, "Cross Section")?;
        // Event dataset IDs use the network before internal rating-curve splits.
        // Each split adds two solver nodes before the next authored section.
        let inserted = split_nodes.iter().filter(|&&index| index <= node).count() * 2;
        let event_node = node
            .checked_sub(inserted)
            .ok_or_else(|| invalid("invalid original Manning calibration node index"))?;
        let mut attrs = vec![
            enc.i32s("Node Index", &[i32::try_from(event_node)?], false)?,
            enc.string("River", &[place.river], false)?,
            enc.string("Reach", &[place.reach], false)?,
            enc.string("RS", &[place.station], false)?,
            coordinates(enc, &file, section_index(&file, place)?)?,
        ];
        if category == "Flow Hydrographs" {
            attrs.extend([
                enc.string("Data Type", &[DATATYPE], false)?,
                enc.string("Interval", &["Days"], false)?,
                enc.string("Start Date", &[&event_date(event.start)], false)?,
                enc.string("End Date", &[&event_date(event.end)], false)?,
            ]);
        }
        datasets.push(dataset(
            enc.f32s(
                &format!("{CONDITIONS}/{category}/{}", label(place)),
                &series.rows,
                Some(vec![series.rows.len() / 2, 2]),
            )?,
            attrs,
        ));
    }
    const INITIAL: &str = "/Event Conditions/Unsteady/Initial Conditions";
    let levels = event
        .initial_storage
        .iter()
        .map(|(_, v)| v.parse::<f32>())
        .collect::<Result<Vec<_>, _>>()?;
    let names = event
        .initial_storage
        .iter()
        .map(|(name, _)| format!("{name:<16}"))
        .collect::<Vec<_>>();
    let names = names.iter().map(String::as_str).collect::<Vec<_>>();
    let count = levels.len();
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
    Ok(())
}
