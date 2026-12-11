//! G1b provenance-normalised geometry cache admission for nine named rows.
//!
//! Each row below pins the geometry cache of a refreshed stock cache. The batch-2 native post-run cache for the same row differs
//! from it only in HEC-RAS provenance stamps. For these rows only, `require_geometry`
//! also admits a cache whose fingerprint equals the row's pinned value after the
//! stamps in [`G1B_PROVENANCE`] are masked.
//!
//! This is equivalence of the cache *input* with HEC-RAS provenance stamps
//! excluded. It is not a claim that the cache bytes are equal, and it credits no
//! row: each row still needs a two-binary bitwise replay against its batch-2
//! natives.
//!
//! Masking keeps presence, datatype and shape: a listed attribute keeps its
//! name, datatype, size and shape with null data, and a listed compound field
//! keeps its bytes' position with the field zeroed in every record. A value is
//! masked only when it parses as a HEC-RAS stamp. Every other group, dataset,
//! field and attribute compares exactly, and a group or dataset present in only
//! one cache changes the fingerprint.

use crate::{R, bald_eagle_g09_geometry::is_hec_ras_stamp, geometry_source, invalid};
use hdf5_reader::{
    Datatype, StringSize, io::Cursor, messages::datatype::parse_datatype_description,
};
use serde_json::Value;
use std::{fs, path::Path};

/// The closed set of HEC-RAS provenance stamps masked for the listed rows.
pub(crate) struct ProvenanceMask {
    /// Compound dataset fields, by exact dataset path and field name.
    pub(crate) fields: &'static [(&'static str, &'static str)],
    /// Group attributes, by exact group path and attribute name.
    pub(crate) attributes: &'static [(&'static str, &'static str)],
    /// Attributes of each direct child group of a parent, by parent path and
    /// exact attribute name.
    pub(crate) child_attributes: &'static [(&'static str, &'static str)],
}

/// A row admitted by the provenance-normalised fingerprint, with the SHA-256 of
/// the pinned and batch-2 geometry cache files that document its provenance.
pub(crate) struct ProvenanceRow {
    pub(crate) row: &'static str,
    // Provenance only: the admission check is `normalized`, not these file hashes.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) pinned_sha256: &'static str,
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) batch2_sha256: &'static str,
    /// The normalised fingerprint of the pinned cache. This is the check.
    pub(crate) normalized: &'static str,
}

pub(crate) struct ProvenanceAdmission {
    pub(crate) mask: ProvenanceMask,
    pub(crate) rows: &'static [ProvenanceRow],
}

const AREAS: &str = "/Geometry/2D Flow Areas";
const STRUCTURE_TABLES: &str = "/Geometry/Structures/Property Tables";

