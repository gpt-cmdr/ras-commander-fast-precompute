//! The execution sidecar (`.xGG`).

use super::{
    GEOMETRY, JUNCTION, STORAGE,
    authored::Authored,
    compiled::{BANNER, Compiled, CrossSection, End, Kind, Roughness},
    deck::{Deck, coordinate, flag, num},
    outline::height,
    plan::Plan,
    refuse_as,
    structures::{self, Settings, Writer},
};
use crate::R;

/// Totals that native puts in the header, gathered while the body is written.
#[derive(Default)]
pub(super) struct Counts {
    /// Bridge openings seen on the current crossing.
    pub(super) opening: usize,
    pub(super) roughness: usize,
    pub(super) points: usize,
    /// Sections, real and synthetic, with roughness by elevation.
    pub(super) vertical: usize,
    /// Solver nodes added on top of the network nodes.
    pub(super) nodes: usize,
    pub(super) piered: usize,
    pub(super) crossings: usize,
    pub(super) bridges: usize,
    pub(super) culverts: usize,
    pub(super) structures: usize,
    pub(super) inlines: usize,
    pub(super) laterals: usize,
}

/// What a section inside a structure does not take from its cross section.
#[derive(Default)]
pub(super) struct Inside<'a> {
    pub(super) roughness: Option<&'a [[f32; 2]]>,
    /// The road or crest that a levee without a height of its own stands on.
    pub(super) road: &'a [[f32; 2]],
    /// First and last station of an authored section inside a bridge.
    pub(super) ends: Option<[f32; 2]>,
}

/// The roughness, banks, blocks and table settings of a cross section.
pub(super) fn roughness(
    out: &mut Deck,
    counts: &mut Counts,
    section: &CrossSection,
    inside: &Inside<'_>,
) {
    out.line("Section - XS Manning's/Roughness Data");
    let rows = match &section.roughness {
        Roughness::Stations(rows) => Some(rows.as_slice()),
        Roughness::Elevations { .. } => None,
    };
    if let Some(rows) = inside.roughness.or(rows) {
        out.cols(&[&rows.len().to_string(), "F", "F", "0"]);
        out.table(rows.iter().flatten().copied(), 10);
    } else if let Roughness::Elevations {
        stations,
        elevations,
        values,
    } = &section.roughness
    {
        out.cols(&[
            &stations.len().to_string(),
            "F",
            "T",
            &elevations.len().to_string(),
        ]);
        out.cols(&["F"]);
        out.table(stations.iter().copied(), 10);
        out.table(elevations.iter().copied(), 10);
        for at in 0..stations.len() {
            out.table(values.iter().map(|row| row[at]), 10);
        }
        counts.vertical += 1;
    }
    let mut levees = section.levees;
    for (side, _) in section.grounded.iter().enumerate().filter(|(_, on)| **on) {
        if let Some(top) = height(inside.road, levees[2 * side]) {
            levees[2 * side + 1] = top;
        }
    }
    out.cols(&[
        num(levees[0]),
        num(levees[1]),
        num(levees[2]),
        num(levees[3]),
        flag(!levees[0].is_nan()).to_owned(),
        flag(!levees[2].is_nan()).to_owned(),
        num(section.banks[0]),
        num(section.banks[1]),
        "F".to_owned(),
        "F".to_owned(),
        num(section.losses[0]),
        num(section.losses[1]),
        num(section.losses[2]),
        num(section.losses[3]),
    ]);
    out.cols(&[section.obstructions.len().to_string().as_str(), "0", "F"]);
    out.table(section.obstructions.iter().flatten().copied(), 9);
    out.cols(&[section.ineffective.len().to_string().as_str(), "F"]);
    let outer = [section.ground.first(), section.ground.last()].map(|p| p.map(|p| p[0]));
    for (block, permanent) in &section.ineffective {
        // A block that ends with the cross section ends with the section inside the bridge.
        let end = |at: usize| match inside.ends {
            Some(ends) if outer[at] == Some(block[at]) => ends[at],
            _ => block[at],
        };
        out.cols(&[
            num(end(0)),
            num(end(1)),
            num(block[2]),
            flag(*permanent).to_owned(),
        ]);
    }
    let (start, step, count) = section.table;
    out.cols(&[num(start), num(step), count.to_string()]);
}

