//! Execution records of crossings, weirs and gates.

use super::{
    BRIDGE, COMPILED, CULVERT, GATE, INLINE, LATERAL, STORAGE,
    authored::{Deck, Station},
    compiled::{Compiled, CrossSection, Kind, Structures, last_by_station},
    deck::{Deck as Sidecar, flag, num},
    execution::{Counts, Inside, roughness},
    outline::{Gap, NO_CHORD, Pier, Point, opening, raised, touches, with_caps, with_piers},
    refuse_as,
};
use crate::{R, general_2d::text::number};

type Curves = [Vec<[String; 2]>];

/// Solver settings of the plan that every crossing repeats.
pub(super) struct Settings {
    pub(super) step_tolerance: f32,
    pub(super) flow_ratio: f32,
    pub(super) trials: i32,
}

pub(super) struct Writer<'a> {
    pub(super) geometry: &'a Compiled,
    pub(super) found: &'a Structures,
    pub(super) settings: &'a Settings,
}

/// The weir record that opens every overflow.
fn weir(out: &mut Sidecar, writer: &Writer<'_>, id: usize, scope: &'static str) -> R<()> {
    let table = &writer.found.attributes;
    let name = writer.found.label(id);
    let ogee = match table.text(id, "Weir Shape")? {
        "Broad Crested" | "" => false,
        "Ogee" => true,
        shape => return refuse_as(scope, format!("{name}: weir shape {shape:?}")),
    };
    let head = table.f32(id, "Weir Design EG Head")?;
    let family = table.text(id, "Type")? == "Connection"
        && !table.f32(id, "Linear Routing Elevation")?.is_nan();
    let low = table.f32(id, "Weir Min Elevation")?;
    out.cols(&[
        flag(ogee).to_owned(),
        num(table.f32(id, "Weir Coef")?),
        num(table.f32(id, "Weir Max Submergence")?),
        flag(!low.is_nan()).to_owned(),
        num(low),
        num(head),
        flag(family).to_owned(),
        "F".to_owned(),
        flag(!ogee).to_owned(),
        "F".to_owned(),
    ]);
    Ok(())
}

/// Hydraulic table limits of a crossing.
fn limits(out: &mut Sidecar, writer: &Writer<'_>, id: usize) -> R<()> {
    let table = &writer.found.attributes;
    let [head, tail, flow] = ["HTAB HW Max", "HTAB TW Max", "HTAB Max Flow"];
    let (head, tail, flow) = (
        table.f32(id, head)?,
        table.f32(id, tail)?,
        table.f32(id, flow)?,
    );
    out.cols(&[
        table.i32(id, "HTAB FF Points")?.to_string(),
        table.i32(id, "HTAB RC Count")?.to_string(),
        table.i32(id, "HTAB RC Points")?.to_string(),
        num(head),
        num(tail),
        "0".to_owned(),
        num(flow),
    ]);
    out.cols(&[
        flag(!head.is_nan()),
        flag(!tail.is_nan()),
        "F",
        flag(!flow.is_nan()),
    ]);
    Ok(())
}

/// A ground line that carries the roughness of its cross section.
fn synthetic(
    out: &mut Sidecar,
    counts: &mut Counts,
    line: &[Point],
    section: &CrossSection,
    inside: &Inside<'_>,
) {
    out.cols(&["1", "F"]);
    out.profile(line);
    roughness(out, counts, section, inside);
}

fn barrels(out: &mut Sidecar, writer: &Writer<'_>, id: usize) -> R<usize> {
    let name = writer.found.label(id);
    let Some((groups, stations)) = &writer.found.culverts else {
        return refuse_as(CULVERT, format!("{name} has no culvert table"));
    };
    let owned = Structures::owned(groups, id)?;
    for &row in &owned {
        if groups.f32(row, "Depth for Bottom Mann")? != 0.0
            || groups.f32(row, "Depth Blocked")? != 0.0
        {
            return refuse_as(
                CULVERT,
                format!("{name}: a blocked or partly rough culvert is not supported"),
            );
        }
        let shape = groups.i32(row, "Shape")?;
        if !matches!(shape, 1 | 2) {
            return refuse_as(
                CULVERT,
                format!("{name}: only circular and box culverts are supported, not shape {shape}"),
            );
        }
        let count = groups.i32(row, "Barrels")?;
        out.line(&format!(
            "{:>8}{:>8}{:<16}{:>8}{:>8}{:>8}{:>8}{:>8}",
            shape,
            count,
            groups.text(row, "Name")?,
            "F",
            "0",
            "0",
            "F",
            num(groups.f32(row, "Mann Bottom")?)
        ));
        out.cols(&[
            groups.i32(row, "Chart")?.to_string(),
            groups.i32(row, "Scale")?.to_string(),
            "20".to_owned(),
            "0".to_owned(),
        ]);
        let mut fields = Vec::new();
        for column in [
            "Mann Top",
            "Entrance Loss",
            "Exit Loss",
            "Rise",
            "Span",
            "Length",
            "US Invert",
            "DS Invert",
        ] {
            fields.push(num(groups.f32(row, column)?));
        }
        fields.extend([".01".to_owned(), ".001".to_owned()]);
        fields.push(num(groups.f32(row, "US Distance")?));
        out.cols(&fields);
        let mut pairs = Vec::new();
        for at in Structures::owned(stations, id)? {
            if stations.count(at, "Culvert Group ID")? == row {
                pairs.push(stations.f32(at, "US Station")?);
                pairs.push(stations.f32(at, "DS Station")?);
            }
        }
        if pairs.len() != 2 * usize::try_from(count)? {
            return refuse_as(CULVERT, format!("{name}: barrel stations are missing"));
        }
        out.table(pairs, 10);
    }
    Ok(owned.len())
}

