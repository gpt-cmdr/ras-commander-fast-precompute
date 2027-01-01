//! Plan text admission: every record is on this list with a supported value, or the plan is
//! refused by record name.

use super::{
    Release, refuse,
    text::{Cards, Document, Record, decimal, integer, number, positive_f32, records},
};
use crate::R;
use chrono::{Duration, NaiveDate, NaiveDateTime};

/// How a record is admitted.
#[derive(Clone, Copy)]
pub(crate) enum Rule {
    /// One of these exact values.
    Text(&'static [&'static str]),
    /// This number, however it is spelled in plain decimal notation.
    Number(f64),
    /// Comma-separated fields equal to these after trimming each field.
    List(&'static str),
    /// Read into [`Plan`] and checked there.
    Used,
    /// Inactive while the switches above it are off. Any printable value is kept in the staged
    /// plan and reaches no solver input.
    Dormant,
}

use Rule::{Dormant, List, Number, Text, Used};

/// Records that must be present: each one feeds, or is baked into, a solver input.
const REQUIRED: &[(&str, Rule)] = &[
    ("Plan Title", Used),
    ("Program Version", Text(super::TEXT_VERSIONS)),
    ("Short Identifier", Used),
    ("Simulation Date", Used),
    ("Geom File", Used),
    ("Flow File", Used),
    ("K Sum by GR", Number(0.0)),
    ("Std Step Tol", Number(0.01)),
    ("Critical Tol", Number(0.01)),
    ("Num of Std Step Trials", Number(20.0)),
    ("Max Error Tol", Number(0.3)),
    ("Flow Tol Ratio", Number(0.001)),
    ("Split Flow NTrial", Number(30.0)),
    ("Split Flow Tol", Number(0.02)),
    ("Split Flow Ratio", Number(0.02)),
    ("Friction Slope Method", Number(1.0)),
    ("Unsteady Friction Slope Method", Number(2.0)),
    ("Unsteady Bridges Friction Slope Method", Number(1.0)),
    ("Computation Interval", Used),
    ("Output Interval", Used),
    ("Instantaneous Interval", Used),
    ("Mapping Interval", Used),
    ("Run HTab", Number(-1.0)),
    ("Run UNet", Number(-1.0)),
    ("Run Sediment", Number(0.0)),
    ("Run WQNet", Number(0.0)),
    ("UNET Theta", Used),
    ("UNET Theta Warmup", Used),
    ("UNET ZTol", Used),
    ("UNET ZSATol", Used),
    ("UNET QTol", Text(&[""])),
    ("UNET MxIter", Used),
    ("UNET Max Iter WO Improvement", Number(0.0)),
    ("UNET MaxInSteps", Used),
    ("UNET DtIC", Used),
    ("UNET DtMin", Number(0.0)),
    ("UNET MaxCRTS", Used),
    ("UNET WFStab", Used),
    ("UNET SFStab", Used),
    ("UNET WFX", Number(1.0)),
    ("UNET SFX", Number(1.0)),
    ("UNET Gravity", Number(32.17405)),
    ("UNET 1D Methodology", Text(&["Finite Difference"])),
    ("UNET DSS MLevel", Used),
    ("UNET Pardiso", Number(0.0)),
    ("UNET DZMax Abort", Used),
    ("UNET Froude Reduction", Text(&["False"])),
    ("UNET Froude Limit", Used),
    ("UNET Froude Power", Used),
    ("UNET D1 Cores", Used),
    ("UNET D1D2 MaxIter", Number(0.0)),
    ("UNET D1D2 ZTol", Used),
    ("UNET D1D2 QTol", Used),
    ("UNET D1D2 MinQTol", Used),
    ("DSS File", Text(&["dss"])),
    ("HDF Write Warmup", Number(0.0)),
    ("HDF Write Time Slices", Number(0.0)),
    ("HDF Flush", Number(0.0)),
    ("HDF Compression", Number(1.0)),
    ("HDF Chunk Size", Number(1.0)),
    ("HDF Spatial Parts", Number(1.0)),
    ("HDF Use Max Rows", Number(0.0)),
    ("HDF Fixed Rows", Number(1.0)),
];