/// The G1b ignore set and the nine rows it applies to. Receipts:
/// `g1b-cache-diff.json` (sha256 1a753ce1…) and `g1b-field-diff.json`
/// (sha256 26d9814a…) on the qualification worker.
pub(crate) const G1B_PROVENANCE: ProvenanceAdmission = ProvenanceAdmission {
    mask: ProvenanceMask {
        fields: &[
            ("/Geometry/Cross Sections/Attributes", "Last Edited"),
            ("/Geometry/Structures/Attributes", "Last Edited"),
        ],
        attributes: &[
            ("/Geometry", "Geometry Time"),
            ("/Geometry", "Terrain File Date"),
        ],
        child_attributes: &[
            (AREAS, "Data Date"),
            (AREAS, "Property Tables Last Computed"),
            (AREAS, "Land Cover Date Last Modified"),
            (AREAS, "Land Cover File Date"),
            (AREAS, "Terrain File Date"),
            (STRUCTURE_TABLES, "Edited Date/Time"),
        ],
    },
    rows: &[
        ProvenanceRow {
            row: "BaldEagleCrkMulti2D-BaldEagleDamBrk-p05",
            pinned_sha256: "4edc05de677c9d961a6c999797bec73fce8277d0574a6cb154dd6dc3ed4f4b1a",
            batch2_sha256: "9223698152afadb8750539bae96e49a47d808ed8cfa66e35daa4e5fc83f991be",
            normalized: "7550046b39699ceb7e763581f9b9c24acc246fd7223e9da45700f9d175ea778a",
        },
        ProvenanceRow {
            row: "BaldEagleCrkMulti2D-BaldEagleDamBrk-p13",
            pinned_sha256: "1fb9df611fdc6c9bd564276e20ae4541f4ac8e9d4a38c1e01ce8f57b8f764fe8",
            batch2_sha256: "d43c4de23e940776435b9826991bd30eaf1defdc65067a2de4ea59c77138cd0a",
            normalized: "bf16cc404092f2e3ff4b0ad15a019e4f73c7ebfb26f0936a11ef6700240d377b",
        },
        ProvenanceRow {
            row: "BaldEagleCrkMulti2D-BaldEagleDamBrk-p15",
            pinned_sha256: "43eef92ba0d01558f0417db8d9c012a71e4bb81cc620c100f041d4468a9c76c2",
            batch2_sha256: "dcd30387c4e0bd37a52c80b69ecdc3a873e230ac0570333eb205870a14ea8837",
            normalized: "9657f851cc823a598536db6144c6d05f047fe7e8c3ca0363eafe80e9d335916b",
        },
        ProvenanceRow {
            row: "BaldEagleCrkMulti2D-BaldEagleDamBrk-p17",
            pinned_sha256: "8c6b70c76444ef2120c7bfe53904d240d2d01482d35f086687538f485e741843",
            batch2_sha256: "e1e25d8243c0489ba9162739318d7c47eee34ff6f411bb342638793e3754cdcf",
            normalized: "730cc99e3aaffd8bea29ed9621f622092137304195c9f25d393f545a21fd533c",
        },
        ProvenanceRow {
            row: "BaldEagleCrkMulti2D-BaldEagleDamBrk-p18",
            pinned_sha256: "b808e3a08be0d1b79b31ea6bd8bd8db1aa702194cf38b195da5e453f8c107bf9",
            batch2_sha256: "1e1f9b830b141003ebb63258498784cb13495dc21f7b52fdb75dbad6f995b552",
            normalized: "248dabf50b2155d0bf4f690bccb00cf18ecee6f2bb14c1509ba59055296d4351",
        },
        ProvenanceRow {
            row: "ContractionExpansionMino-ContExp-p03",
            pinned_sha256: "0ebf500b91316cc529fdadb7a10d26d458324bbe5c4b798bcd25dfca3e55f9b4",
            batch2_sha256: "ef847802c9214739668c53954e051ab309bb03a699a498dd83ea414c7c5ccd90",
            normalized: "ca8a29ba9b7fa1909a25d1d851ba3a049dc690ad93b82c9910d4f85cf281181d",
        },
        ProvenanceRow {
            row: "ContractionExpansionMino-ContExp-p04",
            pinned_sha256: "a453106406af0abef07bccc951c229ea5bc69227414a860a80078dda1e310ff7",
            batch2_sha256: "b8170d9c5bf69f54e907ca6cc2e969a4009c7adfb955f9d8976c895797e2f857",
            normalized: "79edef824ba55156bce2b348e8561d7855e5e3821e0cdb54b39bf3a7bf442277",
        },
        // Baxter's batch-2 cache also differs in the `/Geometry` root `Terrain File
        // Date` (a terrain file mtime), listed for this reason.
        ProvenanceRow {
            row: "RAS_Model-Baxter-p02",
            pinned_sha256: "2a2f5c85c64e92c3db6c5435750111b15bddbf740a29d00f41910eeedade48a1",
            batch2_sha256: "900f665665e1152f54765e51ba51229f8703f81b80ca395c6b4986c344344986",
            normalized: "ddbedd440365dc096f6d67b239491d008124e4cd7577849a7064a54e6850a1d6",
        },
        ProvenanceRow {
            row: "Unsteady_Flow_Encroachme-UnsteadyEncroachment-p02",
            pinned_sha256: "9aa864900bc484f471aa6fe9a2c2225027d916fc2551334a58e3d7695476f71c",
            batch2_sha256: "983cd2227c342e125f040cfd45dc36eadccdbf19a92ed11fa4e2fad9075d140a",
            normalized: "27458cde106fe1562e3bf0d8c38d93d7a96fc0daf4149d1e1207cffbdf2aadf4",
        },
    ],
};

pub(crate) const BALD_EAGLE_P05: &str = "BaldEagleCrkMulti2D-BaldEagleDamBrk-p05";
pub(crate) const BALD_EAGLE_P13: &str = "BaldEagleCrkMulti2D-BaldEagleDamBrk-p13";
pub(crate) const BALD_EAGLE_P15: &str = "BaldEagleCrkMulti2D-BaldEagleDamBrk-p15";
pub(crate) const BALD_EAGLE_P17: &str = "BaldEagleCrkMulti2D-BaldEagleDamBrk-p17";
pub(crate) const BALD_EAGLE_P18: &str = "BaldEagleCrkMulti2D-BaldEagleDamBrk-p18";
pub(crate) const BAXTER_P02: &str = "RAS_Model-Baxter-p02";

/// The listed ContExp row for a plan and geometry pair, if any.
pub(crate) fn contexp_row(plan: &str, geometry: &str) -> Option<&'static str> {
    match (plan, geometry) {
        ("03", "02") => Some("ContractionExpansionMino-ContExp-p03"),
        ("04", "03") => Some("ContractionExpansionMino-ContExp-p04"),
        _ => None,
    }
}

