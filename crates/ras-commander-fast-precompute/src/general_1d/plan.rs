//! Plan text admission for a 1D finite-difference unsteady plan.

use super::{BREACH, PLAN, refuse_as, rekey};
use crate::{
    R,
    general_2d::{
        plan::{
            Field, OPTIONAL,
            Rule::{self, Dormant, List, Number, Text, Used},
            check, field, interval, moment, rule, title, whole,
        },
        text::{Cards, Document, integer, number, records},
    },
};
use chrono::NaiveDateTime;

/// `Program Version=` values whose record layout is known.
const TEXT_VERSIONS: &[&str] = &["4.00", "4.20", "5.00", "6.60"];

const REQUIRED: &[(&str, Rule)] = &[
    ("Plan Title", Used),
    ("Program Version", Text(TEXT_VERSIONS)),
    ("Short Identifier", Used),
    ("Simulation Date", Used),
    ("Geom File", Used),
    ("Flow File", Used),
    ("K Sum by GR", Number(0.0)),
    ("Std Step Tol", Used),
    ("Critical Tol", Used),
    ("Num of Std Step Trials", Used),
    ("Max Error Tol", Used),
    ("Flow Tol Ratio", Used),
    ("Split Flow NTrial", Used),
    ("Split Flow Tol", Number(0.02)),
    ("Split Flow Ratio", Number(0.02)),
    ("Friction Slope Method", Text(&["1", "2"])),
    ("Unsteady Friction Slope Method", Number(2.0)),
    ("Unsteady Bridges Friction Slope Method", Number(1.0)),
    ("Computation Interval", Used),
    ("Output Interval", Used),
    ("Instantaneous Interval", Used),
    ("Run UNet", Text(&["1", "-1"])),
    ("UNET Theta", Used),
    ("UNET Theta Warmup", Used),
    ("UNET ZTol", Used),
    ("UNET ZSATol", Used),
    ("UNET QTol", Text(&[""])),
    ("UNET MxIter", Used),
    ("UNET MaxInSteps", Used),
    ("UNET DtIC", Number(0.0)),
    ("UNET DtMin", Number(0.0)),
    ("UNET MaxCRTS", Used),
    ("UNET WFStab", Used),
    ("UNET SFStab", Used),
    ("UNET WFX", Used),
    ("UNET SFX", Used),
    ("UNET DSS MLevel", Used),
    ("UNET DZMax Abort", Used),
    ("UNET Froude Reduction", Text(&["True", "False"])),
    ("UNET Froude Limit", Used),
    ("UNET Froude Power", Used),
    ("DSS File", Used),
];

/// Records that differ from the list the 2D route shares. HEC-RAS 6.6 reads an absent record as
/// the value given here or in [`parse`].
const LOCAL: &[(&str, Rule)] = &[
    ("Mapping Interval", Used),
    // Without a target the plan does not adjust its flows.
    ("Flow Ratio Target", Text(&[""])),
    ("Flow Ratio Tolerance", Dormant),
    ("Flow Ratio Initial Ratio", Dormant),
    ("Flow Ratio Min Ratio", Dormant),
    ("Flow Ratio Max Ratio", Dormant),
    ("Flow Ratio Max Iterations", Dormant),
    ("Flow Ratio Reference", Dormant),
    // Used only when the plan writes restart files, which it must not.
    ("Write IC File Reoccurance", Dormant),
    ("Run HTab", Text(&["1", "-1"])),
    ("Run PostProcess", Text(&["0", "1", "-1"])),
    ("Run Sediment", Number(0.0)),
    ("Run WQNet", Number(0.0)),
    ("Global Vel Dist", Dormant),
    ("Computation Time Step Use Courant", Number(0.0)),
    ("Computation Time Step Max Courant", Dormant),
    ("Computation Time Step Min Courant", Dormant),
    ("Computation Time Step Count To Double", Dormant),
    ("Computation Time Step Max Doubling", Dormant),
    ("Computation Time Step Max Halving", Dormant),
    ("UNET Max Iter WO Improvement", Number(0.0)),
    ("UNET Gravity", Number(32.17405)),
    ("UNET 1D Methodology", Text(&["Finite Difference"])),
    ("UNET Pardiso", Number(0.0)),
    ("UNET D1 Cores", Used),
    ("UNET Time Slicing", List("0,0,5")),
    ("UNET Junction Losses", Number(0.0)),
    ("UNET Convert EG Bridges", Number(0.0)),
    ("Detailed Time", Used),
    ("Disregard all LS", Number(0.0)),
    ("Disregard all Conn", Number(0.0)),
    ("Disregard all Breaches", Number(0.0)),
    ("Disregard all Pumps", Number(0.0)),
    ("Output Increment", Dormant),
    ("IC Time", Dormant),
    ("Processes Affected by Predictor", Dormant),
    ("HDF Write Warmup", Number(0.0)),
    ("HDF Write Time Slices", Number(0.0)),
    ("HDF Flush", Number(0.0)),
    ("HDF Compression", Number(1.0)),
    ("HDF Chunk Size", Number(1.0)),
    ("HDF Spatial Parts", Number(1.0)),
    ("HDF Use Max Rows", Number(0.0)),
    ("HDF Fixed Rows", Number(1.0)),
];

