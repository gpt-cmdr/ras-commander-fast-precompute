//! The admission registry: every project and plan the compiler can accept.
//!
//! `build` selects its profile from [`select`], which walks [`ROUTES`] in order, so this table is
//! the dispatch table, not a copy of it. A route accepts a project file name and plan number only;
//! the profile's own `require_profile` then refuses any input revision outside its pins. The
//! frozen-geometry ledger routes are selected by feature set, not by name, so they are listed in
//! [`ledger_profiles`].
//!
//! `docs/equivalence.md` must carry a row for each route and profile. The test at the end of this
//! file enforces that, using the keys `<!-- route: PROJECT.prj NN -->` and
//! `<!-- profile: ID -->` in each row's first cell.

use crate::{
    bald_eagle_1d, bald_eagle_legacy_plan, bald_eagle_p05, bald_eagle_p13, bald_eagle_p15,
    bald_eagle_p17, bald_eagle_p18, baxter_plan, beaver_crossings_plan, contexp_plan, diamond_plan,
    encroachment_plan, groundwater_interac, hager_plan, ib_stage_full, inline_gates_full,
    l40_levee_plan, levee_breach_plan, mannings_calibration_plan, mixed_flow_plan, modpuls_plan,
    navigation_dam_plan, orleans_plan, overflow_complex_plan, overflow_plan, pumps_plan,
    rule_stock_plan, same_area, sedrulelat_plan, stock_1d, stock_crossings_plan, stock_gate_plans,
    three_reaches, three_unsteady, toro_negro_plan, toro_negro_upper_plan, two_gates, ungaged_plan,
    weise_plan,
};

pub(crate) const ETHER_HOLLOW: &str = "ether-hollow-7.0.1-inline";
pub(crate) const CHIPPEWA: &str = "chippewa-sediment";
pub(crate) const SILETZ: &str = "siletz";
pub(crate) const DAVIS: &str = "davis-pipe-network";
pub(crate) const MUNCIE: &str = "muncie-mixed-1d-2d";
pub(crate) const JUNCTION: &str = "junction-hydraulics-1d";
pub(crate) const BALD_EAGLE_G01: &str = "bald-eagle-g01-storage";
pub(crate) const BALD_EAGLE_BREACH: &str = "bald-eagle-7.0.1-breach";
pub(crate) const BALD_EAGLE_DRY_CONTROL: &str = "bald-eagle-7.0.1-dry-control";
pub(crate) const BALD_EAGLE_DSS6: &str = "bald-eagle-7.0.1-dss6";
pub(crate) const KLAWITTER: &str = "klawitter-dss7";

/// A condition on the resolved sources beyond the project name, plan number and unit flags.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Guard {
    Any,
    /// The 1D BaldEagleDamBrk source (no projection or mapper, English, plans 02-11).
    Bald1dSource,
    /// Not the 1D source.
    NotBald1dSource,
    /// The plan has no gridded DSS precipitation input.
    NoGriddedDss,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Route {
    pub projects: &'static [&'static str],
    pub plans: &'static [&'static str],
    pub sediment: bool,
    pub english: bool,
    pub guard: Guard,
    pub profile: &'static str,
}

const fn route(
    projects: &'static [&'static str],
    plans: &'static [&'static str],
    sediment: bool,
    english: bool,
    guard: Guard,
    profile: &'static str,
) -> Route {
    Route {
        projects,
        plans,
        sediment,
        english,
        guard,
        profile,
    }
}

/// Plain English-unit, clear-water route.
const fn stock(
    projects: &'static [&'static str],
    plans: &'static [&'static str],
    profile: &'static str,
) -> Route {
    route(projects, plans, false, true, Guard::Any, profile)
}