/// Records that may be absent. Switches that would reach the solver must be off when present.
pub(crate) const OPTIONAL: &[(&str, Rule)] = &[
    ("Log Output Level", Number(0.0)),
    ("Global Vel Dist", List("0,0,0")),
    ("Global Log Level", Number(0.0)),
    ("CheckData", Text(&["True"])),
    ("Encroach Param", List("-1,0,0,0")),
    ("Computation Time Step Use Courant", Used),
    ("Computation Time Step Use Time Series", Number(0.0)),
    ("Computation Time Step Max Courant", Used),
    ("Computation Time Step Min Courant", Used),
    ("Computation Time Step Count To Double", Used),
    ("Computation Time Step Max Doubling", Used),
    ("Computation Time Step Max Halving", Used),
    ("Computation Time Step Residence Courant", Number(0.0)),
    // Asks HEC-RAS to post-process after the solve. In 6.6 and 7.0.2 no pre-solve file records it.
    ("Run PostProcess", Text(&["0", "-1"])),
    ("Run RASMapper", Number(0.0)),
    ("UNET Use Existing IB Tables", Dormant),
    ("UNET WindReference", Dormant),
    ("UNET WindDragFormulation", Dormant),
    ("Write IC File", Number(0.0)),
    ("Write IC File at Fixed DateTime", Number(0.0)),
    ("IC Time", List(",,")),
    ("Write IC File Reoccurance", Text(&[""])),
    ("Write IC File at Sim End", Number(0.0)),
    ("Echo Input", Text(&["False"])),
    ("Echo Parameters", Text(&["False"])),
    ("Echo Output", Text(&["False"])),
    // Selects the detailed log. No solver input records it.
    ("Write Detailed", Text(&["0", "1"])),
    ("Calibration Method", Number(0.0)),
    ("Calibration Iterations", Dormant),
    ("Calibration Max Change", Dormant),
    ("Calibration Tolerance", Dormant),
    ("Calibration Maximum", Dormant),
    ("Calibration Minimum", Dormant),
    ("Calibration Optimization Method", Dormant),
    ("Calibration Window", Dormant),
    ("WQ ULTIMATE", Dormant),
    ("WQ Max Comp Step", Dormant),
    ("WQ Output Interval", Dormant),
    ("WQ Output Selected Increments", Dormant),
    ("WQ Create Restart", Number(0.0)),
    ("WQ Fixed Restart", Number(0.0)),
    ("WQ Restart Simtime", Dormant),
    ("WQ Restart Date", Dormant),
    ("WQ Restart Hour", Dormant),
    ("WQ System Summary", Dormant),
    ("WQ Write To DSS", Dormant),
    ("Sorting and Armoring Iterations", Dormant),
    ("XS Update Threshold", Dormant),
    ("Bed Roughness Predictor", Dormant),
    ("Hydraulics Update Threshold", Dormant),
    ("Energy Slope Method", Dormant),
    ("Volume Change Method", Dormant),
    ("Sediment Retention Method", Dormant),
    ("Sediment TS Multiplier", Dormant),
    ("Warm Up Method", Dormant),
    ("Warm Up Duration", Dormant),
    ("Warm Up Duration - Concentration", Dormant),
    ("Warm Up Duration - Gradation", Dormant),
    ("Warm Up Duration - Bathymetry", Dormant),
    ("XS Weighting Method", Dormant),
    ("Number of US Weighted Cross Sections", Dormant),
    ("Number of DS Weighted Cross Sections", Dormant),
    ("Upstream XS Weight", Dormant),
    ("Main XS Weight", Dormant),
    ("Downstream XS Weight", Dormant),
    ("Number of DS XS's Weighted with US Boundary", Dormant),
    ("Upstream Boundary Weight", Dormant),
    ("Weight of XSs Associated with US Boundary", Dormant),
    ("Number of US XS's Weighted with DS Boundary", Dormant),
    ("Downstream Boundary Weight", Dormant),
    ("Weight of XSs Associated with DS Boundary", Dormant),
    ("Percentile Method", Dormant),
    ("Sediment Output Level", Dormant),
    ("Mass or Volume Output", Dormant),
    ("Output Increment Type", Dormant),
    ("Profile and TS Output Increment", Dormant),
    ("XS Output Flag", Dormant),
    ("XS Output Increment", Dormant),
    ("Read HDF5 Sediment Hotstart", Number(0.0)),
    ("Sediment Hotstart Type", Dormant),
    ("Sediment Hotstart File", Text(&[""])),
    ("Sediment Hotstart Date", Dormant),
    ("Sediment Hotstart Time", Dormant),
    ("Write Gradation File", Number(0.0)),
    ("Read Gradation Hotstart", Number(0.0)),
    ("Gradation File Name", Text(&[""])),
    ("Write HDF5 File", Dormant),
    ("Write Binary Output", Dormant),
    ("Write DSS Sediment File", Dormant),
    ("DSS Sediment Output Type", Dormant),
    ("DSS Location", Dormant),
    ("Summary Reach", Dormant),
    ("SV Curve", Dormant),
    ("Specific Gage Flag", Dormant),
    ("Subcell Erosion Methods", Dormant),
    ("Subcell Deposition Methods", Dormant),
    ("Advection Scheme", Dormant),
    ("Matrix Solver", Dormant),
    ("Implicit Weighting Factor", Dormant),
    ("Maximum Outer Loop Convergence Iterations", Dormant),
    ("Convergence Maximum Absolute", Dormant),
    ("Convergence RMSE", Dormant),
    ("Grain Fractions Max Abs Error", Dormant),
    ("Max Subgrid Regions", Dormant),
    ("Max Subgrid Length Scale", Dormant),
    ("Initial Layer Thickness", Dormant),
    ("Min Layer Thickness", Dormant),
    ("Max Layer Thickness", Dormant),
    ("Number of Layers", Dormant),
];

