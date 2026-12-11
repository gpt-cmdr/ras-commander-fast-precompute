//! Content admission for the Bald Eagle 7.0.2 p03/p06 g09 source and primary caches.

use crate::{R, geometry_source, invalid};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, path::Path};

pub(super) const AREA: &str = "/Geometry/2D Flow Areas/BaldEagleCr";
const INFILTRATION: &str = "/Geometry/2D Flow Areas/BaldEagleCr/Infiltration";
const IMPERVIOUS: &str = "/Geometry/2D Flow Areas/BaldEagleCr/Percent Impervious";

// The exact group pairs accepted by the fast-preprocess observational
// comparator on the four qualified native g09 files. See the projection test.
pub(super) const TIMESTAMPS: &[(&str, &str)] = &[
    (INFILTRATION, "Infiltration Date Last Modified"),
    (INFILTRATION, "Infiltration File Date"),
    (IMPERVIOUS, "Percent Impervious Date Last Modified"),
    (IMPERVIOUS, "Percent Impervious File Date"),
    (AREA, "Infiltration Date Last Modified"),
    (AREA, "Infiltration File Date"),
    (AREA, "Land Cover Date Last Modified"),
    (AREA, "Land Cover File Date"),
    (AREA, "Percent Impervious Date Last Modified"),
    (AREA, "Percent Impervious File Date"),
    (AREA, "Property Tables Last Computed"),
    (AREA, "Terrain File Date"),
    ("/Geometry", "Geometry Time"),
    ("/Geometry", "Infiltration Date Last Modified"),
    ("/Geometry", "Infiltration File Date"),
    ("/Geometry", "Land Cover Date Last Modified"),
    ("/Geometry", "Land Cover File Date"),
    ("/Geometry", "Percent Impervious Date Last Modified"),
    ("/Geometry", "Percent Impervious File Date"),
    ("/Geometry", "Terrain File Date"),
];

const PROPERTY_TABLES: &str = "/Geometry/GeomPreprocess/Property Tables";
// All four native pins have identical explicit fills outside this subtree.
const NATIVE_FILLS: &str = "f495caf9f24e1fdb886f22645463520363e67c038ba2a9842f5273b2d5cb73c8";

pub(super) fn applies_to(plan: &str, geometry: &str) -> bool {
    geometry == "09" && matches!(plan, "03" | "06")
}

pub(super) fn is_observational_timestamp(group: &str, attr: &Value, directory: &Path) -> R<bool> {
    let Some(name) = attr["name"].as_str() else {
        return Ok(false);
    };
    if !TIMESTAMPS.contains(&(group, name)) {
        return Ok(false);
    }
    let path = attr["data"]
        .as_str()
        .ok_or_else(|| invalid("missing g09 timestamp payload"))?;
    Ok(is_hec_ras_stamp(&fs::read(directory.join(path))?))
}

/// The fast-preprocess comparator accepts DDMonYYYY HH:MM:SS with optional trailing NUL padding.
pub(super) fn is_hec_ras_stamp(bytes: &[u8]) -> bool {
    let end = bytes.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1);
    let stamp = &bytes[..end];
    stamp.len() == 18
        && stamp[2..5].iter().all(u8::is_ascii_alphabetic)
        && stamp[9] == b' '
        && stamp[12] == b':'
        && stamp[15] == b':'
        && [
            &stamp[..2],
            &stamp[5..9],
            &stamp[10..12],
            &stamp[13..15],
            &stamp[16..],
        ]
        .into_iter()
        .flatten()
        .all(u8::is_ascii_digit)
}

fn property_table_child(path: &str) -> bool {
    path.strip_prefix(PROPERTY_TABLES)
        .is_some_and(|suffix| suffix.starts_with('/'))
}

// Logical fingerprint of the Windows ledger file with SHA-256 prefix 81b05041.
pub(super) const LEDGER_SOURCE_FINGERPRINT: &str =
    "cfc8ba87c76bae4abb45de2fadea1c497328947326ff79e09fb5d1586c67a845";

