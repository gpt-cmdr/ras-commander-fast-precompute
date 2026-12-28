//! Source-built Texas p01 normal-depth and DSS7 inflow boundaries.
use crate::{
    CONDITIONS, Encoder, R, dataset, event_date, external_faces, geometry_source::area_node, group,
    invalid, junction_hdf, parse_dates, source::ProjectSources, value, wa2_event, weise_plan,
};
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use dss_core::dss7::{Dss7File, TsReadOptions, TsWindow};
use serde_json::Value;
use std::fs;

fn normal_depth(raw: &str) -> R<f32> {
    let (slope, flag) = raw
        .split_once(',')
        .ok_or_else(|| invalid("missing normal-depth flag"))?;
    let slope: f32 = slope.trim().parse()?;
    if flag.trim() != "0" || !slope.is_finite() || slope <= 0. {
        return Err(invalid("unsupported 6.6 normal-depth setting").into());
    }
    Ok(slope)
}

fn read_inflow(
    sources: &ProjectSources,
    block: &str,
    start: NaiveDateTime,
    end: NaiveDateTime,
) -> R<Vec<f32>> {
    let pathname = value(block, "DSS Path")?;
    if value(block, "Use DSS")? != "True"
        || value(block, "Use Fixed Start Time")? != "False"
        || value(block, "DSS File")? != r".\DSS_Input\UPGU2.dss"
        || value(block, "Stage Hydrograph TW Check")? != "0"
        || !pathname.contains("/30Minute/")
    {
        return Err(invalid("unsupported UPGU3 inflow").into());
    }
    let root = sources
        .unsteady
        .parent()
        .ok_or_else(|| invalid("missing UPGU3 project"))?;
    let dss = crate::source::local_reference(root, value(block, "DSS File")?)?;
    // The active DSS record is half-hourly. The dormant inline flow
    // interval is 15 minutes and does not describe these samples.
    let epoch = NaiveDate::from_ymd_opt(1899, 12, 31)
        .expect("HEC epoch")
        .and_time(NaiveTime::MIN);
    let first = (start - epoch).num_seconds();
    let last = (end - epoch).num_seconds();
    let count = usize::try_from((last - first) / 1800 + 1)?;
    let mut reader = Dss7File::open(&dss)?;
    let catalog = reader.catalog()?;
    let options = TsReadOptions {
        window: Some(TsWindow {
            start: first,
            end: last,
        }),
        trim_missing: false,
    };
    let decoded = reader.read_ts_with_catalog(&catalog, pathname.as_bytes(), &options)?;
    let values = decoded.ts.values.to_f64();
    if !decoded.ts.units.eq_ignore_ascii_case("CFS")
        || decoded.ts.data_type != "INST-VAL"
        || decoded.meta.pattern
        || decoded.ts.times.len() != count
        || values.len() != count
        || decoded.ts.times.last() != Some(&last)
    {
        return Err(invalid(&format!(
            "unsupported 6.6 DSS7 inflow series ({} {} {} samples)",
            decoded.ts.units,
            decoded.ts.data_type,
            values.len()
        ))
        .into());
    }
    let mut rows = Vec::with_capacity(count * 2);
    for (i, (&t, q)) in decoded.ts.times.iter().zip(values).enumerate() {
        if t != first + i64::try_from(i)? * 1800
            || !q.is_finite()
            || !(0.0..=f64::from(f32::MAX)).contains(&q)
        {
            return Err(invalid("invalid UPGU3 time or discharge").into());
        }
        rows.extend([((t - first) as f64 / 86_400.) as f32, q as f32]);
    }
    Ok(rows)
}

