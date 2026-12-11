//! Validate a 1D geometry refresh against its frozen primary geometry.

use crate::{R, geometry_source, invalid, invoke_writer, source::assessment};
use chrono::NaiveDateTime;
use hdf5_reader::{Datatype, Hdf5File, StringSize};
use serde_json::Value;
use std::{fs, path::Path};

const CROSS_SECTIONS: &str = "/Geometry/Cross Sections/Attributes";
const EDITED: &str = "Last Edited";

pub(crate) fn export(
    writer: &Path,
    primary: &Path,
    primary_dir: &Path,
    primary_schema: &Value,
    refreshed: &Path,
    refreshed_dir: &Path,
) -> R<(Value, Value)> {
    let identity = assessment(refreshed)?;
    invoke_writer(writer, &[Path::new("export"), refreshed, refreshed_dir])?;
    let schema = serde_json::from_slice(&fs::read(refreshed_dir.join("schema.json"))?)?;
    let expected = fingerprint(primary, primary_dir, primary_schema)?;
    let actual = fingerprint(refreshed, refreshed_dir, &schema)?;
    if actual != expected {
        return Err(invalid(
            "unqualified inline-gate geometry refresh: changes beyond Geometry Time and cross-section Last Edited",
        )
        .into());
    }
    if identity != assessment(refreshed)? {
        return Err(invalid("inline-gate geometry refresh changed during compilation").into());
    }
    // Carrier dependency: use the exported refresh payload with its original Last
    // Edited values. The masked copy is only used for verification against the pin.
    Ok((schema, identity))
}

fn fingerprint(geometry: &Path, directory: &Path, schema: &Value) -> R<String> {
    let file = Hdf5File::open(geometry)?;
    let dataset = file.dataset(CROSS_SECTIONS)?;
    let Datatype::Compound { fields, .. } = dataset.dtype() else {
        return Err(invalid("expected compound cross-section attributes").into());
    };
    if !fields.iter().any(|field| {
        field.name == EDITED
            && matches!(
                field.datatype,
                Datatype::String {
                    size: StringSize::Fixed(_),
                    ..
                }
            )
    }) {
        return Err(invalid("expected a fixed-width cross-section edit date").into());
    }

    let (row_width, start, width) = geometry_source::compound(&dataset, EDITED)?;
    let mut schema = schema.clone();
    if let Some(geometry_time) = schema["groups"]
        .as_array_mut()
        .and_then(|groups| groups.iter_mut().find(|group| group["name"] == "/Geometry"))
        .and_then(|group| group["attrs"].as_array_mut())
        .and_then(|attrs| {
            attrs
                .iter_mut()
                .find(|attr| attr["name"] == "Geometry Time")
        })
    {
        geometry_time["data"] = Value::Null;
    }
    let item = schema["datasets"]
        .as_array_mut()
        .and_then(|items| items.iter_mut().find(|item| item["name"] == CROSS_SECTIONS))
        .ok_or_else(|| invalid("missing exported cross-section attributes"))?;
    let path = item["data"]
        .as_str()
        .ok_or_else(|| invalid("missing exported cross-section attribute payload"))?;
    let mut bytes = fs::read(directory.join(path))?;
    mask_edit_dates(&mut bytes, row_width, start, width)?;
    let masked = "cross-section-attributes-without-edit-dates.bin";
    fs::write(directory.join(masked), bytes)?;
    item["data"] = Value::String(masked.into());

    geometry_source::refresh_fingerprint(&schema, directory)
}

fn mask_edit_dates(bytes: &mut [u8], row_width: usize, start: usize, width: usize) -> R<()> {
    let end = start
        .checked_add(width)
        .filter(|end| *end <= row_width)
        .ok_or_else(|| invalid("invalid cross-section edit date bounds"))?;
    if row_width == 0 || width == 0 || !bytes.len().is_multiple_of(row_width) {
        return Err(invalid("invalid cross-section attribute rows").into());
    }
    for row in bytes.chunks_exact_mut(row_width) {
        let date = &mut row[start..end];
        let stamp = geometry_source::trim_field(date)?;
        if !stamp.is_empty() && NaiveDateTime::parse_from_str(stamp, "%d%b%Y %H:%M:%S").is_err() {
            return Err(invalid("invalid cross-section Last Edited timestamp").into());
        }
        date.fill(0);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_only_the_approved_compound_member() -> R<()> {
        let mut primary = *b"ab28Apr2009 08:25:41\0cd";
        let mut refresh = *b"ab28Apr2009 03:26:04\0cd";
        let mut wrong = *b"ab28Apr2009 03:26:04\0cx";
        let row_width = primary.len();
        for bytes in [&mut primary, &mut refresh, &mut wrong] {
            mask_edit_dates(bytes, row_width, 2, 19)?;
        }
        assert_eq!(primary, refresh);
        assert_ne!(primary, wrong);
        assert!(mask_edit_dates(&mut refresh, row_width, 3, 30).is_err());
        refresh[2] = b'?';
        assert!(mask_edit_dates(&mut refresh, row_width, 2, 19).is_err());
        Ok(())
    }
}
