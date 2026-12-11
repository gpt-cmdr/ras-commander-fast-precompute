//! Project-file (`.prj`) revision admission with inert-field equivalence.
//!
//! Profiles pin every authored input by SHA-256. A `.prj` that differs from the pinned
//! revision is still admitted when it differs **only in inert fields** and its pinned
//! revision is listed in [`QUALIFIED`]. The inert fields are:
//!
//! - the `Current Plan=` record;
//! - `Geom File=`, `Flow File=`, `Unsteady File=` and `Plan File=` declarations that do not
//!   name the selected plan file, the geometry it uses (`Geom File=` in the plan) or the
//!   unsteady flow file it uses (`Flow File=` in the plan).
//!
//! Every other byte must match: record order, line endings, units, DSS settings, titles,
//! descriptions and the selected plan's own declarations. The plan, geometry, unsteady
//! and other role pins are not relaxed here.
//!
//! Evidence for each [`QUALIFIED`] entry (2026-12-08): the batch-2 stock 7.0.2
//! capture of that plan staged a `.prj` whose canonical form equals the pinned revision's
//! canonical form, with plan, geometry and unsteady SHA-256 equal to their pins, and the
//! bundle built from those staged inputs and that capture's post-run geometry cache is
//! bitwise equal to the capture's native pre-solve bundle (`DEFAULT_ALLOWLIST`).
//!
//! The Rio Toro Negro Upper Reach row (2026-12-10) rests on a one-core capture of that plan:
//! the staged `.prj` (018df60b...) is the raw
//! ScienceBase file (4af09eb8...) trimmed to plan 05's roster, and both share the canonical
//! form recorded here. The bundle built from the capture's inputs equals the native bundle
//! under `DEFAULT_ALLOWLIST`.

use std::{fs, io, path::Path};

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::source::ProjectSources;

const DECLARATIONS: [&[u8]; 4] = [b"Geom File", b"Flow File", b"Unsteady File", b"Plan File"];

