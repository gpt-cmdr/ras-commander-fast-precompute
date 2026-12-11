//! Content admission for the Bald Eagle 7.0.2 p19 g12 source and primary caches.
//!
//! Admission rule (2026-12-08): extend the g09 observational-timestamp
//! treatment to p19/g12 only for stamp classes already on the g09 list, with no
//! new classes. `Data Date` stays significant, as for g09. Terrain File Date and
//! the Land Cover dates also stay significant: they derive from the source files
//! and a cold-chain build must reproduce them. That leaves only the per-area
//! `Property Tables Last Computed`, a wall-clock stamp of the native property
//! table computation. `/Geometry` `Geometry Time` is already excluded by the v1
//! scheme this extends.

use crate::{R, bald_eagle_g09_geometry, invalid};
use serde_json::Value;
use std::{fs, path::Path};

use bald_eagle_g09_geometry::AREA;

/// The (group, attribute) pairs whose payload is masked on p19/g12.
pub(super) const TIMESTAMPS: &[(&str, &str)] = &[(AREA, "Property Tables Last Computed")];

pub(super) fn applies_to(plan: &str, geometry: &str) -> bool {
    geometry == "12" && plan == "19"
}

/// True for a listed g12 group attribute whose payload parses as a HEC-RAS stamp.
pub(super) fn is_observational_timestamp(group: &str, attr: &Value, directory: &Path) -> R<bool> {
    let Some(name) = attr["name"].as_str() else {
        return Ok(false);
    };
    if !TIMESTAMPS.contains(&(group, name)) {
        return Ok(false);
    }
    let path = attr["data"]
        .as_str()
        .ok_or_else(|| invalid("missing g12 timestamp payload"))?;
    Ok(bald_eagle_g09_geometry::is_hec_ras_stamp(&fs::read(
        directory.join(path),
    )?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry_source;
    use serde_json::json;
    use sha2::{Digest, Sha256};

    // Native p19 refresh stamp attributes (HEC-RAS 7.0.2), as group pairs.
    const NATIVE_STAMPS: &[(&str, &str)] = &[
        ("/Geometry", "Geometry Time"),
        ("/Geometry", "Land Cover Date Last Modified"),
        ("/Geometry", "Land Cover File Date"),
        ("/Geometry", "Terrain File Date"),
        (AREA, "Data Date"),
        (AREA, "Land Cover Date Last Modified"),
        (AREA, "Land Cover File Date"),
        (AREA, "Property Tables Last Computed"),
        (AREA, "Terrain File Date"),
    ];

    #[test]
    fn g12_mask_digest() -> R<()> {
        let mut pairs = TIMESTAMPS.to_vec();
        pairs.sort_by_key(|(path, attr)| format!("{path}@{attr}"));
        let digest = format!("{:x}", Sha256::digest(serde_json::to_vec(&pairs)?));
        assert_eq!(
            digest,
            "cb09343e5033587eef5929fc5627bd718b31da026f84dd884cc9518ed10682de"
        );
        Ok(())
    }

    #[test]
    fn g12_mask_adds_no_new_stamp_class() {
        for pair in TIMESTAMPS {
            assert!(
                bald_eagle_g09_geometry::TIMESTAMPS.contains(pair),
                "{pair:?} is not a g09 stamp class"
            );
        }
        // Ruled significant on g12 although some are g09 classes.
        for name in [
            "Data Date",
            "Terrain File Date",
            "Land Cover File Date",
            "Land Cover Date Last Modified",
        ] {
            assert!(!TIMESTAMPS.contains(&(AREA, name)));
            assert!(!TIMESTAMPS.contains(&("/Geometry", name)));
        }
    }

    #[test]
    fn g12_applies_only_to_p19_g12_and_g09_scope_is_unchanged() {
        assert!(applies_to("19", "12"));
        for (plan, geometry) in [("18", "12"), ("19", "11"), ("03", "09"), ("06", "09")] {
            assert!(!applies_to(plan, geometry));
        }
        assert!(bald_eagle_g09_geometry::applies_to("03", "09"));
        assert!(bald_eagle_g09_geometry::applies_to("06", "09"));
        assert!(!bald_eagle_g09_geometry::applies_to("19", "12"));
    }

    fn fixture(path: &Path) -> R<Value> {
        for (file, bytes) in [
            ("original-date", b"06DEC2026 08:46:15".as_slice()),
            ("new-date", b"31Dec1999 11:59:58\0\0"),
            ("invalid-date", b"this is not a date"),
            ("original", &[1]),
        ] {
            fs::write(path.join(file), bytes)?;
        }
        let mut groups: std::collections::BTreeMap<&str, Vec<Value>> = Default::default();
        for &(group, name) in NATIVE_STAMPS {
            groups.entry(group).or_default().push(json!({
                "name": name, "shape": null, "dtype_hex": "03001300000012000000",
                "size": 18, "data": "original-date"
            }));
        }
        Ok(json!({
            "groups": groups.into_iter().map(|(name, attrs)| json!({"name": name, "attrs": attrs})).collect::<Vec<_>>(),
            "datasets": [{"name": "/Geometry/Values", "attrs": [], "data": "original", "fill": "original"}],
            "hard_links": [],
        }))
    }

    fn digest(value: &Value) -> R<String> {
        Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(value)?)))
    }

    /// The g12 projection equals the v1 projection except that the masked
    /// attributes' data is null; nothing else is removed or changed.
    fn assert_mask_removes_only_listed_pairs(schema: &Value, path: &Path) -> R<()> {
        let v1 = geometry_source::normalized_with_fill_values(schema, path)?;
        let g12 = geometry_source::normalized_bald_eagle_g12(schema, path)?;
        let mut expected = v1.clone();
        let mut masked = 0;
        for group in expected["groups"].as_array_mut().unwrap() {
            let name = group["name"].as_str().unwrap().to_owned();
            for attr in group["attrs"].as_array_mut().unwrap() {
                if TIMESTAMPS.contains(&(name.as_str(), attr["name"].as_str().unwrap())) {
                    attr["data"] = Value::Null;
                    masked += 1;
                }
            }
        }
        assert_eq!(masked, TIMESTAMPS.len());
        assert_eq!(g12, expected);
        Ok(())
    }

    #[test]
    fn g12_mask_removes_only_the_intended_pairs() -> R<()> {
        let dir = tempfile::tempdir()?;
        let schema = fixture(dir.path())?;
        assert_mask_removes_only_listed_pairs(&schema, dir.path())
    }

    #[test]
    fn g12_admits_only_masked_stamp_changes() -> R<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path();
        let schema = fixture(path)?;
        let pin = digest(&geometry_source::normalized_bald_eagle_g12(&schema, path)?)?;
        let check = |schema: &Value| -> R<bool> {
            Ok(digest(&geometry_source::normalized_bald_eagle_g12(schema, path)?)? == pin)
        };
        for (i, group) in schema["groups"].as_array().unwrap().iter().enumerate() {
            let group_name = group["name"].as_str().unwrap();
            for (j, attr) in group["attrs"].as_array().unwrap().iter().enumerate() {
                let pair = (group_name, attr["name"].as_str().unwrap());
                let mut changed = schema.clone();
                changed["groups"][i]["attrs"][j]["data"] = json!("new-date");
                // Geometry Time is dropped by v1; the g12 pair is masked.
                let admitted = TIMESTAMPS.contains(&pair) || pair == ("/Geometry", "Geometry Time");
                assert_eq!(check(&changed)?, admitted, "{pair:?}");
                if TIMESTAMPS.contains(&pair) {
                    let mut invalid = schema.clone();
                    invalid["groups"][i]["attrs"][j]["data"] = json!("invalid-date");
                    assert!(
                        !check(&invalid)?,
                        "unparseable {pair:?} must stay significant"
                    );
                    let mut reshaped = changed.clone();
                    reshaped["groups"][i]["attrs"][j]["shape"] = json!([1]);
                    assert!(!check(&reshaped)?, "{pair:?} shape must stay significant");
                }
            }
        }
        Ok(())
    }

    /// Evidence run against the native p19 refresh. Set FPC_P19_NATIVE_SCHEMA_DIR
    /// to a `fast-precompute-hdf-writer export` of it and run with --ignored.
    #[test]
    #[ignore = "needs a native HEC-RAS 7.0.2 export that is not distributed"]
    fn g12_projection_against_native_p19_pin() -> R<()> {
        let Ok(dir) = std::env::var("FPC_P19_NATIVE_SCHEMA_DIR") else {
            panic!("set FPC_P19_NATIVE_SCHEMA_DIR");
        };
        let dir = Path::new(&dir);
        let schema: Value = serde_json::from_slice(&fs::read(dir.join("schema.json"))?)?;
        let v1 = geometry_source::schema_fingerprint_with_fill_values(&schema, dir)?;
        assert_eq!(
            v1, "ab52fe820a1868e7fb447afc003a7e6838c1e7ea69d8cc23c3fc2ccaf29bb4dd",
            "export is not the previously pinned native p19 refresh"
        );
        assert_mask_removes_only_listed_pairs(&schema, dir)?;
        let g12 = digest(&geometry_source::normalized_bald_eagle_g12(&schema, dir)?)?;
        println!("p19 g12 v1 {v1}\np19 g12 g12-timestamps-v1 {g12}");
        let pinned = crate::bald_eagle_primary_geometry::pinned("19", "12").unwrap();
        assert_eq!(g12, pinned);
        Ok(())
    }
}