pub(crate) fn append(enc: &mut Encoder<'_>, schema: &mut Value, sources: &ProjectSources) -> R<()> {
    let midg = sources.project.ends_with("MIDG02.prj");
    let area = if midg { "Perimeter 1" } else { "UPGU3_2DArea" };
    let geom = hdf5_reader::Hdf5File::open(&sources.geometry_hdf)?;
    let node = area_node(&geom, area)?;
    let mut bindings = external_faces::read(&geom, area)?;
    let plan = fs::read_to_string(&sources.plan)?;
    let (start, end) = parse_dates(&plan)?;
    let flow = fs::read_to_string(&sources.unsteady)?;
    // The MIDG02 project description uses a Windows-1252 dash.
    let project = crate::source::read_ras_text(&sources.project)?;
    junction_hdf::append_plan_text(enc, schema, sources, "Mapping Interval", &project)?;
    if value(&plan, "Computation Time Step Use Courant")? != "-1"
        || value(&plan, "Computation Time Step Residence Courant")? != "0"
    {
        return Err(invalid("expected representative-length Courant control").into());
    }
    let info = schema["groups"]
        .as_array_mut()
        .and_then(|g| {
            g.iter_mut()
                .find(|o| o["name"] == "/Plan Data/Plan Information")
        })
        .and_then(|g| g["attrs"].as_array_mut())
        .ok_or_else(|| invalid("missing plan information"))?;
    for key in [
        "Computation Time Step Max Courant",
        "Computation Time Step Min Courant",
    ] {
        info.push(enc.f32s(key, &[value(&plan, key)?.parse()?], None)?);
    }
    for key in [
        "Computation Time Step Count To Double",
        "Computation Time Step Max Doubling",
        "Computation Time Step Max Halving",
    ] {
        info.push(enc.i32s(key, &[value(&plan, key)?.parse()?], false)?);
    }
    info.push(enc.string(
        "Computation Time Courant Method",
        &["Representative Length/Velocity"],
        false,
    )?);
    weise_plan::append_2d_parameters(enc, &plan, schema, &[area])?;
    let normal = format!("{CONDITIONS}/Normal Depths");
    let inflow = format!("{CONDITIONS}/Flow Hydrographs");
    let groups = schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing 6.6 groups"))?;
    groups.push(group(&normal, vec![]));
    if !midg {
        groups.push(group(&inflow, vec![]));
    }
    let datasets = schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing 6.6 datasets"))?;
    let mut n = 0;
    let mut q = 0;
    for block in flow.split("\nBoundary Location=").skip(1) {
        let loc = block
            .lines()
            .next()
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .collect::<Vec<_>>();
        let ["", "", "", "", "", a, "", label, ""] = loc.as_slice() else {
            return Err(invalid("unexpected 6.6 boundary location").into());
        };
        if *a != area {
            return Err(invalid("boundary refers to another flow area").into());
        }
        let binding = bindings
            .remove(*label)
            .ok_or_else(|| invalid(&format!("unbound 6.6 boundary {label}")))?;
        let mut attrs = wa2_event::binding_attrs(enc, label, binding)?;
        attrs.extend([
            enc.string("2D Flow Area", &[area], false)?,
            enc.i32s("Node Index", &[node], false)?,
        ]);
        if let Ok(raw) = value(block, "Friction Slope") {
            let name = format!("{normal}/2D: {area} BCLine: {label}");
            attrs.push(enc.string("BC Line WS", &["Multiple"], false)?);
            datasets.push(dataset(
                enc.f32s(&name, &[normal_depth(raw)?], Some(vec![1]))?,
                attrs,
            ));
            n += 1;
        } else if !midg && *label == "Inflow_from_UPGU2" {
            let rows = read_inflow(sources, block, start, end)?;
            let name = format!("{inflow}/2D: {area} BCLine: {label}");
            attrs.extend([
                enc.string("Interval", &["Days"], false)?,
                enc.string("Data Type", &["INST-VAL"], false)?,
                enc.string("Start Date", &[&event_date(start)], false)?,
                enc.string("End Date", &[&event_date(end)], false)?,
                enc.f32s(
                    "EG Slope For Distributing Flow",
                    &[value(block, "Flow Hydrograph Slope")?.parse()?],
                    None,
                )?,
            ]);
            datasets.push(dataset(
                enc.f32s(&name, &rows, Some(vec![rows.len() / 2, 2]))?,
                attrs,
            ));
            q += 1;
        } else {
            return Err(invalid("unsupported 6.6 boundary").into());
        }
    }
    if !bindings.is_empty() || (n, q) != if midg { (36, 0) } else { (3, 1) } {
        return Err(invalid("unexpected 6.6 Texas boundary inventory").into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn texas_requires_positive_finite_normal_depth_and_zero_flag() {
        assert_eq!(normal_depth("0.005,0").unwrap(), 0.005);
        for invalid in ["1", "1,1", "0,0", "-0.1,0", "NaN,0", "inf,0", "1,0,0"] {
            assert!(normal_depth(invalid).is_err());
        }
    }
}