pub(super) fn verify(schema: &Value, directory: &Path, expected: &[&str]) -> R<String> {
    let normalized = geometry_source::normalized_bald_eagle_g09(schema, directory)?;
    let digest = format!("{:x}", Sha256::digest(serde_json::to_vec(&normalized)?));
    if expected.contains(&digest.as_str()) {
        return Ok(digest);
    }
    if digest == LEDGER_SOURCE_FINGERPRINT {
        return Err(invalid(
            "Bald Eagle requires the qualified 7.0.2 g09 geometry: the ledger's Data Date on /Geometry/2D Flow Areas/BaldEagleCr differs from the plan's native post-refresh value",
        )
        .into());
    }

    // Supplemental diagnostics after the complete content check has failed.
    let fills: BTreeMap<_, _> = normalized["datasets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|dataset| Some((dataset["name"].as_str()?, dataset["fill"].as_str()?)))
        .filter(|(name, _)| !property_table_child(name))
        .collect();
    let fills_digest = format!("{:x}", Sha256::digest(serde_json::to_vec(&fills)?));
    let has_property_table_children =
        ["groups", "datasets", "hard_links"]
            .into_iter()
            .any(|kind| {
                normalized[kind]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|item| {
                        let path = if kind == "hard_links" {
                            &item[0]
                        } else {
                            &item["name"]
                        };
                        path.as_str().is_some_and(property_table_child)
                    })
            });
    let mut message = format!(
        "Bald Eagle requires the qualified 7.0.2 g09 geometry (content fingerprint {digest}, expected {})",
        expected.join(" or ")
    );
    if fills_digest != NATIVE_FILLS {
        message.push_str(". Dataset fill values or fill-bearing dataset paths differ");
    }
    if has_property_table_children {
        message.push_str(". Unexpected /Geometry/GeomPreprocess/Property Tables objects");
    }
    Err(invalid(&message).into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn bald_eagle_g09_allowlist_matches_fast_preprocess_pr_44() -> R<()> {
        // Canonical compact JSON projection of the unmodified upstream comparator
        // over timestamp mutations on the p03 and p06 source and primary oracles.
        // gpt-cmdr/ras-commander-fast-preprocess@3ace089d9a4e6e25d02b4cbc5ea60676306d379b
        // test-support/cold_chain_hdf.py SHA-256:
        // 89b8f8ce573352da99f08570e4915e7cfc3a4b8311cc8620efd26266a9728ccf
        let mut pairs = TIMESTAMPS.to_vec();
        pairs.sort_by_key(|(path, attr)| format!("{path}@{attr}"));
        let digest = format!("{:x}", Sha256::digest(serde_json::to_vec(&pairs)?));
        assert_eq!(
            digest,
            "195566ec0924b85ffa587af9b3507146e0769056949167ac20c426c9dedf9f01"
        );
        Ok(())
    }

    #[test]
    fn bald_eagle_g09_admits_only_observational_payload_changes() -> R<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path();
        for (file, bytes) in [
            ("original-date", b"10Apr2019 10:18:36".as_slice()),
            ("new-date", b"31Dec1999 11:59:58"),
            ("invalid-date", b"this is not a date"),
            ("original", &[1]),
            ("changed", &[2]),
        ] {
            fs::write(path.join(file), bytes)?;
        }

        let mut groups: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
        for &(group, name) in TIMESTAMPS {
            groups.entry(group).or_default().push(json!({
                "name": name, "shape": null, "dtype_hex": "03001300000012000000",
                "size": 18, "data": "original-date"
            }));
        }
        groups
            .get_mut(AREA)
            .unwrap()
            .push(json!({"name": "Data Date", "data": "original-date"}));
        groups.insert(
            "/Geometry/Unqualified",
            vec![json!({"name": "Terrain File Date", "data": "original-date"})],
        );
        let schema = json!({
            "groups": groups.into_iter().map(|(name, attrs)| json!({"name": name, "attrs": attrs})).collect::<Vec<_>>(),
            "datasets": [{"name": "/Geometry/Values", "attrs": [],
                          "data": "original", "fill": "original"}],
            "hard_links": [],
        });
        let normalized = geometry_source::normalized_bald_eagle_g09(&schema, path)?;
        let pin = format!("{:x}", Sha256::digest(serde_json::to_vec(&normalized)?));
        let mut changed = schema.clone();
        for group in changed["groups"].as_array_mut().unwrap() {
            let name = group["name"].as_str().unwrap().to_owned();
            for attr in group["attrs"].as_array_mut().unwrap() {
                if TIMESTAMPS.contains(&(name.as_str(), attr["name"].as_str().unwrap())) {
                    attr["data"] = json!("new-date");
                }
            }
        }
        verify(&changed, path, &[&pin])?;
        for (i, group) in schema["groups"].as_array().unwrap().iter().enumerate() {
            for (j, attr) in group["attrs"].as_array().unwrap().iter().enumerate() {
                let mut changed = schema.clone();
                let field = &mut changed["groups"][i]["attrs"][j];
                if TIMESTAMPS.contains(&(
                    group["name"].as_str().unwrap(),
                    attr["name"].as_str().unwrap(),
                )) {
                    field["data"] = json!("invalid-date");
                    assert!(verify(&changed, path, &[&pin]).is_err());
                    changed["groups"][i]["attrs"][j]["data"] = json!("new-date");
                    changed["groups"][i]["attrs"][j]["shape"] = json!([1]);
                } else {
                    field["data"] = json!("new-date");
                }
                assert!(verify(&changed, path, &[&pin]).is_err());
            }
        }
        for field in ["data", "fill"] {
            let mut changed = schema.clone();
            changed["datasets"][0][field] = json!("changed");
            assert!(verify(&changed, path, &[&pin]).is_err());
        }
        let mut changed = schema;
        changed["groups"].as_array_mut().unwrap().push(json!({
            "name": format!("{PROPERTY_TABLES}/Extra"), "attrs": []
        }));
        assert!(
            verify(&changed, path, &[&pin])
                .unwrap_err()
                .to_string()
                .contains("Property Tables")
        );
        Ok(())
    }
}
