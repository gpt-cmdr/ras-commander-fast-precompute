use crate::{bald_eagle_g09_geometry, bald_eagle_g12_geometry, provenance_pin};
use hdf5_reader::{Dataset, Datatype, Hdf5File as File, StringSize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{fs, io, path::Path};

pub fn error(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub fn compound(dataset: &Dataset, field: &str) -> Result<(usize, usize, usize)> {
    let Datatype::Compound { fields, .. } = dataset.dtype() else {
        return Err(error("expected compound dataset").into());
    };
    let value = fields
        .iter()
        .find(|part| part.name == field)
        .ok_or_else(|| error(format!("missing compound member {field}")))?;
    let raw_size = dataset.raw_element_size()?;
    let offset = value.byte_offset as usize;
    let width = match value.datatype {
        Datatype::FixedPoint { size, .. } => usize::from(size),
        Datatype::String {
            size: StringSize::Fixed(size),
            ..
        } => size as usize,
        _ => return Err(error(format!("unsupported compound member type for {field}")).into()),
    };
    if offset.checked_add(width).is_none_or(|end| end > raw_size) {
        return Err(error(format!("invalid bounds for compound member {field}")).into());
    }
    Ok((raw_size, offset, width))
}

pub fn trim_field(bytes: &[u8]) -> Result<&str> {
    Ok(std::str::from_utf8(bytes)?.trim_matches([' ', '\0']))
}

pub fn connection_ids(file: &File) -> Result<Vec<(String, u32)>> {
    let data = file.dataset("/Geometry/GeomPreprocess/Node Info/Node Attributes")?;
    let (size, name_at, name_width) = compound(&data, "Name")?;
    let (_, kind_at, kind_width) = compound(&data, "Type")?;
    let raw = data.read_raw_bytes()?;
    let mut ids = Vec::new();
    for (index, row) in raw.chunks_exact(size).enumerate() {
        let node_type = trim_field(&row[kind_at..kind_at + kind_width])?;
        if node_type == "SA 2D Conn" {
            let name = trim_field(&row[name_at..name_at + name_width])?;
            ids.push((name.to_owned(), u32::try_from(index + 1)?));
        }
    }
    Ok(ids)
}

pub fn cell_count(file: &File, area: &str) -> Result<usize> {
    let dataset = file.dataset("/Geometry/2D Flow Areas/Attributes")?;
    let (size, name_at, name_width) = compound(&dataset, "Name")?;
    let (_, count_at, count_width) = compound(&dataset, "Cell Count")?;
    if count_width != 4 {
        return Err(error("expected four-byte Cell Count").into());
    }
    let bytes = dataset.read_raw_bytes()?;
    let mut matching = bytes
        .chunks_exact(size)
        .filter(|row| trim_field(&row[name_at..name_at + name_width]).ok() == Some(area))
        .map(|row| u32::from_le_bytes(row[count_at..count_at + 4].try_into().unwrap()));
    match (matching.next(), matching.next()) {
        (Some(n), None) if n != 0 => Ok(n as usize),
        _ => Err(error(format!(
            "missing or ambiguous physical cell count for {area}"
        ))
        .into()),
    }
}

fn bind_payload(item: &mut Value, key: &str, directory: &Path) -> Result<()> {
    if let Some(payload) = item[key].as_str() {
        item[key] = Value::String(format!(
            "{:x}",
            Sha256::digest(fs::read(directory.join(payload))?)
        ));
    }
    Ok(())
}

pub(crate) fn schema_fingerprint(schema: &Value, directory: &Path) -> Result<String> {
    schema_fingerprint_with_timestamps(schema, directory, &[])
}

pub(crate) fn schema_fingerprint_with_timestamps(
    schema: &Value,
    directory: &Path,
    additional_timestamps: &[(&str, &str)],
) -> Result<String> {
    fingerprint(schema, directory, additional_timestamps, false)
}

pub(crate) fn schema_fingerprint_with_fill_values(
    schema: &Value,
    directory: &Path,
) -> Result<String> {
    fingerprint(schema, directory, &[], true)
}

/// The projection behind [`schema_fingerprint_with_fill_values`].
#[cfg(test)]
pub(crate) fn normalized_with_fill_values(schema: &Value, directory: &Path) -> Result<Value> {
    normalize_schema(schema, directory, Timestamps::Legacy(&[]), true)
}

fn fingerprint(
    schema: &Value,
    directory: &Path,
    additional_timestamps: &[(&str, &str)],
    include_fill_values: bool,
) -> Result<String> {
    // Hash the exported schema and payload bytes, independent of object creation
    // order, export filenames, and the time HEC-RAS last processed the geometry.
    let normalized = normalize_schema(
        schema,
        directory,
        Timestamps::Legacy(additional_timestamps),
        include_fill_values,
    )?;
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&normalized)?)
    ))
}