/// `(pinned raw .prj SHA-256, plan number, canonical .prj SHA-256)`.
const QUALIFIED: &[(&str, &str, &str)] = &[
    // BaldEagleCrkMulti2D (BaldEagleDamBrk.prj)
    (
        "a112974c1216382971d60926aaf5f1d0324a4b3da0fe0309bd58e8d13f61a082",
        "05",
        "afb9ff0ed406bd0b469f1715ec0a97d0663a9fa8af44fa701a15122ce32589b3",
    ),
    (
        "a112974c1216382971d60926aaf5f1d0324a4b3da0fe0309bd58e8d13f61a082",
        "13",
        "592436d0d507f634b67edf8618cb0ae53284671a5adec8994d5495433c9719f1",
    ),
    (
        "a112974c1216382971d60926aaf5f1d0324a4b3da0fe0309bd58e8d13f61a082",
        "15",
        "4732f4fdcc32b26dba8f30e3914ab357667d6bd2d814360be91c3747f32d1ae4",
    ),
    (
        "a112974c1216382971d60926aaf5f1d0324a4b3da0fe0309bd58e8d13f61a082",
        "17",
        "bae42a78dcf6491d2d3c6e7108297595bca2aa5fba0a6402c1d27efbefc7c2e2",
    ),
    (
        "a112974c1216382971d60926aaf5f1d0324a4b3da0fe0309bd58e8d13f61a082",
        "18",
        "0bb5b061ce190671147b0e7b5ae05a0f9c4fa0573e2cce1b6294f7b6363c56a4",
    ),
    // ContractionExpansionMinorLosses (ContExp.prj)
    (
        "c4d2d9df9dffb76a80d0e4009b5f07122ce7907621a1a9891cd8eb52a780d0f0",
        "01",
        "f0aa3eb3247f9030e358487f56657b07dbe037714b70034cfb7ba27d05b4f11f",
    ),
    (
        "c4d2d9df9dffb76a80d0e4009b5f07122ce7907621a1a9891cd8eb52a780d0f0",
        "03",
        "d97a07de83156fd1f0be1985660b448d952f0be1a4a5d9fd97315c0339413272",
    ),
    (
        "c4d2d9df9dffb76a80d0e4009b5f07122ce7907621a1a9891cd8eb52a780d0f0",
        "04",
        "8bb90f2c96ba97d4e1941d696c8a996d4291629e162c2406a78dc92f4e07ccdc",
    ),
    // Example 19 Modified Puls (ModPulsRoutingTes.prj)
    (
        "d468d753dc2d6579c88b8b51bdb8f05d53117335dcf5cb0346be22d5c65ad5bd",
        "03",
        "90a73b4ff7c0b0501473c3a316e927d64ce258158523304771f5a0ac2bc684b3",
    ),
    (
        "d468d753dc2d6579c88b8b51bdb8f05d53117335dcf5cb0346be22d5c65ad5bd",
        "06",
        "64638f25dfddeba9ef44c1c84154585386678493cb709188710b1595907cc69f",
    ),
    // Example 21 Overflow Gates (Overflow.prj)
    (
        "65806d7859e37384dc0313592ca9f3e0badcae83451fda8f996b6e4464809a69",
        "01",
        "8898fe8ead0f075fa2b04f3939b1c8063f04a24bd1b9d7a3d8a5a5b01e7aeee2",
    ),
    (
        "65806d7859e37384dc0313592ca9f3e0badcae83451fda8f996b6e4464809a69",
        "05",
        "2310515ba8de999bef76e754d376fd85d72b0fb73e52bcb9dbfe18ed0f8ae6a1",
    ),
    (
        "65806d7859e37384dc0313592ca9f3e0badcae83451fda8f996b6e4464809a69",
        "06",
        "b6b7f50deb035b67cead693bfc5915d6141d86a57ea5fede81f9b49441b65d9a",
    ),
    (
        "65806d7859e37384dc0313592ca9f3e0badcae83451fda8f996b6e4464809a69",
        "07",
        "63c9984b4a5687d9e032a78e342c6d17f303b057db6484bb30ae42ebdb19aff0",
    ),
    // Mixed Flow Regime (MixedFlow.prj)
    (
        "3132721c1887c4ff4fd145965d94d99dee5616770ad4a9d69e039fd3429351d4",
        "02",
        "36fc0d6beca5a93226204d2aca1fcbe51f7a165f26fd8628f69b272bd1ee20d6",
    ),
    // UngagedAreaInflows (Ungaged_area.prj)
    (
        "ea8294799fb337ead0e0b6bc462e64884b00b9c2cbb2b04c5d6529a81a20d36b",
        "02",
        "238c1bc1c41021225538c5b2544eff59cadaee9ae644bef9f78d16094a225b88",
    ),
    (
        "ea8294799fb337ead0e0b6bc462e64884b00b9c2cbb2b04c5d6529a81a20d36b",
        "03",
        "3785e49ae3490c8b5ab2605fc6606f2ebe81e4e69778656158c72eb6ddbb0609",
    ),
    // RAS Model (Baxter.prj)
    (
        "c2c76e6f1970fcc87b2b521459fee6cd542b290465f40312d2ce61a08b2603a4",
        "02",
        "c5339f96fdb1dd35f991846f34930e63815cbaea9c274edf48d7d4f7f616ef61",
    ),
    // Unsteady Flow Encroachment Analysis (UnsteadyEncroachment.prj)
    (
        "6ddbcdb3cddd0f3747849d28cc95f8bc7b11168a24a3d84a72f463ecedd82e13",
        "02",
        "10562911a230a2d75e0d725e1fc7438b49ebf5200e6fea79b539dbf006da1631",
    ),
    // Rio Toro Negro Upper Reach (RioToroNegroUpperReach.prj)
    (
        "4af09eb887ad14df625eb420a6fcaf4ab80fcc901ae81ba1b1be2446947bc11c",
        "05",
        "1700040122a3a4929a93b705fc33d89800813cd6df47f3aabe2f70bcd71eff71",
    ),
];

