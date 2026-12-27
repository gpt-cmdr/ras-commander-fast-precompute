//! Plan and root metadata for the same-area p01 pre-solve profiles.

use crate::{
    Encoder, R,
    geometry_source::FAST_PREPROCESS_PRODUCER,
    group, invalid, parse_dates,
    same_area::{self, Profile, Release},
    source::ProjectSources,
    value,
};
use serde_json::{Value, json};
use std::{fs, path::Path};

/// Plan-text keys of the 2D turbulence block, in plan-file order.
const FORMULATION_KEY: &str = "UNET D2 Turbulence Formulation";
const EDDY_KEYS: [&str; 3] = [
    "UNET D2 Eddy Viscosity",
    "UNET D2 Transverse Eddy Viscosity",
    "UNET D2 Smagorinsky Mixing",
];
/// How a recorded turbulence block is classified in the build receipt.
const TURBULENCE_CLASS: &str = "ignored: DW + formulation None";
/// Where the classification is documented, as written to the build receipt.
const TURBULENCE_EVIDENCE: &str =
    "docs/known-gaps.md#eddy-viscosity-and-turbulence-in-same-area-diffusion-wave-plans";
/// The plan HDF attributes that the solver reads for turbulence. Under diffusion wave with
/// formulation `None` they are always written as `None` and `0.0`, whatever the plan text holds.
const MIXING_ATTRIBUTES: [&str; 3] = [
    "2D Longitudinal Mixing Coefficient",
    "2D Smagorinsky Mixing Coefficient",
    "2D Transverse Mixing Coefficient",
];
const TURBULENCE_ATTRIBUTE: &str = "2D Turbulence Formulation";

fn filename(path: &Path) -> R<&str> {
    path.file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| invalid("invalid filename").into())
}

fn number(plan: &str, key: &str) -> R<f32> {
    let result: f32 = value(plan, key)?.parse()?;
    if !result.is_finite() {
        return Err(invalid(&format!("nonfinite plan value for {key}")).into());
    }
    Ok(result)
}

fn flag(plan: &str, key: &str) -> R<&'static str> {
    match value(plan, key)? {
        "0" => Ok("False"),
        "1" | "-1" => Ok("True"),
        _ => Err(invalid(&format!("invalid plan flag for {key}")).into()),
    }
}

fn cores(plan: &str, key: &str) -> R<i32> {
    match value(plan, key)?.parse()? {
        // The qualified WA2 7.0.1 capture resolved automatic selection to eight.
        0 => Ok(8),
        count if count > 0 => Ok(count),
        _ => Err(invalid(&format!("invalid core count for {key}")).into()),
    }
}

/// Split the plan into global defaults and the single area's settings.
///
/// Plan text written by 6.x carries `UNET D2 Name=` blocks. Older text (5.x) holds one set of
/// 2D settings with no area name, which applies to the single authored area.
fn area_settings<'a>(plan: &'a str, authored: &'a str) -> R<(&'a str, &'a str, &'a str)> {
    let Some((defaults, area)) = plan.split_once("\nUNET D2 Name=") else {
        if plan.contains("UNET D2 Name=") {
            return Err(invalid("unsupported 2D plan area layout").into());
        }
        return Ok((authored, plan, plan));
    };
    let (name, settings) = area
        .split_once('\n')
        .ok_or_else(|| invalid("missing 2D plan area parameters"))?;
    let name = name.trim();
    if name != authored || settings.contains("\nUNET D2 Name=") {
        return Err(invalid("expected one plan area matching the authored geometry area").into());
    }
    Ok((name, defaults, settings))
}

/// First value of `key` in plan text, trimmed, or `None` when the key does not occur.
fn find<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines()
        .filter_map(|line| line.split_once('='))
        .find_map(|(name, item)| (name.trim() == key).then_some(item.trim()))
}