fn node(out: &mut Deck, kind: Kind, reach: &str, station: &str, lengths: [String; 3], name: &str) {
    let number = match kind {
        Kind::CrossSection => 1,
        Kind::Culvert => 2,
        Kind::Bridge => 3,
        Kind::MultipleOpening => 4,
        Kind::Inline => 5,
        Kind::Lateral => 6,
    };
    let [left, channel, right] = lengths;
    out.0.push_str(&format!(
        "NODE{number:>4}{reach:<16}{station:<8}{left:>8}{channel:>8}{right:>8}{:>8}{name:<16}",
        "0"
    ));
}

fn cross_section(out: &mut Deck, counts: &mut Counts, section: &CrossSection) {
    node(
        out,
        Kind::CrossSection,
        &section.id[1],
        &section.id[2],
        section.lengths.map(num),
        &section.name,
    );
    out.line(&format!(
        "{:>16}{:>16}",
        coordinate(section.position[0], 3),
        coordinate(section.position[1], 3)
    ));
    out.cols(&["1", "F"]);
    out.profile(&section.ground);
    roughness(out, counts, section, &Inside::default());
    counts.points += section.ground.len();
    counts.roughness += section.rows;
}

/// Cross sections with a value that differs from the one before.
fn loss_changes(geometry: &Compiled) -> Vec<(f32, f32, usize)> {
    let mut changes: Vec<(f32, f32, usize)> = Vec::new();
    for (_, node) in geometry.nodes() {
        if node.kind != Kind::CrossSection {
            continue;
        }
        let [contraction, expansion, ..] = geometry.sections[node.at].losses;
        if changes
            .last()
            .is_none_or(|last| last.0 != contraction || last.1 != expansion)
        {
            changes.push((contraction, expansion, node.number));
        }
    }
    changes
}

fn junctions(out: &mut Deck, geometry: &Compiled, authored: &Authored) -> R<()> {
    out.line("Section - Junction Information");
    for (junction, text) in geometry.junctions.iter().zip(&authored.junctions) {
        let name = &junction.name;
        let index = |id: &[String; 2]| -> R<usize> {
            match geometry.reaches.iter().position(|reach| reach.id == *id) {
                Some(at) => Ok(at + 1),
                None => refuse_as(
                    JUNCTION,
                    format!("junction {name} joins an unknown reach {} {}", id[0], id[1]),
                ),
            }
        };
        // Two reaches that join, or one that splits. Other shapes have no native capture.
        if !matches!((text.up.len(), text.down.len()), (2, 1) | (1, 2)) || text.lengths.len() != 2 {
            return refuse_as(
                JUNCTION,
                format!("junction {name} is not a confluence or a split of three reaches"),
            );
        }
        if junction.momentum {
            return refuse_as(
                JUNCTION,
                format!("junction {name}: the momentum method is not supported"),
            );
        }
        if text
            .lengths
            .iter()
            .any(|(_, angle)| angle.is_some_and(|a| a != 0.0))
        {
            return refuse_as(
                JUNCTION,
                format!("junction {name}: a tributary angle is not supported"),
            );
        }
        out.cols(&[
            "F",
            &text.up.len().to_string(),
            &text.down.len().to_string(),
            "F",
            ".02",
            flag(junction.energy),
        ]);
        let mut ups = Vec::new();
        for id in &text.up {
            ups.extend([index(id)?.to_string(), "0".to_owned()]);
        }
        out.cols(&ups);
        // Native pairs the angles with the downstream reaches by position.
        let mut downs = Vec::new();
        for (id, (_, angle)) in text.down.iter().zip(&text.lengths) {
            downs.extend([index(id)?.to_string(), num(angle.unwrap_or(f32::NAN))]);
        }
        out.cols(&downs);
        out.table(text.lengths.iter().flat_map(|(length, _)| [*length; 3]), 10);
    }
    Ok(())
}

