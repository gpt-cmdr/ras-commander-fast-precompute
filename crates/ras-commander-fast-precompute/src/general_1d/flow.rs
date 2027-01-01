//! Unsteady flow text admission, and the DSS records it names.

use super::{FLOW, compiled::Compiled, number, plan::Plan, refuse_as, rekey};
use crate::{
    R,
    general_2d::{
        plan::{interval, title},
        text::{Cards, Document, Record, count, fixed_rows, records_without},
    },
};
use serde_json::Value;
use std::path::Path;

fn refuse<T>(detail: impl Into<String>) -> R<T> {
    refuse_as(FLOW, detail)
}

/// Where a series comes from.
enum Source {
    Inline(Vec<f32>),
    Dss { file: String, path: String },
}

pub(super) struct Series {
    /// Seconds between ordinates.
    step: i64,
    label: &'static str,
    source: Source,
    minimum: Option<f32>,
    multiplier: Option<f32>,
}

/// Ordinates over the simulation window.
pub(super) struct Ordinates {
    pub(super) step: i64,
    pub(super) values: Vec<f32>,
}

impl Ordinates {
    /// Hours and values, as the sidecar lists them.
    pub(super) fn hours(&self) -> impl Iterator<Item = [f32; 2]> {
        let minutes = (self.step / 60) as f32;
        self.values
            .iter()
            .enumerate()
            .map(move |(at, value)| [at as f32 * minutes / 60.0, *value])
    }

    /// Days and values, as the plan HDF stores them: native divides the binary32 hours.
    pub(super) fn days(&self) -> Vec<f32> {
        self.hours()
            .flat_map(|[hours, value]| [hours / 24.0, value])
            .collect()
    }
}

pub(super) enum Place {
    Section([String; 3]),
    /// A reach length from the first to the last named station.
    Span([String; 3], String),
    Area(String),
}

pub(super) enum Forcing<S> {
    Flow(S),
    Stage(S),
    NormalDepth(f32),
    /// Stage and flow.
    Rating(Vec<[f32; 2]>),
    Lateral(S),
    Uniform(S),
    /// Opening heights by gate group.
    Gates(Vec<(String, S)>),
}

pub(super) struct Boundary<S> {
    pub(super) place: Place,
    pub(super) forcing: Forcing<S>,
}

pub(super) struct Flow<S> {
    pub(super) title: String,
    pub(super) version: String,
    pub(super) flows: Vec<([String; 3], f32)>,
    pub(super) elevations: Vec<([String; 3], f32)>,
    pub(super) storage: Vec<(String, f32)>,
    pub(super) marks: Vec<([String; 3], f32)>,
    pub(super) boundaries: Vec<Boundary<S>>,
}

/// Records outside the boundary blocks. `None` marks a value no 1D solver input holds.
const GLOBAL: &[(&str, Option<&[&str]>)] = &[
    ("Flow Title", None),
    ("Program Version", None),
    ("Version", None),
    ("Use Restart", Some(&["0"])),
    ("Restart Filename", None),
    ("Precipitation Mode", Some(&["Disable"])),
    ("Wind Mode", Some(&["Disable", "No Wind Forces"])),
    ("Air Density Mode", None),
    ("Wave Mode", Some(&["Disable", "No Wave Forcing"])),
    ("Met Point Raster Parameters", None),
    ("Non-Newtonian Method", Some(&["0", "0 ,"])),
    ("Non-Newtonian Constant Vol Conc", None),
    ("Non-Newtonian Yield Method", None),
    ("Non-Newtonian Yield Coef", None),
    ("User Yeild", None),
    ("Non-Newtonian Sed Visc", None),
    ("Non-Newtonian Obrian B", None),
    ("User Viscosity", None),
    ("User Viscosity Ratio", None),
    ("Herschel-Bulkley Coef", None),
    ("Clastic Method", None),
    ("Coulomb Phi", None),
    ("Voellmy X", None),
    ("Non-Newtonian Hindered FV", None),
    ("Non-Newtonian FV K", None),
    ("Non-Newtonian ds", None),
    ("Non-Newtonian Max Cv", None),
    ("Non-Newtonian Bulking Method", Some(&["0", "0 ,"])),
    ("Non-Newtonian High C Transport", Some(&["0", "0 ,"])),
    ("Lava Activation", Some(&["0"])),
    ("Temperature", None),
    ("Heat Ballance", None),
    ("Viscosity", None),
    ("Yield Strength", None),
    ("Consistency Factor", None),
    ("Profile Coefficient", None),
    ("Lava Param", None),
];

