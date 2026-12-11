use crate::{
    R, bald_eagle_g09_geometry, bald_eagle_primary_geometry, geometry_source, invalid,
    invoke_writer,
    source::{ProjectSources, assessment},
};
use hdf5_reader::Hdf5File;
use serde_json::Value;
use std::{fs, path::Path};

const STRUCTURES: &str = "/Geometry/Structures/Attributes";
const MESHES: &str = "/Geometry/2D Flow Areas/";

struct Provenance {
    kind: &'static str,
    object: String,
    attribute: Option<String>,
    payload: String,
}

fn is_provenance_date(path: &str, attribute: &str) -> bool {
    path.starts_with(MESHES)
        && matches!(
            attribute,
            "Data Date"
                | "Infiltration Date Last Modified"
                | "Infiltration File Date"
                | "Land Cover Date Last Modified"
                | "Land Cover File Date"
                | "Percent Impervious Date Last Modified"
                | "Percent Impervious File Date"
                | "Property Tables Last Computed"
                | "Terrain File Date"
        )
        || path.starts_with("/Geometry/Structures/Property Tables/")
            && attribute == "Edited Date/Time"
}

fn name(item: &Value) -> R<&str> {
    item["name"]
        .as_str()
        .ok_or_else(|| invalid("missing HDF name").into())
}

fn payload(item: &Value) -> R<&str> {
    item["data"]
        .as_str()
        .ok_or_else(|| invalid("missing HDF payload").into())
}

fn snapshot(cache: &Path, directory: &Path, qualified_g09: bool) -> R<(String, Vec<Provenance>)> {
    let mut schema: Value = serde_json::from_slice(&fs::read(directory.join("schema.json"))?)?;
    let mut metadata = Vec::new();
    for kind in ["groups", "datasets"] {
        let objects = schema[kind]
            .as_array_mut()
            .ok_or_else(|| invalid("missing HDF inventory"))?;
        objects.retain(|item| {
            item["name"]
                .as_str()
                .is_some_and(|path| path == "/Geometry" || path.starts_with("/Geometry/"))
        });
        for item in objects {
            let object = name(item)?.to_owned();
            let attrs = item["attrs"]
                .as_array_mut()
                .ok_or_else(|| invalid("missing HDF attributes"))?;
            for attr in attrs {
                let attribute = name(attr)?;
                let g09_root_date = qualified_g09
                    && kind == "groups"
                    && object == "/Geometry"
                    && attribute != "Geometry Time"
                    && bald_eagle_g09_geometry::is_observational_timestamp(
                        &object, attr, directory,
                    )?;
                if !g09_root_date && !is_provenance_date(&object, attribute) {
                    continue;
                }
                metadata.push(Provenance {
                    kind,
                    object: object.clone(),
                    attribute: Some(attribute.to_owned()),
                    payload: payload(attr)?.to_owned(),
                });
                // Retain the attribute identity, type and shape in the digest.
                attr["data"] = Value::Null;
            }
            if object == STRUCTURES {
                let file = Hdf5File::open(cache)?;
                let dataset = file.dataset(STRUCTURES)?;
                let (row_width, offset, len) = geometry_source::compound(&dataset, "Last Edited")?;
                let original = payload(item)?.to_owned();
                let mut data = fs::read(directory.join(&original))?;
                if row_width == 0 || !data.len().is_multiple_of(row_width) {
                    return Err(invalid("invalid geometry structure records").into());
                }
                for row in data.chunks_exact_mut(row_width) {
                    row[offset..offset + len].fill(0);
                }
                let normalized = "structure-data-without-edit-dates.bin";
                fs::write(directory.join(normalized), data)?;
                item["data"] = Value::String(normalized.into());
                metadata.push(Provenance {
                    kind,
                    object,
                    attribute: None,
                    payload: original,
                });
            }
        }
    }
    Ok((
        geometry_source::schema_fingerprint_with_fill_values(&schema, directory)?,
        metadata,
    ))
}

pub(crate) fn apply(
    writer: &Path,
    original_cache: &Path,
    refreshed_cache: &Path,
    directory: &Path,
    schema: &mut Value,
    qualified_g09: Option<&ProjectSources>,
) -> R<Value> {
    let identity = assessment(refreshed_cache)?;
    let refreshed_export = tempfile::tempdir_in(directory)?;
    let fresh_schema = refreshed_export.path().join("geometry");
    invoke_writer(
        writer,
        &[Path::new("export"), refreshed_cache, &fresh_schema],
    )?;
    if let Some(sources) = qualified_g09 {
        let exported = serde_json::from_slice(&fs::read(fresh_schema.join("schema.json"))?)?;
        bald_eagle_primary_geometry::verify(sources, &exported, &fresh_schema)?;
    }
    let (original, _) = snapshot(original_cache, directory, qualified_g09.is_some())?;
    let (refreshed, metadata) = snapshot(refreshed_cache, &fresh_schema, qualified_g09.is_some())?;
    if original != refreshed {
        return Err(
            invalid("refreshed BaldEagle geometry differs beyond qualified date fields").into(),
        );
    }
    if identity != assessment(refreshed_cache)? {
        return Err(invalid("refreshed geometry changed during compilation").into());
    }
    for (index, field) in metadata.iter().enumerate() {
        let item = schema[field.kind]
            .as_array_mut()
            .and_then(|objects| objects.iter_mut().find(|item| item["name"] == field.object))
            .ok_or_else(|| invalid("compiled geometry omitted a provenance object"))?;
        let dest = if let Some(attribute) = &field.attribute {
            item["attrs"]
                .as_array_mut()
                .and_then(|attrs| {
                    attrs
                        .iter_mut()
                        .find(|attr| attr["name"] == attribute.as_str())
                })
                .ok_or_else(|| invalid("compiled geometry omitted a provenance attribute"))?
        } else {
            item
        };
        let filename = format!("refreshed-geometry-{index}.bin");
        fs::copy(fresh_schema.join(&field.payload), directory.join(&filename))?;
        dest["data"] = Value::String(filename);
    }
    Ok(identity)
}