fn gates(out: &mut Sidecar, writer: &Writer<'_>, id: usize) -> R<()> {
    let name = writer.found.label(id);
    let Some((groups, openings)) = &writer.found.gates else {
        return Ok(());
    };
    for row in Structures::owned(groups, id)? {
        let gate = format!("{name} {}", groups.text(row, "Name")?);
        let method = groups.i32(row, "Method")?;
        let coefficient = match method {
            0 => groups.f32(row, "Sluice Coef")?,
            1 => groups.f32(row, "Radial Coef")?,
            _ => {
                return refuse_as(
                    GATE,
                    format!("{gate}: only sluice and radial gates are supported"),
                );
            }
        };
        let ogee = match groups.text(row, "Spillway Shape")? {
            "Broad Crested" => false,
            "Ogee" => true,
            shape => return refuse_as(GATE, format!("{gate}: spillway shape {shape:?}")),
        };
        if !groups.text(row, "User Curve Set")?.is_empty() {
            return refuse_as(GATE, format!("{gate}: user gate curves are not supported"));
        }
        let height = groups.f32(row, "Height")?;
        let count = groups.i32(row, "Openings")?;
        let reference = match groups.i32(row, "Head Reference")? {
            0 => false,
            1 => true,
            _ => return refuse_as(GATE, format!("{gate}: orifice head reference")),
        };
        out.line(&format!(
            "{:<16}{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}",
            groups.text(row, "Name")?,
            num(height),
            num(groups.f32(row, "Width")?),
            num(groups.f32(row, "Invert")?),
            num(groups.f32(row, "Orifice Coef")?),
            flag(reference),
            count,
            "F"
        ));
        out.line("Section - Hydraulic Gate Computation Data");
        out.cols(&[
            num(groups.f32(row, "Trunion Height")?),
            num(coefficient),
            num(groups.f32(row, "Trunion Exponent")?),
            num(groups.f32(row, "Open Exponent")?),
            num(groups.f32(row, "Head Exponent")?),
            num(groups.f32(row, "Weir Coef")?),
            num(groups.f32(row, "Design Head")?),
            flag(ogee).to_owned(),
            "F".to_owned(),
            "F".to_owned(),
        ]);
        out.cols(&[
            "F".to_owned(),
            "F".to_owned(),
            "F".to_owned(),
            "1".to_owned(),
            num(groups.f32(row, "Design Height")?),
        ]);
        out.line("Section - Gate Opening Data");
        out.cols(&[count.to_string(), num(height)]);
        out.line("Section - Gate Centerline Data");
        let mut stations = Vec::new();
        for at in Structures::owned(openings, id)? {
            if openings.count(at, "Gate Group ID")? == row {
                stations.push(openings.f32(at, "Station")?);
            }
        }
        if stations.len() != usize::try_from(count)? {
            return refuse_as(GATE, format!("{gate}: opening stations are missing"));
        }
        out.cols(&[count.to_string()]);
        out.table(stations, 10);
    }
    Ok(())
}

fn gate_groups(writer: &Writer<'_>, id: usize) -> R<usize> {
    match &writer.found.gates {
        Some((groups, _)) => Ok(Structures::owned(groups, id)?.len()),
        None => Ok(0),
    }
}

/// One face of a crossing.
struct Face<'a> {
    section: &'a CrossSection,
    /// The ground below the deck: the section, or the authored section inside the bridge.
    floor: Vec<Point>,
    /// Roughness of an authored section inside the bridge.
    own: Option<Vec<Point>>,
    /// The deck on the ground.
    road: Vec<Point>,
    chord: Vec<Point>,
}

impl Face<'_> {
    fn inside(&self) -> Inside<'_> {
        Inside {
            roughness: self.own.as_deref(),
            road: &self.road,
            ends: self
                .own
                .as_ref()
                .and_then(|_| Some([self.floor.first()?[0], self.floor.last()?[0]])),
        }
    }
}

