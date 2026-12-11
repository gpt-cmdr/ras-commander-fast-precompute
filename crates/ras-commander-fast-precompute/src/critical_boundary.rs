//! Authored critical-boundary settings for 1D flow and point lateral inflow hydrographs.
//!
//! HEC-RAS 7.0.2 carries two independent pre-compute products from the
//! `Is Critical Boundary` / `Critical Boundary Flow` pair of a flow-file boundary:
//!
//! * the `.b##` hydrograph record ends with a limit card after its ordinates. The
//!   card is the authored change threshold when the boundary is critical and the
//!   ` 3.4E+38` sentinel otherwise, even when a threshold value is authored;
//! * a flow hydrograph's HDF dataset carries a scalar float32 `Critical Flow`
//!   attribute whenever a threshold value is authored, whether or not the
//!   boundary is critical. Lateral inflows have no HDF hydrograph dataset.
//!
//! Qualified against the Toro Negro Lower p01, p03, p06 and p07 native 7.0.2
//! pre-solve bundles, and against the 85 stock flow hydrographs that author no
//! threshold and carry no attribute.

use crate::{
    CONDITIONS, Encoder, R,
    bald_eagle_1d::boundary::time_rows,
    dataset, event_date, group, invalid, invoke_writer, parse_dates, read_series,
    source::{assessment, read_ras_text},
    stage_publication,
    stock_1d_execution::{columns, series_field},
};
use serde_json::{Value, json};
use std::{fmt::Write, fs, path::Path};

pub(crate) const NO_LIMIT: &str = " 3.4E+38";

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CriticalSetting {
    pub(crate) critical: bool,
    pub(crate) flow: Option<f32>,
}

impl CriticalSetting {
    /// Reads the pair from one boundary block. Absent keys mean a non-critical
    /// boundary with no threshold; a critical boundary must author a threshold.
    pub(crate) fn read(body: &str) -> R<Self> {
        let critical = match single(body, "Is Critical Boundary")? {
            None | Some("False") => false,
            Some("True") => true,
            Some(_) => return Err(invalid("invalid Is Critical Boundary flag").into()),
        };
        let flow = match single(body, "Critical Boundary Flow")? {
            None | Some("") => None,
            Some(text) => {
                let value: f32 = text.parse()?;
                // Zero or negative thresholds have no qualified native witness.
                if !value.is_finite() || value <= 0.0 {
                    return Err(invalid("unqualified critical boundary flow").into());
                }
                Some(value)
            }
        };
        if critical && flow.is_none() {
            return Err(invalid("critical boundary without a change threshold").into());
        }
        Ok(Self { critical, flow })
    }

    /// The `.b##` card that follows the hydrograph ordinates, without a newline.
    pub(crate) fn limit_card(&self) -> R<String> {
        match (self.critical, self.flow) {
            (true, Some(flow)) => series_field(flow),
            _ => Ok(NO_LIMIT.to_owned()),
        }
    }

    /// The flow-hydrograph HDF attribute, present whenever a threshold is authored.
    pub(crate) fn hdf_attribute(&self, enc: &mut Encoder<'_>) -> R<Option<Value>> {
        self.flow
            .map(|flow| enc.f32s("Critical Flow", &[flow], None))
            .transpose()
    }
}

fn single<'a>(body: &'a str, key: &str) -> R<Option<&'a str>> {
    let mut found = body.lines().filter_map(|line| {
        let (name, item) = line.split_once('=')?;
        (name.trim() == key).then_some(item.trim())
    });
    let first = found.next();
    if found.next().is_some() {
        return Err(invalid(&format!("multiple {key} records")).into());
    }
    Ok(first)
}

struct Reach<'a> {
    river: &'a str,
    name: &'a str,
    stations: Vec<&'a str>,
}

impl<'a> Reach<'a> {
    fn read(geometry: &'a str) -> R<Self> {
        let mut reaches = geometry
            .lines()
            .filter_map(|line| line.strip_prefix("River Reach="));
        let header = reaches
            .next()
            .ok_or_else(|| invalid("missing geometry reach"))?;
        if reaches.next().is_some() {
            return Err(invalid("critical boundary components require one reach").into());
        }
        let (river, name) = header
            .split_once(',')
            .ok_or_else(|| invalid("invalid geometry reach header"))?;
        let mut stations = Vec::new();
        for line in geometry.lines() {
            let Some(record) = line.strip_prefix("Type RM Length L Ch R =") else {
                continue;
            };
            let mut fields = record.split(',').map(str::trim);
            if fields.next() != Some("1") {
                return Err(
                    invalid("critical boundary components require cross sections only").into(),
                );
            }
            let station = fields
                .next()
                .filter(|station| !station.is_empty())
                .ok_or_else(|| invalid("missing cross-section station"))?;
            if stations.contains(&station) {
                return Err(invalid("duplicate cross-section station").into());
            }
            stations.push(station);
        }
        if stations.len() < 2 {
            return Err(invalid("critical boundary components require two cross sections").into());
        }
        Ok(Self {
            river: river.trim(),
            name: name.trim(),
            stations,
        })
    }