/// `UNET D2` records, admitted in the global scope and in the area scope.
const MESH: &[(&str, Rule)] = &[
    ("UNET D2 Theta", Used),
    ("UNET D2 Theta Warmup", Used),
    ("UNET D2 Z Tol", Used),
    ("UNET D2 Volume Tol", Used),
    ("UNET D2 Max Iterations", Used),
    ("UNET D2 Equation", Number(0.0)),
    ("UNET D2 TotalICTime", Used),
    ("UNET D2 RampUpFraction", Used),
    ("UNET D2 TimeSlices", Number(1.0)),
    ("UNET D2 Turbulence Formulation", Text(&["None"])),
    ("UNET D2 BCVolumeCheck", Number(0.0)),
    ("UNET D2 Latitude", Text(&[""])),
    ("UNET D2 Cores", Used),
    ("UNET D2 SolverType", Text(&["PARDISO (Direct)"])),
    ("UNET D2 Eddy Viscosity", Dormant),
    ("UNET D2 Transverse Eddy Viscosity", Dormant),
    ("UNET D2 Smagorinsky Mixing", Dormant),
    ("UNET D2 Minimum Iterations", Dormant),
    ("UNET D2 Maximum Iterations", Dormant),
    ("UNET D2 Restart Number", Dormant),
    ("UNET D2 Relaxation Coeff", Dormant),
    ("UNET D2 SOR Precondition Iterations", Dormant),
    ("UNET D2 ILUT Maximum Fill", Dormant),
    ("UNET D2 ILUT Tolerance", Dormant),
    ("UNET D2 Convergence Tolerance", Dormant),
];

/// Records without `=`.
const BARE: &[&str] = &[
    "Subcritical Flow",
    "Parabolic Critical Depth",
    "WQ AD Non Conservative",
];

const OUTPUT_VARIABLES: &[&str] = &[
    "Cell Velocity",
    "Face Eddy Viscosity",
    "Face Flow",
    "Face Water Surface",
    "Face Shear Stress",
];

/// HEC-RAS interval labels and their length in seconds.
const INTERVALS: &[(&str, i64)] = &[
    ("1SEC", 1),
    ("2SEC", 2),
    ("3SEC", 3),
    ("4SEC", 4),
    ("5SEC", 5),
    ("6SEC", 6),
    ("10SEC", 10),
    ("12SEC", 12),
    ("15SEC", 15),
    ("20SEC", 20),
    ("30SEC", 30),
    ("1MIN", 60),
    ("2MIN", 120),
    ("3MIN", 180),
    ("4MIN", 240),
    ("5MIN", 300),
    ("6MIN", 360),
    ("10MIN", 600),
    ("12MIN", 720),
    ("15MIN", 900),
    ("20MIN", 1200),
    ("30MIN", 1800),
    ("1HOUR", 3600),
    ("2HOUR", 7200),
    ("3HOUR", 10800),
    ("4HOUR", 14400),
    ("6HOUR", 21600),
    ("8HOUR", 28800),
    ("12HOUR", 43200),
    ("1DAY", 86400),
];

