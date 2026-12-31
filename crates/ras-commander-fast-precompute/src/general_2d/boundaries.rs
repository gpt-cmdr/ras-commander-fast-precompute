//! Boundary line bindings, checked against the authored polylines.
//!
//! The compiled geometry says which perimeter faces an external line forces and which cells an
//! internal line crosses. Both are recomputed from the geometry text's polyline and the mesh, so
//! swapped, displaced, leftover or overlapping rows are refused.

use super::{
    compiled::{BREAKLINES, Compiled, LINES, NODES},
    flow::{Flow, Forcing},
    geometry_text::{Geometry, Point},
    mesh::{self, Mesh, apart, at_station, distance, inside, length, part, project},
    refuse,
};
use crate::R;
use std::collections::BTreeSet;

/// Compiled stations are binary32.
const STATION: f64 = 0.01;

/// Perimeter faces of one external line, in line order.
#[derive(Debug, PartialEq)]
pub(super) struct Faces {
    pub(super) faces: Vec<i32>,
    pub(super) points: Vec<i32>,
    pub(super) fractions: Vec<f32>,
}

fn station_error(line: f64) -> f64 {
    STATION + 1.0e-5 * line
}

/// How far an external line may lie from the authored perimeter.
///
/// The limit comes from the authored cell spacing alone. A limit taken from the line's own
/// distance would accept any displacement.
fn beside(text: &Geometry) -> f64 {
    let spacing = text.area.generation[2..].iter().flatten();
    1. + 0.1 * spacing.fold(f64::INFINITY, |low, v| low.min(*v))
}

/// An external line runs along the perimeter, on it or outside it.
pub(super) fn along_perimeter(name: &str, line: &[Point], text: &Geometry) -> R<()> {
    let limit = beside(text);
    let mut ring = text.area.perimeter.clone();
    ring.push(ring[0]);
    let mut clear = apart(line, &ring, STATION).into_iter();
    if let Some(point) = clear.find(|point| inside(&ring, *point)) {
        return refuse(format!(
            "external boundary line {name} runs inside the 2D flow area, {:.3} from its perimeter",
            project(&ring, point).2
        ));
    }
    if let Some(point) = apart(line, &ring, limit).first() {
        return refuse(format!(
            "external boundary line {name} runs {:.3} from the perimeter, more than {limit:.3}",
            project(&ring, *point).2
        ));
    }
    Ok(())
}

/// Two lines stay within `limit` of each other over their whole length.
pub(super) fn follow(path: &[Point], line: &[Point], limit: f64) -> bool {
    apart(line, path, limit).is_empty() && apart(path, line, limit).is_empty()
}

/// Compiled feature polylines, each of one part.
fn polylines(compiled: &Compiled, root: &str) -> R<Vec<Vec<Point>>> {
    let points = compiled.points(&format!("{root}/Polyline Points"))?;
    let info = compiled.i32s(&format!("{root}/Polyline Info"))?;
    let parts = compiled.i32s(&format!("{root}/Polyline Parts"))?;
    let (info, parts) = (info.as_chunks::<4>().0, parts.as_chunks::<2>().0);
    let mut next = 0;
    let mut out = Vec::new();
    for (index, row) in info.iter().enumerate() {
        let count = usize::try_from(row[1]).unwrap_or(0);
        let supported = count >= 2
            && *row == [next as i32, row[1], index as i32, 1]
            && parts.get(index) == Some(&[0, row[1]]);
        match points.get(next..next + count).filter(|_| supported) {
            Some(line) => out.push(line.to_vec()),
            None => {
                return refuse(format!(
                    "compiled polyline {index} of {root} is inconsistent"
                ));
            }
        }
        next += count;
    }
    if next == points.len() && parts.len() == info.len() {
        Ok(out)
    } else {
        refuse(format!("compiled polylines of {root} are inconsistent"))
    }
}