fn face<'a>(
    writer: &Writer<'_>,
    counts: &mut Counts,
    id: usize,
    label: &str,
    section: &'a CrossSection,
    deck: &Deck,
) -> R<Face<'a>> {
    let found = writer.found;
    let floor = found.points(id, &format!("{label} BR Profile"))?;
    let own = super::table::slice(
        "bridge roughness",
        &found.roughness,
        found.info.i32(id, &format!("{label} BR Mann (Index)"))?,
        found.info.i32(id, &format!("{label} BR Mann (Count)"))?,
    )?;
    if floor.is_empty() != own.is_empty() {
        return refuse_as(
            BRIDGE,
            format!(
                "{}: the {label} section inside the bridge has no ground or no roughness",
                found.label(id)
            ),
        );
    }
    for side in ["Left", "Right"] {
        let bank = found
            .attributes
            .f32(id, &format!("BR {label} {side} Bank"))?;
        if !bank.is_nan() {
            return refuse_as(
                BRIDGE,
                format!(
                    "{}: bank stations inside the bridge are not supported",
                    found.label(id)
                ),
            );
        }
    }
    counts.points += floor.len();
    counts.roughness += 2 * own.len();
    let chord: Vec<Point> = deck
        .iter()
        .map(|row| [row[0], if row[2].is_nan() { NO_CHORD } else { row[2] }])
        .collect();
    let crest: Vec<Point> = deck.iter().map(|row| [row[0], row[1]]).collect();
    // Native keeps the deck as text and compiles its outline without the points on a straight
    // line, so either one being newer shows here.
    let low: Vec<Point> = chord.iter().copied().filter(|p| p[1] != NO_CHORD).collect();
    for (part, authored) in [("Weir", &crest), ("Lid", &low)] {
        let line = found.points(id, &format!("{label} BR {part} Profile"))?;
        // A gap between two parts of the low chord is a blank point.
        let mut drawn = line.iter().filter(|p| !p[1].is_nan());
        let back = drawn.all(|p| touches(authored, *p));
        if !back || !authored.iter().all(|p| touches(line, *p)) {
            return refuse_as(
                COMPILED,
                format!(
                    "the compiled geometry does not match the geometry text: the {label} deck of {}",
                    found.label(id)
                ),
            );
        }
    }
    let mut ground = if floor.is_empty() {
        section.ground.clone()
    } else {
        floor.to_vec()
    };
    // Blocked obstructions are part of the ground inside a structure.
    for [left, right, top] in &section.obstructions {
        ground = raised(&ground, &[[*left, *top], [*right, *top]]);
    }
    Ok(Face {
        section,
        road: raised(&ground, &crest),
        floor: ground,
        own: (!own.is_empty()).then(|| last_by_station(own, floor)),
        chord,
    })
}

fn piers(writer: &Writer<'_>, id: usize, scope_name: &str) -> R<Vec<[Pier; 2]>> {
    let Some((table, points)) = &writer.found.piers else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for row in Structures::owned(table, id)? {
        if table.flag(row, "Use Debris")? {
            return refuse_as(
                BRIDGE,
                format!("{scope_name}: pier debris is not supported"),
            );
        }
        let shape = |side: &str| -> R<Vec<Point>> {
            Ok(super::table::slice(
                "pier profile",
                points,
                table.i32(row, &format!("{side} Profile (Index)"))?,
                table.i32(row, &format!("{side} Profile (Count)"))?,
            )?
            .to_vec())
        };
        out.push([
            Pier {
                center: table.f32(row, "US Station")?,
                shape: shape("US")?,
            },
            Pier {
                center: table.f32(row, "DS Station")?,
                shape: shape("DS")?,
            },
        ]);
    }
    Ok(out)
}

/// What a bridge opening adds to the allocation header.
struct Opening<'a> {
    range: Option<[[f32; 2]; 2]>,
    remaining: f32,
    faces: &'a [Face<'a>; 2],
    piers: Vec<&'a [Pier; 2]>,
}

