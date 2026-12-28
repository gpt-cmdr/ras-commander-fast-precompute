//! Source DSS7 grid values for qualified precipitation events.

use crate::{R, invalid, parse_dates, source, stage_publication};
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use dss_core::dss7::Dss7File;
use ras_commander_fast_precompute_rain::RainSource;
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{BufWriter, Write},
    path::Path,
};

fn parts(pathname: &str) -> R<[&str; 6]> {
    pathname
        .strip_prefix('/')
        .and_then(|path| path.strip_suffix('/'))
        .and_then(|path| path.split('/').collect::<Vec<_>>().try_into().ok())
        .ok_or_else(|| invalid("expected a six-part grid pathname").into())
}

fn dss_datetime(text: &str) -> R<NaiveDateTime> {
    let (day, clock) = text
        .split_once(':')
        .ok_or_else(|| invalid("invalid DSS interval time"))?;
    let date = NaiveDate::parse_from_str(day, "%d%b%Y")?;
    if clock == "2400" {
        return date
            .succ_opt()
            .map(|day| day.and_time(NaiveTime::MIN))
            .ok_or_else(|| invalid("DSS interval date overflow").into());
    }
    Ok(date.and_time(NaiveTime::parse_from_str(clock, "%H%M")?))
}

// 6.6 emits two right-edge timestamps before the first in-window interval.
// Both rows are actual DSS data, including the row ending at the plan start.
fn event_start(
    start: NaiveDateTime,
    cadence: chrono::Duration,
    legacy_66: bool,
) -> R<NaiveDateTime> {
    if !legacy_66 {
        return Ok(start);
    }
    if cadence <= chrono::Duration::zero() {
        return Err(invalid("nonpositive DSS7 precipitation interval").into());
    }
    cadence
        .checked_mul(2)
        .and_then(|prior| start.checked_sub_signed(prior))
        .ok_or_else(|| invalid("DSS7 antecedent interval overflow").into())
}

pub(crate) fn write_event(
    sources: &source::ProjectSources,
    output: &Path,
    legacy_66: bool,
) -> R<(RainSource, Value)> {
    let dss = sources
        .gridded_dss
        .as_ref()
        .ok_or_else(|| invalid("missing gridded DSS input"))?;
    let selection = RainSource::parse(&fs::read_to_string(&sources.unsteady)?)
        .map_err(|error| invalid(&error.to_string()))?;
    let [_, _, _, representative_start, representative_end, _] =
        parts(&selection.representative_pathname)?;
    let cadence = dss_datetime(representative_end)? - dss_datetime(representative_start)?;
    let ratio = selection.ratio.unwrap_or(1.0);
    let (start, end) = parse_dates(&fs::read_to_string(&sources.plan)?)?;
    let start = event_start(start, cadence, legacy_66)?;
    let epoch = NaiveDate::from_ymd_opt(1899, 12, 31)
        .expect("valid HEC epoch")
        .and_time(NaiveTime::MIN);
    let mut reader = Dss7File::open(dss)?;
    let catalog = reader.catalog()?;
    let mut intervals = Vec::new();
    for index in catalog.resolved_live() {
        let path = std::str::from_utf8(&catalog.catalog.entries[index].pathname)?;
        let [a, b, c, d, e, f] = parts(path)?;
        if ![a, b, c, f]
            .iter()
            .zip(&selection.family)
            .all(|(x, y)| x.eq_ignore_ascii_case(y))
        {
            continue;
        }
        let (left, right) = (dss_datetime(d)?, dss_datetime(e)?);
        if right <= start || left >= end {
            continue;
        }
        if left < start || right > end || right - left != cadence {
            return Err(invalid(&format!("unaligned DSS7 interval {path}")).into());
        }
        intervals.push((left, right, path));
    }
    intervals.sort_unstable();
    let Some((first, _, _)) = intervals.first() else {
        return Err(invalid("no DSS7 intervals in the selected simulation").into());
    };
    if legacy_66 && intervals.last().is_none_or(|(_, right, _)| *right != end) {
        return Err(invalid("DSS7 precipitation does not cover the simulation end").into());
    }
    if *first != start
        || intervals
            .windows(2)
            .any(|windows| windows[0].1 != windows[1].0)
    {
        return Err(
            invalid("DSS7 interval gap, overlap, duplicate or missing start interval").into(),
        );
    }

    let mut values = BufWriter::new(File::create(output.join("values.f32le"))?);
    let mut timestamps = BufWriter::new(File::create(output.join("timestamps.s22"))?);
    let mut layout = None;
    for &(left, right, path) in &intervals {
        let grid = reader.read_grid(path.as_bytes())?;
        if !grid.is_interval
            || !grid.is_time_stamped
            || grid.data_type != 1
            || !grid.data_units.eq_ignore_ascii_case("INCHES")
            || grid.start_time != Some((left - epoch).num_seconds())
            || grid.end_time != Some((right - epoch).num_seconds())
            || grid.nx == 0
            || grid.ny == 0
            || grid.nx.checked_mul(grid.ny) != Some(grid.data.len())
        {
            return Err(invalid(&format!("unexpected DSS7 interval grid at {path}")).into());
        }
        let extent = grid.extent().map(|coord| f64::from(coord as f32));
        let row_layout = json!({
            "rows":grid.ny,"cols":grid.nx,
            "left":extent[0],"top":extent[3],
            "spacing":(extent[2]-extent[0])/grid.nx as f64,
            "units":"in","projection":grid.srs_definition,
            "record_type":grid.record_type,
            "null_bits":grid.null_value.to_bits(),
            "timezone_id":grid.time_zone_id,
            "timezone_offset":grid.time_zone_raw_offset
        });
        if layout
            .as_ref()
            .is_some_and(|previous| *previous != row_layout)
        {
            return Err(invalid(
                "the spatial or storage metadata changes within the DSS7 grid family",
            )
            .into());
        }
        layout = Some(row_layout);
        let stamp = right.format("%d%b%Y %H:%M:%S.000").to_string();
        if stamp.len() != 22 {
            return Err(invalid("invalid 22-byte event timestamp").into());
        }
        timestamps.write_all(stamp.as_bytes())?;
        for row in grid.data.chunks_exact(grid.nx).rev() {
            for &item in row {
                let value = if grid.is_missing(item) {
                    0.0
                } else {
                    item * ratio
                };
                if !value.is_finite() {
                    return Err(invalid("nonfinite rainfall ordinate").into());
                }
                values.write_all(&value.to_le_bytes())?;
            }
        }
    }
    values.flush()?;
    timestamps.flush()?;
    // Close the handles before moving the output directory on Windows.
    drop(values);
    drop(timestamps);
    let receipt = json!({
        "scope":"DSS7 gridded rainfall payload and raster metadata",
        "intervals":intervals.len(),
        "first_start":first.to_string(),
        "last_end":intervals.last().ok_or_else(|| invalid("missing last interval"))?.1.to_string(),
        "last_pathname":intervals.last().ok_or_else(|| invalid("missing last interval"))?.2,
        "ratio":ratio,"interval_seconds":cadence.num_seconds(),"grid":layout,
    });
    Ok((selection, receipt))
}