/// True when `role` matches its pin, or `role` is `project` and the staged `.prj` is an
/// inert-field variant of a [`QUALIFIED`] pinned revision for the selected plan.
pub(crate) fn role_matches(
    sources: &ProjectSources,
    manifest: &Value,
    role: &str,
    expected: impl AsRef<str>,
) -> bool {
    let expected = expected.as_ref();
    if manifest["inputs"][role]["sha256"] == expected {
        return true;
    }
    role == "project"
        && inert_variant(
            QUALIFIED,
            expected,
            &sources.plan_number,
            &sources.project,
            &sources.plan,
        )
}

fn inert_variant(
    table: &[(&str, &str, &str)],
    pinned: &str,
    plan_number: &str,
    project: &Path,
    plan: &Path,
) -> bool {
    let Some(&(_, _, canonical)) = table
        .iter()
        .find(|(raw, number, _)| *raw == pinned && *number == plan_number)
    else {
        return false;
    };
    canonical_sha256(project, plan).is_ok_and(|digest| digest == canonical)
}

fn card<'a>(text: &'a [u8], key: &[u8]) -> Option<&'a [u8]> {
    text.split(|&byte| byte == b'\n').find_map(|line| {
        let equals = line.iter().position(|&byte| byte == b'=')?;
        (line[..equals].trim_ascii() == key).then(|| line[equals + 1..].trim_ascii())
    })
}

