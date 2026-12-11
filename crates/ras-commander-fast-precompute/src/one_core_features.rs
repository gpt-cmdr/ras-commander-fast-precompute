//! Feature inventory for the frozen-geometry one-core route.
//!
//! A detected feature is evidence for dispatch. Each compiler must also validate the
//! grammar and values it supports. An inventory alone cannot qualify a compilation.

use crate::{
    R, contexp_plan, frozen_geometry, inline_gate_loss_settings, invalid, modpuls_plan,
    modpuls_settings, same_area,
    source::{ProjectSources, read_ras_text},
};
use serde_json::{Value, json};
use std::{collections::BTreeSet, path::Path};

/// The admitted feature set of the same-area 2D weir recipe.
pub(crate) const SAME_MESH_FEATURES: [&str; 3] =
    ["2d-diffusion-wave", "precip-hydrograph", "same-mesh-weirs"];

#[derive(Clone, Copy)]
pub(crate) enum Recipe {
    InlineGateLosses,
    ModifiedPuls,
    SameMeshWeirs,
}

impl Recipe {
    /// Every recipe the frozen-geometry ledger can admit (read by the documentation coverage test).
    #[cfg(test)]
    pub(crate) const ALL: [Recipe; 3] = [
        Self::InlineGateLosses,
        Self::ModifiedPuls,
        Self::SameMeshWeirs,
    ];

    pub(crate) fn profile(self) -> &'static str {
        match self {
            Self::InlineGateLosses => contexp_plan::PROFILE,
            Self::ModifiedPuls => modpuls_plan::PROFILE,
            Self::SameMeshWeirs => same_area::WA3.name,
        }
    }

    pub(crate) fn validate_refresh(self, refresh: Option<&Path>) -> R<()> {
        match (self, refresh) {
            (Self::InlineGateLosses, None) => {
                Err(invalid("inline-gate feature compilation requires --geometry-refresh").into())
            }
            (Self::ModifiedPuls, Some(_)) => Err(invalid(
                "Modified Puls feature compilation uses the frozen geometry directly. Omit --geometry-refresh",
            )
            .into()),
            (Self::SameMeshWeirs, Some(_)) => Err(invalid(
                "same-mesh weir feature compilation reads the frozen carrier geometry directly. Omit --geometry-refresh",
            )
            .into()),
            _ => Ok(()),
        }
    }
}

pub(crate) struct Admission {
    pub(crate) recipe: Recipe,
    pub(crate) pin: frozen_geometry::VerifiedPin,
    pub(crate) features: BTreeSet<&'static str>,
}

impl Admission {
    /// Receipt evidence for the same-area recipe.
    pub(crate) fn evidence(&self) -> Value {
        json!({
            "features": self.features,
            "frozen_geometry_key": self.pin.key,
            "frozen_geometry_sha256": self.pin.sha256,
            "cold_run_gate_credit": false,
            "geometry_dependency": "carrier dependency",
            "last_edited_source": "verified frozen geometry HDF",
        })
    }
}

pub(crate) fn verify(sources: &ProjectSources, ledger: &Path) -> R<Admission> {
    let pin = frozen_geometry::verify(ledger, &sources.geometry_hdf)?;
    let plan = read_ras_text(&sources.plan)?;
    let geometry = read_ras_text(&sources.geometry)?;
    let flow = read_ras_text(&sources.unsteady)?;
    let mut features = detect(
        &plan,
        &geometry,
        &flow,
        sources.english,
        sources.sediment_active,
    );
    // The same-area recipe carries a map projection through the carrier. The inventory it
    // replaces lists only the raw 2D features, so no other recipe overlaps with it.
    let same_mesh = same_mesh_features(&plan, &geometry, &flow, &features);
    if sources.gridded_dss.is_some() || (sources.projection.is_some() && same_mesh.is_none()) {
        return Err(invalid(&refusal(&features, &pin.key)).into());
    }
    if let Some(admitted) = same_mesh {
        features = admitted;
        return Ok(Admission {
            recipe: Recipe::SameMeshWeirs,
            pin,
            features,
        });
    }
    let recipe = match features.iter().copied().collect::<Vec<_>>().as_slice() {
        ["cross-sections", "inline-structures", "time-series-gates"] => {
            inline_gate_loss_settings::validate(&plan, &geometry, &flow)?;
            Recipe::InlineGateLosses
        }
        ["cross-sections"] | ["cross-sections", "modified-puls-routing"] => {
            modpuls_settings::validate(
                &plan,
                &geometry,
                &flow,
                features.contains("modified-puls-routing"),
            )?;
            Recipe::ModifiedPuls
        }
        _ => return Err(invalid(&refusal(&features, &pin.key)).into()),
    };
    Ok(Admission {
        recipe,
        pin,
        features,
    })
}