fn breaklines(compiled: &Compiled, text: &Geometry) -> R<()> {
    if text.breaklines.is_empty() {
        return Ok(());
    }
    let table = compiled.table(&format!("{BREAKLINES}/Attributes"))?;
    let lines = polylines(compiled, BREAKLINES)?;
    if table.len() != text.breaklines.len() || lines.len() != text.breaklines.len() {
        return refuse(format!(
            "the geometry text has {} breaklines, the compiled geometry {}",
            text.breaklines.len(),
            table.len()
        ));
    }
    for (row, wanted) in text.breaklines.iter().enumerate() {
        let what = format!("breakline {} ({:?})", row + 1, wanted.name);
        let spacing = |authored: Option<f64>, column: &str| -> R<bool> {
            let found = table.number(row, column)?;
            Ok(authored.map_or(found.is_nan(), |v| f64::from(v as f32) == found))
        };
        if table.text(row, "Name")? != wanted.name
            || !spacing(wanted.near, "Cell Spacing Near")?
            || !spacing(wanted.far, "Cell Spacing Far")?
            || table.index(row, "Near Repeats")? != wanted.repeats
            || (table.number(row, "Protection Radius")? != 0.) != (wanted.protection != 0)
        {
            return refuse(format!(
                "{what} differs between the geometry text and the compiled geometry"
            ));
        }
        mesh::same_line(&what, &wanted.line, &lines[row])?;
    }
    Ok(())
}

/// The solver's node table: the 2D area, then the synthetic reach.
fn nodes(compiled: &Compiled, area: &str) -> R<()> {
    let table = compiled.table(NODES)?;
    let columns = ["River", "Reach", "Station", "Name", "Type"];
    let wanted = [
        ["", "", "", area, "2D Area"],
        ["Fake River", "Fake Reach", "100", "", "Cross Section"],
        ["Fake River", "Fake Reach", "0", "", "Cross Section"],
    ];
    for (row, wanted) in wanted.iter().enumerate() {
        for (column, value) in columns.iter().zip(wanted) {
            if table.text(row, column)? != *value {
                return refuse(format!(
                    "compiled node {row} has {column} {:?}, expected {value:?}",
                    table.text(row, column)?
                ));
            }
        }
        let kind = if row == 0 { 8 } else { 1 };
        if table.index(row, "Snet Type")? != kind {
            return refuse(format!("compiled node {row} has an unexpected Snet Type"));
        }
    }
    Ok(())
}

struct Row {
    line: usize,
    face: usize,
    points: [usize; 2],
    stations: [f64; 2],
}

/// Rows of a face table, with the face oriented from its first to its second listed point.
fn face_rows(compiled: &Compiled, name: &str, mesh: &Mesh, lines: usize) -> R<Vec<Row>> {
    let name = format!("{LINES}/{name}");
    if !compiled.has(&name) {
        return Ok(Vec::new());
    }
    let table = compiled.table(&name)?;
    (0..table.len())
        .map(|row| {
            let index = |column: &str| -> R<usize> {
                Ok(usize::try_from(table.index(row, column)?).unwrap_or(usize::MAX))
            };
            let found = Row {
                line: index("BC Line ID")?,
                face: index("Face Index")?,
                points: [index("FP Start Index")?, index("FP End Index")?],
                stations: [
                    table.number(row, "Station Start")?,
                    table.number(row, "Station End")?,
                ],
            };
            let [a, b] = found.points;
            let known = mesh.face_points.get(found.face);
            if found.line >= lines || !(known == Some(&[a, b]) || known == Some(&[b, a])) {
                return refuse(format!(
                    "compiled table {name} row {row} is not a mesh face"
                ));
            }
            Ok(found)
        })
        .collect()
}

fn polyline(mesh: &Mesh, row: &Row) -> Vec<Point> {
    let mut line = mesh.face(row.face);
    if mesh.face_points[row.face] != row.points {
        line.reverse();
    }
    line
}

