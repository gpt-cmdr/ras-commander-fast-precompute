//! Observed DSS6 boundary and ungaged-area controls for Ungaged_area p02.
use crate::{
    Encoder, R,
    contexp_plan::fields,
    dataset, event_date, group, invalid,
    mixed_flow_execution::Reach,
    source::{ProjectSources, assessment},
    stock_1d_execution::{columns, numeric},
    ungaged_execution::{ControlNode, Layout},
    value,
};
use chrono::{NaiveDate, NaiveDateTime, TimeDelta};
use dss_core::{
    TsKind,
    dss6::{DatasetOptions, Dss6File},
    is_missing,
};
use serde_json::{Value, json};
use std::fmt::Write;

const STEP: i64 = 1800;
// Native records are packed, with no alignment padding between their fields.
const ATTRIBUTE_TYPE: &str = concat!(
    "0300160300003e0000005479706500000000000000000000000000000000000000000000000000000000000000000000",
    "000013000000100000004e616d6500000000100000000000000000000000000000000000000000000000000000000000",
    "000013000000170000004461746173657400270000000000000000000000000000000000000000000000000000000000",
    "00001300000017000000",
);
const SAMPLE_TYPE: &str = concat!(
    "0300160300001e0000004461746500000000000000000000000000000000000000000000000000000000000000000000",
    "0000130000001200000053696d756c6174696f6e2054696d650012000000000000000000000000000000000000000000",
    "0000000000000000000011203f000800000000004000340b0034ff03000056616c75650000001a000000000000000000",
    "0000000000000000000000000000000000000000000011201f000400000000002000170800177f000000",
);
const GROUP: &str = "/Event Conditions/Observed Data";

#[derive(Clone, Copy, Eq, PartialEq)]
enum Kind {
    Flow,
    Stage,
}

impl Kind {
    fn metadata(self) -> (&'static str, &'static str) {
        match self {
            Self::Flow => ("Flow", "cfs"),
            Self::Stage => ("Stage", "feet"),
        }
    }
}

struct Observation {
    node: usize,
    path: String,
    kind: Kind,
    samples: Vec<f32>,
}

struct Lateral<'a> {
    first: usize,
    last: Option<usize>,
    factor: f64,
    response: &'a str,
    maximum: &'a str,
    initial: &'a str,
    name: &'a str,
}

pub(super) struct Observed<'a> {
    layout: Layout,
    observations: Vec<Observation>,
    laterals: Vec<Lateral<'a>>,
    filename: String,
    start: NaiveDateTime,
    end: NaiveDateTime,
}

fn pathname(path: &str) -> R<(Kind, String)> {
    let mut parts = path.split('/').collect::<Vec<_>>();
    let &["", _, _, parameter, _, "30MIN", _, ""] = parts.as_slice() else {
        return Err(invalid("invalid Ungaged_area 30-minute DSS pathname").into());
    };
    let kind = match parameter {
        "FLOW" => Kind::Flow,
        "STAGE" => Kind::Stage,
        _ => return Err(invalid("unsupported Ungaged_area observed parameter").into()),
    };
    parts[4] = "";
    Ok((kind, parts.join("/").to_ascii_uppercase()))
}

fn read_samples(
    file: &Dss6File<dss_core::dss6::FileSource>,
    path: &str,
    kind: Kind,
    start: i64,
    end: i64,
) -> R<Vec<f32>> {
    let result = file.read_ts_dataset(path.as_bytes(), &DatasetOptions::window(start, end))?;
    let series = result.series;
    let (_, units) = kind.metadata();
    let count = usize::try_from((end - start) / STEP + 1)?;
    if series.kind
        != (TsKind::Regular {
            interval_seconds: STEP,
        })
        || series.units != units
        || series.data_type != "INST-VAL"
        || series.times.len() != count
        || series.values.len() != count
        || series.quality.is_some()
        || series.time_zone.is_some()
        || result.report.time_offset_minutes != Some(0)
        || result.report.filled_no_data != 0
        || !result.report.warnings.is_empty()
    {
        return Err(invalid(&format!(
            "incomplete or unsupported Ungaged_area DSS6 series {path}"
        ))
        .into());
    }
    series
        .times
        .into_iter()
        .zip(series.values.to_f64())
        .enumerate()
        .map(|(index, (time, value))| {
            if time != start + i64::try_from(index)? * STEP
                || is_missing(value)
                || !(value as f32).is_finite()
            {
                return Err(invalid(
                    format!("invalid Ungaged_area DSS6 sample {index} in {path}").as_str(),
                )
                .into());
            }
            Ok(value as f32)
        })
        .collect()
}