/// The listed UnsteadyEncroachment row for a project, plan and geometry, if any.
pub(crate) fn encroachment_row(
    project: Option<&str>,
    plan: &str,
    geometry: &str,
) -> Option<&'static str> {
    (project == Some("UnsteadyEncroachment.prj") && plan == "02" && geometry == "01")
        .then_some("Unsteady_Flow_Encroachme-UnsteadyEncroachment-p02")
}

#[cfg(test)]
fn listed(row: &str) -> Option<&'static ProvenanceRow> {
    G1B_PROVENANCE.rows.iter().find(|item| item.row == row)
}

/// True when `row` is listed and the cache's provenance-normalised fingerprint
/// equals the row's pinned normalised value. Any other row is never admitted here.
pub(crate) fn admits(row: &str, schema: &Value, directory: &Path) -> R<bool> {
    admits_in(G1B_PROVENANCE.rows, row, schema, directory)
}

fn admits_in(rows: &[ProvenanceRow], row: &str, schema: &Value, directory: &Path) -> R<bool> {
    let Some(pin) = rows.iter().find(|item| item.row == row) else {
        return Ok(false);
    };
    Ok(geometry_source::provenance_fingerprint(schema, directory)? == pin.normalized)
}

/// True for a listed group attribute whose payload parses as a HEC-RAS stamp.
pub(super) fn is_masked_attribute(group: &str, attr: &Value, directory: &Path) -> R<bool> {
    let Some(name) = attr["name"].as_str() else {
        return Ok(false);
    };
    let mask = &G1B_PROVENANCE.mask;
    let child_of = |parent: &str| {
        group
            .strip_prefix(parent)
            .and_then(|rest| rest.strip_prefix('/'))
            .is_some_and(|child| !child.is_empty() && !child.contains('/'))
    };
    let listed = mask.attributes.contains(&(group, name))
        || mask
            .child_attributes
            .iter()
            .any(|&(parent, attribute)| attribute == name && child_of(parent));
    if !listed {
        return Ok(false);
    }
    let path = attr["data"]
        .as_str()
        .ok_or_else(|| invalid("missing provenance stamp payload"))?;
    Ok(is_hec_ras_stamp(&fs::read(directory.join(path))?))
}