/// Raw inventory entries that, together, describe a single-area 2D plan with connections
/// and DSS forcing and nothing else this crate recognizes.
const SAME_MESH_RAW: [&str; 4] = [
    "2d-flow-areas",
    "dss-inputs",
    "hydraulic-connections",
    "storage-areas",
];

/// Classify a same-area 2D plan: diffusion wave, every connection joining the area to
/// itself, and a precipitation hydrograph boundary. Anything else returns `None`.
fn same_mesh_features(
    plan: &str,
    geometry: &str,
    flow: &str,
    raw: &BTreeSet<&'static str>,
) -> Option<BTreeSet<&'static str>> {
    if !raw.iter().copied().eq(SAME_MESH_RAW) {
        return None;
    }
    let equations: Vec<_> = records(plan)
        .filter(|(key, _)| *key == "UNET D2 Equation")
        .map(|(_, value)| value)
        .collect();
    let value_of = |text, key| -> Vec<String> {
        records(text)
            .filter(|(name, _)| *name == key)
            .map(|(_, value)| value.to_owned())
            .collect()
    };
    let (up, down) = (
        value_of(geometry, "Connection Up SA"),
        value_of(geometry, "Connection Dn SA"),
    );
    let connections = records(geometry)
        .filter(|(key, _)| *key == "Connection")
        .count();
    let precipitation = records(flow)
        .filter(|(key, _)| *key == "Precipitation Hydrograph")
        .count();
    let diffusion = equations == ["0"];
    let same_mesh = connections > 0 && up.len() == connections && up == down;
    (diffusion && same_mesh && precipitation == 1).then(|| SAME_MESH_FEATURES.into())
}

fn refusal(features: &BTreeSet<&str>, pin: &str) -> String {
    let detected = if features.is_empty() {
        "none recognized".to_owned()
    } else {
        features.iter().copied().collect::<Vec<_>>().join(", ")
    };
    format!(
        "unqualified one-core feature set: {detected}; no compiler has been qualified for this set (verified frozen geometry pin {pin})"
    )
}

fn records(text: &str) -> impl Iterator<Item = (&str, &str)> {
    text.lines()
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.trim(), value.trim()))
}

fn active(value: &str) -> bool {
    let value = value.split(',').next().unwrap_or_default().trim();
    !value.is_empty()
        && value != "0"
        && !value.eq_ignore_ascii_case("false")
        && !value.eq_ignore_ascii_case("disable")
}