/// Routes in dispatch order: the first match wins.
pub(crate) const ROUTES: &[Route] = &[
    // The Bald Eagle storage-area family is built before the table below is consulted.
    route(
        &["BaldEagleDamBrk.prj"],
        &["01", "02", "04", "19"],
        false,
        true,
        Guard::NotBald1dSource,
        BALD_EAGLE_G01,
    ),
    stock(&["Baxter.prj"], &["02"], baxter_plan::PROFILE),
    stock(&["OrleansEx.prj"], &["02"], orleans_plan::PROFILE),
    stock(
        &["UnsteadyEncroachment.prj"],
        &["03"],
        encroachment_plan::PROFILE,
    ),
    stock(&["Diamond.prj"], &["01"], diamond_plan::PROFILE),
    stock(
        &["Manning'snCalibra.prj"],
        &["01", "02", "03", "04", "05"],
        mannings_calibration_plan::PROFILE,
    ),
    stock(&["EtherHollow.prj"], &["01"], ETHER_HOLLOW),
    route(
        &["BaldEagleDamBrk.prj"],
        &["02", "03", "04", "05", "06", "07", "08", "09", "10", "11"],
        false,
        true,
        Guard::Bald1dSource,
        bald_eagle_1d::PROFILE,
    ),
    stock(&["BaldEagleDamBrk.prj"], &["18"], bald_eagle_p18::PROFILE),
    stock(&["BaldEagleDamBrk.prj"], &["15"], bald_eagle_p15::PROFILE),
    stock(&["BaldEagleDamBrk.prj"], &["05"], bald_eagle_p05::PROFILE),
    stock(&["BaldEagleDamBrk.prj"], &["13"], bald_eagle_p13::PROFILE),
    stock(&["BaldEagleDamBrk.prj"], &["17"], bald_eagle_p17::PROFILE),
    stock(&["BaldEagleDamBrk.prj"], &["03"], BALD_EAGLE_BREACH),
    route(
        &["BaldEagleDamBrk.prj"],
        &["06"],
        false,
        true,
        Guard::NoGriddedDss,
        BALD_EAGLE_DRY_CONTROL,
    ),
    stock(&["BaldEagleDamBrk.prj"], &["06"], BALD_EAGLE_DSS6),
    route(
        &["SedRuleLat.prj"],
        &["05"],
        true,
        true,
        Guard::Any,
        sedrulelat_plan::PROFILE,
    ),
    route(
        &["Weise.prj"],
        &["01"],
        true,
        false,
        Guard::Any,
        weise_plan::PROFILE,
    ),
    route(
        &["Chippewa_2D.prj"],
        &["02"],
        true,
        true,
        Guard::Any,
        CHIPPEWA,
    ),
    stock(&["Siletz_2D.prj"], &["08"], SILETZ),
    stock(&["DavisStormSystem.prj"], &["02"], DAVIS),
    stock(&["Muncie.prj"], &["01", "03", "04"], MUNCIE),
    stock(
        &["LeveeBreach.prj", "LeveeBreachErosion.prj"],
        &["01"],
        levee_breach_plan::PROFILE,
    ),
    stock(
        &["L40_Levee_Outflow_H.prj"],
        &["06"],
        l40_levee_plan::PROFILE,
    ),
    stock(&["StPaul.prj"], &["03"], navigation_dam_plan::PROFILE),
    stock(&["ROCK_TEST.prj"], &["02"], navigation_dam_plan::PROFILE),
    stock(
        &["BaldEagle.prj", "BaldEDmbrk.prj"],
        &["01"],
        bald_eagle_legacy_plan::PROFILE,
    ),
    stock(
        &["JunctionHydraulics.prj"],
        &["01", "02"],
        stock_crossings_plan::PROFILE,
    ),
    stock(
        &["3ReachUnsteady.prj"],
        &["01"],
        stock_crossings_plan::PROFILE,
    ),
    stock(&["JunctionHydraulics.prj"], &["03", "04"], JUNCTION),
    stock(
        &[
            "Beav_Culvert.prj",
            "CulvertFlap.prj",
            "LatMultXS.prj",
            "LatWeirCulverts.prj",
            "Beav_Lateral.prj",
            "BeaverSALeak.prj",
        ],
        &["01"],
        beaver_crossings_plan::PROFILE,
    ),
    stock(
        &["UnsteadyEncroachment.prj"],
        &["02"],
        beaver_crossings_plan::PROFILE,
    ),
    stock(&["beaver.prj"], &["03"], beaver_crossings_plan::PROFILE),
    stock(&["Beaver_LS_SAConn.prj"], &["01"], stock_1d::PROFILE),
    stock(
        &["GroundwaterInterac.prj"],
        &["01", "02"],
        groundwater_interac::PROFILE,
    ),
    stock(
        &[
            "RuleTimeofDay.prj",
            "RuleAndTimeSeries.prj",
            "RulePoolAndLat.prj",
            "Canal.prj",
        ],
        &["01"],
        rule_stock_plan::PROFILE,
    ),
    stock(&["TwoGateGrps.prj"], &["01"], two_gates::PROFILE),
    stock(&["3Reach_with_Lat.prj"], &["01"], three_reaches::PROFILE),
    stock(&["3ReachUnsteady.prj"], &["02"], three_unsteady::PROFILE),
    stock(&["IBStageFlowTest.prj"], &["01"], ib_stage_full::PROFILE),
    stock(&["Inline_3Gates.prj"], &["01"], inline_gates_full::PROFILE),
    stock(&["Pumps.prj"], &["01"], pumps_plan::PROFILE),
    stock(&["PumpRule.prj"], &["03"], pumps_plan::PROFILE),
    stock(&["MixedFlow.prj"], &["02"], mixed_flow_plan::PROFILE),
    stock(
        &["ToroNegroLowerReach.prj"],
        &["08"],
        toro_negro_plan::PROFILE,
    ),
    stock(
        &["RioToroNegroUpperReach.prj"],
        &["05"],
        toro_negro_upper_plan::PROFILE,
    ),
    stock(&["Ungaged_area.prj"], &["02", "03"], ungaged_plan::PROFILE),
    stock(
        &["ElevControledGates.prj", "InlineStructureE.prj"],
        &["01"],
        stock_gate_plans::PROFILE,
    ),
    stock(&["ContExp.prj"], &["01", "03", "04"], contexp_plan::PROFILE),
    stock(
        &["HagerLatWeir.prj"],
        &["06", "07", "08"],
        hager_plan::PROFILE,
    ),
    stock(
        &["ModPulsRoutingTes.prj"],
        &["03", "06"],
        modpuls_plan::PROFILE,
    ),
    stock(&["Overflow.prj"], &["05"], overflow_complex_plan::PROFILE),
    stock(
        &["Overflow.prj"],
        &["01", "02", "03", "04", "06", "07"],
        overflow_plan::PROFILE,
    ),
];

