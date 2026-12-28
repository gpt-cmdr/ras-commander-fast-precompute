//! DSS6 discharge and precipitation-excess boundary payloads for the same-area profiles.

use crate::{
    R, invalid, parse_dates,
    same_area::{DssRules, interval_seconds},
    source::assessment,
    stage_publication, value,
};
use chrono::NaiveDate;
use dss_core::{
    TsKind,
    dss6::{DatasetOptions, Dss6File},
    is_missing,
};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Flow,
    PrecipitationExcess,
}

struct Input<'a> {
    kind: Kind,
    area: &'a str,
    line: &'a str,
    slope: Option<f32>,
    dss: PathBuf,
    pathname: &'a str,
    /// Record interval, from the DSS pathname.
    seconds: i64,
}

impl Kind {
    fn record_spec(self) -> (&'static str, &'static str, bool) {
        match self {
            Self::Flow => ("CFS", "INST-VAL", true),
            Self::PrecipitationExcess => ("IN", "PER-CUM", false),
        }
    }
}

fn boundary_inputs<'a>(unsteady: &'a str, root: &Path, rules: DssRules) -> R<Vec<Input<'a>>> {
    let mut inputs = Vec::new();
    for block in unsteady.split("\nBoundary Location=").skip(1) {
        let (location, fields) = block
            .split_once('\n')
            .ok_or_else(|| invalid("expected unsteady boundary settings"))?;
        let (kind, key) = match (
            value(fields, "Flow Hydrograph").ok(),
            value(fields, "Precipitation Hydrograph").ok(),
        ) {
            (Some(_), None) => (Kind::Flow, "Flow Hydrograph"),
            (None, Some(_)) => (Kind::PrecipitationExcess, "Precipitation Hydrograph"),
            (None, None) => continue,
            (Some(_), Some(_)) => {
                return Err(invalid("boundary declares both flow and precipitation").into());
            }
        };
        if matches!(rules, DssRules::LegacyInlineFlows)
            && kind == Kind::Flow
            && value(fields, "Use DSS")? == "False"
        {
            continue;
        }
        let location: Vec<_> = location.split(',').map(str::trim).collect();
        let ["", "", "", "", "", area, "", line] = location.as_slice() else {
            return Err(invalid("expected a 2D flow-area boundary location").into());
        };
        if area.is_empty()
            || (line.is_empty() != (kind == Kind::PrecipitationExcess))
            || value(fields, key)? != "0"
            || value(fields, "Use DSS")? != "True"
            || value(fields, "Use Fixed Start Time")? != "False"
            || value(fields, "Is Critical Boundary")? != "False"
            || value(fields, "Flow Hydrograph QMin").is_ok()
            || value(fields, "Flow Hydrograph QMult").is_ok()
        {
            return Err(invalid("unsupported DSS6 boundary settings").into());
        }
        let slope = if kind == Kind::Flow {
            let slope: f32 = value(fields, "Flow Hydrograph Slope")?.parse()?;
            if !slope.is_finite() || slope <= 0.0 {
                return Err(invalid("invalid 2D flow distribution slope").into());
            }
            Some(slope)
        } else {
            None
        };
        let pathname = value(fields, "DSS Path")?;
        let parts: Vec<_> = pathname.split('/').collect();
        let (parameter, interval) = match kind {
            Kind::Flow => ("FLOW", "1HOUR"),
            Kind::PrecipitationExcess => ("PRECIP-EXCESS", "30MIN"),
        };
        let ["", _, _, c, _, e, _, ""] = parts.as_slice() else {
            return Err(invalid(
                "DSS6 pathname does not match the boundary parameter and interval",
            )
            .into());
        };
        let seconds = match rules {
            DssRules::Fixed
                if c.eq_ignore_ascii_case(parameter) && e.eq_ignore_ascii_case(interval) =>
            {
                interval_seconds(interval)?
            }
            DssRules::AnyInterval | DssRules::LegacyInlineFlows
                if c.eq_ignore_ascii_case(parameter) =>
            {
                interval_seconds(e)?
            }
            _ => {
                return Err(invalid(
                    "DSS6 pathname does not match the boundary parameter and interval",
                )
                .into());
            }
        };
        let reference = value(fields, "DSS File")?.replace('\\', "/");
        let relative = Path::new(reference.strip_prefix("./").unwrap_or(&reference));
        if relative
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
            || !relative
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extension.eq_ignore_ascii_case("dss"))
        {
            return Err(invalid("expected a project-relative DSS filename").into());
        }
        let dss = root.join(relative).canonicalize()?;
        if !dss.starts_with(root) || !dss.is_file() {
            return Err(invalid("DSS file is outside the unsteady flow directory").into());
        }
        inputs.push(Input {
            kind,
            area,
            line,
            slope,
            dss,
            pathname,
            seconds,
        });
    }
    let precipitation = inputs
        .iter()
        .filter(|input| input.kind == Kind::PrecipitationExcess)
        .count();
    let discharge = inputs.len() - precipitation;
    let admitted = match rules {
        DssRules::LegacyInlineFlows => precipitation == 1 && discharge == 0,
        DssRules::Fixed => precipitation == 1 && discharge == 1,
        DssRules::AnyInterval => precipitation == 1 && discharge <= 1,
    };
    if !admitted || inputs.iter().any(|input| input.area != inputs[0].area) {
        return Err(invalid(match rules {
            DssRules::LegacyInlineFlows => "expected one DSS precipitation-excess boundary",
            DssRules::Fixed => "expected one discharge and one precipitation-excess boundary in the same flow area",
            DssRules::AnyInterval => "expected one precipitation-excess boundary and at most one discharge boundary in the same flow area",
        })
        .into());
    }
    Ok(inputs)
}

