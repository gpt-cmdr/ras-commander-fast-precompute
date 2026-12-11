//! Verify host-dependent structure edit stamps in a native 7.0.2 geometry HDF.
//!
//! HEC-RAS 7.0.2 writes each structure's `Last Edited` as the earlier of the
//! authored `Node Last Edited Time` and the geometry text's modification time,
//! converted to wall-clock time with the compiling host's current UTC bias. The
//! same local modification time is written as the `/Geometry` `Geometry Time`
//! attribute. The stamp therefore depends on how the inputs were staged and on
//! the host's time zone, not on the model.
//!
//! Admission masks these stamps out of the geometry fingerprint and derives each
//! one again from the staged inputs: the authored text value, the staged
//! geometry text modification time, and the UTC offset that `Geometry Time`
//! implies for that modification time. Any stamp that does not follow the rule
//! refuses the geometry.

use crate::{R, geometry_source, invalid, source::read_ras_text};
use chrono::{DateTime, NaiveDateTime};
use hdf5_reader::Hdf5File;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

const STRUCTURES: &str = "/Geometry/Structures/Attributes";
const EDITED: &str = "Last Edited";
const STAMP: &str = "%d%b%Y %H:%M:%S";
const AUTHORED: &str = "%b/%d/%Y %H:%M:%S";
/// Real UTC offsets lie within +/-14 h and are whole quarter hours.
const MAX_OFFSET_SECONDS: i64 = 14 * 3600;
const OFFSET_STEP_SECONDS: i64 = 900;

pub(crate) struct Verified {
    /// Fingerprint of the exported schema with structure edit stamps masked.
    pub fingerprint: String,
    pub evidence: Value,
}

pub(crate) fn verify(
    schema: &Value,
    directory: &Path,
    geometry: &Path,
    geometry_hdf: &Path,
) -> R<Verified> {
    let geometry_time = parse_stamp(&geometry_time(schema, directory)?)?;
    let modified_utc = whole_second_utc(fs::metadata(geometry)?.modified()?)?;
    let offset = (geometry_time - modified_utc).num_seconds();
    if offset.abs() > MAX_OFFSET_SECONDS || offset % OFFSET_STEP_SECONDS != 0 {
        return Err(invalid(&geometry_time_refusal_message(
            &geometry_time.format(STAMP).to_string(),
            &modified_utc.format(STAMP).to_string(),
        ))
        .into());
    }

    let authored = authored_edits(&read_ras_text(geometry)?)?;
    let file = Hdf5File::open(geometry_hdf)?;
    let dataset = file.dataset(STRUCTURES)?;
    let (row_width, start, width) = geometry_source::compound(&dataset, EDITED)?;
    let fields = ["River", "Reach", "RS"].map(|name| geometry_source::compound(&dataset, name));
    let bytes = dataset.read_raw_bytes()?;
    if row_width == 0 || !bytes.len().is_multiple_of(row_width) {
        return Err(invalid("invalid structure attribute rows").into());
    }
    let mut structures = Vec::new();
    for row in bytes.chunks_exact(row_width) {
        let mut key = [""; 3];
        for (slot, field) in key.iter_mut().zip(&fields) {
            let (_, offset, width) = field
                .as_ref()
                .map_err(|_| invalid("missing structure location"))?;
            *slot = geometry_source::trim_field(&row[*offset..*offset + *width])?;
        }
        let authored = *authored
            .get(&key.map(str::to_owned))
            .ok_or_else(|| invalid("structure without an authored Node Last Edited Time"))?;
        let (expected, source) = if modified_local_is_earlier(geometry_time, authored) {
            (geometry_time, "geometry text modification time")
        } else {
            (authored, "authored")
        };
        let written = geometry_source::trim_field(&row[start..start + width])?;
        if written != expected.format(STAMP).to_string() {
            return Err(invalid(
                "structure Last Edited does not follow min(authored, local geometry text modification time)",
            )
            .into());
        }
        structures.push(json!({
            "river": key[0],
            "reach": key[1],
            "rs": key[2],
            "authored": authored.format(STAMP).to_string(),
            "last_edited": written,
            "source": source,
        }));
    }

    let fingerprint = masked_fingerprint(schema, directory, row_width, start, width)?;
    Ok(Verified {
        fingerprint,
        evidence: json!({
            "rule": "Last Edited = min(authored Node Last Edited Time, local geometry text mtime)",
            "geometry_text_mtime_utc": modified_utc.format(STAMP).to_string(),
            "geometry_time": geometry_time.format(STAMP).to_string(),
            "implied_utc_offset_seconds": offset,
            "structures": structures,
        }),
    })
}

