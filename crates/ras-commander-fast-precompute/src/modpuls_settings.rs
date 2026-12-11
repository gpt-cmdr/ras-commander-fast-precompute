//! Source settings for the single-reach Modified Puls and rating compiler.

use crate::{
    R, invalid,
    one_core_source_settings::{
        FLOW_CARDS, GEOMETRY_CARDS, require_core_cards, require_known_cards, require_single_cards,
        solver_settings_sha256,
    },
    value,
};

const SOLVER_SETTINGS_SHA256: &str =
    "1e5e3ab9df91f3012cf7b7a916b8143ca2932c07935856d1e0e077ec7c78a17a";

const ROUTING_CARDS: &[&str] = &[
    "Composite Channel Slope",
    "Modified Puls Routing RC",
    "Modified Puls Routing Region",
    "Use Modified Puls Routing",
];

pub(crate) fn validate(plan: &str, geometry: &str, flow: &str, routing: bool) -> R<()> {
    let timestep = value(plan, "Computation Interval")?;
    if solver_settings_sha256(plan, Some("Computation Interval"))? != SOLVER_SETTINGS_SHA256
        || timestep != if routing { "30SEC" } else { "2MIN" }
    {
        return Err(
            invalid("unqualified one-core feature set: Modified Puls solver settings").into(),
        );
    }
    require_core_cards(plan, "Modified Puls")?;
    require_known_cards(geometry, GEOMETRY_CARDS, ROUTING_CARDS, "Modified Puls")?;
    require_known_cards(flow, FLOW_CARDS, &[], "Modified Puls")?;
    require_single_cards(&[
        (geometry, "River Reach"),
        (flow, "Flow Hydrograph"),
        (flow, "Rating Curve"),
        (flow, "Initial Flow Loc"),
    ])?;
    let flag = crate::one_core_source_settings::records(geometry, "Use Modified Puls Routing")
        .collect::<Vec<_>>();
    let regions =
        crate::one_core_source_settings::records(geometry, "Modified Puls Routing Region").count();
    let has_curves = crate::one_core_source_settings::records(geometry, "Modified Puls Routing RC")
        .next()
        .is_some();
    if (routing && (flag != ["-1"] || regions != 1 || !has_curves))
        || (!routing && (!matches!(flag.as_slice(), [] | ["0"]) || regions != 0 || has_curves))
    {
        return Err(
            invalid("unqualified one-core feature set: inconsistent Modified Puls cards").into(),
        );
    }
    Ok(())
}