/// Records of one boundary block.
const BLOCK: &[(&str, Option<&[&str]>)] = &[
    ("Interval", None),
    ("Flow Hydrograph", None),
    ("Stage Hydrograph", None),
    ("Lateral Inflow Hydrograph", None),
    ("Uniform Lateral Inflow Hydrograph", None),
    ("Rating Curve", None),
    ("Friction Slope", None),
    ("Stage Hydrograph TW Check", Some(&["0"])),
    ("Flow Hydrograph QMin", None),
    ("Flow Hydrograph QMult", None),
    ("DSS File", None),
    ("DSS Path", None),
    ("Use DSS", Some(&["True", "False"])),
    ("CWMS InputPosition", None),
    ("Use Fixed Start Time", Some(&["False"])),
    ("Fixed Start Date/Time", None),
    ("Is Critical Boundary", Some(&["False"])),
    ("Critical Boundary Flow", None),
];

const GATE: &[(&str, Option<&[&str]>)] = &[
    ("Gate Name", None),
    ("Gate DSS File", None),
    ("Gate DSS Path", None),
    ("Gate Use DSS", Some(&["False"])),
    ("Gate Time Interval", None),
    ("Gate Use Fixed Start Time", Some(&["False"])),
    ("Gate Fixed Start Date/Time", None),
    ("Gate Openings", None),
];

/// The record that supplies the values of a boundary.
const KINDS: &[&str] = &[
    "Flow Hydrograph",
    "Stage Hydrograph",
    "Lateral Inflow Hydrograph",
    "Uniform Lateral Inflow Hydrograph",
    "Rating Curve",
];

fn admit(table: &[(&str, Option<&[&str]>)], key: &str, value: &str, line: usize) -> R<()> {
    let value = value.trim();
    match table.iter().find(|(name, _)| *name == key) {
        None => refuse(format!("unknown flow record {key}= on line {}", line + 1)),
        Some((_, Some(allowed))) if !allowed.contains(&value) => refuse(format!(
            "flow record {key}={value} on line {} is not supported",
            line + 1
        )),
        Some(_) => Ok(()),
    }
}