pub(crate) fn interval(scope: &str, key: &str, text: &str) -> R<(&'static str, i64)> {
    match INTERVALS.iter().find(|(label, _)| *label == text) {
        Some(found) => Ok(*found),
        None => refuse(format!(
            "{scope} {key}={text} is not a standard HEC-RAS interval"
        )),
    }
}

/// Adaptive time stepping by the representative-length Courant number.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Courant {
    pub(super) max: f32,
    pub(super) min: f32,
    pub(super) count_to_double: i32,
    pub(super) max_doubling: i32,
    pub(super) max_halving: i32,
}

/// A number written to both the HDF (binary32) and a fixed-width sidecar field.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Field {
    pub(crate) value: f32,
    /// Legacy sidecar spelling: no leading zero before the decimal point.
    pub(crate) deck: String,
}

#[derive(Debug)]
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
    pub(super) courant: Option<Courant>,
    pub(super) theta: Field,
    pub(super) theta_warmup: Field,
    pub(super) z_tol: Field,
    pub(super) zsa_tol: Field,
    pub(super) max_iterations: i32,
    pub(super) warmup_steps: i32,
    pub(super) warmup_step: Field,
    pub(super) max_slices: i32,
    pub(super) weir_stability: Field,
    pub(super) spillway_stability: Field,
    pub(super) dss_level: i32,
    pub(super) abort: Field,
    pub(super) froude_limit: Field,
    pub(super) froude_power: Field,
    pub(super) d1d2: [f32; 3],
    pub(super) area: String,
    pub(super) d2_theta: f32,
    pub(super) d2_theta_warmup: f32,
    pub(super) d2_z_tol: f32,
    pub(super) d2_volume_tol: f32,
    pub(super) d2_max_iterations: i32,
    pub(super) d2_warmup_hours: f32,
    pub(super) d2_ramp_fraction: f32,
    pub(super) d1_cores: i32,
    pub(super) d2_cores: i32,
    pub(super) output_variables: Vec<String>,
    /// Lines holding a core card, for [`staged`].
    core_lines: Vec<usize>,
}

pub(crate) fn check(scope: &str, key: &str, raw: &str, rule: Rule) -> R<()> {
    let value = raw.trim();
    let supported = match rule {
        Text(allowed) => allowed.contains(&value),
        Number(wanted) => decimal(value) == Some(wanted),
        List(wanted) => value.split(',').map(str::trim).eq(wanted.split(',')),
        Used => true,
        Dormant => value.len() <= 256,
    };
    if supported {
        Ok(())
    } else {
        refuse(format!("{scope} record {key}={value} is not supported"))
    }
}

pub(crate) fn rule(table: &[(&str, Rule)], key: &str) -> Option<Rule> {
    table
        .iter()
        .find(|(name, _)| *name == key)
        .map(|(_, rule)| *rule)
}

/// Titles are written into positional sidecar lines that the solver finds by section heading.
pub(crate) fn title(what: &str, text: &str, width: usize) -> R<String> {
    if text.is_empty() || text.len() > width || !text.bytes().all(|b| (b' '..=b'~').contains(&b)) {
        return refuse(format!(
            "{what} must be 1 to {width} printable ASCII characters"
        ));
    }
    let folded = text.to_ascii_lowercase();
    if let Some(heading) = super::decks::HEADINGS
        .iter()
        .find(|heading| folded.starts_with(&heading.trim().to_ascii_lowercase()))
    {
        return refuse(format!(
            "{what} {text:?} collides with the sidecar section heading {:?}",
            heading.trim()
        ));
    }
    Ok(text.to_owned())
}

/// A bounded number that must also fit an eight-column sidecar field exactly.
pub(crate) fn field(cards: &Cards<'_>, key: &str, low: f64, high: f64) -> R<Field> {
    let text = cards.need("plan", key)?;
    let Some(exact) = decimal(text).filter(|value| (low..=high).contains(value)) else {
        return refuse(format!(
            "plan record {key}={text} is not a number from {low} to {high}"
        ));
    };
    let plain = exact.to_string();
    let deck = plain
        .strip_prefix("0.")
        .map_or(plain.clone(), |fraction| format!(".{fraction}"));
    let value: f32 = text.parse()?;
    if deck.len() > 8 || (exact != 0.0 && !value.is_normal()) {
        return refuse(format!(
            "plan record {key}={text} does not fit its eight-column sidecar field"
        ));
    }
    Ok(Field { value, deck })
}