/// Settings of solvers a 1D geometry never starts. `UNET D2 Coriolis` is the exception: native
/// stores it for every plan.
const FOREIGN: &[&str] = &["UNET D2 ", "UNET D1D2 ", "PS ", "WQ "];

const BARE: &[&str] = &[
    "Subcritical Flow",
    "Parabolic Critical Depth",
    "WQ AD Non Conservative",
    // Asks the post-processor for one more profile variable.
    "Calc Critical at every XS",
];

pub(super) struct Plan {
    pub(super) title: String,
    pub(super) short_id: String,
    pub(super) version: String,
    pub(super) geometry: String,
    pub(super) flow: String,
    pub(super) start: NaiveDateTime,
    pub(super) end: NaiveDateTime,
    pub(super) compute: &'static str,
    pub(super) output: &'static str,
    pub(super) instantaneous: &'static str,
    pub(super) mapping: &'static str,
    /// Hours of the detailed log window.
    pub(super) detailed: Option<[f32; 2]>,
    pub(super) theta: Field,
    pub(super) theta_warmup: Field,
    pub(super) z_tol: Field,
    pub(super) zsa_tol: Field,
    pub(super) max_iterations: i32,
    pub(super) warmup_steps: i32,
    pub(super) max_slices: i32,
    pub(super) weir_stability: Field,
    pub(super) spillway_stability: Field,
    pub(super) weir_exponent: Field,
    pub(super) spillway_exponent: Field,
    /// The output DSS file as authored: a name, or `dss` for the project name.
    pub(super) dss: String,
    pub(super) dss_level: i32,
    pub(super) abort: Field,
    pub(super) mixed: bool,
    pub(super) froude_limit: Field,
    pub(super) froude_power: Field,
    pub(super) coriolis: bool,
    pub(super) cores: i32,
    pub(super) step_tolerance: f32,
    pub(super) critical_tolerance: f32,
    pub(super) step_trials: i32,
    pub(super) max_error: f32,
    pub(super) flow_ratio: f32,
    pub(super) split_trials: i32,
    /// Cross sections with stage and flow output: river, reach and station.
    pub(super) hydrographs: Vec<[String; 3]>,
    /// Line of the short identifier.
    short_id_line: usize,
    /// Lines that hold the 1D core record.
    core_lines: Vec<usize>,
}

fn refuse<T>(detail: impl Into<String>) -> R<T> {
    refuse_as(PLAN, detail)
}

/// A record HEC-RAS 6.6 fills in when it is absent.
fn count_or(cards: &Cards<'_>, key: &str, default: i32, high: i32) -> R<i32> {
    match cards.get(key) {
        None => Ok(default),
        Some(text) => whole("plan", key, text, 0, high),
    }
}

fn positive(cards: &Cards<'_>, key: &str) -> R<f32> {
    let text = cards.need("plan", key)?;
    match number(text).map(|n| n as f32) {
        Some(value) if value.is_normal() && (0.0..=100.0).contains(&value) => Ok(value),
        _ => refuse(format!(
            "plan record {key}={text} is not a positive number up to 100"
        )),
    }
}

fn dss_file(text: &str) -> R<String> {
    let bad = text.is_empty() || text.contains(['/', '\\', ':', '%', '"', '*', '?', '<', '>', '|']);
    if bad || text.starts_with('.') || text.len() > 128 {
        return refuse(format!(
            "plan record DSS File={text} is not a file in the project folder"
        ));
    }
    Ok(text.to_owned())
}

fn window(text: &str) -> Option<[NaiveDateTime; 2]> {
    let fields: Vec<&str> = text.split(',').map(str::trim).collect();
    let [a, b, c, d] = fields.as_slice() else {
        return None;
    };
    Some([moment(a, b)?, moment(c, d)?])
}

pub(super) fn parse(doc: &Document) -> R<Plan> {
    rekey(PLAN, read(doc))
}