fn reaches(out: &mut Deck, geometry: &Compiled) -> R<()> {
    out.line("Section - Reach Boundaries");
    for reach in &geometry.reaches {
        let ends = [&reach.up, &reach.down];
        let first = reach.nodes.first().map_or(0, |n| n.number);
        let last = reach.nodes.last().map_or(0, |n| n.number);
        let outer = ends.map(|end| flag(*end == End::External));
        let area = ends.map(|end| flag(matches!(end, End::StorageArea(_))));
        out.line(&format!(
            "{:>8}{:>8}{first:>8}{last:>8}{:8}{:<16}{:>8}{:>8}",
            outer[0], outer[1], "", reach.id[0], area[0], area[1]
        ));
        for end in ends {
            match end {
                End::External => {}
                End::Junction(name) => {
                    match geometry.junctions.iter().position(|j| j.name == *name) {
                        Some(at) => out.cols(&[(at + 1).to_string()]),
                        None => {
                            return refuse_as(JUNCTION, format!("there is no junction {name:?}"));
                        }
                    }
                }
                End::StorageArea(name) => {
                    out.cols(&[geometry.area(name)?.to_string().as_str(), "F"]);
                }
            }
        }
    }
    Ok(())
}

fn storage(out: &mut Deck, geometry: &Compiled) -> R<()> {
    out.line("Section - Storage Area Data");
    for area in &geometry.areas {
        out.line(&format!("SA{:>6}{:56}{:<16}", 8, "", area.name));
        out.cols(&[
            num(area.area),
            num(area.low),
            area.curve.len().to_string(),
            area.polygon.len().to_string(),
            "F".to_owned(),
        ]);
        out.table(area.curve.iter().flatten().copied(), 10);
        for row in area.polygon.chunks(5) {
            let mut line = String::new();
            for value in row.iter().flatten() {
                let text = value.to_string();
                if text.len() > 16 {
                    return refuse_as(
                        STORAGE,
                        format!("the outline of {} does not fit its columns", area.name),
                    );
                }
                line.push_str(&format!("{text:>16}"));
            }
            out.line(&line);
        }
    }
    Ok(())
}