pub(crate) fn whole(scope: &str, key: &str, text: &str, low: i32, high: i32) -> R<i32> {
    match integer(text).filter(|value| (low..=high).contains(value)) {
        Some(value) => Ok(value),
        None => refuse(format!(
            "{scope} record {key}={text} is not an integer from {low} to {high}"
        )),
    }
}

fn tolerance(scope: &str, key: &str, text: &str, high: f64) -> R<f32> {
    match positive_f32(text).filter(|value| f64::from(*value) <= high) {
        Some(value) => Ok(value),
        None => refuse(format!(
            "{scope} record {key}={text} is not a positive number up to {high}"
        )),
    }
}

/// `DDMMMYYYY` and `HHMM`, `HH:MM`, `2400` or `24:00`.
pub(crate) fn moment(date: &str, time: &str) -> Option<NaiveDateTime> {
    const MONTHS: [&str; 12] = [
        "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
    ];
    if !date.is_ascii() || date.len() != 9 {
        return None;
    }
    let digits = |text: &str| -> Option<u32> {
        text.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| text.parse().ok())
            .flatten()
    };
    let day = digits(&date[..2])?;
    let month = MONTHS
        .iter()
        .position(|name| name.eq_ignore_ascii_case(&date[2..5]))? as u32
        + 1;
    let year = digits(&date[5..]).filter(|year| (1900..=2200).contains(year))?;
    let clock = match time.split_once(':') {
        Some((hour, minute)) if hour.len() == 2 && minute.len() == 2 => format!("{hour}{minute}"),
        None if time.len() == 4 => time.to_owned(),
        _ => return None,
    };
    let clock = digits(&clock)?;
    let day = NaiveDate::from_ymd_opt(year as i32, month, day)?;
    if clock == 2400 {
        return day
            .and_hms_opt(0, 0, 0)?
            .checked_add_signed(Duration::days(1));
    }
    day.and_hms_opt(clock / 100, clock % 100, 0)
}

/// A number in a range whose binary32 value is not lost to underflow.
fn bounded(scope: &str, key: &str, text: &str, low: f64, high: f64) -> R<f32> {
    if let Some(exact) = number(text).filter(|value| (low..=high).contains(value)) {
        let single: f32 = text.parse()?;
        if exact == 0.0 || single.is_normal() {
            return Ok(single);
        }
    }
    refuse(format!(
        "{scope} record {key}={text} is not a number from {low} to {high}"
    ))
}

/// The area value of a mesh setting, else the global one. The overridden global value must be
/// valid too: a value this route cannot read is refused wherever it stands.
fn mesh_setting<T>(found: &Scopes<'_>, key: &str, read: impl Fn(&str, &str) -> R<T>) -> R<T> {
    let area = found.area.get(key).map(|text| read("2D area plan", text));
    let global = found.global.get(key).map(|text| read("plan", text));
    let (area, global) = (area.transpose()?, global.transpose()?);
    match area.or(global) {
        Some(value) => Ok(value),
        None => refuse(format!("missing plan record {key}=")),
    }
}

struct Scopes<'a> {
    global: Cards<'a>,
    area: Cards<'a>,
    name: Option<&'a str>,
    variables: Vec<&'a str>,
    core_lines: Vec<usize>,
    global_cores: Option<&'a str>,
}