/// The refusal text for a geometry file whose modified time does not fit the geometry HDF's
/// `Geometry Time`. It names both times, says what is wrong in plain words and how to fix it.
/// The CLI reports it as `input.refused`; the words are chosen so no key classifier matches
/// them (the CLI test pins that).
pub fn geometry_time_refusal_message(geometry_time: &str, modified_utc: &str) -> String {
    format!(
        "the geometry file's modified time ({modified_utc} UTC) is out of step with the Geometry Time \
         recorded in the geometry HDF ({geometry_time}); no whole-quarter-hour UTC offset reconciles \
         them, which usually means the project was copied without its modified times. Copy the \
         project with modified times preserved, or recompute the geometry in HEC-RAS"
    )
}

/// HEC-RAS 7.0.2 truncates the file time to whole seconds (it never rounds):
/// 44 stock natives with a fractional mtime of 0.5 s or more all write
/// the truncated second as `Geometry Time`.
fn whole_second_utc(modified: SystemTime) -> R<NaiveDateTime> {
    let since = modified
        .duration_since(UNIX_EPOCH)
        .map_err(|_| invalid("geometry text modification time precedes 1970"))?;
    Ok(DateTime::from_timestamp(i64::try_from(since.as_secs())?, 0)
        .ok_or_else(|| invalid("invalid geometry text modification time"))?
        .naive_utc())
}

fn modified_local_is_earlier(local_mtime: NaiveDateTime, authored: NaiveDateTime) -> bool {
    local_mtime < authored
}

fn parse_stamp(text: &str) -> R<NaiveDateTime> {
    NaiveDateTime::parse_from_str(text, STAMP)
        .map_err(|_| invalid("invalid HEC-RAS timestamp").into())
}

fn geometry_time(schema: &Value, directory: &Path) -> R<String> {
    let path = schema["groups"]
        .as_array()
        .and_then(|groups| groups.iter().find(|group| group["name"] == "/Geometry"))
        .and_then(|group| group["attrs"].as_array())
        .and_then(|attrs| attrs.iter().find(|attr| attr["name"] == "Geometry Time"))
        .and_then(|attr| attr["data"].as_str())
        .ok_or_else(|| invalid("missing exported Geometry Time"))?;
    Ok(geometry_source::trim_field(&fs::read(directory.join(path))?)?.to_owned())
}

/// Map (river, reach, station) to the authored `Node Last Edited Time`.
fn authored_edits(text: &str) -> R<BTreeMap<[String; 3], NaiveDateTime>> {
    let mut edits = BTreeMap::new();
    let (mut river, mut reach, mut station) = (String::new(), String::new(), None::<String>);
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key.trim_end() {
            "River Reach" => {
                let (name, segment) = value
                    .split_once(',')
                    .ok_or_else(|| invalid("invalid River Reach record"))?;
                (river, reach, station) = (name.trim().into(), segment.trim().into(), None);
            }
            "Type RM Length L Ch R" => {
                station = Some(
                    value
                        .split(',')
                        .nth(1)
                        .ok_or_else(|| invalid("invalid node record"))?
                        .trim()
                        .into(),
                );
            }
            "Node Last Edited Time" => {
                let Some(station) = station.take() else {
                    continue;
                };
                let stamp = NaiveDateTime::parse_from_str(value.trim(), AUTHORED)
                    .map_err(|_| invalid("invalid Node Last Edited Time"))?;
                if edits
                    .insert([river.clone(), reach.clone(), station], stamp)
                    .is_some()
                {
                    return Err(invalid("duplicate node edit time").into());
                }
            }
            _ => {}
        }
    }
    Ok(edits)
}