fn lateral<'a>(data: &'a str, reach: &Reach<'_>, layout: &Layout) -> R<(usize, Lateral<'a>)> {
    let (location, settings) = data
        .split_once('\n')
        .ok_or_else(|| invalid("missing Ungaged_area gage settings"))?;
    let [gage, river, name, station] = fields(location)?;
    let [
        target_river,
        target_reach,
        first,
        last,
        factor,
        response,
        maximum,
        initial,
        label,
    ] = fields(value(settings, "Ungaged Area Lateral Inflow")?)?;
    let authored = reach.node(&format!("{river},{name},{station}"))?;
    let first =
        layout.solver_node(reach.node(&format!("{target_river},{target_reach},{first}"))?)?;
    let last = if last.is_empty() {
        None
    } else {
        Some(layout.solver_node(reach.node(&format!("{target_river},{target_reach},{last}"))?)?)
    };
    let factor: f64 = factor.parse()?;
    if gage.is_empty()
        || label.is_empty()
        || label.len() > 12
        || !label.is_ascii()
        || factor <= 0.0
        || !factor.is_finite()
        || last.is_some_and(|last| last <= first)
    {
        return Err(invalid("unsupported Ungaged_area inferred lateral settings").into());
    }
    // The pinned point-source control encodes its authored gain relative
    // to the unit coefficient in the Z-Q relation.
    let factor = if last.is_none() {
        factor / (1.0 + factor)
    } else {
        factor
    };
    Ok((
        authored,
        Lateral {
            first,
            last,
            factor,
            response,
            maximum,
            initial,
            name: label,
        },
    ))
}