fn external(name: &str, line: &[Point], rows: &[Row], mesh: &Mesh, limit: f64) -> R<Faces> {
    let total = length(line);
    let error = station_error(total);
    if rows.len() < 2 {
        return refuse(format!(
            "external boundary line {name} covers fewer than two perimeter faces"
        ));
    }
    let chain: Vec<Vec<Point>> = rows.iter().map(|row| polyline(mesh, row)).collect();
    for (at, row) in rows.iter().enumerate() {
        if mesh.face_cells[row.face][1] < mesh.cells {
            return refuse(format!(
                "external boundary line {name} holds face {}, which is not on the perimeter",
                row.face
            ));
        }
        let [start, end] = row.stations;
        let joined = at == 0
            || (rows[at - 1].points[1] == row.points[0]
                && (rows[at - 1].stations[1] - start).abs() <= error);
        let exact = ((end - start) - length(&chain[at])).abs() <= error;
        if !joined || !exact {
            return refuse(format!(
                "external boundary line {name}: face {} does not continue the line",
                row.face
            ));
        }
    }

    // The line's ends select the first and last face.
    let (first, last) = (0, rows.len() - 1);
    let ends = [(first, line[0]), (last, line[line.len() - 1])];
    for (at, end) in ends {
        let mine = project(&chain[at], end).2;
        let nearest = mesh
            .perimeter
            .iter()
            .map(|&face| project(&mesh.face(face), end).2)
            .fold(f64::INFINITY, f64::min);
        if mine > nearest + STATION {
            return refuse(format!(
                "external boundary line {name}: face {} is not the perimeter face at the end of \
                 the authored line",
                rows[at].face
            ));
        }
    }
    let (before, first_length, _) = project(&chain[first], line[0]);
    let (within, last_length, _) = project(&chain[last], line[line.len() - 1]);
    if (rows[first].stations[0] + before).abs() > error {
        return refuse(format!(
            "external boundary line {name} starts at station {}, expected {}",
            rows[first].stations[0], -before
        ));
    }
    // Covered perimeter and authored line have one length, and stay beside each other.
    let covered = rows[last].stations[0] + within;
    if (covered - total).abs() > 0.02 * total + 1. {
        return refuse(format!(
            "external boundary line {name} is {total} long but its faces cover {covered}"
        ));
    }
    let mut path: Vec<Point> = chain.iter().flat_map(|face| face[1..].to_vec()).collect();
    path.insert(0, chain[0][0]);
    // The first and the last face may go on past the ends of the line.
    let covered = part(&path, before, length(&path) - (last_length - within));
    if !follow(&covered, line, limit) {
        return refuse(format!(
            "external boundary line {name}: its faces do not follow the authored line"
        ));
    }

    let mut fractions = vec![1.; rows.len()];
    fractions[first] = (1. - before / first_length) as f32;
    fractions[last] = (within / last_length) as f32;
    if fractions.iter().any(|f| *f <= 0.) {
        return refuse(format!(
            "external boundary line {name} has a terminal face it does not overlap"
        ));
    }
    let mut points: Vec<i32> = rows.iter().map(|row| row.points[0] as i32).collect();
    points.push(rows[last].points[1] as i32);
    Ok(Faces {
        faces: rows.iter().map(|row| row.face as i32).collect(),
        points,
        fractions,
    })
}

