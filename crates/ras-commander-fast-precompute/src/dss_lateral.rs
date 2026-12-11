//! Experimental DSS7 lateral ordinate blocks for 1D HEC-RAS 7.0.1 sidecars.

use crate::{R, invalid, parse_dates, source::assessment, stage_publication, value};
use chrono::NaiveDate;
use dss_core::dss7::{Dss7File, TsReadOptions, TsWindow};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, btree_map::Entry},
    fmt::Write,
    fs,
    path::{Component, Path, PathBuf},
};

const STEP_SECONDS: i64 = 300;
const MINUTES_PER_SAMPLE: f32 = 5.0;

struct Lateral<'a> {
    uniform: bool,
    river: &'a str,
    reach: &'a str,
    station: &'a str,
    end_station: &'a str,
    dss_file: PathBuf,
    dss_path: &'a str,
    minimum: f32,
    multiplier: f32,
}

fn lateral_inputs<'a>(flow: &'a str, root: &Path) -> R<Vec<Lateral<'a>>> {
    let mut items = Vec::new();
    let mut locations = BTreeSet::new();
    for block in flow.split("\nBoundary Location=").skip(1) {
        let (location, data) = block
            .split_once('\n')
            .ok_or_else(|| invalid("boundary record lacks flow settings"))?;
        let uniform = data
            .lines()
            .any(|line| line.starts_with("Uniform Lateral Inflow Hydrograph="));
        if !uniform
            && !data
                .lines()
                .any(|line| line.starts_with("Lateral Inflow Hydrograph="))
        {
            continue;
        }
        let loc: Vec<_> = location
            .split(',')
            .map(|field| field.trim_matches([' ', '\r', '\0']))
            .collect();
        let [river, reach, station, end_station, tail @ ..] = loc.as_slice() else {
            return Err(invalid("missing fields in lateral cross-section location").into());
        };
        let (river, reach, station, end_station) = (*river, *reach, *station, *end_station);
        if [river, reach, station].contains(&"")
            || tail.iter().any(|item| !item.is_empty())
            || uniform == end_station.is_empty()
            || !locations.insert((river, reach, station, uniform))
        {
            return Err(invalid("invalid or duplicate 1D lateral cross-section location").into());
        }
        let key = if uniform {
            "Uniform Lateral Inflow Hydrograph"
        } else {
            "Lateral Inflow Hydrograph"
        };
        if value(data, key)? != "0"
            || value(data, "Use DSS")? != "True"
            || value(data, "Use Fixed Start Time")? != "False"
            || value(data, "Interval")? != "5MIN"
        {
            return Err(invalid(
                "expected a DSS-supplied lateral inflow at a five-minute interval",
            )
            .into());
        }
        let pathname = value(data, "DSS Path")?;
        let parts: Vec<_> = pathname.split('/').collect();
        if !matches!(parts.as_slice(), ["", _, _, _, _, "5MIN", _, ""]) {
            return Err(invalid("expected a complete DSS pathname with a 5MIN interval").into());
        }
        let dss_ref = value(data, "DSS File")?.replace('\\', "/");
        let dss_ref = Path::new(&dss_ref);
        if dss_ref
            .components()
            .any(|item| !matches!(item, Component::Normal(_)))
            || dss_ref
                .extension()
                .and_then(|value| value.to_str())
                .is_none_or(|value| !value.eq_ignore_ascii_case("dss"))
        {
            return Err(invalid("expected a project-relative DSS filename").into());
        }
        let dss_file = root.join(dss_ref).canonicalize()?;
        if !dss_file.starts_with(root) || !dss_file.is_file() {
            return Err(invalid("DSS file is outside the unsteady flow directory").into());
        }
        let minimum: f32 = value(data, "Flow Hydrograph QMin")?.parse()?;
        let multiplier: f32 = value(data, "Flow Hydrograph QMult")?.parse()?;
        if !minimum.is_finite() || minimum < 0.0 || !multiplier.is_finite() || multiplier < 0.0 {
            return Err(invalid("invalid lateral hydrograph multiplier or minimum").into());
        }
        items.push(Lateral {
            uniform,
            river,
            reach,
            station,
            end_station,
            dss_file,
            dss_path: pathname,
            minimum,
            multiplier,
        });
    }
    if items.is_empty() {
        return Err(invalid("unsteady file has no DSS7 lateral hydrographs").into());
    }
    Ok(items)
}

fn field(value: f32) -> R<String> {
    crate::stock_1d_execution::series_field(value)
}

fn encode_rows(times: &[String], flows: impl Iterator<Item = R<f32>>) -> R<String> {
    let mut rows = format!("{:>8}\r\n", times.len());
    for (index, (hour, flow)) in times.iter().zip(flows).enumerate() {
        write!(rows, "{hour}{}", field(flow?)?)?;
        if (index + 1) % 5 == 0 || index + 1 == times.len() {
            rows.push_str("\r\n");
        }
    }
    Ok(rows)
}