fn detect(
    plan: &str,
    geometry: &str,
    flow: &str,
    english: bool,
    sediment_active: bool,
) -> BTreeSet<&'static str> {
    let mut features = BTreeSet::new();
    if !english {
        features.insert("si-units");
    }
    if sediment_active {
        features.insert("sediment");
    }

    features.extend(records(plan).filter_map(|(key, value)| match key {
        "Breach Loc" => Some("breaching"),
        "Run WQNet" if active(value) => Some("water-quality"),
        "Computation Time Step Use Courant" | "Computation Time Step Use Time Series"
            if active(value) =>
        {
            Some("variable-time-step")
        }
        "UNET Froude Reduction" if active(value) => Some("mixed-flow"),
        _ => None,
    }));

    features.extend(records(geometry).filter_map(|(key, value)| match key {
        "Type RM Length L Ch R" => match value.split(',').next().map(str::trim) {
            Some("1") => Some("cross-sections"),
            Some("2" | "3" | "4") => Some("bridge-or-culvert"),
            Some("5") => Some("inline-structures"),
            Some("6") => Some("lateral-structures"),
            _ => Some("unknown-geometry-node"),
        },
        "Storage Area" => Some("storage-areas"),
        "Storage Area Is2D" if active(value) => Some("2d-flow-areas"),
        "Connection" => Some("hydraulic-connections"),
        "Pump Station" => Some("pumps"),
        "IW Gate Opening" | "LW Gate Opening" | "Conn Gate Opening" => Some("gates"),
        "Multiple Barrel Culv" | "LW Culv" | "Connection Culv" => Some("culverts"),
        "Use Modified Puls Routing" if active(value) => Some("modified-puls-routing"),
        _ => None,
    }));

    features.extend(records(flow).filter_map(|(key, value)| match key {
        "Elev Controlled Gate" => Some("elevation-controlled-gates"),
        "Gate Openings" => Some("time-series-gates"),
        "Rule Operation" => Some("rules"),
        "Ground Water Interflow" if active(value) => Some("groundwater-interflow"),
        "Precipitation Mode" if active(value) => Some("precipitation"),
        "Gate Use DSS" | "Use DSS" if active(value) => Some("dss-inputs"),
        "Use Restart" if active(value) => Some("restart"),
        "Non-Newtonian Method" if active(value) => Some("non-newtonian-flow"),
        _ => None,
    }));

    features
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combines_features_across_source_roles() {
        let plan = "Breach Loc=example\nRun WQNet=0\nDisregard all Pumps=0\n";
        let geometry = "Type RM Length L Ch R= 1,42,20,20,20\n\
                        Type RM Length L Ch R= 6,41,20,20,20\n\
                        Pump Station=P1\nLW Culv=1\n";
        let flow = "Use DSS=False\nGate Use DSS= True\nRule Operation= example\n\
                    Gate Openings= 25\nUse Restart=0\n";
        assert_eq!(
            detect(plan, geometry, flow, true, true),
            BTreeSet::from([
                "breaching",
                "cross-sections",
                "culverts",
                "dss-inputs",
                "lateral-structures",
                "pumps",
                "rules",
                "sediment",
                "time-series-gates",
            ])
        );
    }

    const GEOMETRY: &str = "Storage Area=WA3,1,2\nStorage Area Is2D=-1\n\
                            Connection=W1,1,2\nConnection Up SA=WA3\nConnection Dn SA=WA3\n\
                            Connection=W2,1,2\nConnection Up SA=WA3\nConnection Dn SA=WA3\n";
    const FLOW: &str = "Boundary Location= , , , , ,WA3, ,\nUse DSS=True\n\
                        Precipitation Hydrograph=0\nBoundary Location= , , , , ,WA3, ,N1\n\
                        Friction Slope=0.001,0\n";

    #[test]
    fn same_area_weir_plan_collapses_to_the_admitted_feature_set() {
        let plan = "UNET D2 Name=WA3\nUNET D2 Equation=0\n";
        let raw = detect(plan, GEOMETRY, FLOW, true, false);
        assert_eq!(
            raw.iter().copied().collect::<Vec<_>>(),
            SAME_MESH_RAW,
            "the raw inventory is what the classifier replaces"
        );
        let admitted = same_mesh_features(plan, GEOMETRY, FLOW, &raw).unwrap();
        assert_eq!(
            admitted.iter().copied().collect::<Vec<_>>(),
            SAME_MESH_FEATURES
        );
    }

    #[test]
    fn same_area_classification_refuses_anything_beyond_the_recipe() {
        let plan = "UNET D2 Name=WA3\nUNET D2 Equation=0\n";
        let raw = detect(plan, GEOMETRY, FLOW, true, false);
        // Shallow water, a connection that joins two areas, a missing precipitation
        // boundary and an extra feature each break the recipe.
        let shallow = "UNET D2 Name=WA3\nUNET D2 Equation=1\n";
        assert!(same_mesh_features(shallow, GEOMETRY, FLOW, &raw).is_none());
        let joined = GEOMETRY.replacen("Connection Dn SA=WA3", "Connection Dn SA=OTHER", 1);
        assert!(same_mesh_features(plan, &joined, FLOW, &raw).is_none());
        let dry = FLOW.replace("Precipitation Hydrograph=0\n", "");
        assert!(same_mesh_features(plan, GEOMETRY, &dry, &raw).is_none());
        let gated = format!("{GEOMETRY}Conn Gate Opening=1\n");
        let with_gate = detect(plan, &gated, FLOW, true, false);
        assert!(with_gate.contains("gates"));
        assert!(same_mesh_features(plan, &gated, FLOW, &with_gate).is_none());
        let si = detect(plan, GEOMETRY, FLOW, false, false);
        assert!(same_mesh_features(plan, GEOMETRY, FLOW, &si).is_none());
        // No connections: the area alone is not the recipe.
        let bare = "Storage Area=WA3,1,2\nStorage Area Is2D=-1\n";
        let alone = detect(plan, bare, FLOW, true, false);
        assert!(same_mesh_features(plan, bare, FLOW, &alone).is_none());
    }

    #[test]
    fn unknown_geometry_and_unrecognized_feature_sets_are_refused() {
        let features = detect("", "Type RM Length L Ch R=99,42", "", true, false);
        assert!(refusal(&features, "test pin").contains("unknown-geometry-node"));
        let unknown = detect("", "", "Unsupported New Feature=1", true, false);
        assert!(refusal(&unknown, "test pin").starts_with("unqualified one-core feature set"));
    }
}
