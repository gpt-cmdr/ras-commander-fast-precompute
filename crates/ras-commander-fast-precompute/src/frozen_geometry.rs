//! Verify a compiled geometry against the retained fast-preprocess reference ledger.

use crate::{R, invalid, source::assessment};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

/// SHA-256 of each ledger revision this build accepts.
const QUALIFIED_LEDGER_SHA256S: &[&str] = &[
    // The fast-preprocess 0.2.0 stock 7.0.2 Windows ledger (fast-preprocess main
    // `3131c36bcafbba4668180947b0ba213ef85f5468`, `docs/evidence/stock-702-windows-ledger.json`,
    // LF SHA-256 below). It lists 70 rows. Its row
    // `eBFE/Amite_WA3/Amite_WA3.prj/g01` (7.0.2, source host `win702-b`, geometry
    // `60aaf1e6e1aade33eb2e8deb09b91c60b7a6fc4f33de5eca5320f7d0fc2dc6c1`) is the Amite WA3 p01
    // pre-solve capture carrier.
    "9207e4be16511752f7a6c482a097dcb60a11bdbb1c1959b4b471f440147dd3c6",
];

/// Hosts a ledger row's geometry reference may name.
const QUALIFIED_SOURCE_HOSTS: &[&str] = &[
    "win702-a",
    // The host that took the Amite WA3 p01 7.0.2 pre-solve capture. Admitting
    // the name alone does not admit a row: the ledger revision SHA-256 must be pinned above
    // and the row's geometry SHA-256 must equal the compiled geometry.
    "win702-b",
];

pub(crate) struct VerifiedPin {
    pub(crate) key: String,
    pub(crate) sha256: String,
}

pub(crate) fn verify(ledger: &Path, geometry: &Path) -> R<VerifiedPin> {
    let bytes = fs::read(ledger).map_err(|error| {
        invalid(&format!(
            "frozen geometry pin: cannot read ledger {}: {error}",
            ledger.display()
        ))
    })?;
    let ledger = verified_ledger(&bytes, QUALIFIED_LEDGER_SHA256S)?;
    let identity = assessment(geometry)?;
    let digest = identity["sha256"].as_str().unwrap_or_default();
    Ok(VerifiedPin {
        key: reference_key(&ledger, digest)?.to_owned(),
        sha256: digest.to_owned(),
    })
}

fn verified_ledger(bytes: &[u8], accepted: &[&str]) -> R<Value> {
    let digest = format!("{:x}", Sha256::digest(bytes));
    if !accepted.contains(&digest.as_str()) {
        return Err(invalid("frozen geometry pin: unrecognized ledger SHA-256").into());
    }
    let ledger: Value =
        serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes))?;
    if ledger["schema_version"] != 1 {
        return Err(invalid("frozen geometry pin: unsupported ledger schema").into());
    }
    Ok(ledger)
}

fn reference_key<'a>(ledger: &'a Value, digest: &str) -> R<&'a str> {
    let rows = ledger["rows"]
        .as_array()
        .ok_or_else(|| invalid("frozen geometry pin: missing ledger rows"))?;
    let mut matches = rows.iter().filter(|row| {
        let reference = &row["geometry_reference"];
        row["hec_ras_version"] == "7.0.2"
            && reference["source_host"]
                .as_str()
                .is_some_and(|host| QUALIFIED_SOURCE_HOSTS.contains(&host))
            && reference["sha256"] == digest
            && reference["fp_commit"]
                .as_str()
                .is_some_and(|value| !value.is_empty())
    });
    let key = matches
        .next()
        .and_then(|row| row["key"].as_str())
        .filter(|key| !key.is_empty())
        .ok_or_else(|| {
            invalid(
                "frozen geometry pin: selected compiled geometry has no qualified ledger SHA-256",
            )
        })?;
    if matches.next().is_some() {
        return Err(invalid("frozen geometry pin: ambiguous ledger SHA-256").into());
    }
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn verifies_original_ledger_bytes_before_reading_pins() -> R<()> {
        let bytes = b"\xef\xbb\xbf{\"schema_version\":1,\"rows\":[]}\n";
        let digest = format!("{:x}", Sha256::digest(bytes));
        assert!(verified_ledger(bytes, &[&digest]).is_ok());
        assert!(verified_ledger(&bytes[..bytes.len() - 1], &[&digest]).is_err());
        assert!(verified_ledger(bytes, QUALIFIED_LEDGER_SHA256S).is_err());
        // Each pinned revision is accepted independently.
        assert!(verified_ledger(bytes, &["other", &digest]).is_ok());
        assert!(verified_ledger(bytes, &[]).is_err());
        Ok(())
    }

    #[test]
    fn retired_ledger_revisions_are_not_accepted() {
        // Earlier revisions carried host names that this build no longer admits.
        for retired_prefix in ["c31d7055", "f9623149"] {
            assert!(
                !QUALIFIED_LEDGER_SHA256S
                    .iter()
                    .any(|digest| digest.starts_with(retired_prefix))
            );
        }
        assert_eq!(QUALIFIED_LEDGER_SHA256S.len(), 1);
    }

    #[test]
    fn matches_geometry_digest_and_reference_provenance() -> R<()> {
        let digest = "1111111111111111111111111111111111111111111111111111111111111111";
        let mut row = json!({
            "key": "a/category/Example.prj/g05",
            "plan": "p03",
            "hec_ras_version": "7.0.2",
            "geometry_reference": {"source_host": "win702-a", "sha256": digest, "fp_commit": "abc"}
        });
        assert_eq!(
            reference_key(&json!({"rows": [row]}), digest)?,
            "a/category/Example.prj/g05"
        );
        assert!(reference_key(&json!({"rows": [row]}), "other digest").is_err());
        assert!(reference_key(&json!({"rows": [row, row]}), digest).is_err());
        row["geometry_reference"]["source_host"] = json!("win702-x");
        assert!(reference_key(&json!({"rows": [row]}), digest).is_err());
        Ok(())
    }
}