fn project(input: &Input<'_>, start: i64, end: i64) -> R<(Vec<[f32; 2]>, Value)> {
    let fingerprint = assessment(&input.dss)?;
    let (units, data_type, includes_start) = input.kind.record_spec();
    let seconds = input.seconds;
    let duration = end - start;
    if duration <= 0 || start % seconds != 0 || duration % seconds != 0 {
        return Err(
            invalid("simulation window does not align with the source DSS6 interval").into(),
        );
    }
    let first = if includes_start {
        start
    } else {
        start + seconds
    };
    let dss = Dss6File::open(&input.dss)?;
    let result = dss.read_ts_dataset(
        input.pathname.as_bytes(),
        &DatasetOptions::window(first, end),
    )?;
    let series = result.series;
    let count = usize::try_from((end - first) / seconds + 1)?;
    if series.kind
        != (TsKind::Regular {
            interval_seconds: seconds,
        })
        || series.units != units
        || series.data_type != data_type
        || series.quality.is_some()
        || series.time_zone.is_some()
        || result.report.time_offset_minutes != Some(0)
        || result.report.filled_no_data != 0
        || !result.report.warnings.is_empty()
        || !matches!(series.record_type, 100 | 105)
        || series.times.len() != count
        || series.values.len() != count
    {
        return Err(invalid(&format!(
            "unsupported metadata or incomplete DSS6 series {}",
            input.pathname
        ))
        .into());
    }
    let rows = series
        .times
        .into_iter()
        .zip(series.values.to_f64())
        .enumerate()
        .map(|(index, (stamp, ordinate))| {
            let value = ordinate as f32;
            if stamp != first + i64::try_from(index)? * seconds
                || is_missing(ordinate)
                || !value.is_finite()
            {
                return Err(invalid(&format!(
                    "invalid DSS6 sample {index} in {}",
                    input.pathname
                ))
                .into());
            }
            Ok([((stamp - start) / 60) as f32 / 60.0 / 24.0, value])
        })
        .collect::<R<Vec<_>>>()?;
    if assessment(&input.dss)? != fingerprint {
        return Err(invalid("DSS6 source changed during boundary compilation").into());
    }

    let group = match input.kind {
        Kind::Flow => "Flow Hydrographs",
        Kind::PrecipitationExcess => "Precipitation Hydrographs",
    };
    let name = if input.line.is_empty() {
        format!("2D: {}", input.area)
    } else {
        format!("2D: {} BCLine: {}", input.area, input.line)
    };
    let metadata = json!({
        "area": input.area,
        "boundary_line": input.line,
        "distribution_slope": input.slope,
        "dss": fingerprint,
        "source_pathname": input.pathname,
        "dss_record_type": series.record_type,
        "dss_blocks_found": result.report.blocks_found,
        "units": units,
        "data_type": data_type,
        "interval_seconds": seconds,
        "includes_start": includes_start,
        "hdf_path": format!("/Event Conditions/Unsteady/Boundary Conditions/{group}/{name}"),
        "shape": [count, 2],
        "dtype": "<f4",
    });
    Ok((rows, metadata))
}