/// Admit or refuse the 2D equation set and turbulence block of one area's plan text.
///
/// The compiler targets the diffusion wave solver, which does not read the plan-text eddy
/// viscosity values: the solver takes the plan HDF attributes, and for formulation `None` those
/// are `None` and `0.0` whatever the text holds. A value is *set* when its key occurs with a
/// non-empty value. Rules:
///
/// - `UNET D2 Equation` other than `0` is refused.
/// - Formulation key absent and no eddy value set (the 5.x text form): admitted, nothing recorded.
/// - Formulation `None` with all three eddy values set and numeric: admitted, and the raw text
///   values are returned for the receipt. They are never folded into any numeric attribute.
/// - Any other formulation is refused, naming the key and value.
/// - Any other combination (some keys set, some not, or a value that does not parse) is a partial
///   block and is refused.
fn turbulence_block(settings: &str) -> R<Option<Value>> {
    let equation = find(settings, "UNET D2 Equation")
        .ok_or_else(|| invalid("plan equation: UNET D2 Equation is missing"))?;
    if equation != "0" {
        return Err(invalid(&format!(
            "plan equation: UNET D2 Equation={equation} is not the diffusion wave equation set (0)"
        ))
        .into());
    }
    let formulation = find(settings, FORMULATION_KEY);
    let eddy: Vec<(&str, &str)> = EDDY_KEYS
        .into_iter()
        .map(|key| (key, find(settings, key).unwrap_or("")))
        .collect();
    let set = eddy.iter().filter(|(_, text)| !text.is_empty()).count();
    let partial = |detail: &str| -> R<Option<Value>> {
        Err(invalid(&format!(
            "plan turbulence block: {detail}; admitted forms are no formulation key with no eddy              values, or {FORMULATION_KEY}=None with all three eddy values"
        ))
        .into())
    };
    match formulation {
        None if set == 0 => Ok(None),
        None => partial(&format!(
            "{} is set without {FORMULATION_KEY}",
            eddy.iter()
                .filter(|(_, text)| !text.is_empty())
                .map(|(key, text)| format!("{key}={text}"))
                .collect::<Vec<_>>()
                .join(", ")
        )),
        Some("None") => {
            if let Some((key, _)) = eddy.iter().find(|(_, text)| text.is_empty()) {
                return partial(&format!(
                    "{FORMULATION_KEY}=None without a value for {key} ({set} of 3 eddy values set)"
                ));
            }
            for (key, text) in &eddy {
                match text.parse::<f32>() {
                    Ok(number) if number.is_finite() && number >= 0.0 => {}
                    _ => {
                        return partial(&format!(
                            "{key}={text} is not a finite non-negative number"
                        ));
                    }
                }
            }
            // Raw plan text only; the solver inputs are fixed separately (see `MIXING_ATTRIBUTES`).
            let mut plan_text = serde_json::Map::new();
            plan_text.insert(FORMULATION_KEY.into(), json!("None"));
            for (key, text) in &eddy {
                plan_text.insert((*key).into(), json!(text));
            }
            Ok(Some(json!({
                "classification": TURBULENCE_CLASS,
                "evidence_note": TURBULENCE_EVIDENCE,
                "plan_text": plan_text,
                "hdf_attributes": {
                    TURBULENCE_ATTRIBUTE: "None",
                    MIXING_ATTRIBUTES[0]: 0.0,
                    MIXING_ATTRIBUTES[1]: 0.0,
                    MIXING_ATTRIBUTES[2]: 0.0,
                },
            })))
        }
        Some(other) => Err(invalid(&format!(
            "plan turbulence formulation: {FORMULATION_KEY}={other} is not admitted for the              diffusion wave plan (only None)"
        ))
        .into()),
    }
}