    fn node(&self, river: &str, reach: &str, station: &str) -> R<usize> {
        if river != self.river || reach != self.name {
            return Err(invalid("boundary outside the geometry reach").into());
        }
        self.stations
            .iter()
            .position(|item| *item == station)
            .map(|index| index + 1)
            .ok_or_else(|| invalid("boundary station is not a cross section").into())
    }
}

enum Kind {
    Flow,
    Lateral,
}

struct Boundary<'a> {
    kind: Kind,
    river: &'a str,
    reach: &'a str,
    station: &'a str,
    minutes: usize,
    values: Vec<f32>,
    setting: CriticalSetting,
}

pub(crate) fn minutes(interval: &str) -> R<usize> {
    let (count, unit) = interval
        .find(|c: char| !c.is_ascii_digit())
        .map(|at| interval.split_at(at))
        .ok_or_else(|| invalid("invalid boundary interval"))?;
    let scale = match unit {
        "MIN" => 1,
        "HOUR" => 60,
        _ => return Err(invalid("unsupported boundary interval").into()),
    };
    Ok(count.parse::<usize>()? * scale)
}

fn adjustment(body: &str, suffix: &str) -> R<Option<f32>> {
    let mut found = body.lines().filter_map(|line| {
        let (name, item) = line.split_once('=')?;
        name.trim().ends_with(suffix).then_some(item.trim())
    });
    let first = found.next();
    if found.next().is_some() {
        return Err(invalid(&format!("multiple {suffix} records")).into());
    }
    let value = first
        .filter(|item| !item.is_empty())
        .map(str::parse::<f32>)
        .transpose()?;
    if value.is_some_and(|item| !item.is_finite()) {
        return Err(invalid("nonfinite boundary adjustment").into());
    }
    Ok(value)
}

/// An inline hydrograph with its authored `QMult` and `QMin` applied in float32.
pub(crate) fn adjusted_series(body: &str, key: &str) -> R<Vec<f32>> {
    let multiplier = adjustment(body, "QMult")?.unwrap_or(1.0);
    let minimum = adjustment(body, "QMin")?;
    read_series(body, key)?
        .into_iter()
        .map(|item| {
            let adjusted = item * multiplier;
            if !adjusted.is_finite() {
                return Err(invalid("nonfinite hydrograph ordinate").into());
            }
            Ok(minimum.map_or(adjusted, |floor| adjusted.max(floor)))
        })
        .collect()
}

fn boundaries(flow: &str) -> R<Vec<Boundary<'_>>> {
    let mut items = Vec::new();
    for block in flow.split("\nBoundary Location=").skip(1) {
        let (line, body) = block.split_once('\n').unwrap_or((block, ""));
        let body = body
            .split_once("\nBoundary Location=")
            .map_or(body, |(head, _)| head);
        let (kind, key) = if single(body, "Flow Hydrograph")?.is_some() {
            (Kind::Flow, "Flow Hydrograph")
        } else if single(body, "Lateral Inflow Hydrograph")?.is_some() {
            (Kind::Lateral, "Lateral Inflow Hydrograph")
        } else if single(body, "Uniform Lateral Inflow Hydrograph")?.is_some() {
            return Err(invalid("uniform lateral inflows are not qualified").into());
        } else {
            // Stage, normal-depth and empty location records carry no critical card.
            continue;
        };
        let fields = line.split(',').map(str::trim).collect::<Vec<_>>();
        let [river, reach, station, rest @ ..] = fields.as_slice() else {
            return Err(invalid("invalid boundary location").into());
        };
        if rest.iter().any(|item| !item.is_empty()) {
            return Err(invalid("only point river-station boundaries are qualified").into());
        }
        if single(body, "Use DSS")? != Some("False")
            || single(body, "Use Fixed Start Time")? != Some("False")
        {
            return Err(invalid("only inline unfixed hydrographs are qualified").into());
        }
        let interval = single(body, "Interval")?.ok_or_else(|| invalid("missing Interval"))?;
        let values = adjusted_series(body, key)?;
        items.push(Boundary {
            kind,
            river,
            reach,
            station,
            minutes: minutes(interval)?,
            values,
            setting: CriticalSetting::read(body)?,
        });
    }
    Ok(items)
}

