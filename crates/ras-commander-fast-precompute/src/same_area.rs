//! Profile parameters shared by the same-area 2D pre-solve compilers.
//!
//! One 2D flow area, a diffusion-wave plan, same-mesh weir connections, normal-depth
//! boundary lines and DSS6 forcing. WA2 (7.0.1) is the qualified instance. WA3 (7.0.2)
//! generalizes it: the area, the connection list, the boundary-line count and the DSS
//! record interval come from the authored text and the carrier instead of constants.
//!
//! Each profile pins the inputs it admits by SHA-256 and by the carrier schema fingerprint.
//! A profile that depends on evidence not yet captured lists it in [`Profile::pending`].
//! The compiler refuses with that list after every other check has passed, so the refusal
//! itself documents what a qualification run must still show.

use crate::{R, bald_eagle_sidecar::RELEASE, davis_hdf::DavisRelease, invalid};
use sha2::{Digest, Sha256};
use std::path::Path;

/// HEC-RAS release that produced the carrier geometry HDF and that the bundle targets.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Release {
    V66,
    V701,
    V702,
}

impl Release {
    /// Banner and `File Version` text. The carrier version must start with this string.
    pub(crate) fn banner(self) -> &'static str {
        match self {
            Self::V66 => "HEC-RAS 6.6 September 2024",
            Self::V701 => RELEASE,
            Self::V702 => "HEC-RAS 7.0.2 October 2026",
        }
    }

    pub(crate) fn davis(self) -> DavisRelease {
        match self {
            Self::V66 | Self::V701 => DavisRelease::V701,
            Self::V702 => DavisRelease::V702,
        }
    }
}

/// How the authored connection list is matched.
#[derive(Clone, Copy)]
pub(crate) enum Connections {
    /// Exactly these names, in this order (the qualified WA2 pair).
    Named(&'static [&'static str]),
    /// Every authored `Connection=` block, in authored order. At least one is required.
    Authored,
}

/// Which `Conn Use RC Family` / `Conn Weir WD` arrangements a profile admits.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum WeirForms {
    /// `RC Family=True` with an empty `Weir WD` (any finite coefficient).
    RatingFamily,
    /// The rating-family form and the plain weir form: `RC Family=False`, `Weir WD=0`,
    /// coefficient `0`.
    RatingFamilyAndPlain,
}

/// How DSS records are matched to boundary conditions.
#[derive(Clone, Copy)]
pub(crate) enum DssRules {
    /// One DSS precipitation series and ten in-file hourly flow hydrographs.
    LegacyInlineFlows,
    /// One discharge (`FLOW`, `1HOUR`) and one precipitation excess (`PRECIP-EXCESS`,
    /// `30MIN`) record: the qualified WA2 inventory.
    Fixed,
    /// One precipitation-excess record at any regular interval, plus at most one
    /// discharge record at any regular interval.
    AnyInterval,
}

/// A fact the compiler cannot derive from text and that a native capture must supply.
/// Both qualified profiles list none; the mechanism stays for the next profile.
#[derive(Clone, Copy)]
pub(crate) struct Pending {
    pub(crate) key: &'static str,
    pub(crate) detail: &'static str,
}

#[cfg_attr(not(feature = "dss"), allow(dead_code))]
pub(crate) struct Profile {
    pub(crate) name: &'static str,
    pub(crate) release: Release,
    /// Required area name, or `None` to take the single authored area as it is.
    pub(crate) area: Option<&'static str>,
    /// Project and unsteady file names, or `None` for the project that
    /// [`is_inline_inflow_project`] recognizes by its content.
    pub(crate) files: Option<(&'static str, &'static str)>,
    /// `(role, sha256)` pins for the authored text inputs.
    pub(crate) pins: [(&'static str, &'static str); 4],
    /// Fingerprint of the exported carrier schema and payload.
    pub(crate) geometry_fingerprint: &'static str,
    pub(crate) connections: Connections,
    pub(crate) weir_forms: WeirForms,
    /// Exact normal-depth boundary-line count, or `None` to take it from the text.
    pub(crate) normal_depths: Option<usize>,
    pub(crate) dss: DssRules,
    /// Positional control in the execution header (second row, second field).
    pub(crate) roughness_slots: &'static str,
    /// Unresolved facts. A non-empty list makes the compile refuse after validation.
    pub(crate) pending: &'static [Pending],
}