pub(crate) struct ProjectedBoundary {
    pub(crate) rows: Vec<[f32; 2]>,
    pub(crate) metadata: Value,
    filename: &'static str,
}

pub(crate) fn read(
    plan: &Path,
    unsteady: &Path,
    rules: DssRules,
) -> R<(Vec<ProjectedBoundary>, Value)> {
    let plan = plan.canonicalize()?;
    let unsteady = unsteady.canonicalize()?;
    let root = unsteady
        .parent()
        .ok_or_else(|| invalid("missing unsteady flow directory"))?;
    if plan.file_stem() != unsteady.file_stem() || plan.parent() != Some(root) {
        return Err(
            invalid("plan and unsteady flow must share a project basename and directory").into(),
        );
    }
    let plan_receipt = assessment(&plan)?;
    let unsteady_receipt = assessment(&unsteady)?;
    let plan_text = fs::read_to_string(&plan)?;
    let flow_id = value(&plan_text, "Flow File")?;
    if unsteady.extension().and_then(|p| p.to_str()) != Some(flow_id)
        || !matches!(flow_id.as_bytes(), [b'u', a, b] if a.is_ascii_digit() && b.is_ascii_digit())
    {
        return Err(invalid("plan does not select the supplied unsteady flow file").into());
    }
    let (start, end) = parse_dates(&plan_text)?;
    let epoch = NaiveDate::from_ymd_opt(1899, 12, 31)
        .and_then(|date| date.and_hms_opt(0, 0, 0))
        .expect("DSS epoch time");
    let flow_text = fs::read_to_string(&unsteady)?;
    let inputs = boundary_inputs(&flow_text, root, rules)?;
    let mut boundaries = Vec::with_capacity(inputs.len());
    for input in inputs {
        let (rows, metadata) = project(
            &input,
            (start - epoch).num_seconds(),
            (end - epoch).num_seconds(),
        )?;
        let filename = match input.kind {
            Kind::Flow => "flow.f32le",
            Kind::PrecipitationExcess => "precipitation-excess.f32le",
        };
        boundaries.push(ProjectedBoundary {
            rows,
            metadata,
            filename,
        });
    }
    if assessment(&plan)? != plan_receipt || assessment(&unsteady)? != unsteady_receipt {
        return Err(invalid("authored source changed during boundary compilation").into());
    }
    let receipt = json!({
        "scope": "2D DSS6 flow and precipitation-excess HDF dataset payloads",
        "start": start.to_string(),
        "end": end.to_string(),
        "plan": plan_receipt,
        "unsteady": unsteady_receipt,
    });
    Ok((boundaries, receipt))
}

pub(crate) fn build(plan: &Path, unsteady: &Path, destination: &Path) -> R<()> {
    let (boundaries, mut receipt) = read(plan, unsteady, DssRules::Fixed)?;
    let (_lock, stage) = stage_publication(destination)?;
    let output = stage.path().join("boundaries");
    fs::create_dir(&output)?;
    let mut written = Vec::with_capacity(boundaries.len());
    for boundary in boundaries {
        let path = output.join(boundary.filename);
        let bytes: Vec<u8> = boundary
            .rows
            .into_iter()
            .flatten()
            .flat_map(f32::to_le_bytes)
            .collect();
        fs::write(&path, bytes)?;
        let mut fingerprint = assessment(&path)?;
        fingerprint["path"] = json!(boundary.filename);
        let mut metadata = boundary.metadata;
        metadata["file"] = fingerprint;
        written.push(metadata);
    }
    receipt["boundaries"] = json!(written);
    fs::write(
        output.join("boundaries.json"),
        serde_json::to_vec_pretty(&receipt)?,
    )?;
    fs::rename(output, destination)?;
    Ok(())
}
