//! Unsteady flow text admission: inline flow hydrographs, normal-depth outlets and
//! stage-hydrograph outlets on 2D boundary lines.

use super::{
    Release, plan, refuse,
    text::{Cards, Document, Record, count, fixed_rows, positive_f32, records},
};
use crate::R;

#[derive(Debug)]
pub(super) struct Flow {
    pub(super) title: String,
    pub(super) version: String,
    pub(super) boundaries: Vec<Boundary>,
}

#[derive(Debug)]
pub(super) struct Boundary {
    pub(super) line: String,
    pub(super) forcing: Forcing,
}

#[derive(Debug)]
pub(super) enum Forcing {
    Flow {
        slope: f32,
        rows: Vec<f32>,
    },
    Stage {
        use_initial_stage: bool,
        rows: Vec<f32>,
    },
    NormalDepth {
        slope: f32,
    },
}

impl Flow {
    /// Lines the boundary sidecar counts under `Hydrograph Data`, without the synthetic reach.
    pub(super) fn hydrographs(&self) -> usize {
        self.boundaries
            .iter()
            .filter(|b| !matches!(b.forcing, Forcing::NormalDepth { .. }))
            .count()
    }
}

/// Records outside the boundary blocks: `(key, supported values)`. `None` marks a parameter of
/// a feature whose switch is off.
const GLOBAL: &[(&str, Option<&[&str]>)] = &[
    ("Flow Title", None),
    ("Program Version", Some(super::TEXT_VERSIONS)),
    ("Use Restart", Some(&["0"])),
    ("Precipitation Mode", Some(&["Disable"])),
    ("Wind Mode", Some(&["Disable", "No Wind Forces"])),
    ("Air Density Mode", Some(&["Specified"])),
    ("Wave Mode", Some(&["Disable", "No Wave Forcing"])),
    ("Met BC=Precipitation|Mode", Some(&["None"])),
    ("Met BC=Precipitation|Expanded View", None),
    ("Met BC=Evapotranspiration|Mode", Some(&["Disable", "None"])),
    ("Met BC=Evapotranspiration|Expanded View", None),
    ("Met BC=Wind Speed|Expanded View", None),
    ("Met BC=Wind Direction|Expanded View", None),
    ("Met BC=Wind Velocity X|Expanded View", None),
    ("Met BC=Wind Velocity Y|Expanded View", None),
    ("Met BC=Air Density|Mode", Some(&["Constant"])),
    ("Met BC=Air Density|Expanded View", None),
    ("Met BC=Air Temperature|Expanded View", None),
    ("Met BC=Humidity|Expanded View", None),
    ("Met BC=Air Pressure|Mode", Some(&["Constant"])),
    ("Met BC=Air Pressure|Expanded View", None),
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

/// Records of one boundary block. The hydrograph rows are read separately.
const BLOCK: &[(&str, Option<&[&str]>)] = &[
    ("Interval", None),
    ("Flow Hydrograph", None),
    ("Flow Hydrograph Slope", None),
    ("Stage Hydrograph", None),
    ("Stage Hydrograph TW Check", Some(&["0"])),
    ("Stage Hydrograph Use Initial Stage", Some(&["-1", "0"])),
    ("Friction Slope", None),
    ("DSS Path", Some(&[""])),
    ("Use DSS", Some(&["False"])),
    ("Use Fixed Start Time", Some(&["False"])),
    ("Fixed Start Date/Time", Some(&[","])),
    ("Is Critical Boundary", Some(&["False"])),
    ("Critical Boundary Flow", Some(&[""])),
];

fn admit(
    scope: &str,
    table: &[(&str, Option<&[&str]>)],
    key: &str,
    value: &str,
    line: usize,
) -> R<()> {
    let value = value.trim();
    match table.iter().find(|(name, _)| *name == key) {
        None => refuse(format!(
            "unknown {scope} record {key}= on line {}",
            line + 1
        )),
        Some((_, Some(allowed))) if !allowed.contains(&value) => refuse(format!(
            "{scope} record {key}={value} on line {} is not supported",
            line + 1
        )),
        Some(_) if value.len() > 256 => refuse(format!(
            "{scope} record {key}= on line {} is too long",
            line + 1
        )),
        Some(_) => Ok(()),
    }
}

/// `River,Reach,RS,DSRS,Connection,2D Area,Pump Station,BC Line[,...]`
fn location<'a>(value: &'a str, area: &str, line: usize) -> R<&'a str> {
    let fields: Vec<&str> = value.split(',').map(str::trim).collect();
    let name = fields.get(7).copied().unwrap_or_default();
    let other = fields
        .iter()
        .enumerate()
        .any(|(at, field)| !matches!(at, 5 | 7) && !field.is_empty());
    if fields.len() > 10 || other || name.is_empty() || fields.get(5) != Some(&area) {
        return refuse(format!(
            "flow boundary on line {} is not a boundary line of the 2D flow area {area}",
            line + 1
        ));
    }
    Ok(name)
}