fn masked_fingerprint(
    schema: &Value,
    directory: &Path,
    row_width: usize,
    start: usize,
    width: usize,
) -> R<String> {
    let mut schema = schema.clone();
    let item = schema["datasets"]
        .as_array_mut()
        .and_then(|items| items.iter_mut().find(|item| item["name"] == STRUCTURES))
        .ok_or_else(|| invalid("missing exported structure attributes"))?;
    let path = item["data"]
        .as_str()
        .ok_or_else(|| invalid("missing exported structure attribute payload"))?;
    let mut bytes = fs::read(directory.join(path))?;
    if !bytes.len().is_multiple_of(row_width) || start + width > row_width {
        return Err(invalid("invalid exported structure attribute rows").into());
    }
    for row in bytes.chunks_exact_mut(row_width) {
        row[start..start + width].fill(0);
    }
    // `directory` is the per-build schema export under the compiler's temporary
    // stage directory, so the masked payload never reaches an input or output.
    let masked = "structure-attributes-without-edit-dates.bin";
    fs::write(directory.join(masked), bytes)?;
    item["data"] = Value::String(masked.into());
    geometry_source::schema_fingerprint(&schema, directory)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "River Reach=Beaver Creek    ,Kentwood        \n\
Type RM Length L Ch R = 1 ,5.99    ,73.33,100,66.67\n\
Node Last Edited Time=Apr/10/2000 14:16:22\n\
Type RM Length L Ch R = 6 ,5.4     ,,,\n\
Node Last Edited Time=Mar/10/2008 16:53:22\n";

    #[test]
    fn authored_edits_are_keyed_by_river_reach_and_station() -> R<()> {
        let edits = authored_edits(TEXT)?;
        let key = ["Beaver Creek", "Kentwood", "5.4"].map(str::to_owned);
        assert_eq!(edits[&key].format(STAMP).to_string(), "10Mar2008 16:53:22");
        assert_eq!(edits.len(), 2);
        Ok(())
    }

    #[test]
    fn mtime_refusal_says_what_is_wrong_and_how_to_fix_it() {
        let message = geometry_time_refusal_message("30Nov2026 21:34:09", "01Dec2026 09:23:07");
        assert!(message.contains("geometry file's modified time (01Dec2026 09:23:07 UTC)"));
        assert!(message.contains("Geometry Time"));
        assert!(message.contains("30Nov2026 21:34:09"));
        assert!(message.contains("project with modified times preserved"));
        assert!(message.contains("recompute the geometry in HEC-RAS"));
        assert!(!message.contains('\n'));
    }

    #[test]
    fn modification_time_is_truncated_not_rounded() -> R<()> {
        use std::time::Duration;
        // BaldEDmbrk.g02 (simplified physical breach, p01): mtime 12:21:42.997Z,
        // native Geometry Time 01Dec2026 07:21:42 (EST), not 07:21:43.
        let utc = parse_stamp("01Dec2026 12:21:42")?;
        let seconds = u64::try_from(utc.and_utc().timestamp())?;
        let mtime = UNIX_EPOCH + Duration::new(seconds, 997_000_000);
        assert_eq!(whole_second_utc(mtime)?, utc);
        Ok(())
    }

    #[test]
    fn clamp_keeps_the_earlier_wall_clock() -> R<()> {
        let authored = parse_stamp("10Mar2008 16:53:22")?;
        // Staging on win702-d: copied 30Nov2026, so the authored stamp is earlier.
        assert!(!modified_local_is_earlier(
            parse_stamp("30Nov2026 21:34:09")?,
            authored
        ));
        // Staging on win702-c: archive mtime 17:53:26Z at the current CST bias.
        assert!(modified_local_is_earlier(
            parse_stamp("10Mar2008 11:53:26")?,
            authored
        ));
        Ok(())
    }
}