pub(super) fn normalized_bald_eagle_g09(schema: &Value, directory: &Path) -> Result<Value> {
    normalize_schema(schema, directory, Timestamps::BaldEagleG09, true)
}

/// The v1 projection with fill values, plus the g12 stamp mask: the masked
/// attributes keep their name, datatype, size and shape with null data.
pub(super) fn normalized_bald_eagle_g12(schema: &Value, directory: &Path) -> Result<Value> {
    normalize_schema(schema, directory, Timestamps::BaldEagleG12, true)
}

// The feature refresh masks the approved values before normalizing. Keep their
// types and shapes in the comparison and include every other timestamp.
pub(crate) fn refresh_fingerprint(schema: &Value, directory: &Path) -> Result<String> {
    let normalized = normalize_schema(schema, directory, Timestamps::Exact, true)?;
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&normalized)?)
    ))
}

/// The G1b provenance projection with fill values: every listed HEC-RAS stamp in
/// [`provenance_pin::G1B_PROVENANCE`] keeps its presence, datatype and shape with
/// null data (attributes) or zeroed bytes (compound fields); nothing is dropped.
pub(crate) fn normalized_provenance(schema: &Value, directory: &Path) -> Result<Value> {
    normalize_schema(schema, directory, Timestamps::Provenance, true)
}

/// The fingerprint of [`normalized_provenance`]. Only the rows listed in
/// [`provenance_pin::G1B_PROVENANCE`] are admitted by it.
pub(crate) fn provenance_fingerprint(schema: &Value, directory: &Path) -> Result<String> {
    let normalized = normalized_provenance(schema, directory)?;
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&normalized)?)
    ))
}

/// The 6.6 writer stamps additional raster layers from the local source
/// files. Keep every data byte, fill value, attribute type and shape bound.
pub(crate) fn legacy66_fingerprint(schema: &Value, directory: &Path) -> Result<String> {
    let normalized = normalize_schema(schema, directory, Timestamps::Legacy66, true)?;
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&normalized)?)
    ))
}

enum Timestamps<'a> {
    Legacy(&'a [(&'a str, &'a str)]),
    BaldEagleG09,
    BaldEagleG12,
    Provenance,
    Legacy66,
    Exact,
}

