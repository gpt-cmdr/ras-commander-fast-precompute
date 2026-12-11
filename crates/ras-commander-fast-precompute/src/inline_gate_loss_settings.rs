//! Authoring settings qualified for a 1D time-series inline gate and loss coefficients.

use crate::{
    R,
    contexp_execution::{GATE_HEADER, WEIR_HEADER},
    invalid,
    one_core_source_settings::{
        FLOW_CARDS, GEOMETRY_CARDS, require_core_cards, require_known_cards, require_single_cards,
        solver_settings_sha256,
    },
};

// One common set of solver options covers the steady loss, unsteady expansion
// and contraction, and minor-loss variants. The run window, selected files,
// output stations, core cards and titles are validated by the compiler.
const SOLVER_SETTINGS_SHA256: &str =
    "ffc7c7ac31858a8704170a14a7b71ae44223ea341f9330e31cd682f85f836187";

const WEIR_CARDS: &[&str] = &[
    "#Inline Weir SE",
    "Exp/Cntr(USF)",
    "IW Pilot Flow",
    "Minor Loss Coefficient",
];

const GATE_CARDS: &[&str] = &[
    "Gate DSS Path",
    "Gate Fixed Start Date/Time",
    "Gate Name",
    "Gate Openings",
    "Gate Time Interval",
    "Gate Use DSS",
    "Gate Use Fixed Start Time",
];

pub(crate) fn validate(plan: &str, geometry: &str, flow: &str) -> R<()> {
    if solver_settings_sha256(plan, None)? != SOLVER_SETTINGS_SHA256 {
        return Err(
            invalid("unqualified one-core feature set: inline-gate solver settings").into(),
        );
    }
    require_known_cards(geometry, GEOMETRY_CARDS, WEIR_CARDS, "inline-gate")?;
    require_known_cards(flow, FLOW_CARDS, GATE_CARDS, "inline-gate")?;

    // These records have comma-delimited headers instead of assignment cards.
    for header in [WEIR_HEADER, GATE_HEADER] {
        if geometry.lines().filter(|line| *line == header).count() != 1 {
            return Err(invalid(
                "unqualified one-core feature set: expected one inline weir and one gate group",
            )
            .into());
        }
    }

    require_core_cards(plan, "inline-gate")?;
    require_single_cards(&[
        (geometry, "River Reach"),
        (geometry, "#Inline Weir SE"),
        (flow, "Gate Openings"),
        (flow, "Flow Hydrograph"),
        (flow, "Rating Curve"),
        (flow, "Initial Flow Loc"),
    ])
}