impl<'a> Observed<'a> {
    pub(super) fn read(
        sources: &ProjectSources,
        reach: &Reach<'_>,
        plan: &'a str,
        flow: &str,
        start: NaiveDateTime,
        end: NaiveDateTime,
    ) -> R<Self> {
        let layout = Layout::read(sources, reach)?;
        let (path, receipt) = super::dss_source(sources)?;
        let filename = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| invalid("invalid Ungaged_area DSS filename"))?
            .to_owned();
        let file = Dss6File::open(&path)?;
        let epoch = NaiveDate::from_ymd_opt(1899, 12, 31)
            .and_then(|date| date.and_hms_opt(0, 0, 0))
            .expect("DSS calendar epoch");
        let first = (start - epoch).num_seconds();
        let last = (end - epoch).num_seconds();
        if first % STEP != 0 || last <= first || last % STEP != 0 {
            return Err(
                invalid("Ungaged_area observed window is not aligned to half-hours").into(),
            );
        }
        let mut observations = Vec::new();
        for block in flow.split("\nObserved DSS Loc=").skip(1) {
            let (location, data) = block
                .split_once('\n')
                .ok_or_else(|| invalid("missing Ungaged_area observed settings"))?;
            let node = reach.node(location)?;
            let authored = value(data, "Observed DSS Pathname")?;
            let (kind, normalized) = pathname(authored)?;
            if value(data, "Observed DSS Filename")? != "dss"
                || !value(data, "Observed DSS Dn Dist")?.is_empty()
                || observations
                    .iter()
                    .any(|entry: &Observation| entry.node == node && entry.kind == kind)
            {
                return Err(
                    invalid("unsupported Ungaged_area observed DSS source or location").into(),
                );
            }
            observations.push(Observation {
                node,
                path: normalized,
                kind,
                samples: read_samples(&file, authored, kind, first, last)?,
            });
        }
        if observations.len() != 6 || assessment(&path)? != receipt {
            return Err(invalid("missing or changed Ungaged_area observed DSS inputs").into());
        }
        let mut laterals = plan
            .split("\nUngaged Area Gage Location=")
            .skip(1)
            .map(|block| lateral(block, reach, &layout))
            .collect::<R<Vec<_>>>()?;
        laterals.sort_by_key(|(index, _)| *index);
        if laterals
            .iter()
            .map(|(index, _)| *index)
            .ne(layout.controls.iter().map(|control| control.authored))
        {
            return Err(
                invalid("Ungaged_area gages do not match refreshed geometry controls").into(),
            );
        }
        let observed = Self {
            layout,
            observations,
            laterals: laterals.into_iter().map(|(_, lateral)| lateral).collect(),
            filename,
            start,
            end,
        };
        observed.check_boundaries(flow, reach)?;
        Ok(observed)
    }

    fn observation(&self, node: usize, kind: Kind) -> R<&Observation> {
        self.observations
            .iter()
            .find(|value| value.node == node && value.kind == kind)
            .ok_or_else(|| invalid("missing Ungaged_area observed data for gage control").into())
    }

    fn check_boundaries(&self, flow: &str, reach: &Reach<'_>) -> R<()> {
        let mut bindings = Vec::new();
        for block in flow.split("\nBoundary Location=").skip(1) {
            let (location, settings) = block
                .split_once('\n')
                .ok_or_else(|| invalid("missing Ungaged_area boundary settings"))?;
            if value(settings, "Observed Stage and Flow Hydrograph").is_err() {
                continue;
            }
            let node = reach.node(location)?;
            if value(settings, "DSS File")? != "dss"
                || value(settings, "Use DSS")? != "True"
                || value(settings, "Use Fixed Start Time")? != "False"
                || value(settings, "Is Critical Boundary")? != "False"
            {
                return Err(invalid(
                    "unsupported Ungaged_area internal observed boundary settings",
                )
                .into());
            }
            for (key, kind) in [("DSS Path", Kind::Stage), ("DSS Path2", Kind::Flow)] {
                if pathname(value(settings, key)?)?
                    != (kind, self.observation(node, kind)?.path.clone())
                {
                    return Err(invalid("Ungaged_area gage and observed sample path differ").into());
                }
            }
            bindings.push(node);
        }
        bindings.sort_unstable();
        if bindings
            .iter()
            .copied()
            .ne(self.layout.controls.iter().map(|control| control.authored))
        {
            return Err(
                invalid("Ungaged_area internal observed boundary bindings are incomplete").into(),
            );
        }
        Ok(())
    }

    pub(super) fn solver_node(&self, index: usize) -> R<usize> {
        self.layout.solver_node(index)
    }

    pub(super) fn append(
        &self,
        enc: &mut Encoder<'_>,
        schema: &mut Value,
        reach: &Reach<'_>,
    ) -> R<()> {
        let groups = schema["groups"]
            .as_array_mut()
            .ok_or_else(|| invalid("missing Ungaged_area event groups"))?;
        groups.push(group(GROUP, vec![]));
        for kind in [Kind::Flow, Kind::Stage] {
            let (category, _) = kind.metadata();
            groups.push(group(
                &format!("{GROUP}/{category}"),
                vec![enc.string("Data Type", &["Time Series"], false)?],
            ));
        }
        let datasets = schema["datasets"]
            .as_array_mut()
            .ok_or_else(|| invalid("missing Ungaged_area observed datasets"))?;
        for kind in [Kind::Flow, Kind::Stage] {
            let (category, units) = kind.metadata();
            let path = format!("{GROUP}/{category}");
            let mut locations = Vec::new();
            let mut count = 0;
            for record in self.observations.iter().filter(|entry| entry.kind == kind) {
                count += 1;
                let station = reach.sections[record.node - 1].station;
                let name = format!("{}, {} ({station})", reach.river, reach.name);
                let label = format!("XS: {name}");
                padded(&mut locations, b"XS", 16)?;
                padded(&mut locations, name.as_bytes(), 23)?;
                padded(&mut locations, label.as_bytes(), 23)?;
                let attrs = vec![
                    enc.string("Source", &["DSS"], false)?,
                    enc.string("DSS Filename", &[&self.filename], false)?,
                    enc.string("DSS Pathname", &[&record.path], false)?,
                    enc.string("Data Units", &[units], false)?,
                    enc.string("Data Type", &["INST-VAL"], false)?,
                ];
                let mut samples = Vec::with_capacity(record.samples.len() * 30);
                for (index, value) in record.samples.iter().enumerate() {
                    let elapsed = i64::try_from(index)? * STEP;
                    let stamp = self
                        .start
                        .checked_add_signed(TimeDelta::seconds(elapsed))
                        .ok_or_else(|| invalid("Ungaged_area DSS date overflow"))?;
                    let legacy = event_date(stamp).to_ascii_uppercase();
                    let (date, hhmm) = legacy
                        .split_once(' ')
                        .ok_or_else(|| invalid("invalid Ungaged_area observed timestamp"))?;
                    let date = format!("{date} {}:{}:00", &hhmm[..2], &hhmm[2..]);
                    padded(&mut samples, date.as_bytes(), 18)?;
                    samples.extend((elapsed as f64 * (1.0 / 86_400.0)).to_le_bytes());
                    samples.extend(value.to_le_bytes());
                }
                datasets.push(compressed(
                    enc,
                    &format!("{path}/{label}"),
                    record.samples.len(),
                    SAMPLE_TYPE,
                    30,
                    &samples,
                    attrs,
                )?);
            }
            if count != 3 {
                return Err(
                    invalid("expected three Ungaged_area observed locations per category").into(),
                );
            }
            datasets.push(compressed(
                enc,
                &format!("{path}/Attributes"),
                count,
                ATTRIBUTE_TYPE,
                62,
                &locations,
                vec![],
            )?);
        }
        Ok(())
    }

    pub(super) fn boundary_records(&self, out: &mut String) -> R<()> {
        columns(out, &[&self.layout.controls.len().to_string()])?;
        let hours = ((self.end - self.start).num_seconds() / 3600).to_string();
        for control in &self.layout.controls {
            columns(out, &[&control.observation.to_string(), "T", "F", "F"])?;
            let stage = &self.observation(control.authored, Kind::Stage)?.samples;
            let flow = &self.observation(control.authored, Kind::Flow)?.samples;
            columns(out, &[&stage.len().to_string(), &hours, &hours])?;
            let fields = stage
                .iter()
                .zip(flow)
                .enumerate()
                .flat_map(|(index, (stage, flow))| {
                    [
                        sig(index as f64 / 2.0),
                        sig(f64::from(*stage)),
                        sig(f64::from(*flow)),
                    ]
                })
                .collect::<Vec<_>>();
            for row in fields.chunks(9) {
                columns(out, &row.iter().map(String::as_str).collect::<Vec<_>>())?;
            }
        }
        Ok(())
    }

    pub(super) fn ungaged_records(&self, out: &mut String, plan: &str) -> R<()> {
        let count = self.laterals.len().to_string();
        columns(out, &[&count, &count])?;
        let flag = |key| -> R<&'static str> {
            match value(plan, key)? {
                "True" => Ok("T"),
                "False" => Ok("F"),
                _ => Err(invalid("invalid Ungaged_area plan flag").into()),
            }
        };
        columns(
            out,
            &[
                flag("Ungaged Area Simultaneous")?,
                flag("Ungaged Area Target Stage")?,
                value(plan, "Ungaged Area nIterations")?,
                value(plan, "Ungaged Area Flow Tolerance")?,
            ],
        )?;
        for (lateral, control) in self.laterals.iter().zip(&self.layout.controls) {
            write_control(
                out,
                lateral,
                control,
                value(plan, "Ungaged Area Smoothing Window")?,
            )?;
        }
        Ok(())
    }
}