/// SHA-256 of the `.prj` with its inert records removed for the plan at `plan`.
pub(crate) fn canonical_sha256(project: &Path, plan: &Path) -> io::Result<String> {
    let plan_text = fs::read(plan)?;
    let plan_file = plan
        .extension()
        .and_then(|extension| extension.to_str())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "plan file has no extension"))?
        .as_bytes()
        .to_vec();
    let geometry = card(&plan_text, b"Geom File");
    let unsteady = card(&plan_text, b"Flow File");
    // Only unsteady plans (`Flow File=u##`) are covered. Their selected flow file is declared in
    // the `.prj` as `Unsteady File=`, and every `.prj` `Flow File=` (steady) declaration is inert
    // for them. For a steady plan (`Flow File=f##`) the selected `Flow File=` would be dropped, so
    // it is refused here and can never be qualified through this path.
    if !unsteady.is_some_and(|value| {
        value
            .first()
            .is_some_and(|byte| byte.eq_ignore_ascii_case(&b'u'))
    }) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "only unsteady plans (Flow File=u##) have inert-field equivalence",
        ));
    }
    let selected = |key: &[u8]| -> Option<&[u8]> {
        match key {
            b"Plan File" => Some(&plan_file),
            b"Geom File" => geometry,
            b"Unsteady File" => unsteady,
            _ => None,
        }
    };
    let mut digest = Sha256::new();
    for line in fs::read(project)?.split_inclusive(|&byte| byte == b'\n') {
        if let Some(equals) = line.iter().position(|&byte| byte == b'=') {
            let key = &line[..equals];
            if key == b"Current Plan" {
                continue;
            }
            if DECLARATIONS.contains(&key) && selected(key) != Some(line[equals + 1..].trim_ascii())
            {
                continue;
            }
        }
        digest.update(line);
    }
    Ok(format!("{:x}", digest.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: &str = "Proj Title=Example\r\nCurrent Plan=p02\r\nDefault Exp/Contr=0.3,0.1\r\nEnglish Units\r\nGeom File=g01\r\nGeom File=g02\r\nFlow File=f01\r\nUnsteady File=u01\r\nUnsteady File=u02\r\nPlan File=p01\r\nPlan File=p02\r\nDSS File=dss\r\n";
    const PLAN: &str = "Plan Title=Second\r\nGeom File=g02\r\nFlow File=u02\r\n";

    fn stage(directory: &Path, project: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let prj = directory.join("Example.prj");
        let plan = directory.join("Example.p02");
        fs::write(&prj, project).unwrap();
        fs::write(&plan, PLAN).unwrap();
        (prj, plan)
    }

    fn sha(bytes: &[u8]) -> String {
        format!("{:x}", Sha256::digest(bytes))
    }

    fn table_for(directory: &Path) -> (String, String) {
        let (prj, plan) = stage(directory, FULL);
        (sha(FULL.as_bytes()), canonical_sha256(&prj, &plan).unwrap())
    }

    #[test]
    fn admits_a_project_trimmed_to_the_selected_plan() {
        let directory = tempfile::tempdir().unwrap();
        let (raw, canonical) = table_for(directory.path());
        let table = [(raw.as_str(), "02", canonical.as_str())];
        let trimmed = "Proj Title=Example\r\nCurrent Plan=p01\r\nDefault Exp/Contr=0.3,0.1\r\nEnglish Units\r\nGeom File=g02\r\nUnsteady File=u02\r\nPlan File=p02\r\nDSS File=dss\r\n";
        let (prj, plan) = stage(directory.path(), trimmed);
        assert!(inert_variant(&table, &raw, "02", &prj, &plan));
    }

    #[test]
    fn refuses_a_non_inert_project_change() {
        let directory = tempfile::tempdir().unwrap();
        let (raw, canonical) = table_for(directory.path());
        let table = [(raw.as_str(), "02", canonical.as_str())];
        for changed in [
            // Units are significant.
            FULL.replace("English Units", "SI Units"),
            // So is any other record, such as the DSS file.
            FULL.replace("DSS File=dss", "DSS File=other.dss"),
            // The selected plan's own geometry declaration must stay.
            FULL.replace("Geom File=g02\r\n", ""),
            // Line endings are significant.
            FULL.replace("\r\n", "\n"),
        ] {
            let (prj, plan) = stage(directory.path(), &changed);
            assert!(
                !inert_variant(&table, &raw, "02", &prj, &plan),
                "admitted: {changed:?}"
            );
        }
    }

    #[test]
    fn refuses_a_steady_plan() {
        let directory = tempfile::tempdir().unwrap();
        let prj = directory.path().join("Example.prj");
        let plan = directory.path().join("Example.p02");
        fs::write(&prj, FULL).unwrap();
        fs::write(
            &plan,
            "Plan Title=Steady\r\nGeom File=g02\r\nFlow File=f01\r\n",
        )
        .unwrap();
        assert!(canonical_sha256(&prj, &plan).is_err());
        let raw = sha(FULL.as_bytes());
        let canonical = "0".repeat(64);
        let table = [(raw.as_str(), "02", canonical.as_str())];
        assert!(!inert_variant(&table, &raw, "02", &prj, &plan));
    }

    #[test]
    fn refuses_an_unlisted_pin_or_plan() {
        let directory = tempfile::tempdir().unwrap();
        let (raw, canonical) = table_for(directory.path());
        let (prj, plan) = stage(directory.path(), FULL);
        let table = [(raw.as_str(), "02", canonical.as_str())];
        assert!(!inert_variant(&table, &"0".repeat(64), "02", &prj, &plan));
        assert!(!inert_variant(&table, &raw, "03", &prj, &plan));
    }

    #[test]
    fn qualified_table_is_well_formed() {
        for (raw, plan, canonical) in QUALIFIED {
            assert_eq!(raw.len(), 64);
            assert_eq!(canonical.len(), 64);
            assert!(plan.len() == 2 && plan.bytes().all(|b| b.is_ascii_digit()));
        }
        let mut keys: Vec<_> = QUALIFIED.iter().map(|(raw, plan, _)| (raw, plan)).collect();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), QUALIFIED.len());
    }
}