/// Routes that bypass [`ROUTES`] because the build command or `build_bundle` handles them first.
/// Each carries its own source checks.
pub(crate) const DIRECT_ROUTES: &[Route] = &[
    // WA2: `wa2_event::build` with the qualified same-area profile.
    route(
        &["WA2.prj"],
        &["01"],
        false,
        true,
        Guard::Any,
        same_area::WA2.name,
    ),
    // Klawitter: `build_klawitter`; the release is read from the sources (7.0.1 or 7.0.2).
    route(&["KLW_2D.prj"], &["01"], false, true, Guard::Any, KLAWITTER),
];

/// Select the profile for a resolved project, or `None` when no route admits it.
pub(crate) fn select(
    project: Option<&str>,
    plan: &str,
    sediment: bool,
    english: bool,
    bald_1d_source: bool,
    gridded_dss: bool,
) -> Option<&'static str> {
    let project = project?;
    ROUTES
        .iter()
        .find(|route| {
            route.projects.contains(&project)
                && route.plans.contains(&plan)
                && route.sediment == sediment
                && route.english == english
                && match route.guard {
                    Guard::Any => true,
                    Guard::Bald1dSource => bald_1d_source,
                    Guard::NotBald1dSource => !bald_1d_source,
                    Guard::NoGriddedDss => !gridded_dss,
                }
        })
        .map(|route| route.profile)
}

/// Whether `project` is the project file of the direct route that builds `profile`.
pub(crate) fn is_direct(profile: &str, project: Option<&str>) -> bool {
    project.is_some_and(|project| {
        DIRECT_ROUTES
            .iter()
            .any(|route| route.profile == profile && route.projects.contains(&project))
    })
}

/// Whether the Bald Eagle storage-area family builds this project and plan before the table is
/// consulted.
pub(crate) fn is_bald_eagle_g01(project: Option<&str>, plan: &str) -> bool {
    project.is_some_and(|project| {
        ROUTES.iter().any(|route| {
            route.profile == BALD_EAGLE_G01
                && route.projects.contains(&project)
                && route.plans.contains(&plan)
        })
    })
}

