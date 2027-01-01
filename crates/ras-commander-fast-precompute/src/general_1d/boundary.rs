//! The boundary sidecar (`.bNN`).

use super::{
    FLOW, GATE, JUNCTION, STORAGE,
    compiled::{BANNER, Compiled, End, Kind, Structures},
    deck::{Deck, flag, num},
    flow::{Flow, Forcing, Ordinates, Place},
    plan::Plan,
    refuse_as,
};
use crate::{R, event_date};

/// The largest value of a series block marks its end.
const END: &str = " 3.4E+38";

fn hydrograph(out: &mut Deck, series: &Ordinates) {
    out.cols(&[series.values.len().to_string()]);
    out.table(series.hours().flatten(), 10);
}

/// The outer ends of the network: first or last cross section and its boundary condition.
fn outer<'a>(
    geometry: &Compiled,
    flow: &'a Flow<Ordinates>,
    upstream: bool,
) -> R<Vec<(usize, [String; 3], &'a Forcing<Ordinates>)>> {
    let mut out = Vec::new();
    for reach in &geometry.reaches {
        let (end, node) = if upstream {
            (&reach.up, reach.nodes.first())
        } else {
            (&reach.down, reach.nodes.last())
        };
        let (End::External, Some(node)) = (end, node) else {
            continue;
        };
        let id = geometry.sections[node.at].id.clone();
        let forcing = flow.at(&id)?;
        let fits = match forcing {
            Forcing::Flow(_) => upstream,
            Forcing::Stage(_) | Forcing::NormalDepth(_) | Forcing::Rating(_) => !upstream,
            _ => false,
        };
        if !fits {
            return refuse_as(
                FLOW,
                format!(
                    "the boundary condition at {} {} {} is not supported there",
                    id[0], id[1], id[2]
                ),
            );
        }
        out.push((node.number, id, forcing));
    }
    Ok(out)
}