fn scopes<'a>(records: &[Record<'a>]) -> R<Scopes<'a>> {
    let mut found = Scopes {
        global: Cards::default(),
        area: Cards::default(),
        name: None,
        variables: Vec::new(),
        core_lines: Vec::new(),
        global_cores: None,
    };
    let mut bare: Vec<&str> = Vec::new();
    for record in records {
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
                    "{} plan record {text:?} on line {}",
                    if known { "duplicate" } else { "unknown" },
                    record.line + 1
                ));
            }
            bare.push(text);
            continue;
        };
        match key {
            // An empty time series row belongs to the switch that is off.
            "Computation Time Step TS" => {
                check("plan", key, value, List(",0"))?;
                continue;
            }
            "HDF Additional Output Variable" => {
                let value = value.trim();
                if !OUTPUT_VARIABLES.contains(&value) || found.variables.contains(&value) {
                    return refuse(format!("plan record {key}={value} is not supported"));
                }
                found.variables.push(value);
                continue;
            }
            "UNET D2 Name" => {
                if found.name.is_some() {
                    return refuse("the plan names more than one 2D flow area".to_owned());
                }
                found.name = Some(value.trim());
                continue;
            }
            "UNET D2 Coriolis" if found.name.is_none() => {
                check("plan", key, value, Number(0.0))?;
                found.global.insert("plan", key, value, record.line)?;
                continue;
            }
            "UNET D2 Cores" | "UNET D1 Cores" => found.core_lines.push(record.line),
            _ => {}
        }
        if key.starts_with("UNET D2 ") {
            let (scope, cards) = if found.name.is_some() {
                ("2D area plan", &mut found.area)
            } else {
                ("plan", &mut found.global)
            };
            let Some(rule) = rule(MESH, key) else {
                return refuse(format!(
                    "unknown {scope} record {key}= on line {}",
                    record.line + 1
                ));
            };
            check(scope, key, value, rule)?;
            // HEC-RAS writes the global mesh core card twice. Both must say the same.
            if key == "UNET D2 Cores" && found.name.is_none() {
                match found.global_cores {
                    Some(first) if first != value.trim() => {
                        return refuse(format!(
                            "plan records {key}={first} and {key}={} disagree",
                            value.trim()
                        ));
                    }
                    Some(_) => continue,
                    None => found.global_cores = Some(value.trim()),
                }
            }
            cards.insert(scope, key, value, record.line)?;
            continue;
        }
        let Some(rule) = rule(REQUIRED, key).or_else(|| rule(OPTIONAL, key)) else {
            return refuse(format!(
                "unknown plan record {key}= on line {}",
                record.line + 1
            ));
        };
        check("plan", key, value, rule)?;
        found.global.insert("plan", key, value, record.line)?;
    }
    for (key, _) in REQUIRED {
        found.global.need("plan", key)?;
    }
    if !bare.contains(&"Subcritical Flow") {
        return refuse("the plan has no Subcritical Flow record".to_owned());
    }
    Ok(found)
}