/// Hours with up to three decimals.
pub(super) fn hours(seconds: i64) -> String {
    let text = format!("{:.3}", seconds as f64 / 3600.);
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// Ordinates of one series: ten eight-character fields to a row.
fn series(
    key: &str,
    header: Record<'_>,
    rows: &[Record<'_>],
    at: &mut usize,
    allow_negative: bool,
) -> R<Vec<f32>> {
    let scope = format!("flow record {key}");
    let value = header.card().map_or("", |(_, value)| value).trim();
    let count = count("flow record", key, value)?;
    let first = *at;
    fixed_rows(&scope, rows, at, count, 8, 10, false)?
        .into_iter()
        .enumerate()
        .map(|(index, exact)| {
            let single = exact as f32;
            let line = rows[first + index / 10].line + 1;
            // A plain decimal has no exponent, so a binary32 underflow cannot reach here.
            if (!allow_negative && (exact < 0.0 || exact.is_sign_negative()))
                || !single.is_finite()
                || (exact != 0.0 && !single.is_normal())
            {
                return refuse(format!(
                    "{scope} line {line}: ordinate {exact} is out of range"
                ));
            }
            Ok(single)
        })
        .collect()
}

fn block(
    release: Release,
    cards: &Cards<'_>,
    name: &str,
    values: Option<(&'static str, Vec<f32>)>,
    plan: &plan::Plan,
) -> R<Forcing> {
    let scope = format!("boundary {name}");
    let has = |key: &str| cards.raw(key).is_some();
    let Some((kind, values)) = values else {
        for key in cards.keys() {
            if key != "Friction Slope" {
                return refuse(format!(
                    "{scope}: record {key}= does not belong to a normal-depth outlet"
                ));
            }
        }
        // `slope` or `slope,0`: the second field selects a different energy-slope rule.
        let text = cards.need(&scope, "Friction Slope")?;
        let slope = text
            .split_once(',')
            .map_or(Some(text), |(slope, rule)| {
                (rule.trim() == "0").then_some(slope.trim())
            })
            .and_then(positive_f32)
            .filter(|slope| *slope < 1.0);
        return match slope {
            Some(slope) => Ok(Forcing::NormalDepth { slope }),
            None => refuse(format!(
                "{scope}: Friction Slope={text} is not a slope between 0 and 1"
            )),
        };
    };
    if has("Friction Slope") {
        return refuse(format!("{scope}: Friction Slope= is combined with {kind}="));
    }
    let (_, step) = plan::interval(&scope, "Interval", cards.need(&scope, "Interval")?)?;
    if step < 60 {
        return refuse(format!("{scope}: Interval= is below one minute"));
    }
    cards.need(&scope, "Use DSS")?;
    let duration = (plan.end - plan.start).num_seconds();
    if duration % step != 0 || values.len() as i64 != duration / step + 1 {
        return refuse(format!(
            "{scope}: {kind}={} ordinates do not cover the simulation window exactly: at \
             Interval={} they span {} hours, the window is {} hours",
            values.len(),
            cards.need(&scope, "Interval")?,
            hours((values.len() as i64 - 1) * step),
            hours(duration)
        ));
    }
    let rows = values
        .iter()
        .enumerate()
        .flat_map(|(at, value)| [(at as i64 * step) as f32 / 86_400.0, *value])
        .collect();
    if kind == "Flow Hydrograph" {
        // The tailwater switch is a card of the flow hydrograph editor as well.
        let key = "Stage Hydrograph Use Initial Stage";
        if has(key) {
            return refuse(format!(
                "{scope}: record {key}= does not belong to a flow hydrograph"
            ));
        }
        let text = cards.need(&scope, "Flow Hydrograph Slope")?;
        return match positive_f32(text).filter(|slope| *slope < 1.0) {
            Some(slope) => Ok(Forcing::Flow { slope, rows }),
            None => refuse(format!(
                "{scope}: Flow Hydrograph Slope={text} is not a slope between 0 and 1"
            )),
        };
    }
    if has("Flow Hydrograph Slope") {
        return refuse(format!(
            "{scope}: record Flow Hydrograph Slope= does not belong to a stage hydrograph"
        ));
    }
    // Only a constant stage has a 7.0.2 capture. Its level is not limited: a coastal outlet can
    // lie below the vertical datum, and native HEC-RAS states no lower bound.
    let varies = values.iter().any(|value| *value != values[0]);
    if release == Release::V702 && varies {
        return refuse(format!(
            "{scope}: a varying Stage Hydrograph= has no HEC-RAS 7.0.2 evidence; only a constant \
             stage is supported"
        ));
    }
    let use_initial_stage = match cards.get("Stage Hydrograph Use Initial Stage") {
        None | Some("-1") => true,
        // Native 6.6 writes False. No 7.0.2 capture shows what an explicit 0 becomes.
        Some(_) if release == Release::V66 => false,
        Some(value) => {
            return refuse(format!(
                "{scope}: Stage Hydrograph Use Initial Stage={value} has no HEC-RAS 7.0.2 evidence"
            ));
        }
    };
    Ok(Forcing::Stage {
        use_initial_stage,
        rows,
    })
}

pub(super) fn parse(doc: &Document, plan: &plan::Plan, release: Release) -> R<Flow> {
    let rows = records(doc, "BEGIN DESCRIPTION:", "END DESCRIPTION:")?;
    let mut global = Cards::default();
    let mut boundaries: Vec<Boundary> = Vec::new();
    let mut at = 0;
    while at < rows.len() {
        let row = rows[at];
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
        if key == "Boundary Location" {
            let name = location(value, &plan.area, row.line)?;
            if boundaries.iter().any(|b| b.line == name) {
                return refuse(format!("boundary {name} is defined more than once"));
            }
            let scope = format!("boundary {name}");
            let mut cards = Cards::default();
            let mut values = None;
            while let Some(row) = rows.get(at).copied() {
                let Some((key, value)) = row.card() else {
                    break;
                };
                if !BLOCK.iter().any(|(name, _)| *name == key) {
                    break;
                }
                admit(&scope, BLOCK, key, value, row.line)?;
                cards.insert(&scope, key, value, row.line)?;
                at += 1;
                let kind = match key {
                    "Flow Hydrograph" => "Flow Hydrograph",
                    "Stage Hydrograph" => "Stage Hydrograph",
                    _ => continue,
                };
                if values.is_some() {
                    return refuse(format!("{scope} has both a flow and a stage hydrograph"));
                }
                values = Some((
                    kind,
                    series(kind, row, &rows, &mut at, kind == "Stage Hydrograph")?,
                ));
            }
            boundaries.push(Boundary {
                line: name.to_owned(),
                forcing: block(release, &cards, name, values, plan)?,
            });
            continue;
        }
        let (key, value) = if key == "Met BC" {
            let Some((name, value)) = value.split_once('=') else {
                return refuse(format!(
                    "unknown flow record {} on line {}",
                    row.text.trim(),
                    row.line + 1
                ));
            };
            (format!("Met BC={}", name.trim()), value)
        } else {
            (key.to_owned(), value)
        };
        admit("flow", GLOBAL, &key, value, row.line)?;
        global.insert("flow", &key, value, row.line)?;
    }
    for key in ["Use Restart", "Precipitation Mode"] {
        global.need("flow", key)?;
    }

    let of = |test: fn(&Forcing) -> bool| boundaries.iter().filter(|b| test(&b.forcing)).count();
    let inflows = of(|f| matches!(f, Forcing::Flow { .. }));
    let stages = of(|f| matches!(f, Forcing::Stage { .. }));
    let depths = of(|f| matches!(f, Forcing::NormalDepth { .. }));
    if inflows == 0 || stages + depths == 0 {
        return refuse(
            "the flow file needs at least one flow hydrograph and one normal-depth or stage outlet",
        );
    }
    // Native evidence covers one stage outlet, without a normal-depth outlet beside it.
    if stages > 1 || (stages == 1 && depths > 0) {
        return refuse("a stage-hydrograph outlet is supported only as the single outlet");
    }
    let text = global.need("flow", "Flow Title")?;
    let title = plan::title("flow title", text, 80)?;
    Ok(Flow {
        title,
        version: global.need("flow", "Program Version")?.to_owned(),
        boundaries,
    })
}