fn bridge_opening(
    out: &mut Sidecar,
    counts: &mut Counts,
    writer: &Writer<'_>,
    id: usize,
    span: &Opening<'_>,
) -> R<()> {
    let name = writer.found.label(id);
    let table = &writer.found.attributes;
    let Some(bridges) = &writer.found.bridges else {
        return refuse_as(BRIDGE, format!("{name} has no bridge coefficients"));
    };
    let rows = Structures::owned(bridges, id)?;
    let ordinal = counts.opening;
    let Some(&row) = rows.get(ordinal).or(rows.first()) else {
        return refuse_as(BRIDGE, format!("{name} has no bridge coefficients"));
    };
    counts.opening += 1;
    if bridges.flag(row, "Use WSPro")? {
        return refuse_as(BRIDGE, format!("{name}: the WSPRO method is not supported"));
    }
    if !bridges.f32(row, "Low Cord Weir Check")?.is_nan() {
        return refuse_as(
            BRIDGE,
            format!("{name}: a low chord weir check is not supported"),
        );
    }
    let inlet = bridges.f32(row, "Submerged Inlet Cd")?;
    if !bridges.flag(row, "Low Standard Step")? {
        return refuse_as(
            BRIDGE,
            format!("{name}: the energy method is off for low flow"),
        );
    }
    if table.i32(id, "Ice Option")? != 0 {
        return refuse_as(BRIDGE, format!("{name}: ice cover is not supported"));
    }
    let momentum = bridges.flag(row, "Use Momentum")?;
    let yarnell = bridges.flag(row, "Use Yarnell")?;

    let mut built = Vec::new();
    for (side, face) in span.faces.iter().enumerate() {
        let mut floor = face.floor.clone();
        let label = ["US", "DS"][side];
        if let Some((abutments, points)) = &writer.found.abutments {
            for at in Structures::owned(abutments, id)? {
                let shape = super::table::slice(
                    "abutment profile",
                    points,
                    abutments.i32(at, &format!("{label} Profile (Index)"))?,
                    abutments.i32(at, &format!("{label} Profile (Count)"))?,
                )?;
                floor = raised(&floor, shape);
            }
        }
        let range = span.range.map(|r| r[side]);
        let Some(gap) = opening(&floor, &face.chord, range) else {
            return refuse_as(BRIDGE, format!("{name}: no opening under the {label} deck"));
        };
        built.push(gap);
    }
    // Native reports the highest low chord of the upstream opening.
    let high = built[0]
        .roof
        .iter()
        .map(|p| p[1])
        .fold(f32::NEG_INFINITY, f32::max);
    let has_piers = !span.piers.is_empty();
    let caps = span.piers.iter().flat_map(|pair| pair.iter());
    let caps = caps.filter(|pier| pier.is_capped()).count();
    let capped = caps > 0;
    if capped && caps != 2 * span.piers.len() {
        return refuse_as(
            BRIDGE,
            format!("{name}: only some of the piers widen upwards"),
        );
    }
    out.cols(&[
        flag(has_piers).to_owned(),
        bridges.i32(row, "Method")?.to_string(),
        num(high),
        num(bridges.f32(row, "Submerged Inlet-Outlet Cd")?),
        num(inlet),
        flag(inlet.is_nan()).to_owned(),
        num(writer.settings.step_tolerance),
        num(writer.settings.flow_ratio),
        writer.settings.trials.to_string(),
    ]);
    out.cols(&[
        "T",
        flag(yarnell),
        "F",
        flag(bridges.flag(row, "Use High Standard Step")?),
        flag(momentum),
        if table.flag(id, "Use EG for Pressure Criteria")? {
            "1"
        } else {
            "0"
        },
    ]);
    out.cols(&[
        num(span.remaining),
        num(table.f32(id, "Weir Width")?),
        num(table.f32(id, "Upstream Distance")?),
        flag(table.flag(id, "Use Friction in Momentum")?).to_owned(),
        flag(table.flag(id, "Use Weight in Momentum")?).to_owned(),
        flag(table.flag(id, "Use Critical US")?).to_owned(),
    ]);
    if has_piers {
        out.cols(&[
            num(bridges.f32(row, "Yarnell K")?),
            num(bridges.f32(row, "Momentum Cd")?),
            flag(capped).to_owned(),
            flag(capped).to_owned(),
        ]);
    }
    for (side, Gap { bed, roof, closed }) in built.iter().enumerate() {
        let face = &span.faces[side];
        synthetic(out, counts, bed, face.section, &face.inside());
        out.cols(&[closed.len().to_string()]);
        out.table(closed.iter().flatten().copied(), 10);
        if has_piers {
            let own: Vec<Pier> = span
                .piers
                .iter()
                .map(|pair| Pier {
                    center: pair[side].center,
                    shape: pair[side].shape.clone(),
                })
                .collect();
            let Some((line, mut tops)) = with_piers(bed, roof, &own) else {
                return refuse_as(
                    BRIDGE,
                    format!("{name}: a pier does not stand in its opening"),
                );
            };
            out.profile(&line);
            tops.extend(closed.iter().flatten());
            tops.sort_by(f32::total_cmp);
            out.cols(&[(tops.len() / 2).to_string()]);
            out.table(tops, 10);
        }
        out.profile(roof);
        if capped {
            let own = span.piers.iter().map(|pair| &pair[side]);
            let Some(line) = with_caps(roof, own) else {
                return refuse_as(BRIDGE, format!("{name}: unsupported shape of a pier cap"));
            };
            out.profile(&line);
        }
    }
    out.cols(&[span.piers.len().to_string()]);
    let limits = [built[0].bed.first(), built[0].bed.last()].map(|p| p.map_or(f32::NAN, |p| p[0]));
    for pair in &span.piers {
        for (side, pier) in pair.iter().enumerate() {
            // Native tests the downstream pier against the upstream opening, and writes no
            // shape for one that falls outside.
            let known = side == 0 || (limits[0]..=limits[1]).contains(&pier.center);
            counts.points += 2 * pier.shape.len();
            out.cols(&[
                if known { pier.shape.len() } else { 0 }.to_string(),
                num(pier.center),
            ]);
            if known {
                out.table(pier.shape.iter().flatten().copied(), 10);
            }
        }
    }
    counts.bridges += 1;
    counts.structures += 1;
    counts.nodes += 6;
    if has_piers {
        counts.piered += 2;
        counts.nodes += 2;
    }
    Ok(())
}