/// The gate groups of a structure with their opening series, in compiled order.
fn gate_series<'a>(
    geometry: &Compiled,
    flow: &'a Flow<Ordinates>,
) -> R<Vec<(usize, [String; 3], Vec<(String, &'a Ordinates)>)>> {
    let mut out = Vec::new();
    let mut used = 0;
    if let Some(found) = &geometry.structures {
        for (reach, node) in geometry.nodes() {
            let (Kind::Inline | Kind::Lateral, Some((groups, _))) = (node.kind, &found.gates)
            else {
                continue;
            };
            let owned = Structures::owned(groups, node.at)?;
            if owned.is_empty() {
                continue;
            }
            let id = [
                reach.id[0].clone(),
                reach.id[1].clone(),
                found.attributes.text(node.at, "RS")?.to_owned(),
            ];
            let name = found.label(node.at);
            let mut series = flow.boundaries.iter().filter_map(|b| match b {
                super::flow::Boundary {
                    place: Place::Section(section),
                    forcing: Forcing::Gates(gates),
                } if *section == id => Some(gates),
                _ => None,
            });
            let (Some(gates), None) = (series.next(), series.next()) else {
                return refuse_as(GATE, format!("{name} does not have one set of openings"));
            };
            let mut rows = Vec::new();
            for row in owned {
                let group = groups.text(row, "Name")?;
                match gates.iter().find(|(gate, _)| gate == group) {
                    Some((_, openings)) => rows.push((group.to_owned(), openings)),
                    None => {
                        return refuse_as(GATE, format!("{name}: gate {group} has no openings"));
                    }
                }
            }
            if rows.len() != gates.len() {
                return refuse_as(GATE, format!("{name}: the flow file names another gate"));
            }
            used += 1;
            out.push((node.number, id, rows));
        }
    }
    let given = flow
        .boundaries
        .iter()
        .filter(|b| matches!(b.forcing, Forcing::Gates(_)))
        .count();
    if given != used {
        return refuse_as(
            GATE,
            "the flow file opens a gate the geometry does not have",
        );
    }
    Ok(out)
}

fn laterals(out: &mut Deck, geometry: &Compiled, flow: &Flow<Ordinates>) -> R<()> {
    let mut body = Deck::default();
    let mut count = 0;
    for boundary in &flow.boundaries {
        let (Forcing::Lateral(series) | Forcing::Uniform(series)) = &boundary.forcing else {
            continue;
        };
        count += 1;
        let node = |id: &[String; 3], station: &str| -> R<usize> {
            match geometry.section_number([&id[0], &id[1], station]) {
                Some(node) => Ok(node),
                None => refuse_as(
                    FLOW,
                    format!(
                        "the lateral inflow at {} {} {station} is not at a cross section",
                        id[0], id[1]
                    ),
                ),
            }
        };
        let (from, to, uniform, label) = match &boundary.place {
            Place::Area(name) => (
                geometry.area(name)?,
                0,
                false,
                format!("Lateral Inflow Time Series - SA: {name}"),
            ),
            Place::Span(id, last) => {
                let (from, to) = (node(id, &id[2])?, node(id, last)?);
                if to <= from {
                    return refuse_as(
                        FLOW,
                        format!(
                            "the lateral inflow at {} {} {} runs upstream",
                            id[0], id[1], id[2]
                        ),
                    );
                }
                let label = format!(
                    "Uniform Lateral Inflow Time Series - River: {}  Reach: {}  RS: {} to {last}",
                    id[0], id[1], id[2]
                );
                (from, to, true, label)
            }
            Place::Section(id) => {
                let from = node(id, &id[2])?;
                let next = geometry
                    .reaches
                    .iter()
                    .find(|reach| reach.id[..] == id[..2])
                    .and_then(|reach| {
                        let next = reach
                            .nodes
                            .iter()
                            .find(|n| n.kind == Kind::CrossSection && n.number > from)?;
                        Some((reach.nodes.first()?.number, next.at))
                    });
                let Some((first, next)) = next else {
                    return refuse_as(
                        FLOW,
                        format!(
                            "the lateral inflow at {} {} {} is at the end of its reach",
                            id[0], id[1], id[2]
                        ),
                    );
                };
                let label = format!(
                    "Lateral Inflow Time Series - River: {}  Reach: {}  RS: {} to {}",
                    id[0], id[1], id[2], geometry.sections[next].id[2]
                );
                // Without a last station native writes the node in front of the reach.
                (from, first - 1, false, label)
            }
        };
        body.cols(&[
            from.to_string().as_str(),
            &to.to_string(),
            flag(uniform),
            "F",
            "",
            "",
            "F",
        ]);
        body.line(&label);
        hydrograph(&mut body, series);
        body.line(END);
    }
    out.line("Lateral Inflows, Ungaged Lateral Inflows, Outlet TS, and Observed DSS");
    out.cols(&[count.to_string().as_str(), "0", "0", "0"]);
    out.0.push_str(&body.0);
    Ok(())
}

/// Start level of every storage area, in solver order.
pub(super) fn storage_levels(geometry: &Compiled, flow: &Flow<Ordinates>) -> R<Vec<f32>> {
    // HEC-RAS ignores a level for an area the geometry does not have.
    geometry
        .areas
        .iter()
        .map(|area| {
            let mut found = flow.storage.iter().filter(|(name, _)| *name == area.name);
            match (found.next(), found.next()) {
                (Some((_, level)), None) => Ok(*level),
                _ => refuse_as(
                    STORAGE,
                    format!("storage area {} does not have one initial level", area.name),
                ),
            }
        })
        .collect()
}

/// Native solves separate networks too, but no capture shows how it lays them out.
fn connected(geometry: &Compiled) -> R<()> {
    let mut group: Vec<usize> = (0..geometry.reaches.len()).collect();
    let ends = |at: usize| [&geometry.reaches[at].up, &geometry.reaches[at].down];
    for a in 0..group.len() {
        for b in 0..a {
            let touch = ends(a)
                .iter()
                .any(|end| **end != End::External && ends(b).contains(end));
            if touch && group[a] != group[b] {
                let (old, new) = (group[a], group[b]);
                group
                    .iter_mut()
                    .filter(|g| **g == old)
                    .for_each(|g| *g = new);
            }
        }
    }
    if group.iter().any(|g| *g != group[0]) {
        return refuse_as(JUNCTION, "the reaches are not one connected network");
    }
    Ok(())
}

/// The initial conditions of the outer ends, then of the storage areas.
fn starts(
    out: &mut Deck,
    up: &[(usize, [String; 3], &Forcing<Ordinates>)],
    down: &[(usize, [String; 3], &Forcing<Ordinates>)],
    elevations: &[(usize, f32)],
    levels: &[f32],
) {
    for (node, _, _) in up {
        match elevations.iter().find(|(at, _)| at == node) {
            Some((_, level)) => out.cols(&["1", &num(*level), "0"]),
            None => out.cols(&["2", "0", "0"]),
        }
    }
    for (_, _, forcing) in down {
        match forcing {
            Forcing::NormalDepth(slope) => out.cols(&["3", "0", &num(*slope)]),
            Forcing::Stage(series) => {
                out.cols(&[
                    "1",
                    &num(series.values.first().copied().unwrap_or(0.0)),
                    "0",
                ]);
            }
            Forcing::Rating(rows) => {
                out.cols(&["4"]);
                out.cols(&[rows.len().to_string()]);
                out.table(rows.iter().map(|row| row[1]), 10);
                out.table(rows.iter().map(|row| row[0]), 10);
            }
            _ => {}
        }
    }
    for level in levels {
        out.cols(&[num(*level)]);
    }
}

pub(super) fn write(
    geometry: &Compiled,
    plan: &Plan,
    flow: &Flow<Ordinates>,
    project_title: &str,
    dss: &str,
) -> R<String> {
    let up = outer(geometry, flow, true)?;
    let down = outer(geometry, flow, false)?;
    if down.is_empty() {
        return refuse_as(FLOW, "the network has no outlet");
    }
    connected(geometry)?;
    for boundary in &flow.boundaries {
        // Only the ends of the network take the other kinds.
        let inner = matches!(boundary.forcing, Forcing::Lateral(_) | Forcing::Gates(_));
        if let Place::Section(id) = &boundary.place
            && !inner
            && !up.iter().chain(&down).any(|(_, end, _)| end == id)
        {
            return refuse_as(
                FLOW,
                format!(
                    "the internal boundary condition at {} {} {} is not supported",
                    id[0], id[1], id[2]
                ),
            );
        }
    }
    let flows = flow.by_node("initial flow", geometry, &flow.flows)?;
    for reach in &geometry.reaches {
        let first = reach.nodes.first().map_or(0, |node| node.number);
        if !flows.iter().any(|(node, _)| *node == first) {
            return refuse_as(
                FLOW,
                format!("reach {} {} has no initial flow", reach.id[0], reach.id[1]),
            );
        }
    }
    let elevations = flow.by_node("initial elevation", geometry, &flow.elevations)?;
    let levels = storage_levels(geometry, flow)?;
    let curves = down
        .iter()
        .filter(|(_, _, forcing)| matches!(forcing, Forcing::Rating(_)))
        .count();
    let sizes = [1, flows.len(), curves, elevations.len()].map(|n| n.to_string());

    let mut out = Deck::default();
    out.line(BANNER);
    out.cols(&sizes);
    out.cols(&["0", "0"]);
    out.cols(&[flag(plan.mixed)]);
    out.cols(&["1"]);
    out.line("Initial Conditions Flow Information");
    out.line(&format!("{:>8}        Initial Profile", flows.len()));
    for row in flows.chunks(5) {
        let fields: Vec<String> = row
            .iter()
            .flat_map(|(node, value)| [num(*value), node.to_string()])
            .collect();
        out.cols(&fields);
    }
    out.line("Flow and Seasonal Roughness Flag (plan)");
    out.cols(&["F", "F"]);
    if !elevations.is_empty() {
        out.line("Set WS Elevations");
        for (node, level) in &elevations {
            out.cols(&[node.to_string()]);
            out.cols(&["3", &num(*level)]);
        }
    }
    starts(&mut out, &up, &down, &elevations, &levels);
    out.cols(&sizes);
    out.cols(&["0", "0"]);
    out.cols(&[flag(plan.mixed)]);
    out.line("Project Title, Plan Title and Plan ShortID");
    out.line(project_title);
    out.line(&plan.title);
    out.line(&format!("{:<64}", plan.short_id));

    out.line("Job Control Information");
    for (name, value) in [
        ("Computation Interval", plan.compute),
        ("Warmup Interval", " 0 "),
        ("Instantaneous Profile", plan.instantaneous),
        ("Hydrograph Interval", plan.output),
    ] {
        out.line(&format!("  {name:<22}= {value}"));
    }
    for (name, value) in [
        ("Theta Simulation", plan.theta.deck.as_str()),
        ("Theta Warmup", &plan.theta_warmup.deck),
        ("Friction Slope Method", "2"),
        ("Maximum Iterations", &plan.max_iterations.to_string()),
        ("Max Iter WOImprovement", "0"),
        ("Number Warmup Steps", &plan.warmup_steps.to_string()),
        ("Abort DZ Tolerance", &plan.abort.deck),
        ("DZ Tolerance", &plan.z_tol.deck),
        ("DZSA Tolerance", &plan.zsa_tol.deck),
        ("DQ Tolerance", "3.1E+38"),
        ("Weir Flow Stability", &plan.weir_stability.deck),
        ("Spillway Stability", &plan.spillway_stability.deck),
        ("Write Restart File", "F       F"),
        ("Echo Input TS", "F"),
        ("Echo Parameters", "F"),
        ("Echo Output TS", "F"),
        ("DSS Message Level", &plan.dss_level.to_string()),
        ("Write HDF5 File", "T"),
        ("Write DSS File", "T"),
    ] {
        let width = if name == "Write Restart File" { 16 } else { 8 };
        out.line(&format!("  {name:<22}= {value:>width$}"));
    }
    out.line(dss);
    out.line("Computational Time Window");
    out.line(&format!(
        "  Start Date/Time       = {}",
        event_date(plan.start)
    ));
    out.line(&format!(
        "  End Date/Time         = {}",
        event_date(plan.end)
    ));
    out.line("Initial Conditions (use restart file?)");
    out.cols(&["F"]);
    out.line("Log File Information");
    match plan.detailed {
        Some([from, to]) => out.cols(&["T", &num(from), &num(to)]),
        None => out.cols(&["T", "-3.4E+38", "3.4E+38"]),
    }
    out.line("Computation Level Output");
    out.line(&format!(
        "       F-3.4E+38 3.4E+38{}{:>8}",
        "       F".repeat(9),
        plan.mapping
    ));
    out.line("Mixed Flow - Acceleration term reduction based on Froude number");
    out.cols(&[
        flag(plan.mixed),
        &plan.froude_power.deck,
        &plan.froude_limit.deck,
        "1",
    ]);

    let gates = gate_series(geometry, flow)?;
    let groups: usize = gates.iter().map(|(_, _, rows)| rows.len()).sum();
    let ordinates: usize = gates
        .iter()
        .flat_map(|(_, _, rows)| rows.iter().map(|(_, series)| series.values.len()))
        .sum();
    out.line("Number of Gate Groups and Internal Boundaries with Gates");
    out.cols(&[groups, ordinates, gates.len(), 0].map(|n| n.to_string()));
    for (node, id, rows) in &gates {
        out.line(&format!(
            "Time Series of Gate Opening Data for:{:<16}{:<16}{:<8}",
            id[0], id[1], id[2]
        ));
        out.cols(&[
            node.to_string().as_str(),
            &rows.len().to_string(),
            "T",
            "F",
            "F",
        ]);
        for (name, series) in rows {
            out.line(&format!("Gate:{name:<12}"));
            hydrograph(&mut out, series);
        }
    }
    out.line("Breach Data");
    out.cols(&["0"]);

    out.line("Hydrograph Data");
    let hydrographs = up.len()
        + down
            .iter()
            .filter(|(_, _, forcing)| matches!(forcing, Forcing::Stage(_)))
            .count();
    out.cols(&[hydrographs.to_string()]);
    for (_, id, forcing) in &up {
        if let Forcing::Flow(series) = forcing {
            out.cols(&["F", "F", "T", "F", "F", "", "F"]);
            out.line(&format!(
                "Upstream Flow Hydrograph - River: {}  Reach: {}  RS: {}",
                id[0], id[1], id[2]
            ));
            hydrograph(&mut out, series);
            out.line(END);
        }
    }
    for (_, id, forcing) in &down {
        match forcing {
            Forcing::Stage(series) => {
                out.cols(&["F", "T", "F", "F", "F"]);
                out.line(&format!(
                    "Downstream Stage Hydrograph - River: {}  Reach: {}  RS: {}",
                    id[0], id[1], id[2]
                ));
                hydrograph(&mut out, series);
            }
            Forcing::NormalDepth(slope) => {
                out.cols(&["F", "F", "F", "T", "F"]);
                out.line("Downstream Normal Depth");
                out.cols(&[num(*slope)]);
            }
            Forcing::Rating(rows) => {
                out.cols(&["F", "F", "F", "F", "T"]);
                out.line("Downstream Rating Curve");
                out.profile(rows);
            }
            _ => {}
        }
    }
    out.line("Internal Observed Stage/Flow Boundaries");
    out.cols(&["0"]);
    out.line("Ground Water Interflows");
    out.cols(&["0"]);
    out.line("Old River Diversions");
    out.cols(&["F"]);
    laterals(&mut out, geometry, flow)?;
    out.line("Stage and Flow Boundary and Ungaged Areas");
    out.cols(&["0", "0"]);
    out.line("Time Slicing Parameters");
    out.cols(&["F"]);
    let mut places = geometry.control_sections();
    for [river, reach, station] in &plan.hydrographs {
        // Records that no longer name a cross section are left out.
        places.extend(geometry.section_number([river, reach, station]));
    }
    places.sort_unstable();
    places.dedup();
    out.line("HYDROGRAPH LOCATIONS");
    out.line(&format!(" {} ", places.len()));
    for row in places.chunks(10) {
        out.cols(&row.iter().map(usize::to_string).collect::<Vec<_>>());
    }
    out.line("Rules (number of rule sets, number of lookbacks, number of tables)");
    out.cols(&["0", "0", "0"]);
    out.line("Extra Commands");
    out.cols(&["0"]);
    Ok(out.0.replace('\n', "\r\n"))
}