pub(crate) const WA2: Profile = Profile {
    name: "wa2-7.0.1-dss6",
    release: Release::V701,
    area: Some("WA2"),
    files: Some(("WA2.prj", "WA2.u01")),
    pins: [
        (
            "project",
            "f82b1d538e9e834892e3ebcd41b54d963b578320431afa4a6fe5a730d8df7de3",
        ),
        (
            "plan",
            "6f3cd555522e7b640979b2ceb6dd24a1af942faec43e25c07ced9d4aa59489d1",
        ),
        (
            "geometry",
            "a578e9c458e3217783f6e33c3dd044e943115674275b37e29d193adc84de4973",
        ),
        (
            "unsteady",
            "3b08dbac53a29ed0bb1111b1c05a654ac152ae6c630bbd55d3c3b80816712e1f",
        ),
    ],
    geometry_fingerprint: "dcd124033d210798d8b958505ec65bd9c89170e7d7bb618d5a54e55086b96afa",
    connections: Connections::Named(&["Gage No. 0737900", "Gage No. 0738000"]),
    weir_forms: WeirForms::RatingFamily,
    normal_depths: Some(8),
    dss: DssRules::Fixed,
    roughness_slots: "11",
    pending: &[],
};

/// Amite WA3 p01 under HEC-RAS 7.0.2: 17 same-mesh weir connections, 12 normal-depth lines
/// and one 15-minute DSS6 precipitation-excess boundary.
pub(crate) const WA3: Profile = Profile {
    name: "wa3-7.0.2-dss6",
    release: Release::V702,
    area: None,
    files: Some(("Amite_WA3.prj", "Amite_WA3.u01")),
    pins: [
        (
            "project",
            "db812ff1971135fb845f7da538c8437893f53dea2bc91b8151610929e0c89a78",
        ),
        (
            "plan",
            "376179412b5ba4ca08b5f45afdf68b5b286762e6c8f2e85cbfc44fd61decbe33",
        ),
        (
            "geometry",
            "6af7d32cbe1ec18c5b21edb49dfccaf9414a3950002a3db31ba42f1c988063e3",
        ),
        (
            "unsteady",
            "2fa30cdf3b544b1c5f2b090fbd3acc3616c24970f3a747487068046a27846e6a",
        ),
    ],
    // Measured on the refreshed 7.0.2 carrier of the pre-solve capture. The
    // fingerprint is payload-bound, so it does not admit the earlier native-a1 carrier.
    geometry_fingerprint: "59764ab66bea6ec7d902a4be8eb34930f00891606455d912f58bf47e9c073aee",
    connections: Connections::Authored,
    weir_forms: WeirForms::RatingFamilyAndPlain,
    normal_depths: None,
    dss: DssRules::AnyInterval,
    // The captured value for this pinned input (WA2 carries eleven).
    roughness_slots: "71",
    pending: &[],
};

/// SHA-256 of the project file of the second qualified Amite project, which has
/// ten in-file hourly inflows. legacy66_inputs.json pins its other inputs.
pub(crate) const INLINE_INFLOW_PROJECT: &str =
    "2b2b450535aaf7bd848e9db72391b2230a42c5f6de50de306fb78faca9049234";

/// Whether `project` is the pinned inline-inflow project file, whatever its name.
pub(crate) fn is_inline_inflow_project(project: &Path) -> bool {
    std::fs::read(project)
        .is_ok_and(|bytes| format!("{:x}", Sha256::digest(bytes)) == INLINE_INFLOW_PROJECT)
}

impl Profile {
    pub(crate) fn admits_project(&self, project: &Path) -> bool {
        match self.files {
            Some((name, _)) => project.file_name().is_some_and(|file| file == name),
            None => is_inline_inflow_project(project),
        }
    }

    #[cfg_attr(not(feature = "dss"), allow(dead_code))]
    pub(crate) fn admits_unsteady(&self, project: &Path, unsteady: &Path) -> bool {
        match self.files {
            Some((_, name)) => unsteady.file_name().is_some_and(|file| file == name),
            None => unsteady.file_name() == project.with_extension("u01").file_name(),
        }
    }
}

/// These routes use legacy66_inputs.json for the full text, forcing and geometry pins.
pub(crate) fn legacy_profile(project: &Path) -> R<Profile> {
    let profile = Profile {
        release: Release::V66,
        pins: [("", ""); 4],
        geometry_fingerprint: "",
        ..WA3
    };
    match project.file_name().and_then(|name| name.to_str()) {
        Some("Amite_WA3.prj") => Ok(Profile {
            name: "wa3-6.6-dss6",
            normal_depths: Some(12),
            ..profile
        }),
        _ if is_inline_inflow_project(project) => Ok(Profile {
            name: "amite-inline-6.6-dss6",
            files: None,
            roughness_slots: "11",
            normal_depths: Some(4),
            dss: DssRules::LegacyInlineFlows,
            ..profile
        }),
        _ => Err(invalid("unqualified 6.6 same-area project").into()),
    }
}

/// Connection-count derived sizes in the execution header.
pub(crate) struct Sizes {
    /// Solver nodes: the area, each connection and the two synthetic cross sections.
    pub(crate) nodes: usize,
    /// Authored crest ordinate pairs over all connections.
    pub(crate) profile_pairs: usize,
    /// Connection count.
    pub(crate) connections: usize,
}