fn culvert_opening(
    out: &mut Sidecar,
    counts: &mut Counts,
    writer: &Writer<'_>,
    id: usize,
    reach: f32,
    faces: &[Face<'_>; 2],
) -> R<()> {
    let mut groups = Sidecar::default();
    let count = barrels(&mut groups, writer, id)?;
    // The road is as long as the first culvert here, whatever the deck says.
    let Some((pipes, _)) = &writer.found.culverts else {
        return refuse_as(CULVERT, "the culvert table is missing");
    };
    let Some(&first) = Structures::owned(pipes, id)?.first() else {
        return refuse_as(
            CULVERT,
            format!("{} has no culvert", writer.found.label(id)),
        );
    };
    let (length, distance) = (
        pipes.f32(first, "Length")?,
        pipes.f32(first, "US Distance")?,
    );
    let remaining = reach - distance - length;
    out.cols(&[
        count.to_string(),
        num(remaining),
        num(length),
        num(distance),
        "F".to_owned(),
        "F".to_owned(),
        "F".to_owned(),
        num(faces[0].section.low_point()),
        num(faces[1].section.low_point()),
    ]);
    out.0.push_str(&groups.0);
    counts.culverts += count;
    counts.structures += 1;
    counts.nodes += 2 * count;
    Ok(())
}

/// User hydraulic tables that replace the computed ones: free flow, then one per tailwater.
fn curves(out: &mut Sidecar, writer: &Writer<'_>, id: usize, authored: &Curves) -> R<()> {
    let name = writer.found.label(id);
    let bad = |what: &str| refuse_as(BRIDGE, format!("{name}: user hydraulic table {what}"));
    let Some((table, points)) = &writer.found.curves else {
        return bad("rows are missing");
    };
    let mut found = Vec::new();
    for row in Structures::owned(table, id)? {
        found.push(super::table::slice(
            "user curve",
            points,
            table.i32(row, "RC (Index)")?,
            table.i32(row, "RC (Count)")?,
        )?);
    }
    let same = |text: &str, value: f32| number(text).is_some_and(|n| n as f32 == value);
    let equal = authored.len() == found.len()
        && authored.iter().zip(&found).all(|(text, rows)| {
            text.len() == rows.len()
                && text
                    .iter()
                    .zip(*rows)
                    .all(|(t, v)| same(&t[0], v[0]) && same(&t[1], v[1]))
        });
    if !equal {
        return bad("rows differ between the geometry text and the compiled geometry");
    }
    let Some((free, submerged)) = authored.split_first() else {
        return bad("rows are missing");
    };
    out.cols(&["T", "T"]);
    out.cols(&["3E+38"; 6]);
    out.cols(&[free.len(), submerged.len()].map(|n| n.to_string()));
    for (at, curve) in authored.iter().enumerate() {
        let Some([_, level]) = curve.first() else {
            return bad("has an empty curve");
        };
        out.line(&if at == 0 {
            format!("{:>8}{:>8}{level:>16}{level:>16}", 0, 0)
        } else {
            format!("{:>8}{level:>16}", curve.len())
        });
        for row in curve.chunks(5) {
            let line: String = row
                .iter()
                .map(|[flow, level]| format!("{level:>16}{flow:>16}"))
                .collect();
            out.line(&line);
        }
    }
    Ok(())
}

/// A connection between two storage areas: a simple spill, or a weir with culverts.
pub(super) fn connection(
    out: &mut Sidecar,
    counts: &mut Counts,
    writer: &Writer<'_>,
    id: usize,
) -> R<()> {
    let table = &writer.found.attributes;
    let name = writer.found.label(id);
    let refuse = |what: &str| refuse_as(STORAGE, format!("{name}: {what}"));
    if gate_groups(writer, id)? != 0 {
        return refuse("a connection with gates is not supported");
    }
    let spill = match table.text(id, "Mode")? {
        "Linear Routing" => true,
        "Weir/Gate/Culverts" => false,
        mode => return refuse(&format!("the connection method {mode:?} is not supported")),
    };
    let groups = table.i32(id, "Culvert Groups")?;
    if spill != (groups == 0) {
        return refuse("only a simple spill or a weir with culverts is supported");
    }
    out.line(&format!(
        "Conn{:>4}{:56}{:<16}",
        10,
        "",
        table.text(id, "Connection")?
    ));
    out.cols(&[
        writer
            .geometry
            .area(table.text(id, "US SA/2D")?)?
            .to_string(),
        writer
            .geometry
            .area(table.text(id, "DS SA/2D")?)?
            .to_string(),
    ]);
    weir(out, writer, id, STORAGE)?;
    let width = if spill {
        out.cols(&[
            num(table.f32(id, "Linear Routing Positive Coef")?),
            num(table.f32(id, "Linear Routing Negative Coef")?),
            num(table.f32(id, "Linear Routing Elevation")?),
        ]);
        0.0
    } else {
        table.f32(id, "Weir Width")?
    };
    out.cols(&[
        "F",
        "0",
        "0",
        &num(width),
        "0",
        "F",
        "0",
        flag(!spill),
        "F",
        flag(!spill),
        "F",
        "F",
    ]);
    out.line("Section - Gate Data");
    let mut pipes = 0;
    if spill {
        out.cols(&["1", "F"]);
        out.cols(&["0"]);
    } else {
        out.line("Inline Structure Culverts");
        let mut body = Sidecar::default();
        pipes = barrels(&mut body, writer, id)?;
        out.cols(&[pipes.to_string().as_str(), "F", "F"]);
        out.0.push_str(&body.0);
        out.cols(&["1", "F"]);
        out.profile(writer.found.points(id, "Centerline Profile")?);
    }
    // The cross section a connection does not have.
    out.line("Section - XS Manning's/Roughness Data");
    out.cols(&["0", "F", "F", "0"]);
    out.cols(&[
        "", "", "", "", "F", "F", "", "", "F", "F", ".1", ".3", "", "",
    ]);
    out.cols(&["0", "0", "F"]);
    out.cols(&["0", "F"]);
    out.cols(&["", "", "0"]);
    if !spill {
        limits(out, writer, id)?;
        out.cols(&["F"]);
    }
    // Native reserves this much for the cross section a connection does not have.
    counts.points += 4;
    counts.roughness += 5;
    counts.crossings += 1;
    counts.culverts += pipes;
    counts.structures += 1;
    counts.nodes += 2 + 2 * pipes;
    Ok(())
}

pub(super) fn crossing(
    out: &mut Sidecar,
    counts: &mut Counts,
    writer: &Writer<'_>,
    kind: Kind,
    id: usize,
    station: &Station,
    around: [&CrossSection; 2],
) -> R<()> {
    let table = &writer.found.attributes;
    let name = writer.found.label(id);
    let scope = if kind == Kind::Culvert {
        CULVERT
    } else {
        BRIDGE
    };
    let Some(decks) = &station.decks else {
        return refuse_as(scope, format!("{name} has no deck record"));
    };
    let faces = [
        face(writer, counts, id, "US", around[0], &decks[0])?,
        face(writer, counts, id, "DS", around[1], &decks[1])?,
    ];
    let remaining =
        around[0].lengths[1] - table.f32(id, "Upstream Distance")? - table.f32(id, "Weir Width")?;
    let piers = piers(writer, id, &name)?;

    let mut parts: Vec<(i32, [[f32; 2]; 2])> = Vec::new();
    if kind == Kind::MultipleOpening {
        let Some(openings) = &writer.found.openings else {
            return refuse_as(BRIDGE, format!("{name} has no opening table"));
        };
        for row in Structures::owned(openings, id)? {
            parts.push((
                openings.i32(row, "Type")?,
                [
                    [
                        openings.f32(row, "US Sta L")?,
                        openings.f32(row, "US Sta R")?,
                    ],
                    [
                        openings.f32(row, "DS Sta L")?,
                        openings.f32(row, "DS Sta R")?,
                    ],
                ],
            ));
        }
        let of = |wanted: i32| parts.iter().filter(|(kind, _)| *kind == wanted).count();
        let known = of(1) + of(2) + of(3);
        if known != parts.len() || of(2) > 1 || known == 0 {
            return refuse_as(BRIDGE, format!("{name}: unsupported set of openings"));
        }
        out.cols(&[of(3), of(2), of(1)].map(|n| n.to_string()));
    }
    limits(out, writer, id)?;
    for side in &faces {
        synthetic(out, counts, &side.road, side.section, &side.inside());
    }
    if kind == Kind::MultipleOpening {
        let solid: Vec<_> = parts.iter().filter(|(kind, _)| *kind != 1).collect();
        for _ in &solid {
            weir(out, writer, id, scope)?;
        }
        for (kind, [up, down]) in &parts {
            out.cols(&[
                kind.to_string(),
                num(up[0]),
                num(up[1]),
                num(down[0]),
                num(down[1]),
            ]);
        }
        for _ in solid
            .iter()
            .filter(|_| parts.iter().any(|(kind, _)| *kind == 2))
        {
            out.cols(&[
                num(remaining),
                num(table.f32(id, "Weir Width")?),
                num(table.f32(id, "Upstream Distance")?),
            ]);
        }
        counts.nodes += 1;
    } else {
        weir(out, writer, id, scope)?;
    }
    counts.opening = 0;
    match kind {
        Kind::Culvert => {
            culvert_opening(out, counts, writer, id, around[0].lengths[1], &faces)?;
            counts.nodes += 2;
        }
        Kind::Bridge => bridge_opening(
            out,
            counts,
            writer,
            id,
            &Opening {
                range: None,
                remaining,
                faces: &faces,
                piers: piers.iter().collect(),
            },
        )?,
        _ => {
            for (kind, range) in &parts {
                match kind {
                    2 => {
                        let reach = around[0].lengths[1];
                        culvert_opening(out, counts, writer, id, reach, &faces)?;
                    }
                    3 => bridge_opening(
                        out,
                        counts,
                        writer,
                        id,
                        &Opening {
                            range: Some(*range),
                            remaining,
                            faces: &faces,
                            piers: piers
                                .iter()
                                .filter(|pair| {
                                    (range[0][0]..=range[0][1]).contains(&pair[0].center)
                                })
                                .collect(),
                        },
                    )?,
                    _ => {}
                }
            }
        }
    }
    // Native reserves room for the road and for each opening, not for what it writes.
    let openings = parts.len().max(1);
    let ground: usize = around.iter().map(|side| side.ground.len()).sum();
    let rows: usize = around.iter().map(|side| side.rows).sum();
    counts.points += (openings + 2) * ground + 3 * (decks[0].len() + decks[1].len());
    counts.roughness += (openings + 1) * rows;
    counts.crossings += 1;
    if table.flag(id, "Use Override HTabIBCurves")? {
        return curves(out, writer, id, &station.curves);
    }
    out.cols(&["F"]);
    Ok(())
}

pub(super) fn inline(
    out: &mut Sidecar,
    counts: &mut Counts,
    writer: &Writer<'_>,
    id: usize,
    upstream: &CrossSection,
) -> R<()> {
    let table = &writer.found.attributes;
    let name = writer.found.label(id);
    if table.i32(id, "Culvert Groups")? != 0 {
        return refuse_as(INLINE, format!("{name}: inline culverts are not supported"));
    }
    if table.f32(id, "Pilot Flow")? != 0.0 {
        return refuse_as(INLINE, format!("{name}: a pilot flow is not supported"));
    }
    let (distance, width) = (
        table.f32(id, "Upstream Distance")?,
        table.f32(id, "Weir Width")?,
    );
    weir(out, writer, id, INLINE)?;
    let groups = gate_groups(writer, id)?;
    out.cols(&[
        "T".to_owned(),
        groups.to_string(),
        num(distance),
        num(width),
        num(upstream.lengths[1] - distance - width),
        "F".to_owned(),
        "0".to_owned(),
        "F".to_owned(),
        "F".to_owned(),
        "F".to_owned(),
        "F".to_owned(),
        "F".to_owned(),
    ]);
    out.line("Section - Gate Data");
    gates(out, writer, id)?;
    let crest = writer.found.points(id, "Centerline Profile")?;
    let road = raised(&upstream.ground, crest);
    let inside = Inside {
        road: &road,
        ..Inside::default()
    };
    synthetic(out, counts, &road, upstream, &inside);
    counts.points += upstream.ground.len() + crest.len();
    counts.roughness += upstream.rows;
    counts.inlines += 1;
    counts.structures += 1;
    counts.nodes += 2;
    Ok(())
}

/// Headwater cross sections of a lateral weir and the weir station at each.
fn headwater(
    writer: &Writer<'_>,
    id: usize,
    number: usize,
    crest: &[Point],
) -> R<Vec<(usize, f32)>> {
    let table = &writer.found.attributes;
    let name = writer.found.label(id);
    if table.flag(id, "Use Override HW Connectivity")? {
        return refuse_as(
            LATERAL,
            format!("{name}: user-defined headwater stations are not supported"),
        );
    }
    let position = table.count(id, "LW HW Position")?;
    let Some(which) = [0, 1, 1, 2].get(position).copied() else {
        return refuse_as(LATERAL, format!("{name}: unknown headwater position"));
    };
    let Some((reach, at)) = writer.geometry.reaches.iter().find_map(|reach| {
        let at = reach.nodes.iter().position(|node| node.number == number)?;
        Some((reach, at))
    }) else {
        return refuse_as(LATERAL, format!("{name} is not on a reach"));
    };
    let length = crest.last().map_or(0.0, |p| f64::from(p[0]));
    let sections: Vec<_> = reach
        .nodes
        .iter()
        .filter(|node| node.kind == Kind::CrossSection)
        .collect();
    let Some(first) = reach.nodes[..at]
        .iter()
        .filter(|node| node.kind == Kind::CrossSection)
        .count()
        .checked_sub(1)
    else {
        return refuse_as(LATERAL, format!("{name} has no upstream cross section"));
    };
    let mut station = -f64::from(table.f32(id, "LW HW Distance")?);
    let mut rows = Vec::new();
    for node in &sections[first..] {
        rows.push((node.number, station as f32));
        if station >= length {
            return Ok(rows);
        }
        station += f64::from(writer.geometry.sections[node.at].lengths[which]);
    }
    refuse_as(
        LATERAL,
        format!("{name} runs past the last cross section of its reach"),
    )
}

pub(super) fn lateral(
    out: &mut Sidecar,
    counts: &mut Counts,
    writer: &Writer<'_>,
    id: usize,
    number: usize,
) -> R<()> {
    let table = &writer.found.attributes;
    let name = writer.found.label(id);
    let target = match table.text(id, "DS Type")? {
        "SA" | "Storage Area" | "SA/2D" => Some(writer.geometry.area(table.text(id, "DS SA/2D")?)?),
        "--" | "" => None,
        kind => {
            return refuse_as(
                LATERAL,
                format!("{name}: a lateral structure to {kind} is not supported"),
            );
        }
    };
    if table.text(id, "Mode")? != "Weir/Gate/Culverts" {
        return refuse_as(LATERAL, format!("{name}: only weirs, gates and culverts"));
    }
    for (column, on) in [
        ("LW Span Multiple", false),
        ("Use 2D for Overflow", false),
        ("Use Velocity into 2D", false),
        ("Use Override TW Connectivity", false),
        ("Use WS for Weir Reference", true),
    ] {
        if table.flag(id, column)? != on {
            return refuse_as(LATERAL, format!("{name}: unsupported setting of {column}"));
        }
    }
    if !table.f32(id, "Hagers Weir Coef")?.is_nan() {
        return refuse_as(
            LATERAL,
            format!("{name}: Hager's equation is not supported"),
        );
    }
    // Flap gates change no field here: native writes the same record with and without them.
    let mut pipes = Sidecar::default();
    let groups = if table.i32(id, "Culvert Groups")? == 0 {
        0
    } else {
        barrels(&mut pipes, writer, id)?
    };
    let gated = gate_groups(writer, id)?;
    let crest = writer.found.points(id, "Centerline Profile")?;
    let bindings = headwater(writer, id, number, crest)?;
    let coefficient = num(table.f32(id, "Weir Coef")?);
    weir(out, writer, id, LATERAL)?;
    let position = match table.i32(id, "LW HW Position")? {
        0 => "2",
        3 => "4",
        _ => "3",
    };
    let mut fields = vec![
        coefficient,
        crest.len().to_string(),
        "T".to_owned(),
        position.to_owned(),
        num(table.f32(id, "LW HW Distance")?),
        flag(gated > 0).to_owned(),
        gated.to_string(),
        "F".to_owned(),
        ".02".to_owned(),
        flag(groups > 0).to_owned(),
    ];
    fields.extend(["F", "F", "F", "", ""].map(str::to_owned));
    fields.push(num(table.f32(id, "Weir Width")?));
    fields.extend(["", "F", "F", "0"].map(str::to_owned));
    out.cols(&fields);
    let (tied, area) = match target {
        Some(area) => ("T", area),
        None => ("F", 0),
    };
    out.cols(&[
        tied,
        &area.to_string(),
        "F",
        "0",
        "F",
        "F",
        "F",
        "0",
        "0",
        "T",
        &bindings.len().to_string(),
        "0",
        "F",
    ]);
    for row in bindings.chunks(5) {
        let fields: Vec<String> = row
            .iter()
            .flat_map(|(node, station)| [node.to_string(), num(*station)])
            .collect();
        out.cols(&fields);
    }
    out.table(crest.iter().flatten().copied(), 10);
    out.line(" 3.4E+38");
    out.line("Section - Gate Data");
    gates(out, writer, id)?;
    if groups > 0 {
        let flaps = match table.i32(id, "Culverts Flap Gates")? {
            0 => "F",
            _ => "T",
        };
        out.cols(&[groups.to_string().as_str(), flaps, "F"]);
        out.0.push_str(&pipes.0);
    }
    counts.laterals += 1;
    counts.culverts += groups;
    counts.structures += 1;
    counts.nodes += 1 + 2 * groups;
    Ok(())
}