fn normalize_schema(
    schema: &Value,
    directory: &Path,
    timestamps: Timestamps<'_>,
    include_fill_values: bool,
) -> Result<Value> {
    let mut normalized = schema.clone();
    for kind in ["groups", "datasets"] {
        let objects = normalized[kind]
            .as_array_mut()
            .ok_or_else(|| error("invalid exported geometry schema"))?;
        for object in objects.iter_mut() {
            let name = object["name"]
                .as_str()
                .ok_or_else(|| error("missing exported HDF object name"))?
                .to_owned();
            let attrs = object["attrs"]
                .as_array_mut()
                .ok_or_else(|| error("missing exported HDF attribute list"))?;
            let additional_timestamps = match timestamps {
                Timestamps::Legacy(additional_timestamps) => Some(additional_timestamps),
                // g12 extends v1, which drops Geometry Time.
                Timestamps::BaldEagleG12 => Some(&[][..]),
                _ => None,
            };
            if let Some(additional_timestamps) = additional_timestamps {
                attrs.retain(|attr| {
                    let attribute = attr["name"].as_str().unwrap_or_default();
                    (name != "/Geometry" || attribute != "Geometry Time")
                        && !additional_timestamps.contains(&(name.as_str(), attribute))
                });
            }
            for attr in attrs.iter_mut() {
                let observational = kind == "groups"
                    && match timestamps {
                        Timestamps::BaldEagleG09 => {
                            bald_eagle_g09_geometry::is_observational_timestamp(
                                &name, attr, directory,
                            )?
                        }
                        Timestamps::BaldEagleG12 => {
                            bald_eagle_g12_geometry::is_observational_timestamp(
                                &name, attr, directory,
                            )?
                        }
                        Timestamps::Legacy66 => {
                            provenance_pin::is_masked_attribute(&name, attr, directory)?
                                || crate::legacy66::layer_stamp(&name, attr, directory)?
                        }
                        Timestamps::Provenance => {
                            provenance_pin::is_masked_attribute(&name, attr, directory)?
                        }
                        _ => false,
                    };
                if observational {
                    // Keep presence, datatype and shape bound to the native pin.
                    attr["data"] = Value::Null;
                } else {
                    bind_payload(attr, "data", directory)?;
                }
            }
            attrs.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
            let masked = match timestamps {
                Timestamps::Provenance if kind == "datasets" => {
                    provenance_pin::masked_dataset(object, directory)?
                }
                _ => None,
            };
            if let Some(bytes) = masked {
                // Hash the payload with the listed stamp fields zeroed in place.
                object["data"] = Value::String(format!("{:x}", Sha256::digest(bytes)));
            } else {
                bind_payload(object, "data", directory)?;
            }
            if include_fill_values && kind == "datasets" {
                bind_payload(object, "fill", directory)?;
            }
        }
        objects.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    }
    Ok(normalized)
}

/// The root attribute fast-preprocess writes on every geometry HDF it produces.
pub(crate) const FAST_PREPROCESS_PRODUCER: &str = "ras-commander Producer";

/// Remove the fast-preprocess root attribute from an exported geometry schema.
///
/// Returns true when a root attribute with that exact name was removed.
///
/// Admission rule: a geometry HDF is admitted when its normalised content equals the
/// profile's pinned native cache after ignoring the stamps the profile already masks and
/// this one root attribute. The attribute's value and datatype are never read and grant
/// nothing; the content comparison that follows decides alone. The pinned caches are
/// native HEC-RAS files and none carries the attribute, so when the attribute is present
/// and the build is admitted, removing it was necessary to match. That is the only
/// condition under which a build is recorded as `fast-preprocess`; a native file that
/// carries a copy of the attribute is therefore recorded the same way, and its content
/// is still compared in full. No other root attribute, and no attribute elsewhere, is
/// removed.
pub(crate) fn remove_fast_preprocess_producer(schema: &mut Value) -> bool {
    let Some(groups) = schema["groups"].as_array_mut() else {
        return false;
    };
    let mut removed = false;
    for group in groups.iter_mut().filter(|group| group["name"] == "/") {
        if let Some(attrs) = group["attrs"].as_array_mut() {
            let before = attrs.len();
            attrs.retain(|attr| attr["name"] != FAST_PREPROCESS_PRODUCER);
            removed |= attrs.len() != before;
        }
    }
    removed
}

pub(crate) fn area_node(file: &File, area: &str) -> Result<i32> {
    let nodes = file.dataset("/Geometry/GeomPreprocess/Node Info/Node Attributes")?;
    let (size, name, name_width) = compound(&nodes, "Name")?;
    let (_, kind, kind_width) = compound(&nodes, "Type")?;
    let bytes = nodes.read_raw_bytes()?;
    if size == 0 || !bytes.len().is_multiple_of(size) {
        return Err(error("invalid solver node records").into());
    }
    let mut hit = None;
    for (index, row) in bytes.chunks_exact(size).enumerate() {
        if trim_field(&row[kind..kind + kind_width])? == "2D Area"
            && trim_field(&row[name..name + name_width])? == area
            && hit.replace(i32::try_from(index + 1)?).is_some()
        {
            return Err(error("ambiguous solver node").into());
        }
    }
    hit.ok_or_else(|| error("missing solver node").into())
}