fn numbers(key: &str, rows: &[Record<'_>], at: &mut usize, count: usize) -> R<Vec<f32>> {
    let found = fixed_rows(&format!("flow record {key}"), rows, at, count, 8, 10, true)?;
    let values: Vec<f32> = found.into_iter().map(|value| value as f32).collect();
    if values.iter().any(|value| !value.is_finite()) {
        return refuse(format!("flow record {key} holds a value outside binary32"));
    }
    Ok(values)
}

/// `River,Reach,RS,value`, with blank fields allowed only between the station and the value.
fn located(key: &str, value: &str, width: usize) -> R<([String; 3], f32)> {
    let fields: Vec<&str> = value.split(',').map(str::trim).collect();
    if let [river, reach, station, middle @ .., last] = fields.as_slice()
        && fields.len() == width
        && middle.iter().all(|field| field.is_empty())
        && let Some(number) = number(last)
    {
        return Ok(([river, reach, station].map(|t| (*t).to_owned()), number));
    }
    refuse(format!(
        "flow record {key}={} is not supported",
        value.trim()
    ))
}

fn place(value: &str, line: usize) -> R<Place> {
    let fields: Vec<&str> = value.split(',').map(str::trim).collect();
    let field = |at: usize| fields.get(at).copied().unwrap_or_default().to_owned();
    // River, reach, station, end station, connection, storage area, then 2D and pipe objects.
    let known = [0, 1, 2, 3, 5];
    let other = fields
        .iter()
        .enumerate()
        .any(|(at, text)| !known.contains(&at) && !text.is_empty());
    let id = [field(0), field(1), field(2)];
    let section = id.iter().all(|t| !t.is_empty());
    let blank = id.iter().all(String::is_empty) && field(3).is_empty();
    match (other, section, blank, field(5)) {
        (false, true, _, area) if area.is_empty() => Ok(if field(3).is_empty() {
            Place::Section(id)
        } else {
            Place::Span(id, field(3))
        }),
        (false, _, true, area) if !area.is_empty() => Ok(Place::Area(area)),
        _ => refuse(format!(
            "the flow boundary on line {} is not at a cross section or a storage area",
            line + 1
        )),
    }
}

fn series(cards: &Cards<'_>, scope: &str, values: Vec<f32>) -> R<Series> {
    let (label, step) = interval(scope, "Interval", cards.need(scope, "Interval")?)?;
    let source = if cards.get("Use DSS") == Some("True") {
        Source::Dss {
            file: cards.need(scope, "DSS File")?.to_owned(),
            path: cards.need(scope, "DSS Path")?.to_owned(),
        }
    } else {
        Source::Inline(values)
    };
    let factor = |key: &str| -> R<Option<f32>> {
        match cards.get(key) {
            None | Some("") => Ok(None),
            Some(text) => match number(text) {
                Some(value) if value.is_finite() && value >= 0.0 => Ok(Some(value)),
                _ => refuse(format!("{scope}: {key}={text} is not a positive number")),
            },
        }
    };
    Ok(Series {
        step,
        label,
        source,
        minimum: factor("Flow Hydrograph QMin")?,
        multiplier: factor("Flow Hydrograph QMult")?,
    })
}

fn gates(rows: &[Record<'_>], at: &mut usize) -> R<Vec<(String, Series)>> {
    let mut out: Vec<(String, Series)> = Vec::new();
    let mut cards = Cards::default();
    while let Some(row) = rows.get(*at) {
        let Some((key, value)) = row.card() else {
            break;
        };
        if !key.starts_with("Gate ") {
            break;
        }
        admit(GATE, key, value, row.line)?;
        cards.insert("gate", key, value, row.line)?;
        *at += 1;
        if key != "Gate Openings" {
            continue;
        }
        // The opening rows close the block of one gate group.
        let name = cards.need("gate", "Gate Name")?.to_owned();
        let count = count("gate", key, value)?;
        let values = numbers(key, rows, at, count)?;
        let text = cards.need("gate", "Gate Time Interval")?;
        let (label, step) = interval("gate", "Gate Time Interval", text)?;
        if out.iter().any(|(other, _)| *other == name) {
            return refuse(format!("gate {name} has two opening series"));
        }
        out.push((
            name,
            Series {
                step,
                label,
                source: Source::Inline(values),
                minimum: None,
                multiplier: None,
            },
        ));
        cards = Cards::default();
    }
    if cards.keys().next().is_some() {
        return refuse("a gate has no opening series");
    }
    Ok(out)
}

fn boundary(rows: &[Record<'_>], at: &mut usize, place: Place, line: usize) -> R<Boundary<Series>> {
    let scope = format!("boundary on line {}", line + 1);
    let openings = gates(rows, at)?;
    let mut cards = Cards::default();
    let mut values: Option<(&'static str, Vec<f32>)> = None;
    while let Some(row) = rows.get(*at).copied() {
        let Some((key, value)) = row.card() else {
            break;
        };
        if key == "Boundary Location" || GLOBAL.iter().any(|(name, _)| *name == key) || start(key) {
            break;
        }
        admit(BLOCK, key, value, row.line)?;
        cards.insert(&scope, key, value, row.line)?;
        *at += 1;
        let Some(kind) = KINDS.iter().copied().find(|kind| *kind == key) else {
            continue;
        };
        if let Some((first, _)) = values {
            return refuse(format!("{scope} has both {first}= and {kind}="));
        }
        let number = value.trim();
        let ordinates = if number == "0" {
            0
        } else {
            count(&scope, kind, number)? * if kind == "Rating Curve" { 2 } else { 1 }
        };
        values = Some((kind, numbers(kind, rows, at, ordinates)?));
    }
    let single = |what: &str| -> R<()> {
        if cards.keys().any(|key| key != what) || !openings.is_empty() {
            return refuse(format!("{scope}: {what}= is combined with other records"));
        }
        Ok(())
    };
    let forcing = match (values, cards.get("Friction Slope")) {
        (None, None) if !openings.is_empty() && cards.keys().next().is_none() => {
            Forcing::Gates(openings)
        }
        (None, Some(text)) => {
            single("Friction Slope")?;
            let slope = match text
                .split(',')
                .map(str::trim)
                .collect::<Vec<_>>()
                .as_slice()
            {
                [slope] | [slope, "0"] => number(slope),
                _ => None,
            };
            match slope.filter(|slope| slope.is_normal() && (0.0..1.0).contains(slope)) {
                Some(slope) => Forcing::NormalDepth(slope),
                None => {
                    return refuse(format!(
                        "{scope}: Friction Slope={text} is not a slope between 0 and 1"
                    ));
                }
            }
        }
        (Some((kind, values)), None) if openings.is_empty() => {
            if kind == "Rating Curve" {
                let rows = values.as_chunks::<2>().0.to_vec();
                if rows.is_empty() || cards.get("Use DSS") == Some("True") {
                    return refuse(format!("{scope}: the rating curve has no inline rows"));
                }
                Forcing::Rating(rows)
            } else {
                let series = series(&cards, &scope, values)?;
                match kind {
                    "Flow Hydrograph" => Forcing::Flow(series),
                    "Stage Hydrograph" => Forcing::Stage(series),
                    "Lateral Inflow Hydrograph" => Forcing::Lateral(series),
                    _ => Forcing::Uniform(series),
                }
            }
        }
        _ => return refuse(format!("{scope} has no supported set of records")),
    };
    let fits = match (&place, &forcing) {
        (Place::Span(..), Forcing::Uniform(_)) => true,
        (Place::Span(..), _) | (_, Forcing::Uniform(_)) => false,
        (Place::Area(_), forcing) => matches!(forcing, Forcing::Lateral(_)),
        (Place::Section(_), _) => true,
    };
    if !fits {
        return refuse(format!("{scope} does not fit its location"));
    }
    Ok(Boundary { place, forcing })
}

/// Records that hold one start value or one observation.
fn start(key: &str) -> bool {
    matches!(
        key,
        "Initial Flow Loc"
            | "Initial RRR Elev"
            | "Initial Storage Elev"
            | "Observed HWM"
            | "Met BC"
    )
}

pub(super) fn parse(doc: &Document) -> R<Flow<Series>> {
    rekey(FLOW, read(doc))
}

/// The records without the notes on the file and on its boundary conditions.
pub(super) fn rows(doc: &Document) -> R<Vec<Record<'_>>> {
    records_without(
        doc,
        "BEGIN FILE DESCRIPTION:",
        "END FILE DESCRIPTION:",
        Some(("BEGIN BOUNDARY DESCRIPTION:", "END BOUNDARY DESCRIPTION:")),
    )
}

fn read(doc: &Document) -> R<Flow<Series>> {
    let rows = rows(doc)?;
    let mut global = Cards::default();
    let mut out = Flow {
        title: String::new(),
        version: String::new(),
        flows: Vec::new(),
        elevations: Vec::new(),
        storage: Vec::new(),
        marks: Vec::new(),
        boundaries: Vec::new(),
    };
    let mut at = 0;
    while let Some(row) = rows.get(at).copied() {
        at += 1;
        if row.text.trim().is_empty() {
            continue;
        }
        let Some((key, value)) = row.card() else {
            return refuse(format!(
                "unknown flow record {:?} on line {}",
                row.text.trim(),
                row.line + 1
            ));
        };
        match key {
            "Boundary Location" => {
                let place = place(value, row.line)?;
                out.boundaries
                    .push(boundary(&rows, &mut at, place, row.line)?);
            }
            "Initial Flow Loc" => out.flows.push(located(key, value, 4)?),
            "Initial RRR Elev" => out.elevations.push(located(key, value, 4)?),
            "Observed HWM" => out.marks.push(located(key, value, 5)?),
            "Initial Storage Elev" => {
                let fields: Vec<&str> = value.split(',').map(str::trim).collect();
                let found = match fields.as_slice() {
                    // A last field other than 0 holds the level fixed.
                    [name, level] | [name, level, "0"] => number(level).map(|n| (*name, n)),
                    _ => None,
                };
                match found {
                    Some((name, level)) => out.storage.push((name.to_owned(), level)),
                    None => {
                        return refuse(format!(
                            "flow record {key}={} is not supported",
                            value.trim()
                        ));
                    }
                }
            }
            // Precipitation and wind are off, so these settings reach nothing. A mode that is
            // on has its own record above.
            "Met BC" => {
                let mode = value.split_once('|').map(|(_, rest)| rest.trim());
                let known = mode.is_some_and(|text| match text.strip_prefix("Mode=") {
                    Some(mode) => matches!(mode, "" | "None" | "Disable" | "Constant"),
                    None => true,
                });
                if !known {
                    return refuse(format!(
                        "flow record {key}={} is not supported",
                        value.trim()
                    ));
                }
            }
            _ => {
                admit(GLOBAL, key, value, row.line)?;
                global.insert("flow", key, value, row.line)?;
            }
        }
    }
    global.need("flow", "Use Restart")?;
    out.title = title("flow title", global.need("flow", "Flow Title")?, 80)?;
    out.version = global
        .get("Program Version")
        .or(global.get("Version"))
        .unwrap_or_default()
        .to_owned();
    Ok(out)
}

/// The DSS files a flow file names, opened once.
#[derive(Default)]
struct Library {
    #[cfg(feature = "dss")]
    open: std::collections::BTreeMap<
        std::path::PathBuf,
        (
            dss_core::dss7::Dss7File<std::fs::File>,
            dss_core::dss7::Dss7Catalog,
        ),
    >,
    /// The path, size and hash of each file before it was read.
    files: Vec<Value>,
}

impl Library {
    #[cfg(feature = "dss")]
    fn read(&mut self, root: &Path, file: &str, path: &str, step: i64, plan: &Plan) -> R<Vec<f64>> {
        use chrono::NaiveDate;
        use dss_core::dss7::{Dss7File, TsReadOptions, TsWindow};

        let bad = |what: &str| refuse(format!("DSS record {path}: {what}"));
        let file = match crate::source::local_reference(root, file) {
            Ok(file) => file,
            Err(error) => return refuse(format!("DSS file {file}: {error}")),
        };
        if !self.open.contains_key(&file) {
            self.files.push(crate::source::assessment(&file)?);
            let mut reader = match Dss7File::open(&file) {
                Ok(reader) => reader,
                Err(error) => {
                    return refuse(format!(
                        "{} is not a readable DSS 7 file: {error}",
                        file.display()
                    ));
                }
            };
            let catalog = reader.catalog()?;
            self.open.insert(file.clone(), (reader, catalog));
        }
        let Some((reader, catalog)) = self.open.get_mut(&file) else {
            return bad("the DSS file is not open");
        };
        let epoch = NaiveDate::from_ymd_opt(1899, 12, 31)
            .and_then(|date| date.and_hms_opt(0, 0, 0))
            .ok_or("HEC epoch time")?;
        let (start, end) = (
            (plan.start - epoch).num_seconds(),
            (plan.end - epoch).num_seconds(),
        );
        let options = TsReadOptions {
            window: Some(TsWindow { start, end }),
            trim_missing: false,
        };
        let data = match reader.read_ts_with_catalog(catalog, path.as_bytes(), &options) {
            Ok(data) => data,
            Err(error) => return bad(&error.to_string()),
        };
        if data.ts.units != "CFS"
            || data.ts.data_type != "INST-VAL"
            || data.ts.time_zone.is_some()
            || data.ts.quality.is_some()
            || data.meta.pattern
            || !matches!(data.ts.record_type, 100 | 105)
        {
            return bad("only instantaneous values in CFS are supported");
        }
        let regular = data
            .ts
            .times
            .iter()
            .enumerate()
            .all(|(at, time)| *time == start + at as i64 * step);
        let values = data.ts.values.to_f64();
        // The reader fills a gap with the missing markers of HEC-DSS, which are finite numbers.
        let blank = |value: &f64| !value.is_finite() || dss_core::is_hec_missing(*value);
        if !regular || values.iter().any(blank) {
            return bad("the series does not cover the simulation window");
        }
        Ok(values)
    }

    #[cfg(not(feature = "dss"))]
    fn read(&mut self, _: &Path, file: &str, _: &str, _: i64, _: &Plan) -> R<Vec<f64>> {
        refuse(format!("this build cannot read the DSS file {file}"))
    }

    fn ordinates(&mut self, root: &Path, series: &Series, plan: &Plan) -> R<Ordinates> {
        let duration = (plan.end - plan.start).num_seconds();
        // The interval in the pathname counts for a DSS record, not the one of the boundary.
        let (label, step) = match &series.source {
            Source::Inline(_) => (series.label, series.step),
            Source::Dss { path, .. } => match path.split('/').collect::<Vec<_>>().as_slice() {
                ["", _, _, _, _, step, _, ""] => rekey(FLOW, interval("flow", "DSS Path", step))?,
                _ => return refuse(format!("{path:?} is not a DSS pathname")),
            },
        };
        if step < 60 || duration % step != 0 {
            return refuse(format!(
                "a boundary interval of {label} does not divide the simulation window"
            ));
        }
        let count = usize::try_from(duration / step + 1)?;
        let mut values: Vec<f32> = match &series.source {
            Source::Inline(values) => values.clone(),
            Source::Dss { file, path } => self
                .read(root, file, path, step, plan)?
                .into_iter()
                .map(|value| value as f32)
                .collect(),
        };
        if values.len() < count {
            return refuse(format!(
                "a boundary series has {} ordinates; the simulation window needs {count}",
                values.len()
            ));
        }
        values.truncate(count);
        for value in &mut values {
            if let Some(multiplier) = series.multiplier {
                *value *= multiplier;
            }
            if let Some(minimum) = series.minimum {
                *value = value.max(minimum);
            }
            if !value.is_finite() {
                return refuse("a boundary series holds a value outside binary32");
            }
        }
        Ok(Ordinates { step, values })
    }
}

impl Flow<Series> {
    /// Read every series over the simulation window. Also returns the DSS files used.
    pub(super) fn load(self, root: &Path, plan: &Plan) -> R<(Flow<Ordinates>, Vec<Value>)> {
        let mut library = Library::default();
        let mut boundaries = Vec::with_capacity(self.boundaries.len());
        for Boundary { place, forcing } in self.boundaries {
            let mut read = |series: &Series| library.ordinates(root, series, plan);
            let forcing = match forcing {
                Forcing::Flow(series) => Forcing::Flow(read(&series)?),
                // The reader takes only flow records, whose values must not become stages.
                Forcing::Stage(Series {
                    source: Source::Dss { path, .. },
                    ..
                }) => {
                    return refuse(format!(
                        "a stage hydrograph from DSS ({path}) is not supported"
                    ));
                }
                Forcing::Stage(series) => Forcing::Stage(read(&series)?),
                Forcing::Lateral(series) => Forcing::Lateral(read(&series)?),
                Forcing::Uniform(series) => Forcing::Uniform(read(&series)?),
                Forcing::NormalDepth(slope) => Forcing::NormalDepth(slope),
                Forcing::Rating(rows) => Forcing::Rating(rows),
                Forcing::Gates(gates) => Forcing::Gates(
                    gates
                        .into_iter()
                        .map(|(name, series)| Ok((name, read(&series)?)))
                        .collect::<R<Vec<_>>>()?,
                ),
            };
            boundaries.push(Boundary { place, forcing });
        }
        let flow = Flow {
            title: self.title,
            version: self.version,
            flows: self.flows,
            elevations: self.elevations,
            storage: self.storage,
            marks: self.marks,
            boundaries,
        };
        Ok((flow, library.files))
    }
}

impl<S> Flow<S> {
    /// The boundary of a reach end, which must exist and be the only one there.
    pub(super) fn at<'a>(&'a self, id: &[String; 3]) -> R<&'a Forcing<S>> {
        let mut found = self.boundaries.iter().filter(|b| {
            matches!(&b.place, Place::Section(section) if section == id)
                && !matches!(b.forcing, Forcing::Lateral(_))
        });
        match (found.next(), found.next()) {
            (Some(boundary), None) => Ok(&boundary.forcing),
            _ => refuse(format!(
                "the reach end {} {} {} does not have one boundary condition",
                id[0], id[1], id[2]
            )),
        }
    }

    /// Start values by solver node, in node order.
    pub(super) fn by_node(
        &self,
        what: &str,
        geometry: &Compiled,
        rows: &[([String; 3], f32)],
    ) -> R<Vec<(usize, f32)>> {
        let mut out = Vec::with_capacity(rows.len());
        for (id, value) in rows {
            match geometry.section_number([&id[0], &id[1], &id[2]]) {
                Some(node) => out.push((node, *value)),
                None => {
                    return refuse(format!(
                        "the {what} at {} {} {} is not at a cross section",
                        id[0], id[1], id[2]
                    ));
                }
            }
        }
        out.sort_by_key(|(node, _)| *node);
        if out.windows(2).any(|pair| pair[0].0 == pair[1].0) {
            return refuse(format!("a cross section has two values of the {what}"));
        }
        Ok(out)
    }
}