fn plan_parameters(
    enc: &mut Encoder<'_>,
    plan: &str,
    authored: &str,
    release: Release,
) -> R<(Vec<Value>, Option<Value>)> {
    let (area, defaults, settings) = area_settings(plan, authored)?;
    let turbulence = turbulence_block(settings)?;
    if value(defaults, "Unsteady Bridges Friction Slope Method")? != "1"
        || value(defaults, "Unsteady Friction Slope Method")? != "2"
    {
        return Err(invalid("unsupported friction method").into());
    }

    let mut attrs = Vec::new();
    for (name, key) in [
        ("1D Maximum Iterations", "UNET MxIter"),
        (
            "1D Maximum Iterations Without Improvement",
            "UNET Max Iter WO Improvement",
        ),
        ("1D-2D Maximum Iterations", "UNET D1D2 MaxIter"),
        ("1D-2D Maximum Number of Time Slices", "UNET MaxCRTS"),
        ("1D-2D Number of Warmup Steps", "UNET MaxInSteps"),
        ("HDF Compression", "HDF Compression"),
        ("HDF Fixed Rows", "HDF Fixed Rows"),
        ("HDF Spatial Parts", "HDF Spatial Parts"),
        ("HDF Use Max Rows", "HDF Use Max Rows"),
    ] {
        attrs.push(enc.i32s(name, &[value(plan, key)?.parse()?], false)?);
    }
    for (name, key) in [
        (
            "1D Maximum Water Surface Error To Abort",
            "UNET DZMax Abort",
        ),
        ("1D Partial Inertia Limit", "UNET Froude Limit"),
        ("1D Partial Inertia Power", "UNET Froude Power"),
        ("1D Storage Area Elevation Tolerance", "UNET ZSATol"),
        ("1D Theta", "UNET Theta"),
        ("1D Theta Warmup", "UNET Theta Warmup"),
        ("1D Water Surface Elevation Tolerance", "UNET ZTol"),
        ("1D-2D Flow Tolerance", "UNET D1D2 QTol"),
        ("1D-2D Gate Flow Submergence Decay Exponent", "UNET SFX"),
        ("1D-2D IS Stablity Factor", "UNET SFStab"),
        ("1D-2D LS Stablity Factor", "UNET WFStab"),
        ("1D-2D Minimum Flow Tolerance", "UNET D1D2 MinQTol"),
        ("1D-2D Minimum Time Step for Slicing(hours)", "UNET DtMin"),
        ("1D-2D Warmup Time Step (hours)", "UNET DtIC"),
        ("1D-2D Water Surface Tolerance", "UNET D1D2 ZTol"),
        ("1D-2D Weir Flow Submergence Decay Exponent", "UNET WFX"),
        ("HDF Chunk Size", "HDF Chunk Size"),
    ] {
        // The 7.0.1 handoff records the partial-inertia limit and power; the 7.0.2 handoff
        // of the diffusion-wave plan carries neither.
        if release == Release::V702 && name.starts_with("1D Partial Inertia") {
            continue;
        }
        attrs.push(enc.f32s(name, &[number(plan, key)?], None)?);
    }
    let flow_tolerance = if value(defaults, "UNET QTol")?.is_empty() {
        // HEC-RAS writes a negative quiet NaN for automatic tolerance.
        f32::from_bits(0xffc00000)
    } else {
        number(defaults, "UNET QTol")?
    };
    attrs.extend([
        enc.f32s("1D Flow Tolerance", &[flow_tolerance], None)?,
        enc.i32s("1D Cores", &[cores(defaults, "UNET D1 Cores")?], false)?,
        enc.i32s(
            "2D Cores (per mesh)",
            &[cores(defaults, "UNET D2 Cores")?],
            true,
        )?,
        enc.i32s("Reproducibility Mode", &[0], false)?,
        enc.f32s("Gravity", &[32.17405], None)?,
        enc.data(
            "2D Advanced Convergence",
            Some(vec![1]),
            "0300100000000100000000000800",
            1,
            &[0],
        )?,
        enc.string("2D Names", &[area], true)?,
        enc.string("2D Equation Set", &["Diffusion Wave"], true)?,
        enc.string("2D Matrix Solver", &["PARDISO"], true)?,
        enc.string(TURBULENCE_ATTRIBUTE, &["None"], true)?,
        enc.string(
            "2D Boundary Condition Volume Check",
            &[flag(settings, "UNET D2 BCVolumeCheck")?],
            true,
        )?,
    ]);
    for (name, key) in [
        ("2D Coriolis", "UNET D2 Coriolis"),
        ("HDF Flush Buffer", "HDF Flush"),
        ("HDF Write Time Slices", "HDF Write Time Slices"),
        ("HDF Write Warmup", "HDF Write Warmup"),
        ("Pardiso Solver", "UNET Pardiso"),
    ] {
        attrs.push(enc.string(name, &[flag(plan, key)?], false)?);
    }
    for (name, text) in [
        ("1D Methodology", "Finite Difference"),
        ("2D Only", "True"),
        ("Friction Slope Average Method (BR)", "Average Conveyance"),
        (
            "Friction Slope Average Method (XS)",
            "Average Friction Slope",
        ),
    ] {
        attrs.push(enc.string(name, &[text], false)?);
    }
    for (name, key) in [
        ("2D Maximum Iterations", "UNET D2 Max Iterations"),
        ("2D Number of Time Slices", "UNET D2 TimeSlices"),
    ] {
        attrs.push(enc.i32s(name, &[value(settings, key)?.parse()?], true)?);
    }
    for (name, key) in [
        (
            "2D Boundary Condition Ramp Up Fraction",
            "UNET D2 RampUpFraction",
        ),
        ("2D Theta", "UNET D2 Theta"),
        ("2D Theta Warmup", "UNET D2 Theta Warmup"),
        ("2D Volume Tolerance", "UNET D2 Volume Tol"),
        ("2D Water Surface Tolerance", "UNET D2 Z Tol"),
    ] {
        attrs.push(enc.f32s(name, &[number(settings, key)?], Some(vec![1]))?);
    }
    for (name, key, default) in [
        (
            "2D Initial Conditions Ramp Up Time (hrs)",
            "UNET D2 TotalICTime",
            0.0,
        ),
        ("2D Latitude for Coriolis", "UNET D2 Latitude", f32::MAX),
    ] {
        let value = if value(settings, key)?.is_empty() {
            default
        } else {
            number(settings, key)?
        };
        attrs.push(enc.f32s(name, &[value], Some(vec![1]))?);
    }
    // Constant 0.0 for the mixing coefficients, never the plan text (see `turbulence_block`).
    for name in MIXING_ATTRIBUTES.into_iter().chain([
        "2D WS Max Tolerance",
        "2D WS RMS Tolerance",
        "2D WS Stalling Tolerance",
    ]) {
        attrs.push(enc.f32s(name, &[0.0], Some(vec![1]))?);
    }
    Ok((attrs, turbulence))
}