/// The masked payload of a listed compound dataset, or `None` for any other
/// dataset. Each record's listed field is zeroed when it parses as a stamp.
pub(super) fn masked_dataset(dataset: &Value, directory: &Path) -> R<Option<Vec<u8>>> {
    let Some(name) = dataset["name"].as_str() else {
        return Ok(None);
    };
    let fields: Vec<&str> = G1B_PROVENANCE
        .mask
        .fields
        .iter()
        .filter(|(path, _)| *path == name)
        .map(|(_, field)| *field)
        .collect();
    if fields.is_empty() {
        return Ok(None);
    }
    let Some(payload) = dataset["data"].as_str() else {
        return Ok(None);
    };
    let dtype = dataset["dtype_hex"]
        .as_str()
        .ok_or_else(|| invalid("missing provenance dataset type"))?;
    let raw = (0..dtype.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(dtype.get(i..i + 2).unwrap_or("x"), 16))
        .collect::<Result<Vec<_>, _>>()?;
    if raw.len() < 10 || raw[..2] != [3, 0] {
        return Err(invalid("invalid provenance dataset type").into());
    }
    let (datatype, size) = parse_datatype_description(&mut Cursor::new(&raw[2..]))?;
    let Datatype::Compound {
        fields: members, ..
    } = datatype
    else {
        return Err(invalid("provenance dataset is not compound").into());
    };
    let size = size as usize;
    let mut bytes = fs::read(directory.join(payload))?;
    if size == 0 || !bytes.len().is_multiple_of(size) {
        return Err(invalid("invalid provenance dataset payload").into());
    }
    for field in fields {
        let Some(member) = members.iter().find(|member| member.name == field) else {
            continue;
        };
        let Datatype::String {
            size: StringSize::Fixed(width),
            ..
        } = member.datatype
        else {
            return Err(invalid("provenance field is not a fixed string").into());
        };
        let start = member.byte_offset as usize;
        let end = start
            .checked_add(width as usize)
            .filter(|&end| end <= size)
            .ok_or_else(|| invalid("invalid provenance field bounds"))?;
        for record in bytes.chunks_exact_mut(size) {
            if is_hec_ras_stamp(&record[start..end]) {
                record[start..end].fill(0);
            }
        }
    }
    Ok(Some(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use sha2::{Digest, Sha256};

    const XS: &str = "/Geometry/Cross Sections/Attributes";
    const STRUCTURES: &str = "/Geometry/Structures/Attributes";
    const XS_UNLISTED: &str = "/Geometry/Cross Sections/Other Attributes";

    /// Compound type: `Last Edited` S18 at 0, `Len Channel` f32 at 18, size 22.
    fn compound_dtype() -> String {
        let mut raw = vec![3u8, 0];
        // Compound class 6, version 3 (0x36), two members; size 22.
        raw.extend_from_slice(&[0x36, 2, 0, 0]);
        raw.extend_from_slice(&22u32.to_le_bytes());
        // Version 3 members: NUL-terminated name, offset in 1 byte (size < 256), type.
        raw.extend_from_slice(b"Last Edited\0");
        raw.push(0);
        raw.extend_from_slice(&[0x13, 0, 0, 0]);
        raw.extend_from_slice(&18u32.to_le_bytes());
        raw.extend_from_slice(b"Len Channel\0");
        raw.push(18);
        raw.extend_from_slice(&[0x11, 0x20, 0x1f, 0x00]);
        raw.extend_from_slice(&4u32.to_le_bytes());
        raw.extend_from_slice(&[0, 0, 32, 0, 23, 8, 0, 23, 127, 0, 0, 0]);
        raw.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn record(stamp: &[u8; 18], length: f32) -> Vec<u8> {
        let mut bytes = stamp.to_vec();
        bytes.extend_from_slice(&length.to_le_bytes());
        bytes
    }

    fn records(stamps: [&[u8; 18]; 2], lengths: [f32; 2]) -> Vec<u8> {
        let mut bytes = record(stamps[0], lengths[0]);
        bytes.extend(record(stamps[1], lengths[1]));
        bytes
    }

    const OLD: &[u8; 18] = b"28Apr2009 08:25:41";
    const NEW: &[u8; 18] = b"28Apr2009 03:26:04";

    fn write(path: &Path, name: &str, bytes: &[u8]) -> R<String> {
        fs::write(path.join(name), bytes)?;
        Ok(name.to_owned())
    }

    fn stamp_attr(name: &str, payload: &str) -> Value {
        json!({"name": name, "shape": null, "dtype_hex": "03001300000012000000",
               "size": 18, "data": payload})
    }

    fn dataset(name: &str, dtype: &str, payload: &str) -> Value {
        json!({"name": name, "shape": [2], "dtype_hex": dtype, "size": 22,
               "attrs": [], "data": payload, "fill": null})
    }

    /// A geometry schema with every class of listed stamp, plus unlisted values.
    fn fixture(path: &Path, stamp: &[u8; 18], date: &str, length: f32) -> R<Value> {
        let dtype = compound_dtype();
        let tag = date.replace([' ', ':'], "-");
        let stamp_file = write(path, &format!("stamp-{tag}"), date.as_bytes())?;
        let rows = write(
            path,
            &format!(
                "xs-{tag}-{}-{length}",
                String::from_utf8_lossy(stamp).replace([' ', ':'], "-")
            ),
            &records([stamp, stamp], [length, 2.5]),
        )?;
        let constant = write(path, "constant", &[1, 2, 3])?;
        Ok(json!({
            "groups": [
                {"name": "/Geometry", "attrs": [
                    stamp_attr("Geometry Time", &stamp_file),
                    stamp_attr("Title", &constant),
                ]},
                {"name": "/Geometry/2D Flow Areas/Area 1", "attrs": [
                    stamp_attr("Data Date", &stamp_file),
                    stamp_attr("Property Tables Last Computed", &stamp_file),
                    stamp_attr("Land Cover Date Last Modified", &stamp_file),
                    stamp_attr("Land Cover File Date", &stamp_file),
                    stamp_attr("Terrain File Date", &stamp_file),
                ]},
                {"name": "/Geometry/Structures/Property Tables/River, Reach 100", "attrs": [
                    stamp_attr("Edited Date/Time", &stamp_file),
                ]},
            ],
            "datasets": [
                dataset(XS, &dtype, &rows),
                dataset(STRUCTURES, &dtype, &rows),
                {"name": "/Geometry/Values", "attrs": [], "data": constant, "fill": constant},
            ],
            "hard_links": [],
        }))
    }

    /// `admits` with the listed row's pin replaced by a synthetic fixture's.
    fn admitted(row: &str, pin: &str, schema: &Value, path: &Path) -> R<bool> {
        let listed = listed(row).expect("listed row");
        let pin: &'static str = Box::leak(pin.to_owned().into_boxed_str());
        let rows = [ProvenanceRow {
            normalized: pin,
            ..*listed
        }];
        admits_in(&rows, row, schema, path)
    }

    #[test]
    fn mask_is_the_closed_g1b_list() -> R<()> {
        let mask = &G1B_PROVENANCE.mask;
        let mut pairs: Vec<_> = mask
            .fields
            .iter()
            .chain(mask.attributes)
            .chain(mask.child_attributes)
            .map(|(path, name)| format!("{path}@{name}"))
            .collect();
        pairs.sort();
        assert_eq!(
            pairs,
            [
                "/Geometry/2D Flow Areas@Data Date",
                "/Geometry/2D Flow Areas@Land Cover Date Last Modified",
                "/Geometry/2D Flow Areas@Land Cover File Date",
                "/Geometry/2D Flow Areas@Property Tables Last Computed",
                "/Geometry/2D Flow Areas@Terrain File Date",
                "/Geometry/Cross Sections/Attributes@Last Edited",
                "/Geometry/Structures/Attributes@Last Edited",
                "/Geometry/Structures/Property Tables@Edited Date/Time",
                "/Geometry@Geometry Time",
                "/Geometry@Terrain File Date",
            ]
        );
        let digest = format!("{:x}", Sha256::digest(serde_json::to_vec(&pairs)?));
        assert_eq!(
            digest,
            "7def9cdddb611a0f8b4021d84c0ee2fb9a545f10c7fa76fa87053fad275121e1"
        );
        Ok(())
    }

    #[test]
    fn rows_are_the_nine_g1b_rows_with_both_cache_hashes() {
        let rows = G1B_PROVENANCE.rows;
        assert_eq!(rows.len(), 9);
        for (i, row) in rows.iter().enumerate() {
            assert!(rows[..i].iter().all(|other| other.row != row.row));
            for hash in [row.pinned_sha256, row.batch2_sha256, row.normalized] {
                assert_eq!(hash.len(), 64, "{}", row.row);
                assert!(hash.bytes().all(|b| b.is_ascii_hexdigit()), "{}", row.row);
            }
            assert_ne!(row.pinned_sha256, row.batch2_sha256);
        }
        for row in [
            BALD_EAGLE_P05,
            BALD_EAGLE_P13,
            BALD_EAGLE_P15,
            BALD_EAGLE_P17,
            BALD_EAGLE_P18,
            BAXTER_P02,
            contexp_row("03", "02").unwrap(),
            contexp_row("04", "03").unwrap(),
            encroachment_row(Some("UnsteadyEncroachment.prj"), "02", "01").unwrap(),
        ] {
            assert!(listed(row).is_some(), "{row}");
        }
        assert_eq!(contexp_row("01", "01"), None);
        assert_eq!(
            encroachment_row(Some("UnsteadyEncroachment.prj"), "03", "01"),
            None
        );
        assert_eq!(encroachment_row(Some("Beav_Culvert.prj"), "02", "01"), None);
    }

    #[test]
    fn admits_a_provenance_only_difference() -> R<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path();
        let pinned = fixture(path, OLD, "01DEC2026 08:35:42", 100.0)?;
        let pin = geometry_source::provenance_fingerprint(&pinned, path)?;
        // Changed `Last Edited` bytes and every listed attribute stamp, including
        // `Property Tables Last Computed`.
        let batch2 = fixture(path, NEW, "08DEC2026 10:36:39", 100.0)?;
        assert_ne!(
            geometry_source::schema_fingerprint_with_fill_values(&pinned, path)?,
            geometry_source::schema_fingerprint_with_fill_values(&batch2, path)?,
        );
        assert!(admitted(BALD_EAGLE_P05, &pin, &batch2, path)?);
        // Masking keeps presence, datatype and shape.
        let normalized = geometry_source::normalized_provenance(&batch2, path)?;
        let root = &normalized["groups"][0]["attrs"];
        assert_eq!(root[0]["name"], "Geometry Time");
        assert_eq!(root[0]["data"], Value::Null);
        assert_eq!(root[0]["dtype_hex"], "03001300000012000000");
        assert_ne!(root[1]["data"], Value::Null);
        assert_eq!(normalized["datasets"].as_array().unwrap().len(), 3);
        // The `/Geometry` root `Terrain File Date` stamp is masked too (Baxter p02).
        let old_stamp = write(path, "root-terrain-old", b"01DEC2026 07:41:25")?;
        let new_stamp = write(path, "root-terrain-new", b"15OCT2015 10:15:08")?;
        let mut root_terrain = pinned.clone();
        root_terrain["groups"][0]["attrs"]
            .as_array_mut()
            .unwrap()
            .push(stamp_attr("Terrain File Date", &old_stamp));
        let root_pin = geometry_source::provenance_fingerprint(&root_terrain, path)?;
        let mut root_changed = root_terrain.clone();
        root_changed["groups"][0]["attrs"][2]["data"] = json!(new_stamp);
        assert!(admitted(BAXTER_P02, &root_pin, &root_changed, path)?);
        Ok(())
    }

    #[test]
    fn refuses_a_single_numeric_field_change() -> R<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path();
        let pinned = fixture(path, OLD, "01DEC2026 08:35:42", 100.0)?;
        let pin = geometry_source::provenance_fingerprint(&pinned, path)?;
        // Same provenance difference, plus one XS `Len Channel` value.
        let changed = fixture(path, NEW, "08DEC2026 10:36:39", 100.5)?;
        assert!(!admitted(BALD_EAGLE_P05, &pin, &changed, path)?);
        // A numeric change in an unmasked dataset is refused too.
        let mut values = pinned.clone();
        values["datasets"][2]["data"] = json!(write(path, "changed", &[1, 2, 4])?);
        assert!(!admitted(BALD_EAGLE_P05, &pin, &values, path)?);
        // So is a stamp-shaped change in an unlisted attribute or dataset.
        let stamp = write(path, "unlisted-stamp", b"08DEC2026 10:36:39")?;
        let mut title = pinned.clone();
        title["groups"][0]["attrs"][1]["data"] = json!(stamp);
        assert!(!admitted(BALD_EAGLE_P05, &pin, &title, path)?);
        // The only root attributes listed are `Geometry Time` and `Terrain File Date`.
        // Any other root attribute, stamp-shaped or numeric, stays significant.
        let version_old = write(path, "root-version-old", b"7.00 August 2025")?;
        let version_new = write(path, "root-version-new", b"6.60 August 2024")?;
        let number_old = write(path, "root-number-old", &1.0f64.to_le_bytes())?;
        let number_new = write(path, "root-number-new", &1.5f64.to_le_bytes())?;
        let mut root = pinned.clone();
        let attrs = root["groups"][0]["attrs"].as_array_mut().unwrap();
        attrs.push(stamp_attr("Version", &version_old));
        attrs.push(json!({"name": "Root Value", "shape": null,
                          "dtype_hex": "0300112000004000000000000000000000ff000000",
                          "size": 8, "data": number_old}));
        let root_pin = geometry_source::provenance_fingerprint(&root, path)?;
        for (index, payload) in [(2, &version_new), (3, &number_new), (2, &stamp)] {
            let mut changed = root.clone();
            changed["groups"][0]["attrs"][index]["data"] = json!(payload);
            assert!(!admitted(BAXTER_P02, &root_pin, &changed, path)?);
        }
        let mut renamed = pinned.clone();
        renamed["datasets"][0]["name"] = json!(XS_UNLISTED);
        let renamed_pin = geometry_source::provenance_fingerprint(&renamed, path)?;
        let mut edited = fixture(path, NEW, "01DEC2026 08:35:42", 100.0)?;
        edited["datasets"][0]["name"] = json!(XS_UNLISTED);
        assert!(!admitted(BALD_EAGLE_P05, &renamed_pin, &edited, path)?);
        // A masked value that does not parse as a stamp stays significant.
        let text = write(path, "not-a-stamp", b"this is not a date")?;
        let mut invalid = pinned.clone();
        invalid["groups"][1]["attrs"][1]["data"] = json!(text);
        assert!(!admitted(BALD_EAGLE_P05, &pin, &invalid, path)?);
        // So does a listed attribute's shape, and a deeper descendant's stamp.
        let mut reshaped = pinned.clone();
        reshaped["groups"][1]["attrs"][1]["shape"] = json!([1]);
        assert!(!admitted(BALD_EAGLE_P05, &pin, &reshaped, path)?);
        let mut nested = pinned.clone();
        nested["groups"][1]["name"] = json!("/Geometry/2D Flow Areas/Area 1/Sub");
        let nested_pin = geometry_source::provenance_fingerprint(&nested, path)?;
        let mut nested_changed = nested.clone();
        nested_changed["groups"][1]["attrs"][1]["data"] = json!(stamp);
        assert!(!admitted(
            BALD_EAGLE_P05,
            &nested_pin,
            &nested_changed,
            path
        )?);
        Ok(())
    }

    #[test]
    fn refuses_a_dataset_present_in_only_one_cache() -> R<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path();
        let pinned = fixture(path, OLD, "01DEC2026 08:35:42", 100.0)?;
        let pin = geometry_source::provenance_fingerprint(&pinned, path)?;
        let constant = write(path, "constant", &[1, 2, 3])?;
        let mut extra = fixture(path, NEW, "08DEC2026 10:36:39", 100.0)?;
        extra["datasets"]
            .as_array_mut()
            .unwrap()
            .push(json!({"name": "/Geometry/Extra", "attrs": [], "data": constant, "fill": null}));
        assert!(!admitted(BALD_EAGLE_P05, &pin, &extra, path)?);
        let mut missing = fixture(path, NEW, "08DEC2026 10:36:39", 100.0)?;
        missing["datasets"].as_array_mut().unwrap().remove(1);
        assert!(!admitted(BALD_EAGLE_P05, &pin, &missing, path)?);
        let mut group = fixture(path, NEW, "08DEC2026 10:36:39", 100.0)?;
        group["groups"]
            .as_array_mut()
            .unwrap()
            .push(json!({"name": "/Geometry/Extra Group", "attrs": []}));
        assert!(!admitted(BALD_EAGLE_P05, &pin, &group, path)?);
        Ok(())
    }

    #[test]
    fn unlisted_rows_get_no_normalisation() -> R<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path();
        let pinned = fixture(path, OLD, "01DEC2026 08:35:42", 100.0)?;
        let batch2 = fixture(path, NEW, "08DEC2026 10:36:39", 100.0)?;
        for row in [
            "BaldEagleCrkMulti2D-BaldEagleDamBrk-p19",
            "ContractionExpansionMino-ContExp-p01",
            "Unsteady_Flow_Encroachme-UnsteadyEncroachment-p03",
            "",
        ] {
            assert!(!admits(row, &pinned, path)?, "{row}");
            assert!(!admits(row, &batch2, path)?, "{row}");
        }
        assert_eq!(contexp_row("01", "01"), None);
        // The default fingerprint every other row uses is unchanged by the mask.
        assert_ne!(
            geometry_source::schema_fingerprint_with_fill_values(&pinned, path)?,
            geometry_source::schema_fingerprint_with_fill_values(&batch2, path)?,
        );
        Ok(())
    }

    /// The admission pipeline the plain route runs: drop the fast-preprocess root
    /// attribute, then compare content against the pin. Returns the removal flag and
    /// whether `fingerprint` equals `pin`.
    fn plain_route(pin: &str, schema: &Value, path: &Path) -> R<(bool, bool)> {
        let mut schema = schema.clone();
        let removed = geometry_source::remove_fast_preprocess_producer(&mut schema);
        let equal = geometry_source::schema_fingerprint_with_fill_values(&schema, path)? == pin;
        Ok((removed, equal))
    }

    /// A copy with an empty root group, as every real export has one.
    fn rooted(schema: &Value) -> Value {
        let mut copy = schema.clone();
        copy["groups"]
            .as_array_mut()
            .unwrap()
            .push(json!({"name": "/", "attrs": []}));
        copy
    }

    /// A copy of a rooted schema with the producer attribute on the root group.
    fn with_producer(schema: &Value, value: &[u8], path: &Path) -> R<Value> {
        let payload = write(
            path,
            &format!(
                "producer-{}",
                String::from_utf8_lossy(value).replace(' ', "-")
            ),
            value,
        )?;
        let mut copy = schema.clone();
        let root = copy["groups"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|group| group["name"] == "/")
            .expect("rooted schema");
        root["attrs"].as_array_mut().unwrap().push(stamp_attr(
            geometry_source::FAST_PREPROCESS_PRODUCER,
            &payload,
        ));
        Ok(copy)
    }

    #[test]
    fn producer_attribute_is_the_only_root_extra_that_is_ignored() -> R<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path();
        let native = rooted(&fixture(path, OLD, "01DEC2026 08:35:42", 100.0)?);
        let pin = geometry_source::schema_fingerprint_with_fill_values(&native, path)?;
        // A native file has no attribute: nothing is removed, content decides.
        assert_eq!(plain_route(&pin, &native, path)?, (false, true));
        // The fast-preprocess file: the attribute is the only difference, so it is admitted
        // and recorded as fast-preprocess. Its value is never read.
        let produced = with_producer(&native, b"ras-preprocess build-hdf", path)?;
        assert_eq!(plain_route(&pin, &produced, path)?, (true, true));
        let other_value = with_producer(&native, b"anything at all", path)?;
        assert_eq!(plain_route(&pin, &other_value, path)?, (true, true));
        // The unmodified comparison still refuses the extra attribute.
        assert_ne!(
            geometry_source::schema_fingerprint_with_fill_values(&produced, path)?,
            pin
        );
        // A second unknown root attribute is refused, with or without the first.
        let extra = write(path, "extra", b"unknown")?;
        for keep_producer in [true, false] {
            let mut second = if keep_producer {
                produced.clone()
            } else {
                native.clone()
            };
            let root = second["groups"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|group| group["name"] == "/")
                .unwrap();
            root["attrs"]
                .as_array_mut()
                .unwrap()
                .push(stamp_attr("Unknown Root Attribute", &extra));
            let (_, equal) = plain_route(&pin, &second, path)?;
            assert!(!equal, "second root attribute admitted: {keep_producer}");
        }
        // A changed dataset value is refused even with the attribute present.
        let mut changed = produced.clone();
        changed["datasets"][2]["data"] = json!(write(path, "changed-value", &[9, 9, 9])?);
        assert_eq!(plain_route(&pin, &changed, path)?, (true, false));
        // A missing dataset and an extra group are refused too.
        let mut missing = produced.clone();
        missing["datasets"].as_array_mut().unwrap().remove(1);
        assert_eq!(plain_route(&pin, &missing, path)?, (true, false));
        let mut group = produced.clone();
        group["groups"]
            .as_array_mut()
            .unwrap()
            .push(json!({"name": "/Geometry/Extra Group", "attrs": []}));
        assert_eq!(plain_route(&pin, &group, path)?, (true, false));
        // The attribute is removed only from the root group: the same name on another group
        // stays significant.
        let mut nested = native.clone();
        let producer = write(path, "producer-a", b"ras-preprocess build-hdf")?;
        nested["groups"][0]["attrs"]
            .as_array_mut()
            .unwrap()
            .push(stamp_attr(
                geometry_source::FAST_PREPROCESS_PRODUCER,
                &producer,
            ));
        assert_eq!(plain_route(&pin, &nested, path)?, (false, false));
        Ok(())
    }

    #[test]
    fn a_native_file_with_a_producer_attribute_is_decided_by_content() -> R<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path();
        let native = rooted(&fixture(path, OLD, "01DEC2026 08:35:42", 100.0)?);
        let pin = geometry_source::schema_fingerprint_with_fill_values(&native, path)?;
        // Same content plus a copied attribute: admitted by content, recorded as
        // fast-preprocess because the attribute was present and had to go.
        let faked = with_producer(&native, b"ras-preprocess build-hdf", path)?;
        assert_eq!(plain_route(&pin, &faked, path)?, (true, true));
        // The attribute never repairs a content difference.
        let changed = rooted(&fixture(path, OLD, "01DEC2026 08:35:42", 100.5)?);
        let faked_changed = with_producer(&changed, b"ras-preprocess build-hdf", path)?;
        assert_eq!(plain_route(&pin, &faked_changed, path)?, (true, false));
        Ok(())
    }

    #[test]
    fn per_area_stamps_follow_the_same_rule_with_or_without_the_attribute() -> R<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path();
        let pinned = rooted(&fixture(path, OLD, "01DEC2026 08:35:42", 100.0)?);
        let pin = geometry_source::provenance_fingerprint(&pinned, path)?;
        // A non-fast-preprocess file whose per-area stamps differ: admitted for a listed
        // row exactly as before (`admits_a_provenance_only_difference`), refused for any
        // other row (`unlisted_rows_get_no_normalisation`).
        let batch2 = rooted(&fixture(path, NEW, "08DEC2026 10:36:39", 100.0)?);
        assert!(admitted(BALD_EAGLE_P18, &pin, &batch2, path)?);
        assert!(!admits("RAS_Model-Baxter-p99", &batch2, path)?);
        // The same file written by fast-preprocess: the attribute goes, the stamps follow the
        // row's mask.
        let produced = with_producer(&batch2, b"ras-preprocess build-hdf", path)?;
        let mut stripped = produced.clone();
        assert!(geometry_source::remove_fast_preprocess_producer(
            &mut stripped
        ));
        assert!(admitted(BALD_EAGLE_P18, &pin, &stripped, path)?);
        assert!(!admits("RAS_Model-Baxter-p99", &stripped, path)?);
        Ok(())
    }

    /// Evidence run against the real pinned and batch-2 caches. Set
    /// FPC_G1B_EXPORTS to a JSON object mapping each row to
    /// `{"pinned": <export dir>, "batch2": <export dir>}` of
    /// `fast-precompute-hdf-writer export` outputs and run with --ignored.
    #[test]
    #[ignore = "needs native HEC-RAS 7.0.2 exports that are not distributed"]
    fn g1b_normalised_fingerprints_against_native_caches() -> R<()> {
        let Ok(manifest) = std::env::var("FPC_G1B_EXPORTS") else {
            panic!("set FPC_G1B_EXPORTS");
        };
        let manifest: Value = serde_json::from_slice(&fs::read(manifest)?)?;
        let mut report = serde_json::Map::new();
        let mut equal = true;
        for row in G1B_PROVENANCE.rows {
            let mut entry = serde_json::Map::new();
            let mut normalized = Vec::new();
            for side in ["pinned", "batch2"] {
                let dir = manifest[row.row][side]
                    .as_str()
                    .unwrap_or_else(|| panic!("missing {side} export for {}", row.row));
                let dir = Path::new(dir);
                let schema: Value = serde_json::from_slice(&fs::read(dir.join("schema.json"))?)?;
                let exact = geometry_source::schema_fingerprint_with_fill_values(&schema, dir)?;
                let value = geometry_source::provenance_fingerprint(&schema, dir)?;
                entry.insert(format!("{side}_v1_fingerprint"), json!(exact));
                entry.insert(format!("{side}_normalised_fingerprint"), json!(value));
                normalized.push(value);
            }
            let row_equal = normalized[0] == normalized[1];
            equal &= row_equal && normalized[0] == row.normalized;
            entry.insert("normalised_equal".into(), json!(row_equal));
            entry.insert("matches_pin".into(), json!(normalized[0] == row.normalized));
            println!("G1B {} {}", row.row, serde_json::to_string(&entry)?);
            report.insert(row.row.into(), Value::Object(entry));
        }
        if let Ok(out) = std::env::var("FPC_G1B_REPORT") {
            fs::write(out, serde_json::to_vec_pretty(&report)?)?;
        }
        assert!(
            equal,
            "a row's normalised fingerprints differ or miss the pin"
        );
        Ok(())
    }
}