fn write_control(
    out: &mut String,
    lateral: &Lateral<'_>,
    control: &ControlNode,
    smoothing: &str,
) -> R<()> {
    out.push_str("ZQB boundary information\n");
    columns(out, &[&(control.boundary + 1).to_string(), "T", "F"])?;
    columns(out, &["1", smoothing])?;
    let uniform = if lateral.last.is_some() { "T" } else { "F" };
    writeln!(
        out,
        "{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}{uniform:>8}{}",
        sig(lateral.factor),
        numeric(lateral.response),
        numeric(lateral.maximum),
        numeric(lateral.initial),
        lateral.first,
        lateral.last.unwrap_or(0),
        lateral.name
    )?;
    Ok(())
}

fn sig(value: f64) -> String {
    if value == 0.0 {
        return String::from("0");
    }
    let places = (6 - value.abs().log10().floor() as i32).clamp(0, 7);
    let scale = 10_f64.powi(places);
    let rounded = (value * scale).round() / scale;
    let places = places as usize;
    let text = format!("{rounded:.places$}");
    if places == 0 {
        text
    } else {
        numeric(text.trim_end_matches('0').trim_end_matches('.')).to_owned()
    }
}

fn padded(output: &mut Vec<u8>, bytes: &[u8], capacity: usize) -> R<()> {
    if bytes.len() > capacity || !bytes.is_ascii() {
        return Err(invalid("invalid observed data text field").into());
    }
    output.extend(bytes);
    output.resize(output.len() + capacity - bytes.len(), 0);
    Ok(())
}

fn compressed(
    enc: &mut Encoder<'_>,
    path: &str,
    count: usize,
    datatype: &str,
    width: usize,
    data: &[u8],
    attrs: Vec<Value>,
) -> R<Value> {
    let mut object = dataset(
        enc.data(path, Some(vec![count]), datatype, width, data)?,
        attrs,
    );
    object["chunks"] = json!([count]);
    object["max_shape"] = json!([u64::MAX]);
    object["deflate"] = json!(1);
    object["shuffle"] = json!(false);
    Ok(object)
}