pub(crate) fn append(
    enc: &mut Encoder<'_>,
    schema: &mut Value,
    sources: &ProjectSources,
    profile: &Profile,
) -> R<Option<Value>> {
    if !sources.english
        || sources.sediment_active
        || sources.plan_number != "01"
        || sources.geometry_number != "01"
        || filename(&sources.project)? != profile.project_file
        || filename(&sources.unsteady)? != profile.unsteady_file
    {
        return Err(invalid(&format!(
            "expected the {} p01/g01/u01 plan profile",
            profile.name
        ))
        .into());
    }
    let project = fs::read_to_string(&sources.project)?;
    let plan = fs::read_to_string(&sources.plan)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let flow = fs::read_to_string(&sources.unsteady)?;
    let authored_area = same_area::area_name(&geometry, profile)?;
    let (start, end) = parse_dates(&plan)?;
    if start >= end {
        return Err(invalid("invalid simulation window").into());
    }
    let start = start.format("%d%b%Y %H:%M:%S").to_string();
    let end = end.format("%d%b%Y %H:%M:%S").to_string();
    let window = format!("{start} to {end}");
    let title = value(&plan, "Plan Title")?;
    let information = [
        ("Base Output Interval", value(&plan, "Output Interval")?),
        (
            "Computation Time Step Base",
            value(&plan, "Computation Interval")?,
        ),
        ("Flow Filename", filename(&sources.unsteady)?),
        ("Flow Title", value(&flow, "Flow Title")?),
        ("Geometry Filename", filename(&sources.geometry)?),
        ("Geometry Title", value(&geometry, "Geom Title")?),
        ("Plan Filename", filename(&sources.plan)?),
        ("Plan Name", title),
        ("Plan ShortID", value(&plan, "Short Identifier")?),
        ("Plan Title", title),
        (
            "Project Filename",
            sources
                .project
                .to_str()
                .ok_or_else(|| invalid("invalid project path"))?,
        ),
        ("Project Title", value(&project, "Proj Title")?),
        ("Simulation End Time", &end),
        ("Simulation Start Time", &start),
        ("Time Window", &window),
    ]
    .into_iter()
    .map(|(name, text)| enc.string(name, &[text], false))
    .collect::<R<Vec<_>>>()?;
    let (parameters, turbulence) = plan_parameters(enc, &plan, &authored_area, profile.release)?;
    let event = vec![
        enc.string("Completed Successfully", &["True"], false)?,
        // Processing time is provenance and excluded from input equivalence.
        enc.string("Date Processed", &["1/1/2000 12:00:00 AM"], false)?,
    ];
    let groups = schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing geometry groups"))?;
    let root = groups
        .iter_mut()
        .find(|item| item["name"] == "/")
        .ok_or_else(|| invalid("missing HDF root group"))?;
    let kept = carrier_root_attrs(profile.release, root)?;
    let mut root_attrs = vec![
        enc.string("File Type", &["HEC-RAS Results"], false)?,
        enc.string("File Version", &[profile.release.banner()], false)?,
        enc.string("Units System", &["US Customary"], false)?,
    ];
    root_attrs.extend(kept);
    *root = group("/", root_attrs);
    groups.extend([
        group("/Event Conditions", event),
        group("/Plan Data", vec![]),
        group("/Plan Data/Plan Information", information),
        group("/Plan Data/Plan Parameters", parameters),
    ]);
    Ok(turbulence)
}