impl Sizes {
    pub(crate) fn arrays(&self) -> usize {
        5 * self.connections + 2
    }

    pub(crate) fn profile_fields(&self) -> usize {
        2 * self.profile_pairs + 8
    }

    /// First synthetic cross-section node. Nodes are numbered from one.
    pub(crate) fn first_section(&self) -> usize {
        self.nodes - 1
    }
}

/// The single authored 2D flow area of a same-area profile.
///
/// The geometry holds exactly one `Storage Area=` record and no 1D reach or pump station.
pub(crate) fn area_name(geometry: &str, profile: &Profile) -> R<String> {
    let mut areas = geometry
        .lines()
        .filter_map(|row| row.strip_prefix("Storage Area="));
    let name = match (areas.next(), areas.next()) {
        (Some(record), None) => record.split(',').next().unwrap_or("").trim(),
        _ => return Err(invalid("expected a single authored 2D flow area").into()),
    };
    if name.is_empty()
        || name.len() > 16
        || !name.is_ascii()
        || profile.area.is_some_and(|required| required != name)
        || geometry
            .lines()
            .any(|row| row.starts_with("River Reach=") || row.starts_with("Pump Station="))
    {
        return Err(invalid(&format!(
            "expected {} with a single area and a synthetic reach",
            profile.name
        ))
        .into());
    }
    Ok(name.to_owned())
}

/// Parse a DSS regular-interval part (`15MIN`, `1HOUR`, `30MINUTE`, `1DAY`) into seconds.
#[cfg_attr(not(feature = "dss"), allow(dead_code))]
pub(crate) fn interval_seconds(part: &str) -> R<i64> {
    let upper = part.to_ascii_uppercase();
    let digits = upper.chars().take_while(char::is_ascii_digit).count();
    let (count, unit) = upper.split_at(digits);
    let count: i64 = count.parse().map_err(|_| invalid("invalid DSS interval"))?;
    let unit = match unit {
        "MIN" | "MINUTE" | "MINUTES" => 60,
        "HOUR" | "HOURS" => 3600,
        "DAY" | "DAYS" => 86_400,
        _ => return Err(invalid("unsupported DSS interval unit").into()),
    };
    if count <= 0 {
        return Err(invalid("invalid DSS interval").into());
    }
    Ok(count * unit)
}

/// The refusal for a profile whose capture-dependent facts are unresolved.
///
/// A profile with no [`Profile::pending`] entries has nothing left to capture and never
/// refuses here. The qualified profiles list none.
pub(crate) fn refuse_pending(profile: &Profile) -> R<()> {
    if profile.pending.is_empty() {
        return Ok(());
    }
    let detail = profile
        .pending
        .iter()
        .map(|item| format!("{}: {}", item.key, item.detail))
        .collect::<Vec<_>>()
        .join("; ");
    Err(invalid(&format!(
        "capture pending: profile {} needs native capture evidence before it can build ({detail})",
        profile.name
    ))
    .into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intervals_cover_the_observed_record_spellings() {
        for (text, seconds) in [
            ("1MIN", 60),
            ("5MIN", 300),
            ("15MIN", 900),
            ("30MIN", 1800),
            ("30minute", 1800),
            ("1HOUR", 3600),
            ("1DAY", 86_400),
        ] {
            assert_eq!(interval_seconds(text).unwrap(), seconds, "{text}");
        }
        for text in ["", "MIN", "0MIN", "IR-YEAR", "15SEC", "1.5HOUR"] {
            assert!(interval_seconds(text).is_err(), "{text}");
        }
    }

    #[test]
    fn header_sizes_follow_the_connection_count() {
        // The qualified headers carry 12 arrays for two connections and 22 for four.
        let sizes = |connections| Sizes {
            nodes: connections + 3,
            profile_pairs: 0,
            connections,
        };
        assert_eq!(sizes(2).arrays(), 12);
        assert_eq!(sizes(4).arrays(), 22);
        assert_eq!(sizes(17).arrays(), 87);
        assert_eq!(sizes(2).first_section(), 4);
        assert_eq!(sizes(17).nodes, 20);
        assert_eq!(sizes(17).first_section(), 19);
    }

    #[test]
    fn only_profiles_with_open_evidence_refuse() {
        assert!(refuse_pending(&WA2).is_ok());
        assert!(refuse_pending(&WA3).is_ok());
        let open = Profile {
            pending: &[Pending {
                key: "example",
                detail: "an unresolved fact",
            }],
            ..WA3
        };
        let message = refuse_pending(&open).unwrap_err().to_string();
        assert!(message.starts_with("capture pending:"));
        assert!(message.contains("example: an unresolved fact"));
    }
}