pub(super) fn parse(doc: &Document) -> R<Plan> {
    let records = records(doc, "BEGIN DESCRIPTION:", "END DESCRIPTION:")?;
    let found = scopes(&records)?;
    let plan = &found.global;
    let need = |key: &str| plan.need("plan", key);
    let Some(area) = found.name else {
        return refuse("the plan has no UNET D2 Name record".to_owned());
    };
    // An area setting overrides the global one. Neither may be left to a hidden default.
    let mesh = |key: &str| -> R<&str> {
        match found.area.get(key).or_else(|| plan.get(key)) {
            Some(value) => Ok(value),
            None => refuse(format!("missing plan record {key}=")),
        }
    };
    for (key, rule) in MESH {
        if !matches!(rule, Dormant) {
            mesh(key)?;
        }
    }
    need("UNET D2 Coriolis")?;

    let dates = need("Simulation Date")?;
    let window: Vec<&str> = dates.split(',').map(str::trim).collect();
    let (start, end) = match window.as_slice() {
        [a, b, c, d] => (moment(a, b), moment(c, d)),
        _ => (None, None),
    };
    let (Some(start), Some(end)) = (start, end) else {
        return refuse(format!(
            "plan record Simulation Date={dates} is not DDMMMYYYY,HHMM,DDMMMYYYY,HHMM"
        ));
    };
    let duration = (end - start).num_seconds();
    if duration <= 0 {
        return refuse(format!(
            "plan record Simulation Date={dates} ends at or before its start"
        ));
    }
    // Boundary times are binary32 seconds before they are divided into days.
    if duration > 1 << 24 {
        return refuse(format!(
            "plan record Simulation Date={dates} spans more than 194 days"
        ));
    }

    let compute = interval(
        "plan",
        "Computation Interval",
        need("Computation Interval")?,
    )?;
    let mut labels = [""; 3];
    for (slot, key) in labels.iter_mut().zip([
        "Output Interval",
        "Instantaneous Interval",
        "Mapping Interval",
    ]) {
        let (label, seconds) = interval("plan", key, need(key)?)?;
        if seconds % compute.1 != 0 || duration % seconds != 0 {
            return refuse(format!(
                "plan record {key}={label} must be a multiple of the computation interval and \
                 divide the simulation window"
            ));
        }
        *slot = label;
    }
    if duration % compute.1 != 0 {
        return refuse(
            "the simulation window is not a whole number of computation intervals".to_owned(),
        );
    }

    let courant = match plan.get("Computation Time Step Use Courant") {
        None | Some("0") => None,
        Some("-1") => {
            let max = tolerance(
                "plan",
                "Computation Time Step Max Courant",
                need("Computation Time Step Max Courant")?,
                100.0,
            )?;
            let min = tolerance(
                "plan",
                "Computation Time Step Min Courant",
                need("Computation Time Step Min Courant")?,
                100.0,
            )?;
            if min >= max {
                return refuse(format!(
                    "plan minimum Courant number {min} is not below the maximum {max}"
                ));
            }
            let bounded = |key: &str, low, high| -> R<i32> {
                let key = format!("Computation Time Step {key}");
                whole("plan", &key, need(&key)?, low, high)
            };
            Some(Courant {
                max,
                min,
                count_to_double: bounded("Count To Double", 1, 100)?,
                max_doubling: bounded("Max Doubling", 0, 10)?,
                max_halving: bounded("Max Halving", 0, 10)?,
            })
        }
        Some(other) => {
            return refuse(format!(
                "plan record Computation Time Step Use Courant={other} is not supported"
            ));
        }
    };

    let count = |key: &str, low, high| whole("plan", key, need(key)?, low, high);
    let d1d2 = |key: &str| tolerance("plan", key, need(key)?, 1.0e6);
    let bounded = |key: &str, low: f64, high: f64| {
        mesh_setting(&found, key, |scope, text| {
            bounded(scope, key, text, low, high)
        })
    };
    let mesh_tolerance =
        |key: &str| mesh_setting(&found, key, |scope, text| tolerance(scope, key, text, 10.0));
    let warmup_hours = mesh_setting(&found, "UNET D2 TotalICTime", |scope, text| match text {
        "" => Ok(0.0),
        _ => super::plan::bounded(scope, "UNET D2 TotalICTime", text, 0.0, 10_000.0),
    })?;
    // Every mesh core card must agree, so no reader can pick a different one.
    let global_cores = plan.get("UNET D2 Cores");
    let area_cores = found.area.get("UNET D2 Cores");
    if let (Some(global), Some(area)) = (global_cores, area_cores)
        && global != area
    {
        return refuse(format!(
            "plan records UNET D2 Cores={global} and UNET D2 Cores={area} disagree"
        ));
    }
    let cores = |key: &str, text: &str| whole("plan", key, text, 0, 1024);

    Ok(Plan {
        title: title("plan title", need("Plan Title")?, 80)?,
        short_id: title("plan short identifier", need("Short Identifier")?, 64)?,
        version: need("Program Version")?.to_owned(),
        geometry: need("Geom File")?.to_owned(),
        flow: need("Flow File")?.to_owned(),
        start,
        end,
        compute: compute.0,
        output: labels[0],
        instantaneous: labels[1],
        mapping: labels[2],
        courant,
        theta: field(plan, "UNET Theta", 0.5, 1.0)?,
        theta_warmup: field(plan, "UNET Theta Warmup", 0.5, 1.0)?,
        z_tol: field(plan, "UNET ZTol", 1.0e-6, 10.0)?,
        zsa_tol: field(plan, "UNET ZSATol", 1.0e-6, 10.0)?,
        max_iterations: count("UNET MxIter", 1, 100)?,
        warmup_steps: count("UNET MaxInSteps", 0, 100_000)?,
        warmup_step: field(plan, "UNET DtIC", 0.0, 100.0)?,
        max_slices: count("UNET MaxCRTS", 1, 1000)?,
        weir_stability: field(plan, "UNET WFStab", 1.0, 3.0)?,
        spillway_stability: field(plan, "UNET SFStab", 1.0, 3.0)?,
        dss_level: count("UNET DSS MLevel", 1, 10)?,
        abort: field(plan, "UNET DZMax Abort", 1.0, 100_000.0)?,
        froude_limit: field(plan, "UNET Froude Limit", 0.0, 1.0)?,
        froude_power: field(plan, "UNET Froude Power", 1.0, 128.0)?,
        d1d2: [
            d1d2("UNET D1D2 ZTol")?,
            d1d2("UNET D1D2 QTol")?,
            d1d2("UNET D1D2 MinQTol")?,
        ],
        area: area.to_owned(),
        d2_theta: bounded("UNET D2 Theta", 0.5, 1.0)?,
        d2_theta_warmup: bounded("UNET D2 Theta Warmup", 0.5, 1.0)?,
        d2_z_tol: mesh_tolerance("UNET D2 Z Tol")?,
        d2_volume_tol: mesh_tolerance("UNET D2 Volume Tol")?,
        d2_max_iterations: mesh_setting(&found, "UNET D2 Max Iterations", |scope, text| {
            whole(scope, "UNET D2 Max Iterations", text, 1, 100)
        })?,
        d2_warmup_hours: warmup_hours,
        d2_ramp_fraction: bounded("UNET D2 RampUpFraction", 0.0, 1.0)?,
        d1_cores: cores("UNET D1 Cores", need("UNET D1 Cores")?)?,
        d2_cores: cores("UNET D2 Cores", mesh("UNET D2 Cores")?)?,
        output_variables: found.variables.iter().map(|v| (*v).to_owned()).collect(),
        core_lines: found.core_lines,
    })
}