/// Attributes of the carrier's root group that the plan keeps. The 6.6 and 7.0.2
/// handoffs keep the projection, and 6.6 also keeps the fast-preprocess producer
/// marker, which admission has already verified.
fn carrier_root_attrs(release: Release, root: &Value) -> R<Vec<Value>> {
    let names: &[&str] = match release {
        Release::V66 => &["Projection", FAST_PREPROCESS_PRODUCER],
        Release::V701 => &[],
        Release::V702 => &["Projection"],
    };
    let kept: Vec<Value> = names
        .iter()
        .filter_map(|name| {
            let attrs = root["attrs"].as_array()?;
            attrs.iter().find(|attr| attr["name"] == *name).cloned()
        })
        .collect();
    if release == Release::V702 && kept.is_empty() {
        return Err(invalid("the 7.0.2 carrier has no projection attribute").into());
    }
    Ok(kept)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::F32;

    #[test]
    fn only_the_66_plan_keeps_the_producer_marker() {
        let root = json!({"name":"/","attrs":[
            {"name":"File Type"},
            {"name":FAST_PREPROCESS_PRODUCER},
            {"name":"Projection"},
        ]});
        let names = |release| -> Vec<String> {
            let kept = carrier_root_attrs(release, &root).unwrap();
            let name = |attr: &Value| attr["name"].as_str().unwrap().to_owned();
            kept.iter().map(name).collect()
        };
        assert_eq!(
            names(Release::V66),
            ["Projection", FAST_PREPROCESS_PRODUCER]
        );
        assert!(names(Release::V701).is_empty());
        assert_eq!(names(Release::V702), ["Projection"]);
        // A native geometry has no marker, and a 6.6 one may lack a projection.
        let bare = json!({"name":"/","attrs":[]});
        assert!(carrier_root_attrs(Release::V66, &bare).unwrap().is_empty());
        assert!(carrier_root_attrs(Release::V702, &bare).is_err());
    }

    #[test]
    fn named_and_unnamed_two_d_settings_both_select_the_single_area() {
        let named = "UNET D1 Cores= 1\nUNET D2 Name=AREA\nUNET D2 Equation= 0\n";
        let (name, defaults, settings) = area_settings(named, "AREA").unwrap();
        assert_eq!(name, "AREA");
        assert!(defaults.contains("UNET D1 Cores"));
        assert!(settings.contains("UNET D2 Equation"));
        assert!(area_settings(named, "OTHER").is_err());
        // 5.x text has no area name: the whole plan holds the settings.
        let unnamed = "UNET D1 Cores= 1\nUNET D2 Cores= 1\nUNET D2 Equation= 0\n";
        let (name, defaults, settings) = area_settings(unnamed, "AREA").unwrap();
        assert_eq!(name, "AREA");
        assert_eq!((defaults, settings), (unnamed, unnamed));
        // A name on the first line cannot be split from defaults: refuse, do not guess.
        assert!(area_settings("UNET D2 Name=AREA\nUNET D2 Equation= 0\n", "AREA").is_err());
    }

    /// Synthetic plan text only: no model content. `area_block` selects the 6.x layout (global
    /// defaults, then an area block) or the 5.x layout (one global set of 2D settings).
    fn fixture(area_block: bool, turbulence: &str) -> String {
        let defaults = "UNET MxIter= 20\nUNET Max Iter WO Improvement= 5\nUNET D1D2 MaxIter= 20\n\
UNET MaxCRTS= 3\nUNET MaxInSteps= 40\nHDF Compression= 1\nHDF Fixed Rows= 1\nHDF Spatial Parts= 1\n\
HDF Use Max Rows= 0\nUNET DZMax Abort= 100\nUNET Froude Limit= 0.8\nUNET Froude Power= 3\n\
UNET ZSATol= 0.01\nUNET Theta= 1\nUNET Theta Warmup= 1\nUNET ZTol= 0.01\nUNET D1D2 QTol= 0.01\n\
UNET SFX= 1\nUNET SFStab= 0.2\nUNET WFStab= 0.2\nUNET D1D2 MinQTol= 0.01\nUNET DtMin= 0.001\n\
UNET DtIC= 0.002\nUNET D1D2 ZTol= 0.01\nUNET WFX= 1\nHDF Chunk Size= 1\nUNET QTol=\n\
UNET D1 Cores= 1\nUNET D2 Cores= 1\nUNET D2 Coriolis= 0\nHDF Flush= 0\nHDF Write Time Slices= 0\n\
HDF Write Warmup= 0\nUNET Pardiso= 0\nUnsteady Bridges Friction Slope Method= 1\n\
Unsteady Friction Slope Method= 2\n";
        let settings = format!(
            "UNET D2 BCVolumeCheck= 0\nUNET D2 Max Iterations= 20\nUNET D2 TimeSlices= 1\n\
UNET D2 RampUpFraction= 0.5\nUNET D2 Theta= 1\nUNET D2 Theta Warmup= 1\nUNET D2 Volume Tol= 0.01\n\
UNET D2 Z Tol= 0.01\nUNET D2 TotalICTime=\nUNET D2 Latitude=\n{turbulence}"
        );
        if area_block {
            format!("{defaults}UNET D2 Name=AREA\n{settings}")
        } else {
            format!("{defaults}{settings}")
        }
    }

    const QUINTET: &str = "UNET D2 Equation= 0\nUNET D2 Turbulence Formulation=None\n\
UNET D2 Eddy Viscosity=0.3\nUNET D2 Transverse Eddy Viscosity=0.1\nUNET D2 Smagorinsky Mixing=0.05\n";
    const EMPTY_EDDY: &str = "UNET D2 Equation= 0\nUNET D2 Eddy Viscosity=\n";

    fn refusal(settings: &str) -> String {
        turbulence_block(settings).unwrap_err().to_string()
    }

    /// Encoded type, shape, width and bytes of one attribute (the data file name is not part of
    /// the encoding).
    fn encoded(dir: &Path, attrs: &[Value], name: &str) -> (Value, Value, Value, Vec<u8>) {
        let item = attrs
            .iter()
            .find(|item| item["name"] == name)
            .unwrap_or_else(|| panic!("missing attribute {name}"));
        let file = item["data"].as_str().unwrap();
        (
            item["shape"].clone(),
            item["dtype_hex"].clone(),
            item["size"].clone(),
            fs::read(dir.join(file)).unwrap(),
        )
    }

    fn parameters(plan: &str) -> R<(tempfile::TempDir, Vec<Value>, Option<Value>)> {
        let dir = tempfile::tempdir()?;
        let mut enc = Encoder {
            dir: dir.path(),
            next: 0,
        };
        let (attrs, turbulence) = plan_parameters(&mut enc, plan, "AREA", Release::V701)?;
        Ok((dir, attrs, turbulence))
    }

    #[test]
    fn quintet_plan_is_admitted_recorded_and_never_reaches_the_attributes() {
        let (dir, attrs, record) = parameters(&fixture(true, QUINTET)).unwrap();
        let record = record.expect("a turbulence block is recorded");
        assert_eq!(record["classification"], "ignored: DW + formulation None");
        assert_eq!(record["evidence_note"], TURBULENCE_EVIDENCE);
        // Raw plan text, as strings.
        assert_eq!(record["plan_text"][FORMULATION_KEY], "None");
        assert_eq!(record["plan_text"]["UNET D2 Eddy Viscosity"], "0.3");
        assert_eq!(
            record["plan_text"]["UNET D2 Transverse Eddy Viscosity"],
            "0.1"
        );
        assert_eq!(record["plan_text"]["UNET D2 Smagorinsky Mixing"], "0.05");
        assert_eq!(record["hdf_attributes"][TURBULENCE_ATTRIBUTE], "None");
        for name in MIXING_ATTRIBUTES {
            assert_eq!(record["hdf_attributes"][name], 0.0);
            // 1-element float32 array holding 0.0, as in the 6.x and 7.0 results.
            let (shape, dtype, size, bytes) = encoded(dir.path(), &attrs, name);
            assert_eq!(shape, json!([1]));
            assert_eq!(dtype, F32);
            assert_eq!(size, 4);
            assert_eq!(bytes, 0.0f32.to_le_bytes());
        }
        // 1-element fixed-width string `None`.
        let (shape, dtype, size, bytes) = encoded(dir.path(), &attrs, TURBULENCE_ATTRIBUTE);
        assert_eq!(shape, json!([1]));
        assert_eq!(dtype, "030013000000".to_string() + "04000000");
        assert_eq!(size, 4);
        assert_eq!(bytes, b"None");
    }

    #[test]
    fn turbulence_attributes_do_not_depend_on_the_turbulence_text() {
        let names = [TURBULENCE_ATTRIBUTE]
            .into_iter()
            .chain(MIXING_ATTRIBUTES)
            .collect::<Vec<_>>();
        let (quintet_dir, quintet, _) = parameters(&fixture(true, QUINTET)).unwrap();
        let (empty_dir, empty, record) = parameters(&fixture(false, EMPTY_EDDY)).unwrap();
        assert!(record.is_none(), "a 5.x plan records nothing");
        for name in names {
            assert_eq!(
                encoded(quintet_dir.path(), &quintet, name),
                encoded(empty_dir.path(), &empty, name),
                "{name}"
            );
        }
        // Whole attribute list: same names in the same order, same encoding.
        assert_eq!(quintet.len(), empty.len());
        for (a, b) in quintet.iter().zip(&empty) {
            assert_eq!(a["name"], b["name"]);
            assert_eq!(
                encoded(quintet_dir.path(), &quintet, a["name"].as_str().unwrap()),
                encoded(empty_dir.path(), &empty, a["name"].as_str().unwrap())
            );
        }
    }

    #[test]
    fn unset_turbulence_forms_pass_without_a_record() {
        // 5.x text: empty eddy value, other keys absent.
        assert!(turbulence_block(EMPTY_EDDY).unwrap().is_none());
        // Every key absent.
        assert!(turbulence_block("UNET D2 Equation= 0\n").unwrap().is_none());
        // Every eddy key present with an empty value, no formulation key.
        let text = "UNET D2 Equation= 0\nUNET D2 Eddy Viscosity=\nUNET D2 Transverse Eddy Viscosity=\n\
UNET D2 Smagorinsky Mixing=\n";
        assert!(turbulence_block(text).unwrap().is_none());
    }

    #[test]
    fn quintet_with_windows_line_endings_is_admitted() {
        let text = QUINTET.replace('\n', "\r\n");
        assert!(turbulence_block(&text).unwrap().is_some());
    }

    #[test]
    fn non_none_formulations_are_refused_with_key_and_value() {
        for formulation in ["Conservative", "Non-Conservative (original)", "none", ""] {
            let text = format!(
                "UNET D2 Equation= 0\nUNET D2 Turbulence Formulation={formulation}\n\
UNET D2 Eddy Viscosity=0.3\nUNET D2 Transverse Eddy Viscosity=0.1\nUNET D2 Smagorinsky Mixing=0.05\n"
            );
            let message = refusal(&text);
            assert!(
                message.starts_with("plan turbulence formulation:"),
                "{message}"
            );
            assert!(
                message.contains(&format!("{FORMULATION_KEY}={formulation} ")),
                "{message}"
            );
        }
    }

    #[test]
    fn other_equation_sets_are_refused_with_key_and_value() {
        let text = QUINTET.replace("Equation= 0", "Equation= 1");
        let message = refusal(&text);
        assert!(message.starts_with("plan equation:"), "{message}");
        assert!(message.contains("UNET D2 Equation=1"), "{message}");
        // The old empty-eddy rule is gone: Equation 1 with eddy values fails on the equation first.
        let message = refusal("UNET D2 Equation= 1\nUNET D2 Eddy Viscosity=\n");
        assert!(message.starts_with("plan equation:"), "{message}");
        assert!(refusal("UNET D2 Eddy Viscosity=\n").starts_with("plan equation:"));
    }

    #[test]
    fn partial_and_unparsable_blocks_are_refused() {
        for text in [
            // Formulation without the eddy values.
            "UNET D2 Equation= 0\nUNET D2 Turbulence Formulation=None\n",
            // Formulation with only some of the eddy values.
            "UNET D2 Equation= 0\nUNET D2 Turbulence Formulation=None\nUNET D2 Eddy Viscosity=0.3\n",
            "UNET D2 Equation= 0\nUNET D2 Turbulence Formulation=None\nUNET D2 Eddy Viscosity=0.3\n\
UNET D2 Transverse Eddy Viscosity=0.1\nUNET D2 Smagorinsky Mixing=\n",
            // Eddy values without a formulation key.
            "UNET D2 Equation= 0\nUNET D2 Eddy Viscosity=0.3\n",
            "UNET D2 Equation= 0\nUNET D2 Eddy Viscosity=\nUNET D2 Transverse Eddy Viscosity=0.1\n",
            // Values that do not parse or are not finite and non-negative.
            "UNET D2 Equation= 0\nUNET D2 Turbulence Formulation=None\nUNET D2 Eddy Viscosity=abc\n\
UNET D2 Transverse Eddy Viscosity=0.1\nUNET D2 Smagorinsky Mixing=0.05\n",
            "UNET D2 Equation= 0\nUNET D2 Turbulence Formulation=None\nUNET D2 Eddy Viscosity=0.3\n\
UNET D2 Transverse Eddy Viscosity=-0.1\nUNET D2 Smagorinsky Mixing=0.05\n",
            "UNET D2 Equation= 0\nUNET D2 Turbulence Formulation=None\nUNET D2 Eddy Viscosity=NaN\n\
UNET D2 Transverse Eddy Viscosity=0.1\nUNET D2 Smagorinsky Mixing=0.05\n",
        ] {
            let message = refusal(text);
            assert!(
                message.starts_with("plan turbulence block:"),
                "{message}\n{text}"
            );
        }
        let message = refusal(
            "UNET D2 Equation= 0\nUNET D2 Turbulence Formulation=None\nUNET D2 Eddy Viscosity=abc\n\
UNET D2 Transverse Eddy Viscosity=0.1\nUNET D2 Smagorinsky Mixing=0.05\n",
        );
        assert!(message.contains("UNET D2 Eddy Viscosity=abc"), "{message}");
    }

    #[test]
    fn friction_method_refusal_is_unchanged_in_effect() {
        let plan = fixture(true, QUINTET).replace(
            "Unsteady Friction Slope Method= 2",
            "Unsteady Friction Slope Method= 1",
        );
        assert!(parameters(&plan).is_err());
    }
}