/// HDF hydrograph rows of `[days, value]`. Native 7.0.2 forms the offset in
/// float64 hours, rounds it to float32, and divides by 24 in float32. This equals
/// `series_rows` for whole and quarter-hour intervals, but differs by one ulp on
/// 120 of the 421 six-minute Toro Negro rows.
pub(crate) fn day_rows(series: &[f32], minutes: usize, duration: i64) -> R<Vec<f32>> {
    let step = i64::try_from(minutes)? * 60;
    if minutes == 0 || duration < 0 || duration % step != 0 {
        return Err(invalid("hydrograph requires an interval-aligned event window").into());
    }
    let count = usize::try_from(duration / step + 1)?;
    let series = series
        .get(..count)
        .ok_or_else(|| invalid("short inline boundary series"))?;
    let hours = minutes as f64 / 60.0;
    Ok(series
        .iter()
        .enumerate()
        .flat_map(|(index, value)| [(index as f64 * hours) as f32 / 24.0, *value])
        .collect())
}

/// The `.b##` upstream flow record and complete lateral-inflow block, with LF
/// line endings: the flag line through the upstream limit card, then the
/// "Lateral Inflows, ..." header through the last lateral limit card.
pub(crate) fn records(flow_text: &str, geometry_text: &str, plan_text: &str) -> R<String> {
    records_for(flow_text, plan_text, &Reach::read(geometry_text)?)
}

/// As [`records`] for a reach whose node list is supplied by the caller. Node numbers
/// follow the list, so an inline structure counts as a node. The upstream hydrograph is
/// at the first node, and a lateral inflow must sit at a node that has a successor.
pub(crate) fn records_for_nodes(
    flow_text: &str,
    plan_text: &str,
    river: &str,
    name: &str,
    stations: &[&str],
) -> R<String> {
    let mut unique = stations.to_vec();
    unique.sort_unstable();
    unique.dedup();
    if stations.len() < 2 || unique.len() != stations.len() {
        return Err(invalid("critical boundary components require unique nodes").into());
    }
    records_for(
        flow_text,
        plan_text,
        &Reach {
            river,
            name,
            stations: stations.to_vec(),
        },
    )
}

fn records_for(flow_text: &str, plan_text: &str, reach: &Reach<'_>) -> R<String> {
    let (start, end) = parse_dates(plan_text)?;
    let duration = (end - start).num_seconds();
    let items = boundaries(flow_text)?;
    let upstream = upstream_of(&items, reach)?;
    let mut text = String::new();
    text.push_str("       F       F       T       F       F               F\n");
    writeln!(
        text,
        "Upstream Flow Hydrograph - River: {}  Reach: {}  RS: {}",
        upstream.river, upstream.reach, upstream.station
    )?;
    time_rows(&mut text, &upstream.values, upstream.minutes, duration)?;
    writeln!(text, "{}", upstream.setting.limit_card()?)?;

    let laterals = items
        .iter()
        .filter(|item| matches!(item.kind, Kind::Lateral))
        .collect::<Vec<_>>();
    text.push_str("Lateral Inflows, Ungaged Lateral Inflows, Outlet TS, and Observed DSS\n");
    columns(&mut text, &[&laterals.len().to_string(), "0", "0", "0"])?;
    for lateral in &laterals {
        let node = reach.node(lateral.river, lateral.reach, lateral.station)?;
        let next = reach
            .stations
            .get(node)
            .ok_or_else(|| invalid("point lateral inflow at the downstream cross section"))?;
        columns(&mut text, &[&node.to_string(), "0", "F", "F", "", "", "F"])?;
        writeln!(
            text,
            "Lateral Inflow Time Series - River: {}  Reach: {}  RS: {} to {next}",
            lateral.river, lateral.reach, lateral.station
        )?;
        time_rows(&mut text, &lateral.values, lateral.minutes, duration)?;
        writeln!(text, "{}", lateral.setting.limit_card()?)?;
    }

    Ok(text)
}