/// Cells crossed by an internal line, with their stations, and its nearest face chain.
///
/// The cells cover the whole line and are real cells, so the line is inside the area.
fn internal(
    name: &str,
    line: &[Point],
    cells: &[(usize, [f64; 2])],
    rows: &[Row],
    mesh: &Mesh,
) -> R<()> {
    let total = length(line);
    let error = STATION + 1.0e-6 * total;
    let mut next = 0.;
    let mut crossed = BTreeSet::new();
    for (at, &(cell, [start, end])) in cells.iter().enumerate() {
        if cell >= mesh.cells
            || !(start.is_finite() && end.is_finite())
            || (start - next).abs() > error
            || end <= start
        {
            return refuse(format!(
                "internal boundary line {name}: cell {cell} does not continue the line"
            ));
        }
        if !crossed.insert(cell) {
            return refuse(format!(
                "internal boundary line {name} lists cell {cell} more than once"
            ));
        }
        // The line passes from one cell to the next through a face they share.
        if at > 0 {
            let (before, point) = (cells[at - 1].0, at_station(line, start));
            let shared = mesh.sides(cell).iter().any(|(face, _)| {
                mesh.face_cells[*face].contains(&before)
                    && project(&mesh.face(*face), point).2 <= error
            });
            if !shared {
                return refuse(format!(
                    "internal boundary line {name} does not pass from cell {before} to cell \
                     {cell} at station {start}"
                ));
            }
        }
        let ring = mesh.outline(cell);
        let mut closed = ring.clone();
        closed.push(ring[0]);
        // Every stretch of the line between the stations that is clear of the outline is inside it.
        let clear = apart(&part(line, start, end), &closed, error);
        if !clear.iter().all(|point| inside(&ring, *point)) {
            return refuse(format!(
                "internal boundary line {name} does not cross compiled cell {cell} at stations \
                 {start} to {end}"
            ));
        }
        next = end;
    }
    if cells.is_empty() || (next - total).abs() > error {
        return refuse(format!(
            "internal boundary line {name} is {total} long but its cells cover {next}"
        ));
    }
    let mut used = BTreeSet::new();
    for (at, row) in rows.iter().enumerate() {
        if !used.insert(row.face) {
            return refuse(format!(
                "internal boundary line {name} lists face {} more than once",
                row.face
            ));
        }
        let sides = mesh.face_cells[row.face];
        let supported = sides.iter().all(|cell| *cell < mesh.cells)
            && sides.iter().any(|cell| crossed.contains(cell))
            && row.stations.iter().all(|s| s.is_nan())
            && (at == 0 || rows[at - 1].points[1] == row.points[0]);
        if !supported {
            return refuse(format!(
                "internal boundary line {name}: face {} is not beside the line",
                row.face
            ));
        }
    }
    let (Some(first), Some(last)) = (rows.first(), rows.last()) else {
        return refuse(format!("internal boundary line {name} has no faces"));
    };
    // The chain follows the line: no face point is met twice and none lies behind the last one.
    let mut met = BTreeSet::from([first.points[0]]);
    let mut station = project(line, mesh.points[first.points[0]]).0;
    let mut before = station;
    for row in rows {
        let point = row.points[1];
        let ahead = project(line, mesh.points[point]).0;
        if !met.insert(point) || ahead.is_nan() || ahead < station - error {
            return refuse(format!(
                "internal boundary line {name}: its face chain turns back at face {}",
                row.face
            ));
        }
        (before, station) = (station, ahead);
    }
    // The chain has a face of every crossed cell between its ends. The line may go on past the face
    // point where the chain stops, through one or more cells around that point. In native files
    // every cell from there to the end of the line has the point as a corner.
    let around = |cell: usize, point: usize| {
        let mut sides = mesh.sides(cell).iter();
        sides.any(|(face, _)| mesh.face_points[*face].contains(&point))
    };
    let [start, stop] = [first.points[0], last.points[1]];
    let head = cells.iter().take_while(|row| around(row.0, start)).count();
    let tail = cells.iter().rev().take_while(|row| around(row.0, stop));
    let tail = cells.len() - tail.count();
    for (at, &(cell, _)) in cells.iter().enumerate() {
        let beside = mesh.sides(cell).iter().any(|(face, _)| used.contains(face));
        if !beside && at >= head && at < tail {
            return refuse(format!(
                "internal boundary line {name}: its face chain has no face of crossed cell {cell}"
            ));
        }
    }
    // It joins the face points nearest to the ends of the line. Native chains stop earlier at the
    // first point that is level with the end of the line. `station` is that of the last point and
    // `before` that of the one before it.
    let level = |station: f64| station >= total - error;
    let stopped = level(station) && !level(before);
    for (point, end, exempt) in [
        (start, line[0], false),
        (stop, line[line.len() - 1], stopped),
    ] {
        let nearest = mesh
            .points
            .iter()
            .map(|p| distance(*p, end))
            .fold(f64::INFINITY, f64::min);
        if !exempt && distance(mesh.points[point], end) > nearest + STATION {
            return refuse(format!(
                "internal boundary line {name}: its face chain does not end at the line"
            ));
        }
    }
    Ok(())
}