fn read(doc: &Document) -> R<Plan> {
    let mut cards = Cards::default();
    let mut hydrographs: Vec<[String; 3]> = Vec::new();
    let mut core_lines = Vec::new();
    let mut short_id_line = 0;
    let mut bare: Vec<&str> = Vec::new();
    let mut coriolis = false;
    for record in records(doc, "BEGIN DESCRIPTION:", "END DESCRIPTION:")? {
        let text = record.text.trim();
        if text.is_empty() {
            continue;
        }
        let Some((key, value)) = record.card() else {
            let known = BARE.contains(&text)
                || text
                    .strip_prefix("Transport Output Increment ")
                    .is_some_and(|value| integer(value.trim()).is_some());
            if !known || bare.contains(&text) {
                return refuse(format!(
                    "unknown plan record {text:?} on line {}",
                    record.line + 1
                ));
            }
            bare.push(text);
            continue;
        };
        match key {
            "Stage Flow Hydrograph" => {
                let fields: Vec<&str> = value.split(',').map(str::trim).collect();
                match fields.as_slice() {
                    [river, reach, station] if !station.is_empty() => {
                        hydrographs.push([river, reach, station].map(|t| (*t).to_owned()));
                    }
                    _ => {
                        return refuse(format!(
                            "plan record {key}={} does not name a cross section",
                            value.trim()
                        ));
                    }
                }
                continue;
            }
            "Computation Time Step TS" => {
                check("plan", key, value, List(",0"))?;
                continue;
            }
            // Post-processing of one section; the default for all is a dormant record too.
            "Vel Dist Location" => {
                check("plan", key, value, Dormant)?;
                continue;
            }
            "UNET D2 Coriolis" => {
                coriolis = match value.trim() {
                    "0" => false,
                    "-1" => true,
                    other => return refuse(format!("plan record {key}={other} is not a switch")),
                };
                continue;
            }
            // The rest of a breach definition follows the location record.
            "Breach Loc" => {
                return refuse_as(
                    BREACH,
                    format!("plan record {key}={} defines a breach", value.trim()),
                );
            }
            "UNET D1 Cores" => core_lines.push(record.line),
            "Short Identifier" => short_id_line = record.line,
            _ => {}
        }
        if FOREIGN.iter().any(|prefix| key.starts_with(prefix)) {
            check("plan", key, value, Dormant)?;
            continue;
        }
        let Some(rule) = [REQUIRED, LOCAL, OPTIONAL]
            .iter()
            .find_map(|table| rule(table, key))
        else {
            return refuse(format!(
                "unknown plan record {key}= on line {}",
                record.line + 1
            ));
        };
        check("plan", key, value, rule)?;
        cards.insert("plan", key, value, record.line)?;
    }
    for (key, _) in REQUIRED {
        cards.need("plan", key)?;
    }
    if !bare.contains(&"Subcritical Flow") {
        return refuse("the plan has no Subcritical Flow record");
    }
    let need = |key: &str| cards.need("plan", key);

    let dates = need("Simulation Date")?;
    let Some([start, end]) = window(dates) else {
        return refuse(format!(
            "plan record Simulation Date={dates} is not DDMMMYYYY,HHMM,DDMMMYYYY,HHMM"
        ));
    };
    let duration = (end - start).num_seconds();
    // Boundary times are binary32 seconds before they are divided into days.
    if !(1..=1 << 24).contains(&duration) {
        return refuse(format!(
            "plan record Simulation Date={dates} does not span from one second to 194 days"
        ));
    }
    let step = interval(
        "plan",
        "Computation Interval",
        need("Computation Interval")?,
    )?;
    let mut labels = ["1HOUR"; 3];
    for (slot, key) in labels.iter_mut().zip([
        "Output Interval",
        "Instantaneous Interval",
        "Mapping Interval",
    ]) {
        let Some(text) = cards.get(key) else {
            continue;
        };
        let (label, seconds) = interval("plan", key, text)?;
        if seconds % step.1 != 0 {
            return refuse(format!(
                "plan record {key}={label} is not a multiple of the computation interval"
            ));
        }
        *slot = label;
    }
    if duration % step.1 != 0 {
        return refuse("the simulation window is not a whole number of computation intervals");
    }
    let detailed = match cards.get("Detailed Time") {
        None => None,
        Some(text) if text.split(',').all(|field| field.trim().is_empty()) => None,
        Some(text) => match window(text) {
            Some(times) => Some(times.map(|t| (t - start).num_minutes() as f32 / 60.0)),
            None => {
                return refuse(format!(
                    "plan record Detailed Time={text} is not DDMMMYYYY,HHMM,DDMMMYYYY,HHMM"
                ));
            }
        },
    };
    let count = |key: &str, low, high| whole("plan", key, need(key)?, low, high);
    Ok(Plan {
        title: title("plan title", need("Plan Title")?, 80)?,
        short_id: title("plan short identifier", need("Short Identifier")?, 64)?,
        version: need("Program Version")?.to_owned(),
        geometry: need("Geom File")?.to_owned(),
        flow: need("Flow File")?.to_owned(),
        start,
        end,
        compute: step.0,
        output: labels[0],
        instantaneous: labels[1],
        mapping: labels[2],
        detailed,
        theta: field(&cards, "UNET Theta", 0.5, 1.0)?,
        theta_warmup: field(&cards, "UNET Theta Warmup", 0.5, 1.0)?,
        z_tol: field(&cards, "UNET ZTol", 1.0e-6, 10.0)?,
        zsa_tol: field(&cards, "UNET ZSATol", 1.0e-6, 10.0)?,
        max_iterations: count("UNET MxIter", 1, 100)?,
        warmup_steps: count("UNET MaxInSteps", 0, 100_000)?,
        max_slices: count("UNET MaxCRTS", 1, 1000)?,
        weir_stability: field(&cards, "UNET WFStab", 1.0, 3.0)?,
        spillway_stability: field(&cards, "UNET SFStab", 1.0, 3.0)?,
        weir_exponent: field(&cards, "UNET WFX", 1.0, 3.0)?,
        spillway_exponent: field(&cards, "UNET SFX", 1.0, 3.0)?,
        dss: dss_file(need("DSS File")?)?,
        dss_level: count("UNET DSS MLevel", 1, 10)?,
        abort: field(&cards, "UNET DZMax Abort", 1.0, 100_000.0)?,
        mixed: need("UNET Froude Reduction")? == "True",
        froude_limit: field(&cards, "UNET Froude Limit", 0.0, 10.0)?,
        froude_power: field(&cards, "UNET Froude Power", 1.0, 128.0)?,
        coriolis,
        cores: count_or(&cards, "UNET D1 Cores", 0, 1024)?,
        step_tolerance: positive(&cards, "Std Step Tol")?,
        critical_tolerance: positive(&cards, "Critical Tol")?,
        step_trials: count("Num of Std Step Trials", 1, 40)?,
        max_error: positive(&cards, "Max Error Tol")?,
        flow_ratio: positive(&cards, "Flow Tol Ratio")?,
        split_trials: count("Split Flow NTrial", 1, 100)?,
        hydrographs,
        short_id_line,
        core_lines,
    })
}