pub(crate) fn build(
    project: &Path,
    plan: &str,
    destination: &Path,
    include_weights: bool,
) -> R<()> {
    let sources = source::resolve(project, plan)?;
    if !sources.english || sources.sediment_active {
        return Err(
            invalid("DSS7 grid component requires English-unit unsteady hydraulics").into(),
        );
    }
    let inputs = sources.manifest()?;
    let (_lock, stage) = stage_publication(destination)?;
    let output = stage.path().join("rain");
    fs::create_dir(&output)?;
    let (_, mut receipt) = write_event(&sources, &output, false)?;
    let output_receipt = |name: &str| -> R<Value> {
        let mut report = source::assessment(&output.join(name))?;
        report["path"] = json!(name);
        Ok(report)
    };
    receipt["inputs"] = inputs.clone();
    receipt["outputs"] = json!([
        output_receipt("values.f32le")?,
        output_receipt("timestamps.s22")?
    ]);
    if include_weights {
        let weight_dir = output.join("weights");
        fs::create_dir(&weight_dir)?;
        receipt["scope"] = json!("DSS7 gridded rainfall and cell/face interpolation");
        let weights =
            crate::dss7_weights::export(&sources.geometry_hdf, &receipt["grid"], &weight_dir)?;
        let payloads = receipt["outputs"]
            .as_array_mut()
            .ok_or_else(|| invalid("missing DSS7 output receipt list"))?;
        for label in ["cell", "face"] {
            for key in ["Info", "Indexes", "Weights"] {
                let name = weights[label][key]["path"]
                    .as_str()
                    .ok_or_else(|| invalid("missing interpolation payload path"))?;
                payloads.push(output_receipt(&format!("weights/{name}"))?);
            }
        }
        receipt["weights"] = weights;
    }
    if sources.manifest()? != inputs {
        return Err(invalid("source inputs changed during DSS7 rainfall projection").into());
    }
    fs::write(
        output.join("rain.json"),
        serde_json::to_vec_pretty(&receipt)?,
    )?;
    fs::rename(output, destination)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_66_reads_two_real_antecedent_intervals() {
        let start = dss_datetime("01JAN2020:0006").unwrap();
        let step = chrono::Duration::minutes(6);
        assert_eq!(event_start(start, step, false).unwrap(), start);
        assert_eq!(
            event_start(start, step, true).unwrap(),
            dss_datetime("31DEC2019:2354").unwrap()
        );
        assert!(event_start(start, chrono::Duration::zero(), true).is_err());
    }

    #[test]
    fn normalizes_dss_end_of_day() {
        assert_eq!(
            dss_datetime("01JAN2020:2400").unwrap(),
            dss_datetime("02JAN2020:0000").unwrap()
        );
    }
}