/// The binding of every flow boundary, in the order of `flow.boundaries`. `None` is an internal
/// line, which HEC-RAS binds through the geometry alone.
pub(super) fn verify(
    compiled: &Compiled,
    text: &Geometry,
    mesh: &Mesh,
    flow: &Flow,
) -> R<Vec<Option<Faces>>> {
    breaklines(compiled, text)?;
    nodes(compiled, &text.area.name)?;
    let table = compiled.table(&format!("{LINES}/Attributes"))?;
    let lines = polylines(compiled, LINES)?;
    let names: Vec<&str> = text
        .boundary_lines
        .iter()
        .map(|line| line.name.as_str())
        .collect();
    if table.len() != names.len() || lines.len() != names.len() {
        return refuse(format!(
            "the geometry text has {} boundary lines, the compiled geometry {}",
            names.len(),
            table.len()
        ));
    }
    for boundary in &flow.boundaries {
        if !names.contains(&boundary.line.as_str()) {
            return refuse(format!(
                "flow boundary {} has no boundary line in the geometry",
                boundary.line
            ));
        }
    }
    let external_rows = face_rows(compiled, "External Faces", mesh, names.len())?;
    let internal_rows = face_rows(compiled, "Internal Faces", mesh, names.len())?;
    let mut crossed: Vec<(usize, usize, [f64; 2])> = Vec::new();
    let path = format!("{LINES}/Internal Cells");
    if compiled.has(&path) {
        let cells = compiled.table(&path)?;
        for row in 0..cells.len() {
            crossed.push((
                usize::try_from(cells.index(row, "BC Line ID")?).unwrap_or(usize::MAX),
                usize::try_from(cells.index(row, "Cell Index")?).unwrap_or(usize::MAX),
                [
                    cells.number(row, "Station Start")?,
                    cells.number(row, "Station End")?,
                ],
            ));
        }
    }
    // Rows are grouped by line, so a stray row cannot hide behind another line's group.
    let grouped = |ids: Vec<usize>| ids.is_sorted() && ids.iter().all(|id| *id < names.len());
    if !grouped(external_rows.iter().map(|row| row.line).collect())
        || !grouped(internal_rows.iter().map(|row| row.line).collect())
        || !grouped(crossed.iter().map(|row| row.0).collect())
    {
        return refuse("compiled boundary line rows are not grouped by line");
    }
    let mut used = BTreeSet::new();
    if let Some(row) = external_rows.iter().find(|row| !used.insert(row.face)) {
        return refuse(format!(
            "compiled perimeter face {} belongs to more than one external boundary row",
            row.face
        ));
    }

    let mut found = Vec::new();
    for (index, name) in names.iter().enumerate() {
        let authored = &text.boundary_lines[index].line;
        let line = &lines[index];
        if table.text(index, "Name")? != *name || table.text(index, "SA-2D")? != text.area.name {
            return refuse(format!(
                "compiled boundary line {} is {:?}, the geometry text has {name}",
                index + 1,
                table.text(index, "Name")?
            ));
        }
        mesh::same_line(&format!("boundary line {name}"), authored, line)?;
        let total = length(line);
        let error = (table.number(index, "Length")? - total).abs();
        if error.is_nan() || error > station_error(total) {
            return refuse(format!("boundary line {name} has a wrong compiled length"));
        }
        let Some(boundary) = flow.boundaries.iter().find(|b| b.line == *name) else {
            return refuse(format!("boundary line {name} has no flow boundary"));
        };
        let outer = external_rows.partition_point(|row| row.line < index)
            ..external_rows.partition_point(|row| row.line <= index);
        let inner = internal_rows.partition_point(|row| row.line < index)
            ..internal_rows.partition_point(|row| row.line <= index);
        let cells: Vec<(usize, [f64; 2])> = crossed
            .iter()
            .filter(|row| row.0 == index)
            .map(|row| (row.1, row.2))
            .collect();
        found.push(match table.text(index, "Type")? {
            "External" => {
                if !inner.is_empty() || !cells.is_empty() {
                    return refuse(format!(
                        "external boundary line {name} has internal cells or faces"
                    ));
                }
                along_perimeter(name, line, text)?;
                Some(external(
                    name,
                    line,
                    &external_rows[outer],
                    mesh,
                    beside(text),
                )?)
            }
            "Internal" => {
                if !outer.is_empty() {
                    return refuse(format!("internal boundary line {name} has external faces"));
                }
                if !matches!(boundary.forcing, Forcing::Flow { .. }) {
                    return refuse(format!(
                        "internal boundary line {name} supports a flow hydrograph only"
                    ));
                }
                internal(name, line, &cells, &internal_rows[inner], mesh)?;
                None
            }
            kind => {
                return refuse(format!(
                    "boundary line {name} has the unknown type {kind:?}"
                ));
            }
        });
    }
    flow.boundaries
        .iter()
        .map(|boundary| {
            let at = names.iter().position(|name| *name == boundary.line);
            Ok(at.and_then(|at| found[at].take()))
        })
        .collect()
}