/// The plan copy for the bundle. Only the 1D core record and the short identifier may change.
pub(super) fn staged(
    plan: &Plan,
    bytes: &[u8],
    cores: Option<i32>,
    short_id: Option<&str>,
) -> R<Vec<u8>> {
    let mut edits: Vec<(usize, String)> = Vec::new();
    if let Some(count) = cores {
        let [line] = plan.core_lines.as_slice() else {
            return refuse("--cores needs one UNET D1 Cores record in the plan");
        };
        edits.push((*line, format!(" {count} ")));
    }
    if let Some(name) = short_id {
        edits.push((plan.short_id_line, format!("{name:<64}")));
    }
    if edits.is_empty() {
        return Ok(bytes.to_vec());
    }
    let mut out = Vec::with_capacity(bytes.len() + 64);
    for (index, text) in bytes.split_inclusive(|b| *b == b'\n').enumerate() {
        let edit = edits.iter().find(|(line, _)| *line == index);
        match (edit, text.iter().position(|b| *b == b'=')) {
            (Some((_, value)), Some(at)) => {
                let body = text.trim_ascii_end().len().max(at + 1);
                let end = text[body..].iter().position(|b| matches!(b, b'\r' | b'\n'));
                out.extend_from_slice(&text[..=at]);
                out.extend_from_slice(value.as_bytes());
                out.extend_from_slice(&text[end.map_or(text.len(), |n| body + n)..]);
            }
            _ => out.extend_from_slice(text),
        }
    }
    // Read the copy back with the same parser: this is what the solver's user will see.
    let copy = parse(&Document::decode("staged plan", out.clone())?)?;
    if cores.is_some_and(|count| copy.cores != count)
        || short_id.is_some_and(|name| copy.short_id != name)
    {
        return refuse("the staged plan does not hold the requested records");
    }
    Ok(out)
}