fn upstream_of<'b, 'a>(items: &'b [Boundary<'a>], reach: &Reach<'_>) -> R<&'b Boundary<'a>> {
    let upstream = items
        .iter()
        .filter(|item| matches!(item.kind, Kind::Flow))
        .collect::<Vec<_>>();
    let [upstream] = upstream.as_slice() else {
        return Err(
            invalid("critical boundary components require one upstream flow hydrograph").into(),
        );
    };
    if reach.node(upstream.river, upstream.reach, upstream.station)? != 1 {
        return Err(invalid("flow hydrograph is not at the upstream cross section").into());
    }
    Ok(upstream)
}

pub(crate) fn build_components(
    plan: &Path,
    flow: &Path,
    geometry: &Path,
    writer: &Path,
    destination: &Path,
) -> R<()> {
    let identities = [plan, flow, geometry]
        .map(assessment)
        .into_iter()
        .collect::<R<Vec<_>>>()?;
    let plan_text = read_ras_text(plan)?;
    let flow_text = read_ras_text(flow)?;
    let geometry_text = read_ras_text(geometry)?;
    let (start, end) = parse_dates(&plan_text)?;
    let duration = (end - start).num_seconds();
    let reach = Reach::read(&geometry_text)?;
    let items = boundaries(&flow_text)?;
    let upstream = upstream_of(&items, &reach)?;
    let text = records(&flow_text, &geometry_text, &plan_text)?;

    let (_lock, stage) = stage_publication(destination)?;
    let schema_dir = stage.path().join("schema");
    let bundle = stage.path().join("components");
    fs::create_dir(&schema_dir)?;
    fs::create_dir(&bundle)?;
    let mut enc = Encoder {
        dir: &schema_dir,
        next: 0,
    };
    let rows = day_rows(&upstream.values, upstream.minutes, duration)?;
    let mut attrs = upstream
        .setting
        .hdf_attribute(&mut enc)?
        .into_iter()
        .collect::<Vec<_>>();
    attrs.extend([
        enc.string("Start Date", &[&event_date(start)], false)?,
        enc.string("End Date", &[&event_date(end)], false)?,
        enc.string("Interval", &["Days"], false)?,
        enc.string("Data Type", &["INST-VAL"], false)?,
        enc.i32s("Node Index", &[1], false)?,
        enc.string("River", &[upstream.river], false)?,
        enc.string("Reach", &[upstream.reach], false)?,
        enc.string("RS", &[upstream.station], false)?,
    ]);
    let path = format!(
        "{CONDITIONS}/Flow Hydrographs/River: {}  Reach: {}  RS: {}",
        upstream.river, upstream.reach, upstream.station
    );
    let schema = json!({
        "groups": [
            group("/", vec![]),
            group("/Event Conditions", vec![]),
            group("/Event Conditions/Unsteady", vec![]),
            group(CONDITIONS, vec![]),
            group(&format!("{CONDITIONS}/Flow Hydrographs"), vec![]),
        ],
        "datasets": [dataset(enc.f32s(&path, &rows, Some(vec![rows.len() / 2, 2]))?, attrs)],
    });
    let spec = schema_dir.join("critical-boundaries.json");
    fs::write(&spec, serde_json::to_vec(&schema)?)?;
    let hdf_name = "critical-boundaries.hdf";
    let boundary_name = "critical-boundaries.b";
    invoke_writer(writer, &[&spec, &bundle.join(hdf_name)])?;
    fs::write(bundle.join(boundary_name), text.replace('\n', "\r\n"))?;
    let outputs = [hdf_name, boundary_name]
        .into_iter()
        .map(|name| {
            let mut item = assessment(&bundle.join(name))?;
            item["path"] = json!(name);
            Ok(item)
        })
        .collect::<R<Vec<_>>>()?;
    for (path, identity) in [plan, flow, geometry].iter().zip(&identities) {
        if assessment(path)? != *identity {
            return Err(invalid("source changed during bundle staging").into());
        }
    }
    let receipt = json!({
        "schema_version": 1,
        "profile": "critical-boundary-components",
        "scope": "1D upstream flow hydrograph HDF dataset with its Critical Flow attribute, and the .b## upstream flow and point lateral inflow records with their critical limit cards",
        "inputs": {"plan": identities[0], "unsteady": identities[1], "geometry": identities[2]},
        "outputs": outputs,
    });
    fs::write(
        bundle.join("build-receipt.json"),
        serde_json::to_vec_pretty(&receipt)?,
    )?;
    fs::rename(bundle, destination)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setting(flag: &str, flow: &str) -> R<CriticalSetting> {
        CriticalSetting::read(&format!(
            "Is Critical Boundary={flag}\nCritical Boundary Flow={flow}\n"
        ))
    }

    #[test]
    fn limit_card_follows_the_critical_flag() -> R<()> {
        assert_eq!(setting("True", "500")?.limit_card()?, "     500");
        assert_eq!(setting("True", "50")?.limit_card()?, "      50");
        // TN01 upstream and TN03 RS 11 author a threshold on a non-critical boundary.
        assert_eq!(setting("False", "500")?.limit_card()?, NO_LIMIT);
        assert_eq!(setting("False", "")?.limit_card()?, NO_LIMIT);
        assert_eq!(
            CriticalSetting::read("Interval=1HOUR\n")?.limit_card()?,
            NO_LIMIT
        );
        Ok(())
    }

    #[test]
    fn threshold_value_is_kept_without_the_flag() -> R<()> {
        assert_eq!(setting("False", "500")?.flow, Some(500.0));
        assert_eq!(setting("False", "")?.flow, None);
        Ok(())
    }

    #[test]
    fn unqualified_settings_are_rejected() {
        assert!(setting("True", "").is_err());
        assert!(setting("True", "0").is_err());
        assert!(setting("False", "-5").is_err());
        assert!(setting("Maybe", "500").is_err());
        assert!(
            CriticalSetting::read(
                "Is Critical Boundary=True\nIs Critical Boundary=True\nCritical Boundary Flow=5\n"
            )
            .is_err()
        );
    }

    #[test]
    fn day_offsets_follow_native_rounding() -> R<()> {
        let rows = day_rows(&[1.0; 11], 6, 3600)?;
        // Row 9 of the Toro Negro hydrographs: 0.9 h is 0x3d19999a, not 0x3d199999.
        assert_eq!(rows[18].to_bits(), 1_025_087_897);
        assert!(day_rows(&[1.0; 3], 6, 3600).is_err());
        Ok(())
    }

    #[test]
    fn intervals_and_reach_nodes() -> R<()> {
        assert_eq!(minutes("6MIN")?, 6);
        assert_eq!(minutes("1HOUR")?, 60);
        assert!(minutes("1DAY").is_err());
        let geometry = "River Reach=A  ,B  \nType RM Length L Ch R = 1 ,12      ,1\nType RM Length L Ch R = 1 ,1.5*    ,1\nType RM Length L Ch R = 1 ,1       ,1\n";
        let reach = Reach::read(geometry)?;
        assert_eq!(reach.node("A", "B", "1.5*")?, 2);
        assert!(reach.node("A", "C", "1").is_err());
        assert!(Reach::read(&geometry.replace("= 1 ,1.5*", "= 3 ,1.5*")).is_err());
        Ok(())
    }

    #[test]
    fn explicit_nodes_count_a_structure_in_lateral_numbering() -> R<()> {
        let series = |label: &str, value: &str| format!("{label}= 2 \n{value:>8}{value:>8}\n");
        let tail = "DSS Path=\nUse DSS=False\nUse Fixed Start Time=False\nIs Critical Boundary=False\nCritical Boundary Flow=\n";
        let at = |station: &str| {
            format!(
                "Boundary Location=R  ,A  ,{station:<8},        ,                ,                ,      \nInterval=1HOUR\n"
            )
        };
        let flow = format!(
            "Use Restart= 0 \n{}{}{tail}{}{}{tail}",
            at("10"),
            series("Flow Hydrograph", "5"),
            at("3"),
            series("Lateral Inflow Hydrograph", "2"),
        );
        let plan = "Simulation Date=15AUG1998,0000,15AUG1998,0100\n";
        let stations = ["10", "8", "5.5", "3", "1"];
        let text = records_for_nodes(&flow, plan, "R", "A", &stations)?;
        // The station list includes the structure, so the lateral at "3" is node 4.
        let row = format!(
            "{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}\n",
            "4", "0", "F", "F", "", "", "F"
        );
        assert!(text.contains(&row));
        assert!(text.contains("Lateral Inflow Time Series - River: R  Reach: A  RS: 3 to 1\n"));
        assert!(records_for_nodes(&flow, plan, "R", "A", &["10", "3", "3", "1"]).is_err());
        assert!(records_for_nodes(&flow, plan, "R", "A", &["10"]).is_err());
        // A lateral at the last node has no successor.
        assert!(records_for_nodes(&flow, plan, "R", "A", &["10", "8", "3"]).is_err());
        Ok(())
    }
}