/// Profiles reached through the frozen-geometry ledger, selected by feature set.
#[cfg(test)]
pub(crate) fn ledger_profiles() -> Vec<&'static str> {
    crate::one_core_features::Recipe::ALL
        .iter()
        .map(|recipe| recipe.profile())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    const DOCS: &str = include_str!("../../../docs/equivalence.md");

    /// `<!-- route: PROJECT.prj NN -->` for every project and plan a route accepts.
    fn route_keys() -> BTreeSet<String> {
        let mut keys = BTreeSet::new();
        for route in ROUTES.iter().chain(DIRECT_ROUTES) {
            for project in route.projects {
                for plan in route.plans {
                    let suffix = if route.guard == Guard::Bald1dSource {
                        " 1d"
                    } else {
                        ""
                    };
                    keys.insert(format!("{project} {plan}{suffix}"));
                }
            }
        }
        keys
    }

    fn profile_keys() -> BTreeSet<String> {
        ROUTES
            .iter()
            .chain(DIRECT_ROUTES)
            .map(|route| route.profile.to_string())
            .chain(ledger_profiles().into_iter().map(str::to_string))
            .collect()
    }

    /// Every `<!-- kind: value -->` marker in the page.
    fn markers(kind: &str) -> BTreeSet<String> {
        let open = format!("<!-- {kind}: ");
        let mut found = BTreeSet::new();
        let mut rest = DOCS;
        while let Some(start) = rest.find(&open) {
            let after = &rest[start + open.len()..];
            let end = after.find(" -->").expect("unterminated marker");
            found.insert(after[..end].to_string());
            rest = &after[end..];
        }
        found
    }

    #[test]
    fn registry_is_the_dispatch_table() {
        // Each route is reachable through `select` with the inputs it declares.
        for route in ROUTES {
            let bald = route.guard == Guard::Bald1dSource;
            let gridded = route.profile == BALD_EAGLE_DSS6;
            for project in route.projects {
                for plan in route.plans {
                    assert_eq!(
                        select(
                            Some(project),
                            plan,
                            route.sediment,
                            route.english,
                            bald,
                            gridded
                        ),
                        Some(route.profile),
                        "{project} p{plan} is shadowed by an earlier route"
                    );
                }
            }
        }
        // A project outside the table, a plan outside its list and a unit flip are refused.
        assert_eq!(
            select(Some("Nope.prj"), "01", false, true, false, false),
            None
        );
        assert_eq!(
            select(Some("Baxter.prj"), "03", false, true, false, false),
            None
        );
        assert_eq!(
            select(Some("Baxter.prj"), "02", false, false, false, false),
            None
        );
        assert_eq!(select(None, "02", false, true, false, false), None);
    }

    #[test]
    fn every_accepted_route_and_profile_has_an_equivalence_row() {
        let documented_routes = markers("route");
        let documented_profiles = markers("profile");
        let missing_routes: Vec<_> = route_keys()
            .into_iter()
            .filter(|key| !documented_routes.contains(key))
            .collect();
        let missing_profiles: Vec<_> = profile_keys()
            .into_iter()
            .filter(|key| !documented_profiles.contains(key))
            .collect();
        assert!(
            missing_routes.is_empty() && missing_profiles.is_empty(),
            "docs/equivalence.md has no row for routes {missing_routes:?} / profiles {missing_profiles:?}"
        );
    }

    #[test]
    fn every_documented_key_is_an_accepted_route_or_profile() {
        let routes = route_keys();
        let profiles = profile_keys();
        let stale_routes: Vec<_> = markers("route")
            .into_iter()
            .filter(|key| !routes.contains(key))
            .collect();
        let stale_profiles: Vec<_> = markers("profile")
            .into_iter()
            .filter(|key| !profiles.contains(key))
            .collect();
        assert!(
            stale_routes.is_empty() && stale_profiles.is_empty(),
            "docs/equivalence.md names routes {stale_routes:?} / profiles {stale_profiles:?} the binary does not accept"
        );
    }
}
