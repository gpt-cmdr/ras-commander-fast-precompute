//! Fresh compiled geometry inputs qualified against the Windows 7.0.2 handoff.

use crate::{R, invalid, invoke_writer, one_core::CoreParameters, source::assessment};
use serde_json::Value;
use std::{fs, path::Path};

pub(crate) struct Profile {
    sha256: &'static str,
    pub(crate) cores: CoreParameters,
}

impl Profile {
    pub(crate) fn for_plan(project: &Path, plan: &str) -> Option<Self> {
        use CoreParameters::{Mesh, MeshAndPipes, OneDimensional};
        let (sha256, cores) = match (project.file_name()?.to_str()?, plan) {
            ("Chippewa_2D.prj", "02") => (
                "3f481381131e29d12b396a6df2d66ab70acea40badc26e127e760ffccbf3ab43",
                Mesh,
            ),
            ("Weise.prj", "01") => (
                "9b1c046781b615c370337fe403f9be4858d8fc91eb24f59848a06d15e7e43f66",
                Mesh,
            ),
            ("Muncie.prj", "01") => (
                "b27b9c4cf1fb69468e7ca1a368b885ca748d66aeabf5911136f0b7e8ef5a9dba",
                OneDimensional,
            ),
            ("Muncie.prj", "03") => (
                "8830b0be610bc409871ebbf0e1994eff6eb3d11cef802264b5230b302c9cd643",
                Mesh,
            ),
            ("Muncie.prj", "04") => (
                "4dfab2d29d1c633047a5fabae4066b7f1c2ad75ba4e9a86ee7c9b72b325e902f",
                Mesh,
            ),
            ("DavisStormSystem.prj", "02") => (
                "4cb0a2f8d2735480bd2df8067a5aabd20951a115a905317ea4ac307866472262",
                MeshAndPipes,
            ),
            _ => return None,
        };
        Some(Self { sha256, cores })
    }

    pub(crate) fn export(
        &self,
        writer: &Path,
        cache: &Path,
        directory: &Path,
    ) -> R<(Value, Value)> {
        let identity = assessment(cache)?;
        self.require_cache(&identity)?;
        invoke_writer(writer, &[Path::new("export"), cache, directory])?;
        if identity != assessment(cache)? {
            return Err(invalid("refreshed geometry changed during compilation").into());
        }
        let schema = serde_json::from_slice(&fs::read(directory.join("schema.json"))?)?;
        Ok((schema, identity))
    }

    fn require_cache(&self, identity: &Value) -> R<()> {
        if identity["sha256"] != self.sha256 {
            return Err(invalid("unqualified refreshed geometry fingerprint for this plan").into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn muncie_refresh_refuses_a_cache_from_another_plan() -> R<()> {
        let project = Path::new("Muncie.prj");
        let p01 = Profile::for_plan(project, "01").unwrap();
        let p03 = Profile::for_plan(project, "03").unwrap();
        let p04 = Profile::for_plan(project, "04").unwrap();
        assert!(Profile::for_plan(project, "02").is_none());
        for (profile, other) in [(&p01, &p03), (&p03, &p04), (&p04, &p01)] {
            profile.require_cache(&json!({"sha256": profile.sha256}))?;
            assert!(
                profile
                    .require_cache(&json!({"sha256": other.sha256}))
                    .is_err()
            );
        }
        Ok(())
    }
}
