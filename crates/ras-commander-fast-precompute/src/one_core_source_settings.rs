//! Source-card validation shared by the single-reach one-core compilers.

use crate::{R, invalid};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

pub(crate) const GEOMETRY_CARDS: &[&str] = &[
    "#Mann",
    "#Sta/Elev",
    "#XS Ineff",
    "Bank Sta",
    "Chan Stop Cuts",
    "Exp/Cntr",
    "GIS Cross Section Layer",
    "GIS DTM",
    "GIS DTM Type",
    "GIS Data Extents",
    "GIS Datum",
    "GIS Limit At Bridges",
    "GIS Map Projection",
    "GIS Projection Zone",
    "GIS Ratio Cuts To Invert",
    "GIS Stream Layer",
    "GIS Units",
    "GIS Vertical Datum",
    "Geom Title",
    "Levee",
    "Modified Puls Routing Source PlanID",
    "Node Last Edited Time",
    "Node Photo",
    "Permanent Ineff",
    "Program Version",
    "Rch Text X Y",
    "Reach XY",
    "Reverse River Text",
    "River Reach",
    "Type RM Length L Ch R",
    "Use User Specified Reach Order",
    "Viewing Rectangle",
    "XS GIS Cut Line",
    "XS HTab Starting El and Incr",
    "XS Rating Curve",
];

pub(crate) const FLOW_CARDS: &[&str] = &[
    "Boundary Location",
    "CWMS InputPosition",
    "Critical Boundary Flow",
    "DSS Path",
    "Fixed Start Date/Time",
    "Flow Hydrograph",
    "Flow Title",
    "Initial Flow Loc",
    "Interval",
    "Is Critical Boundary",
    "Program Version",
    "Rating Curve",
    "Use DSS",
    "Use Fixed Start Time",
    "Use Restart",
];

pub(crate) fn records<'a>(text: &'a str, card: &'a str) -> impl Iterator<Item = &'a str> {
    text.lines()
        .filter_map(|line| line.split_once('='))
        .filter_map(move |(key, value)| (key.trim() == card).then(|| value.trim()))
}

pub(crate) fn require_known_cards(
    text: &str,
    common: &[&str],
    specific: &[&str],
    recipe: &str,
) -> R<()> {
    for (key, _) in text.lines().filter_map(|line| line.split_once('=')) {
        let key = key.trim();
        if !common.contains(&key) && !specific.contains(&key) {
            return Err(invalid(&format!(
                "unqualified one-core feature set: unsupported {recipe} card {key:?}"
            ))
            .into());
        }
    }
    Ok(())
}

pub(crate) fn require_core_cards(plan: &str, recipe: &str) -> R<()> {
    for core in ["UNET D1 Cores=", "UNET D2 Cores=", "PS Cores="] {
        if !plan.lines().any(|line| line.starts_with(core)) {
            return Err(invalid(&format!(
                "unqualified one-core feature set: missing or malformed {recipe} core cards"
            ))
            .into());
        }
    }
    Ok(())
}

pub(crate) fn require_single_cards(cards: &[(&str, &str)]) -> R<()> {
    for &(text, card) in cards {
        if records(text, card).count() != 1 {
            return Err(invalid(&format!(
                "unqualified one-core feature set: expected one {card} card"
            ))
            .into());
        }
    }
    Ok(())
}

pub(crate) fn solver_settings_sha256(plan: &str, extra_variable_card: Option<&str>) -> R<String> {
    let mut settings = Vec::new();
    let mut variable_cards = BTreeSet::new();
    for line in plan.lines().map(str::trim).filter(|line| !line.is_empty()) {
        let Some((key, value)) = line.split_once('=') else {
            settings.push(line.to_owned());
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        if key == "Stage Flow Hydrograph" {
            continue;
        }
        if Some(key) == extra_variable_card
            || matches!(
                key,
                "Plan Title"
                    | "Short Identifier"
                    | "Simulation Date"
                    | "Geom File"
                    | "Flow File"
                    | "UNET D1 Cores"
                    | "UNET D2 Cores"
                    | "PS Cores"
                    | "Write HDF5 File"
            )
        {
            if !variable_cards.insert(key)
                || (key == "Write HDF5 File" && !matches!(value, "0" | "1"))
                || (matches!(key, "UNET D1 Cores" | "UNET D2 Cores" | "PS Cores")
                    && value.parse::<u32>().is_err())
            {
                return Err(invalid(&format!(
                    "unqualified one-core feature set: invalid or duplicate {key} card"
                ))
                .into());
            }
        } else {
            settings.push(format!("{key}={value}"));
        }
    }
    settings.sort_unstable();
    Ok(format!("{:x}", Sha256::digest(settings.join("\n"))))
}