pub(crate) fn build(plan: &Path, flow: &Path, destination: &Path) -> R<()> {
    let plan = plan.canonicalize()?;
    let flow = flow.canonicalize()?;
    let root = flow
        .parent()
        .ok_or_else(|| invalid("missing unsteady flow directory"))?;
    if plan.file_stem() != flow.file_stem() || plan.parent() != Some(root) {
        return Err(
            invalid("plan and unsteady flow must share a project basename and directory").into(),
        );
    }
    let plan_before = assessment(&plan)?;
    let flow_before = assessment(&flow)?;
    let plan_text = fs::read_to_string(&plan)?;
    if Some(value(&plan_text, "Flow File")?) != flow.extension().and_then(|part| part.to_str())
        || !matches!(flow.extension().and_then(|part| part.to_str()).map(str::as_bytes),
            Some([b'u', a, b]) if a.is_ascii_digit() && b.is_ascii_digit())
    {
        return Err(invalid("plan does not select the supplied unsteady flow file").into());
    }
    let (start, end) = parse_dates(&plan_text)?;
    let epoch = NaiveDate::from_ymd_opt(1899, 12, 31)
        .and_then(|date| date.and_hms_opt(0, 0, 0))
        .expect("HEC epoch time");
    let duration = (end - start).num_seconds();
    if duration < 0 || duration % STEP_SECONDS != 0 {
        return Err(invalid("plan window is not aligned to five-minute increments").into());
    }
    let count = usize::try_from(duration / STEP_SECONDS + 1)?;
    if count > 99_999_999 {
        return Err(invalid("lateral series count exceeds eight characters").into());
    }
    let flow_text = fs::read_to_string(&flow)?;
    let laterals = lateral_inputs(&flow_text, root)?;
    let start_s = (start - epoch).num_seconds();
    let end_s = (end - epoch).num_seconds();
    let options = TsReadOptions {
        window: Some(TsWindow {
            start: start_s,
            end: end_s,
        }),
        trim_missing: false,
    };

    let (_lock, stage) = stage_publication(destination)?;
    let output = stage.path().join("ordinates");
    fs::create_dir(&output)?;
    let mut readers = BTreeMap::new();
    let mut times = Vec::new();
    let mut blocks = Vec::new();
    for (index, lateral) in laterals.iter().enumerate() {
        if let Entry::Vacant(slot) = readers.entry(&lateral.dss_file) {
            let fingerprint = assessment(&lateral.dss_file)?;
            let mut reader = Dss7File::open(&lateral.dss_file)?;
            let catalog = reader.catalog()?;
            slot.insert((reader, catalog, fingerprint));
        }
        let (reader, catalog, _) = readers
            .get_mut(&lateral.dss_file)
            .ok_or_else(|| invalid("DSS reader was not initialized"))?;
        let data = reader.read_ts_with_catalog(catalog, lateral.dss_path.as_bytes(), &options)?;
        let values = data.ts.values.to_f64();
        if data.ts.units != "CFS"
            || data.ts.data_type != "INST-VAL"
            || data.ts.time_zone.is_some()
            || data.ts.quality.is_some()
            || data.meta.pattern
            || !matches!(data.ts.record_type, 100 | 105)
            || values.len() != count
            || data.ts.times.len() != count
        {
            return Err(invalid(&format!("unexpected lateral record {}", lateral.dss_path)).into());
        }
        if times.is_empty() {
            times = (0..count)
                .map(|row| field(row as f32 * MINUTES_PER_SAMPLE / 60.0))
                .collect::<R<Vec<_>>>()?;
        }
        let flows = data
            .ts
            .times
            .iter()
            .zip(values)
            .enumerate()
            .map(|(row, (&time, flow))| {
                if time != start_s + i64::try_from(row)? * STEP_SECONDS || !flow.is_finite() {
                    return Err(invalid(&format!(
                        "invalid lateral series point {}",
                        lateral.dss_path
                    ))
                    .into());
                }
                let scaled = flow as f32 * lateral.multiplier;
                if !scaled.is_finite() {
                    return Err(invalid("nonfinite adjusted lateral discharge").into());
                }
                Ok(scaled.max(lateral.minimum))
            });
        let block = encode_rows(&times, flows)?;
        let filename = format!("{index:04}.txt");
        let path = output.join(&filename);
        fs::write(&path, block)?;
        let mut fingerprint = assessment(&path)?;
        fingerprint["path"] = json!(filename);
        blocks.push(json!({
            "uniform": lateral.uniform, "river": lateral.river, "reach": lateral.reach,
            "station": lateral.station, "end_station": lateral.end_station,
            "dss_path": lateral.dss_path, "dss_file": lateral.dss_file,
            "rows": count, "file": fingerprint,
        }));
    }
    let mut dss_files = Vec::<Value>::new();
    for (path, (_, _, fingerprint)) in readers {
        if assessment(path)? != fingerprint {
            return Err(invalid("DSS source changed during lateral compilation").into());
        }
        dss_files.push(fingerprint);
    }
    if assessment(&plan)? != plan_before || assessment(&flow)? != flow_before {
        return Err(invalid("authored source changed during lateral compilation").into());
    }
    let receipt = json!({
        "scope": "1D DSS7 lateral sample count and time/discharge rows",
        "start": start.to_string(), "end": end.to_string(), "interval_seconds": STEP_SECONDS,
        "plan": plan_before, "unsteady": flow_before, "dss": dss_files, "blocks": blocks,
    });
    fs::write(
        output.join("ordinates.json"),
        serde_json::to_vec_pretty(&receipt)?,
    )?;
    fs::rename(output, destination)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_native_eight_character_fields() {
        for (input, expected) in [
            (0.0, "       0"),
            (5.0 / 60.0, "8.33E-02"),
            (10.0 / 60.0, ".1666667"),
            (3.5288, "  3.5288"),
            (261.40625, "261.4063"),
            (10.640625, "10.64063"),
            (1007.8125, "1007.813"),
        ] {
            assert_eq!(field(input).unwrap(), expected);
        }
        assert!(field(f32::INFINITY).is_err());
        assert!(field(-1.0).is_err());
    }

    #[test]
    fn wraps_after_five_pairs_and_keeps_final_partial_row() {
        let times = (0..6).map(|n| field(n as f32).unwrap()).collect::<Vec<_>>();
        let text = encode_rows(&times, (0..6).map(|_| Ok(1.0))).unwrap();
        assert_eq!(text.lines().map(str::len).collect::<Vec<_>>(), [8, 80, 16]);
        assert!(text.ends_with("       5       1\r\n"));
    }
}