pub(super) fn write(geometry: &Compiled, authored: &Authored, plan: &Plan) -> R<String> {
    let mut counts = Counts::default();
    let mut body = Deck::default();
    let settings = Settings {
        step_tolerance: plan.step_tolerance,
        flow_ratio: plan.flow_ratio,
        trials: plan.step_trials,
    };
    let writer = geometry.structures.as_ref().map(|found| Writer {
        geometry,
        found,
        settings: &settings,
    });

    let mut links = Deck::default();
    links.line("Section - Storage Area Connection Data");
    for &id in &geometry.connections {
        let Some(writer) = &writer else { continue };
        structures::connection(&mut links, &mut counts, writer, id)?;
    }

    let mut stations = authored.stations.iter();
    for reach in &geometry.reaches {
        for (at, item) in reach.nodes.iter().enumerate() {
            let Some(station) = stations.next() else {
                return refuse_as(GEOMETRY, "the geometry text has too few river stations");
            };
            if item.kind == Kind::CrossSection {
                cross_section(&mut body, &mut counts, &geometry.sections[item.at]);
                continue;
            }
            let Some(writer) = &writer else { continue };
            let table = &writer.found.attributes;
            node(
                &mut body,
                item.kind,
                &reach.id[1],
                table.text(item.at, "RS")?,
                [const { String::new() }; 3],
                table.text(item.at, "Node Name")?,
            );
            body.line("");
            let near = |step: bool| {
                let mut nodes: Box<dyn Iterator<Item = _>> = if step {
                    Box::new(reach.nodes[at..].iter())
                } else {
                    Box::new(reach.nodes[..at].iter().rev())
                };
                nodes
                    .find(|n| n.kind == Kind::CrossSection)
                    .map(|n| &geometry.sections[n.at])
            };
            let (Some(up), Some(down)) = (near(false), near(true)) else {
                return refuse_as(GEOMETRY, "a structure has no adjacent cross section");
            };
            match item.kind {
                Kind::Inline => {
                    structures::inline(&mut body, &mut counts, writer, item.at, up)?;
                }
                Kind::Lateral => {
                    structures::lateral(&mut body, &mut counts, writer, item.at, item.number)?;
                }
                kind => structures::crossing(
                    &mut body,
                    &mut counts,
                    writer,
                    kind,
                    item.at,
                    station,
                    [up, down],
                )?,
            }
        }
    }

    let count = |n: usize| n.to_string();
    let changes = loss_changes(geometry);
    let unsteady_losses = geometry.sections.iter().any(|s| !s.losses[2].is_nan());
    let minor_losses = geometry.sections.iter().any(|s| !s.minor_loss.is_nan());
    let total = geometry.node_count;
    let connections = geometry.connections.len();
    let mut out = Deck::default();
    out.line(BANNER);
    out.line("Section - Arrays Sizes");
    out.line(&format!("{:<64}", plan.short_id));
    out.cols(&[
        count(geometry.reaches.len()),
        count(changes.len()),
        count(geometry.junctions.len()),
        count(counts.roughness),
        count(counts.points),
        "F".to_owned(),
    ]);
    out.cols(&[
        count(total),
        count(total + counts.nodes),
        count(counts.piered),
        count(counts.crossings),
        count(counts.bridges),
        count(counts.culverts),
        count(counts.structures),
        "0".to_owned(),
    ]);
    out.cols(&[
        "0".to_owned(),
        count(connections + counts.inlines.min(1)),
        "0".to_owned(),
        "F".to_owned(),
        "T".to_owned(),
        count(counts.laterals),
        "0".to_owned(),
        "0".to_owned(),
        count(geometry.areas.len()),
        count(counts.vertical),
        "0".to_owned(),
        "0".to_owned(),
    ]);
    out.cols(&[
        count(connections).as_str(),
        "0",
        "F",
        "F",
        "0",
        "0",
        "0",
        "F",
        "0",
        "0",
        "F",
    ]);
    out.cols(&["0"]);
    out.cols(&[
        count(geometry.reaches.len()).as_str(),
        &count(changes.len()),
        &count(geometry.junctions.len()),
        "F",
        "T",
        "F",
        "0",
        &count(total),
        &plan.split_trials.to_string(),
        flag(unsteady_losses),
        flag(minor_losses),
        "F",
        "0",
    ]);
    out.cols(&[
        "0".to_owned(),
        num(plan.step_tolerance),
        "F".to_owned(),
        num(plan.critical_tolerance),
        plan.step_trials.to_string(),
        num(plan.max_error),
        ".01".to_owned(),
        "T".to_owned(),
        num(authored.composite_slope),
        "T".to_owned(),
        "F".to_owned(),
    ]);
    out.line("Section - Expansion and Contraction Coefficients");
    for row in changes.chunks(3) {
        let fields: Vec<String> = row
            .iter()
            .flat_map(|(c, e, node)| [num(*c), num(*e), node.to_string()])
            .collect();
        out.cols(&fields);
    }
    if unsteady_losses {
        out.line("Section - Expansion and Contraction Coefficients (Unsteady)");
        out.cols(&[count(geometry.sections.len())]);
        out.table(
            geometry
                .sections
                .iter()
                .flat_map(|s| [s.losses[2], s.losses[3]]),
            10,
        );
    }
    if minor_losses {
        out.line("Section - Minor Loss Coefficients (Geometry)");
        out.cols(&[count(geometry.sections.len())]);
        out.table(geometry.sections.iter().map(|s| s.minor_loss), 10);
    }
    out.line("Section - Job Control");
    out.cols(&[
        "1",
        plan.weir_exponent.deck.as_str(),
        &plan.spillway_exponent.deck,
        "F",
        "F",
        "1",
    ]);
    junctions(&mut out, geometry, authored)?;
    reaches(&mut out, geometry)?;
    for heading in [
        "Encroachment Data",
        "Observed Water Surface Data",
        "Roughness Change Factors",
        "Breach Data",
    ] {
        out.line(&format!("Section - {heading}"));
    }
    storage(&mut out, geometry)?;
    out.0.push_str(&links.0);
    out.line("Section - Pump Station Data");
    out.line("Section - River Reach Data");
    out.0.push_str(&body.0);
    Ok(out.0.replace('\n', "\r\n"))
}