/// The core counts written to the plan HDF, and the count written to the staged core cards
/// when it differs from the authored text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Cores {
    pub(super) one_d: i32,
    pub(super) mesh: i32,
    pub(super) rewrite: Option<i32>,
}

impl Plan {
    /// Resolve the core cards for this release and host.
    ///
    /// HEC-RAS 7.0.2 writes the resolved count for an automatic card (0). HEC-RAS 6.6 keeps
    /// the 0. An explicit card is written as authored, so text and HDF always agree.
    pub(super) fn cores(&self, release: Release, requested: Option<u32>, host: u32) -> R<Cores> {
        let limit = match release {
            Release::V702 => host.min(i32::MAX as u32) as i32,
            // The only counts with a 6.6 witness are automatic and one.
            Release::V66 => 1,
        };
        if let Some(count) = requested {
            if count == 0 {
                return super::refuse_as(
                    "host.processors",
                    "a requested core count must be positive; leave it out for automatic cards",
                );
            }
            if count > limit as u32 {
                return super::refuse_as(
                    "host.processors",
                    match release {
                        Release::V702 => format!(
                            "--cores {count} is above the {host} processors of the target host; \
                             pass --host-processors for another host"
                        ),
                        Release::V66 => format!(
                            "--cores {count} is not supported for HEC-RAS 6.6; use --cores 1 or \
                             the automatic setting"
                        ),
                    },
                );
            }
            let count = count as i32;
            return Ok(Cores {
                one_d: count,
                mesh: count,
                rewrite: Some(count),
            });
        }
        let resolve = |key: &str, authored: i32| -> R<i32> {
            match authored {
                0 if release == Release::V702 => Ok(limit),
                0 => Ok(0),
                count if count > limit => super::refuse_as(
                    "host.processors",
                    format!(
                        "plan record {key}={count} is above the supported count {limit} for this \
                         target; pass --cores to set every core card"
                    ),
                ),
                count => Ok(count),
            }
        };
        Ok(Cores {
            one_d: resolve("UNET D1 Cores", self.d1_cores)?,
            mesh: resolve("UNET D2 Cores", self.d2_cores)?,
            rewrite: None,
        })
    }
}

/// The plan copy for the bundle. With a core override, every core card found by the parser is
/// rewritten whatever its spacing, and nothing else changes.
pub(super) fn staged(plan: &Plan, bytes: &[u8], rewrite: Option<i32>) -> R<Vec<u8>> {
    let Some(count) = rewrite else {
        return Ok(bytes.to_vec());
    };
    let mut out = Vec::with_capacity(bytes.len());
    let mut changed = 0;
    for (index, line) in bytes.split_inclusive(|b| *b == b'\n').enumerate() {
        let at = line.iter().position(|b| *b == b'=');
        match at {
            Some(at) if plan.core_lines.contains(&index) => {
                let body = line
                    .iter()
                    .rposition(|b| !matches!(b, b'\r' | b'\n'))
                    .map_or(0, |last| last + 1);
                out.extend_from_slice(&line[..=at]);
                out.extend_from_slice(format!(" {count} ").as_bytes());
                out.extend_from_slice(&line[body..]);
                changed += 1;
            }
            _ => out.extend_from_slice(line),
        }
    }
    if changed != plan.core_lines.len() {
        return refuse("could not rewrite every core card in the staged plan".to_owned());
    }
    // Read the copy back with the same parser: this is what the solver's user will see.
    let copy = parse(&Document::decode("staged plan", out.clone())?)?;
    if copy.d1_cores != count || copy.d2_cores != count {
        return refuse("the staged plan core cards do not hold the requested count".to_owned());
    }
    Ok(out)
}
