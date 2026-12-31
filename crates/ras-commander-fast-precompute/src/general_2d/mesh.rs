//! Consistency of the compiled mesh with the geometry text and with itself.
//!
//! The mesh tables are copied into the plan HDF, so a stale, partial or edited table would reach
//! the solver unnoticed. Every relation checked here holds in native 6.6 and 7.0.2 geometry.

use super::{
    Release,
    compiled::{AREAS, Compiled, REGIONS, Table},
    geometry_text::{Geometry, Point, Regions},
    refuse,
};
use crate::R;
use chrono::NaiveDateTime;
use std::collections::{BTreeMap, BTreeSet};

/// Authored coordinates carry 16 characters, so they match the compiled ones far closer.
const SAME_POINT: f64 = 1.0e-3;

pub(super) fn distance(a: Point, b: Point) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

pub(super) fn length(line: &[Point]) -> f64 {
    line.windows(2).map(|pair| distance(pair[0], pair[1])).sum()
}

/// Station of the point of `line` nearest to `query`, the line length and the distance.
pub(super) fn project(line: &[Point], query: Point) -> (f64, f64, f64) {
    let (mut length, mut nearest, mut station) = (0., f64::INFINITY, 0.);
    for pair in line.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let [dx, dy] = [b[0] - a[0], b[1] - a[1]];
        let squared = dx * dx + dy * dy;
        if squared == 0. {
            continue;
        }
        let segment = squared.sqrt();
        let t = (((query[0] - a[0]) * dx + (query[1] - a[1]) * dy) / squared).clamp(0., 1.);
        let [ex, ey] = [a[0] + t * dx - query[0], a[1] + t * dy - query[1]];
        let found = ex * ex + ey * ey;
        if found < nearest {
            nearest = found;
            station = length + t * segment;
        }
        length += segment;
    }
    (station, length, nearest.sqrt())
}

/// The point at `station` along `line`.
pub(super) fn at_station(line: &[Point], mut station: f64) -> Point {
    for pair in line.windows(2) {
        let segment = distance(pair[0], pair[1]);
        if segment > 0. && station <= segment {
            let t = (station / segment).max(0.);
            return [
                pair[0][0] + t * (pair[1][0] - pair[0][0]),
                pair[0][1] + t * (pair[1][1] - pair[0][1]),
            ];
        }
        station -= segment;
    }
    line[line.len() - 1]
}

/// The part of `line` between two stations, with every vertex in between.
pub(super) fn part(line: &[Point], from: f64, to: f64) -> Vec<Point> {
    let mut out = vec![at_station(line, from)];
    let mut station = 0.;
    for pair in line.windows(2) {
        station += distance(pair[0], pair[1]);
        if station > from && station < to {
            out.push(pair[1]);
        }
    }
    out.push(at_station(line, to));
    out
}

/// The stretch of the segment `a + t * [dx, dy]` within `limit` of an edge, as a range of `t`.
///
/// The points within `limit` of an edge form a convex set, a rectangle with a disc at each end, so
/// there is one range at most.
fn near(a: Point, [dx, dy]: Point, edge: &[Point], limit: f64) -> Option<(f64, f64)> {
    let size = dx.hypot(dy);
    // `min` and `max` ignore a value that is not a number, so it is excluded first.
    let ends = edge.as_flattened().iter().sum::<f64>();
    if !(a[0] + a[1] + size + ends + limit).is_finite() {
        return None;
    }
    let mut range: Option<(f64, f64)> = None;
    let mut add = |low: f64, high: f64| {
        if low <= high {
            let (first, last) = range.unwrap_or((low, high));
            range = Some((first.min(low), last.max(high)));
        }
    };
    for end in edge {
        let [x, y] = [end[0] - a[0], end[1] - a[1]];
        let off = (x * dy - y * dx) / size;
        if off.abs() <= limit {
            let (middle, half) = ((x * dx + y * dy) / size, (limit * limit - off * off).sqrt());
            add((middle - half) / size, (middle + half) / size);
        }
    }
    let [ex, ey] = [edge[1][0] - edge[0][0], edge[1][1] - edge[0][1]];
    let width = ex.hypot(ey);
    if width > 0. {
        let [ux, uy] = [ex / width, ey / width];
        let [x, y] = [a[0] - edge[0][0], a[1] - edge[0][1]];
        // Along the edge, then across it: the start, the rate, and the allowed range.
        let sides = [
            (x * ux + y * uy, dx * ux + dy * uy, 0., width),
            (x * uy - y * ux, dx * uy - dy * ux, -limit, limit),
        ];
        let (mut low, mut high) = (0_f64, 1_f64);
        for (start, rate, least, most) in sides {
            if rate != 0. {
                let (one, two) = ((least - start) / rate, (most - start) / rate);
                (low, high) = (low.max(one.min(two)), high.min(one.max(two)));
            } else if !(least..=most).contains(&start) {
                high = f64::NEG_INFINITY;
            }
        }
        add(low, high);
    }
    range.filter(|(low, high)| *low <= 1. && *high >= 0.)
}

/// One point of every stretch of `line` that is farther than `limit` from `other`.
///
/// The whole line is examined, not samples of it. A stretch never meets `other`, so when that is a
/// closed ring the stretch is inside it or outside it as a whole, and its point shows which.
pub(super) fn apart(line: &[Point], other: &[Point], limit: f64) -> Vec<Point> {
    /// Rounding between two ranges that touch.
    const GAP: f64 = 1.0e-6;
    let mut found = Vec::new();
    for pair in line.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let step = [b[0] - a[0], b[1] - a[1]];
        let size = step[0].hypot(step[1]);
        if size == 0. {
            continue;
        }
        let mut ranges: Vec<_> = other
            .windows(2)
            .filter_map(|edge| near(a, step, edge, limit))
            .collect();
        ranges.sort_by(|a, b| a.0.total_cmp(&b.0));
        ranges.push((1., 1.));
        let mut reached = 0_f64;
        for (low, high) in ranges {
            let gap = (low - reached) * size;
            if gap > GAP || gap.is_nan() {
                let t = (low + reached) / 2.;
                found.push([a[0] + t * step[0], a[1] + t * step[1]]);
            }
            reached = reached.max(high);
        }
    }
    found
}

/// Even-odd test against an implicitly closed ring.
pub(super) fn inside(ring: &[Point], query: Point) -> bool {
    let mut found = false;
    let mut previous = ring[ring.len() - 1];
    for &point in ring {
        if (point[1] > query[1]) != (previous[1] > query[1])
            && query[0]
                < (previous[0] - point[0]) * (query[1] - point[1]) / (previous[1] - point[1])
                    + point[0]
        {
            found = !found;
        }
        previous = point;
    }
    found
}

/// [`inside`] for many points: each polygon edge visits only the points at its own height.
fn members(ring: &[Point], points: &[Point]) -> Vec<bool> {
    let mut order: Vec<usize> = (0..points.len()).collect();
    order.sort_by(|a, b| points[*a][1].total_cmp(&points[*b][1]));
    let mut found = vec![false; points.len()];
    let mut previous = ring[ring.len() - 1];
    for &point in ring {
        let (low, high) = (point[1].min(previous[1]), point[1].max(previous[1]));
        let first = order.partition_point(|at| points[*at][1] < low);
        for &at in order[first..]
            .iter()
            .take_while(|at| points[**at][1] < high)
        {
            let [x, y] = points[at];
            if x < (previous[0] - point[0]) * (y - point[1]) / (previous[1] - point[1]) + point[0] {
                found[at] = !found[at];
            }
        }
        previous = point;
    }
    found
}

fn signed_area(ring: &[Point]) -> f64 {
    let origin = ring[0];
    let mut twice = 0.;
    let mut previous = ring[ring.len() - 1];
    for &point in ring {
        twice += (previous[0] - origin[0]) * (point[1] - origin[1])
            - (point[0] - origin[0]) * (previous[1] - origin[1]);
        previous = point;
    }
    twice / 2.
}

/// Compare authored points with compiled ones.
pub(super) fn same_line(what: &str, text: &[Point], compiled: &[Point]) -> R<()> {
    if text.len() != compiled.len() {
        return refuse(format!(
            "{what} has {} points in the geometry text and {} in the compiled geometry",
            text.len(),
            compiled.len()
        ));
    }
    match text
        .iter()
        .zip(compiled)
        .position(|(a, b)| distance(*a, *b).is_nan() || distance(*a, *b) > SAME_POINT)
    {
        None => Ok(()),
        Some(at) => refuse(format!(
            "{what} point {} differs between the geometry text and the compiled geometry",
            at + 1
        )),
    }
}

/// The authored and compiled spelling of one binary32 setting.
fn same_number(what: &str, text: f64, compiled: f64) -> R<()> {
    if f64::from(text as f32) == compiled || text == compiled {
        Ok(())
    } else {
        refuse(format!(
            "{what} is {text} in the geometry text and {compiled} in the compiled geometry"
        ))
    }
}

pub(super) struct Mesh {
    /// Real cells. Ghost cells follow them.
    pub(super) cells: usize,
    pub(super) face_cells: Vec<[usize; 2]>,
    pub(super) face_points: Vec<[usize; 2]>,
    pub(super) points: Vec<Point>,
    /// Faces on the area perimeter, in ghost-cell order.
    pub(super) perimeter: Vec<usize>,
    face_info: Vec<(usize, usize)>,
    face_vertices: Vec<Point>,
    cell_info: Vec<(usize, usize)>,
    cell_faces: Vec<(usize, i32)>,
}

impl Mesh {
    /// The face as a polyline in stored direction.
    pub(super) fn face(&self, face: usize) -> Vec<Point> {
        let [a, b] = self.face_points[face];
        let (start, count) = self.face_info[face];
        let mut line = Vec::with_capacity(count + 2);
        line.push(self.points[a]);
        line.extend_from_slice(&self.face_vertices[start..start + count]);
        line.push(self.points[b]);
        line
    }

    /// Faces of a cell with their orientation.
    pub(super) fn sides(&self, cell: usize) -> &[(usize, i32)] {
        let (start, count) = self.cell_info[cell];
        &self.cell_faces[start..start + count]
    }

    /// The closed outline of a real cell, without repeating the first point.
    pub(super) fn outline(&self, cell: usize) -> Vec<Point> {
        let mut ring = Vec::new();
        for &(face, orientation) in self.sides(cell) {
            let mut line = self.face(face);
            if orientation < 0 {
                line.reverse();
            }
            line.pop();
            ring.extend(line);
        }
        ring
    }
}

/// `start, count` rows that partition a value table in order.
fn spans(compiled: &Compiled, info: &str, values: &str) -> R<Vec<(usize, usize)>> {
    let info = compiled.path(info);
    let total = compiled.rows(&compiled.path(values));
    let mut next = 0;
    let mut out = Vec::new();
    for (row, &[start, count]) in compiled.i32s(&info)?.as_chunks::<2>().0.iter().enumerate() {
        let count = usize::try_from(count).unwrap_or(usize::MAX);
        if count == 0 {
            out.push((0, 0));
            continue;
        }
        if usize::try_from(start) != Ok(next) || count > total - next {
            return refuse(format!("compiled table {info} row {row} is not contiguous"));
        }
        out.push((next, count));
        next += count;
    }
    if next == total {
        Ok(out)
    } else {
        refuse(format!(
            "compiled table {info} covers {next} of {total} rows"
        ))
    }
}

fn indexes(compiled: &Compiled, name: &str, limit: usize) -> R<Vec<usize>> {
    let name = compiled.path(name);
    compiled
        .i32s(&name)?
        .into_iter()
        .map(|value| match usize::try_from(value) {
            Ok(index) if index < limit => Ok(index),
            _ => refuse(format!(
                "compiled table {name} holds the invalid index {value}"
            )),
        })
        .collect()
}

pub(super) fn verify(compiled: &Compiled, text: &Geometry) -> R<Mesh> {
    settings(compiled, text)?;
    let area = &text.area;
    let cells = area.points.len();
    let shared = |name: &str| format!("{AREAS}/{name}");
    let outline = area.perimeter.as_slice();

    same_line(
        "the cell points",
        &area.points,
        &compiled.points(&shared("Cell Points"))?,
    )?;
    let centers = compiled.points(&compiled.path("Cells Center Coordinate"))?;
    same_line(
        "the cell centers",
        &area.points,
        centers.get(..cells).unwrap_or(&centers),
    )?;
    same_line(
        "the 2D flow area perimeter",
        outline,
        &compiled.points(&compiled.path("Perimeter"))?,
    )?;
    // HEC-RAS stores the polygon in the opposite direction.
    let mut polygon = compiled.points(&shared("Polygon Points"))?;
    // The ring is closed, so the second point tells the direction.
    if polygon
        .get(1)
        .is_some_and(|p| distance(*p, outline[1]) > SAME_POINT)
    {
        polygon.reverse();
    }
    same_line("the 2D flow area polygon", outline, &polygon)?;
    let counts = |name: &str, wanted: &[i32]| -> R<()> {
        if compiled.i32s(&shared(name))? == wanted {
            Ok(())
        } else {
            refuse(format!("compiled table {} is inconsistent", shared(name)))
        }
    };
    counts("Cell Info", &[0, cells as i32])?;
    counts("Polygon Info", &[0, outline.len() as i32, 0, 1])?;
    counts("Polygon Parts", &[0, outline.len() as i32])?;

    let total = centers.len();
    let faces = compiled.rows(&compiled.path("Faces Cell Indexes"));
    let points = compiled.points(&compiled.path("FacePoints Coordinate"))?;
    let pairs = |name: &str, limit: usize| -> R<Vec<[usize; 2]>> {
        Ok(indexes(compiled, name, limit)?.as_chunks::<2>().0.to_vec())
    };
    let mut mesh = Mesh {
        cells,
        face_cells: pairs("Faces Cell Indexes", total)?,
        face_points: pairs("Faces FacePoint Indexes", points.len())?,
        points,
        perimeter: Vec::new(),
        face_info: spans(compiled, "Faces Perimeter Info", "Faces Perimeter Values")?,
        face_vertices: compiled.points(&compiled.path("Faces Perimeter Values"))?,
        cell_info: spans(
            compiled,
            "Cells Face and Orientation Info",
            "Cells Face and Orientation Values",
        )?,
        cell_faces: compiled
            .i32s(&compiled.path("Cells Face and Orientation Values"))?
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&[face, orientation]| match usize::try_from(face) {
                Ok(index) if index < faces && matches!(orientation, -1 | 1) => {
                    Ok((index, orientation))
                }
                _ => refuse("compiled table Cells Face and Orientation Values is invalid"),
            })
            .collect::<R<_>>()?,
    };
    topology(compiled, &mut mesh, total)?;
    shapes(compiled, &mesh, text, &centers)?;
    hydraulic_tables(compiled, &mesh)?;
    roughness(compiled, &mesh, text, &centers)?;
    Ok(mesh)
}

/// The area settings appear in the text, in the area table and on the area group.
fn settings(compiled: &Compiled, text: &Geometry) -> R<()> {
    const COLUMNS: [&str; 7] = [
        "Cell Vol Tol",
        "Cell Min Area Fraction",
        "Face Profile Tol",
        "Face Area Tol",
        "Face Conv Ratio",
        "Laminar Depth",
        "Min Face Length Ratio",
    ];
    const ATTRIBUTES: [&str; 7] = [
        "Cell Volume Tolerance",
        "Cell Minimum Area Fraction",
        "Face Profile Tolerance",
        "Face Area Elevation Tolerance",
        "Face Area Conveyance Ratio",
        "Laminar Depth",
        "Min Face Length Ratio",
    ];
    let area = &text.area;
    let root = format!("{AREAS}/{}", area.name);
    let table = compiled.table(&format!("{AREAS}/Attributes"))?;
    if table.text(0, "Name")? != area.name {
        return refuse(format!(
            "the compiled 2D flow area {:?} is not {:?} of the geometry text",
            table.text(0, "Name")?,
            area.name
        ));
    }
    // The text has no record for these switches or turns them off.
    for column in ["Locked", "Multiple Face Mann n", "Composite LC"] {
        let mut on = table.number(0, column)? != 0.;
        if column != "Locked" {
            on |= compiled.numbers(&root, column)? != [0.];
        }
        if on {
            return refuse(format!(
                "the compiled 2D flow area has {column} on; the geometry text does not"
            ));
        }
    }
    let attribute =
        |name: &str| -> R<f64> { Ok(*compiled.numbers(&root, name)?.first().unwrap_or(&f64::NAN)) };
    let mannings = "the default Manning's n";
    same_number(mannings, area.mannings, table.number(0, "Mann")?)?;
    same_number(mannings, area.mannings, attribute("Manning's n")?)?;
    for (index, key) in super::geometry_text::TABLE_SETTINGS.iter().enumerate() {
        let value = area.settings[index];
        let key = match index {
            6 if area.default_ratio => "2D Face Min Length Ratio (no record, so the default)",
            _ => key,
        };
        same_number(key, value, table.number(0, COLUMNS[index])?)?;
        same_number(key, value, attribute(ATTRIBUTES[index])?)?;
    }
    for (value, column) in
        area.generation
            .iter()
            .zip(["Shift dx", "Shift dy", "Spacing dx", "Spacing dy"])
    {
        let found = table.number(0, column)?;
        match value {
            Some(value) => same_number(column, *value, found)?,
            None if found.is_nan() => {}
            None => {
                return refuse(format!(
                    "{column} is blank in the geometry text and {found} in the compiled geometry"
                ));
            }
        }
    }
    if table.index(0, "Cell Count")? as usize != area.points.len() {
        return refuse("the compiled cell count differs from the geometry text");
    }
    dates(
        compiled.release,
        area.stamp,
        &compiled.label(&root, "Data Date")?,
    )?;
    let [made, computed] = [
        compiled.label(&root, "Data Date")?,
        compiled.label(&root, "Property Tables Last Computed")?,
    ];
    let date = super::geometry_text::mesh_date;
    if date(&computed).is_none() || date(&computed) < date(&made) {
        return refuse(format!(
            "the compiled mesh has Data Date {made:?}, but its property tables were last computed \
             at {computed:?}; recompute the geometry"
        ));
    }
    let extents = compiled.numbers("/Geometry", "Extents")?;
    if extents.len() != 4
        || extents
            .iter()
            .zip(text.extents)
            .any(|(a, b)| a.is_nan() || (a - b).abs() > 1.0)
    {
        return refuse("the compiled geometry extents differ from Viewing Rectangle=");
    }
    Ok(())
}

/// The compiled mesh is not older than the authored one.
///
/// HEC-RAS 6.6 and fast-preprocess copy the date of the text. HEC-RAS 7.0.2 writes the time of
/// its own refresh, so there only a compiled date before the authored date proves a stale mesh.
fn dates(release: Release, authored: NaiveDateTime, compiled: &str) -> R<()> {
    let known = super::geometry_text::mesh_date(compiled);
    let current = known.is_some_and(|date| match release {
        Release::V702 => date >= authored,
        Release::V66 => date == authored,
    });
    if current {
        return Ok(());
    }
    refuse(format!(
        "the compiled mesh has Data Date {compiled:?}, but the geometry text was last changed at \
         {}; recompute the geometry",
        authored.format("%d%b%Y %H:%M:%S")
    ))
}

fn topology(compiled: &Compiled, mesh: &mut Mesh, total: usize) -> R<()> {
    let cells = mesh.cells;
    // One ghost cell per perimeter face, always in the second column.
    let mut ghosts = vec![usize::MAX; total - cells];
    for (face, &[first, second]) in mesh.face_cells.iter().enumerate() {
        if first >= cells || first == second {
            return refuse(format!("compiled face {face} does not join two cells"));
        }
        if second >= cells && std::mem::replace(&mut ghosts[second - cells], face) != usize::MAX {
            return refuse(format!(
                "compiled ghost cell {second} has more than one face"
            ));
        }
    }
    if ghosts.contains(&usize::MAX) {
        return refuse("a compiled ghost cell has no face");
    }
    mesh.perimeter = ghosts;

    // Every face is listed once by each of its cells, with the matching orientation.
    if mesh.cell_info.len() != total || mesh.cell_faces.len() != 2 * mesh.face_cells.len() {
        return refuse("compiled cells do not list every face exactly twice");
    }
    let mut listed = BTreeSet::new();
    for (cell, &(start, count)) in mesh.cell_info.iter().enumerate() {
        if count < 3 && cell < cells {
            return refuse(format!("compiled cell {cell} has fewer than three faces"));
        }
        for &(face, orientation) in &mesh.cell_faces[start..start + count] {
            let side = usize::from(orientation < 0);
            if mesh.face_cells[face][side] != cell || !listed.insert((face, side)) {
                return refuse(format!("compiled cell {cell} does not own face {face}"));
            }
        }
    }

    // Cell corners.
    let path = compiled.path("Cells FacePoint Indexes");
    let corners = compiled.i32s(&path)?;
    let width = corners.len() / total;
    if width < 3 || corners.len() != width * total {
        return refuse(format!(
            "compiled table {path} has no room for cell corners"
        ));
    }
    for (cell, row) in corners.chunks_exact(width).enumerate() {
        let (start, count) = mesh.cell_info[cell];
        let wanted: BTreeSet<usize> = mesh.cell_faces[start..start + count]
            .iter()
            .flat_map(|(face, _)| mesh.face_points[*face])
            .collect();
        let used = row.iter().position(|v| *v < 0).unwrap_or(row.len());
        let found: BTreeSet<usize> = row[..used].iter().map(|v| *v as usize).collect();
        if found != wanted || found.len() != used || row[used..].iter().any(|v| *v != -1) {
            return refuse(format!(
                "compiled cell {cell} has inconsistent corners in {path}"
            ));
        }
    }

    // Face points: their faces, their cells and the perimeter flag.
    let mut faces_at = vec![BTreeMap::new(); mesh.points.len()];
    let mut cells_at = vec![BTreeSet::new(); mesh.points.len()];
    let mut on_perimeter = vec![0; mesh.points.len()];
    for (face, &[a, b]) in mesh.face_points.iter().enumerate() {
        if a == b {
            return refuse(format!("compiled face {face} has one end point"));
        }
        for (point, orientation) in [(a, -1), (b, 1)] {
            faces_at[point].insert(face as i32, orientation);
            cells_at[point].extend(mesh.face_cells[face].map(|cell| cell as i32));
            if mesh.face_cells[face][1] >= cells {
                on_perimeter[point] = -1;
            }
        }
    }
    let (faces, values) = (
        spans(
            compiled,
            "FacePoints Face and Orientation Info",
            "FacePoints Face and Orientation Values",
        )?,
        compiled.i32s(&compiled.path("FacePoints Face and Orientation Values"))?,
    );
    let values = values.as_chunks::<2>().0;
    let (owners, owner_values) = (
        spans(
            compiled,
            "FacePoints Cell Info",
            "FacePoints Cell Index Values",
        )?,
        compiled.i32s(&compiled.path("FacePoints Cell Index Values"))?,
    );
    let flags = compiled.i32s(&compiled.path("FacePoints Is Perimeter"))?;
    for point in 0..mesh.points.len() {
        let (start, count) = faces[point];
        let found: BTreeMap<i32, i32> = values[start..start + count]
            .iter()
            .map(|&[face, orientation]| (face, orientation))
            .collect();
        let (start, owned) = owners[point];
        let cells: BTreeSet<i32> = owner_values[start..start + owned].iter().copied().collect();
        if found != faces_at[point]
            || found.len() != count
            || cells != cells_at[point]
            || cells.len() != owned
            || flags[point] != on_perimeter[point]
        {
            return refuse(format!("compiled face point {point} is inconsistent"));
        }
    }
    Ok(())
}

fn shapes(compiled: &Compiled, mesh: &Mesh, text: &Geometry, centers: &[Point]) -> R<()> {
    let normals = compiled.f32s(&compiled.path("Faces NormalUnitVector and Length"))?;
    for (face, &[nx, ny, stored]) in normals.as_chunks::<3>().0.iter().enumerate() {
        let [a, b] = mesh.face_points[face].map(|point| mesh.points[point]);
        let chord = distance(a, b);
        // Each comparison stands alone: `f64::max` would hide a NaN component.
        let supported = (f64::from(stored) - chord).abs() <= 1.0e-3 + 1.0e-6 * chord
            && (f64::from(nx) - (b[1] - a[1]) / chord).abs() <= 1.0e-4
            && (f64::from(ny) + (b[0] - a[0]) / chord).abs() <= 1.0e-4;
        if !supported {
            return refuse(format!(
                "compiled face {face} has a normal or length that is not its geometry"
            ));
        }
    }
    let ring = &text.area.perimeter;
    let mut closed = ring.clone();
    closed.push(ring[0]);
    for &face in &mesh.perimeter {
        for point in mesh.face(face) {
            if project(&closed, point).2 > 0.05 {
                return refuse(format!(
                    "compiled perimeter face {face} leaves the authored perimeter"
                ));
            }
        }
    }
    let areas = compiled.f32s(&compiled.path("Cells Surface Area"))?;
    let mut covered = 0.;
    for (cell, &stored) in areas.iter().take(mesh.cells).enumerate() {
        let list = mesh.sides(cell);
        let count = list.len();
        let ends = |(face, orientation): (usize, i32)| {
            let [a, b] = mesh.face_points[face];
            if orientation > 0 { (a, b) } else { (b, a) }
        };
        if (0..count).any(|at| ends(list[at]).1 != ends(list[(at + 1) % count]).0) {
            return refuse(format!(
                "compiled cell {cell} is not a closed ring of faces"
            ));
        }
        let ring = mesh.outline(cell);
        let area = signed_area(&ring).abs();
        if (f64::from(stored) - area).abs().is_nan()
            || (f64::from(stored) - area).abs() > 0.05 + 1.0e-5 * area
        {
            return refuse(format!(
                "compiled cell {cell} has surface area {stored}, its outline covers {area}"
            ));
        }
        covered += area;
        if !inside(&ring, centers[cell]) {
            let mut closed = ring.clone();
            closed.push(ring[0]);
            // Native meshes hold a few centers just outside a concave cell.
            if project(&closed, centers[cell]).2 > 0.25 * area.sqrt() {
                return refuse(format!(
                    "compiled cell {cell} does not hold its cell center"
                ));
            }
        }
    }
    let whole = signed_area(ring).abs();
    if (covered - whole).abs() > 1.0 + 1.0e-5 * whole {
        return refuse(format!(
            "the compiled cells cover {covered}, the authored perimeter covers {whole}"
        ));
    }
    Ok(())
}

/// Rows of one element table: enough of them, rising from nothing at `bottom` to more than nothing
/// in every higher row, with finite values.
fn rising(what: &str, rows: &[&[f32]], bottom: f32, least: usize) -> R<()> {
    let finite = rows.iter().all(|row| row.iter().all(|v| v.is_finite()));
    let ordered = rows
        .windows(2)
        .all(|pair| pair[0][0] < pair[1][0] && pair[0][1] <= pair[1][1] && pair[1][1] > 0.);
    if rows.len() >= least && finite && ordered && rows[0][..2] == [bottom, 0.] {
        Ok(())
    } else {
        refuse(format!("compiled {what} is missing or inconsistent"))
    }
}

fn hydraulic_tables(compiled: &Compiled, mesh: &Mesh) -> R<()> {
    let bottoms = compiled.f32s(&compiled.path("Cells Minimum Elevation"))?;
    let areas = compiled.f32s(&compiled.path("Cells Surface Area"))?;
    let volumes = compiled.f32s(&compiled.path("Cells Volume Elevation Values"))?;
    let info = spans(
        compiled,
        "Cells Volume Elevation Info",
        "Cells Volume Elevation Values",
    )?;
    for (cell, &(start, count)) in info.iter().enumerate() {
        if cell >= mesh.cells {
            if count != 0 {
                return refuse(format!("compiled ghost cell {cell} has a volume table"));
            }
            continue;
        }
        let rows: Vec<&[f32]> = volumes[2 * start..2 * (start + count)]
            .chunks_exact(2)
            .collect();
        rising(
            &format!("volume table of cell {cell}"),
            &rows,
            bottoms[cell],
            2,
        )?;
        // Water in a cell covers at most the cell.
        let excess = rows.windows(2).any(|pair| {
            let [low, high] = [pair[0], pair[1]].map(|row| [row[0], row[1]].map(f64::from));
            let most = (high[0] - low[0]) * f64::from(areas[cell]);
            high[1] - low[1] > most * 1.001 + 1.0e-6 * high[1]
        });
        if excess {
            return refuse(format!(
                "compiled volume table of cell {cell} grows faster than its surface area allows"
            ));
        }
    }

    let cell_bottoms = bottoms;
    let bottoms = compiled.f32s(&compiled.path("Faces Minimum Elevation"))?;
    for (face, sides) in mesh.face_cells.iter().enumerate() {
        if let Some(cell) =
            (sides.iter()).find(|c| **c < mesh.cells && cell_bottoms[**c] > bottoms[face])
        {
            return refuse(format!(
                "compiled face {face} is lower than the minimum elevation of its cell {cell}"
            ));
        }
    }
    let values = compiled.f32s(&compiled.path("Faces Area Elevation Values"))?;
    let info = spans(
        compiled,
        "Faces Area Elevation Info",
        "Faces Area Elevation Values",
    )?;
    for (face, &(start, count)) in info.iter().enumerate() {
        let rows: Vec<&[f32]> = values[4 * start..4 * (start + count)]
            .chunks_exact(4)
            .collect();
        let what = format!("area table of face {face}");
        rising(&what, &rows, bottoms[face], 2)?;
        let shrinks = rows.windows(2).any(|pair| pair[1][2] < pair[0][2]);
        if shrinks || rows.iter().any(|row| row[2] < 0. || row[3] <= 0.) {
            return refuse(format!("compiled {what} is missing or inconsistent"));
        }
        // No row holds more than a rectangle over the whole face. The step between two rows can:
        // native tables are thinned, and some of their steps gain over 20 times that much.
        let span = length(&mesh.face(face));
        let excess = rows.iter().any(|row| {
            let depth = f64::from(row[0]) - f64::from(bottoms[face]);
            f64::from(row[1]) > span * (1.001 * depth + 1.0e-3)
        });
        if excess {
            return refuse(format!(
                "compiled {what} holds more than its length and depth allow"
            ));
        }
    }

    if compiled.release == Release::V702 {
        let values = compiled.f32s(&compiled.path("Faces Profile Values"))?;
        let elevations = compiled.f32s(&compiled.path("FacePoints Elevation"))?;
        let info = spans(compiled, "Faces Profile Info", "Faces Profile Values")?;
        for (face, &(start, count)) in info.iter().enumerate() {
            let rows = values[2 * start..2 * (start + count)].as_chunks::<2>().0;
            let lowest = rows.iter().fold(f32::INFINITY, |low, row| low.min(row[1]));
            let span = length(&mesh.face(face));
            let supported = count >= 2
                && rows.iter().flatten().all(|v| v.is_finite())
                && rows[0][0] == 0.
                && rows.windows(2).all(|pair| pair[0][0] <= pair[1][0])
                && (f64::from(rows[count - 1][0]) - span).abs() <= 0.01 + 1.0e-5 * span
                && lowest == bottoms[face];
            if !supported {
                return refuse(format!(
                    "compiled profile of face {face} is missing or inconsistent"
                ));
            }
            for (point, row) in mesh.face_points[face].into_iter().zip([0, count - 1]) {
                if elevations[point] != rows[row][1] {
                    return refuse(format!(
                        "compiled face point {point} has elevation {}, the profile of face {face} \
                         has {}",
                        elevations[point], rows[row][1]
                    ));
                }
            }
        }
    }
    Ok(())
}

fn region_indexes(table: &Table, column: &str, limit: usize) -> R<BTreeSet<usize>> {
    let mut found = BTreeSet::new();
    for row in 0..table.len() {
        let index = usize::try_from(table.index(row, column)?).unwrap_or(usize::MAX);
        if table.index(row, "Region ID")? != 0 || index >= limit || !found.insert(index) {
            return refuse(format!(
                "the compiled calibration region has an invalid {column}"
            ));
        }
    }
    Ok(found)
}

/// Roughness of the real cells.
///
/// Inside a calibration region the value must come from the region's own table. Outside, the
/// value comes from a land cover raster that this route does not read, so it is only required to
/// be a positive number; without a land cover layer it must be the area default.
fn roughness(compiled: &Compiled, mesh: &Mesh, text: &Geometry, centers: &[Point]) -> R<()> {
    let values = compiled.f32s(&compiled.path("Cells Center Manning's n"))?;
    if values.iter().any(|n| !(n.is_finite() && *n > 0.)) {
        return refuse("compiled table Cells Center Manning's n holds an invalid value");
    }
    let default = text.area.mannings as f32;
    let covered = compiled.label("/Geometry", "Land Cover Filename").is_ok();
    let cells = match &text.regions {
        Some(regions) => members(&regions.polygon, &centers[..mesh.cells]),
        None => vec![false; mesh.cells],
    };
    // Without a land cover layer the default is the only roughness outside a region.
    if !covered && (cells.iter().zip(&values)).any(|(member, n)| !member && *n != default) {
        return refuse("compiled cell roughness differs from the default Manning's n");
    }
    let Some(regions) = &text.regions else {
        return Ok(());
    };
    calibration(compiled, mesh, regions, &cells, &values, default)
}

fn calibration(
    compiled: &Compiled,
    mesh: &Mesh,
    regions: &Regions,
    members: &[bool],
    values: &[f32],
    default: f32,
) -> R<()> {
    let get = |name: &str| compiled.table(&format!("{REGIONS}/{name}"));
    let attributes = get("Attributes")?;
    if attributes.text(0, "Name")? != regions.name
        || attributes.text(0, "2D Area Name")? != compiled.area
    {
        return refuse("the compiled calibration region differs from the geometry text");
    }
    let table = get("Calibration Table")?;
    let column = table.field_name(2).to_owned();
    let mut classes = BTreeSet::new();
    let mut allowed = Vec::new();
    for row in 0..table.len() {
        let class = table.text(row, "Land Cover Name")?;
        let compiled_n = table.number(row, &column)?;
        let authored = regions.table.iter().find(|(name, _)| name == class);
        match authored {
            Some((_, n)) => same_number(&format!("the Manning's n of {class:?}"), *n, compiled_n)?,
            // A class the text does not override keeps its base value.
            None if compiled_n.is_nan() => {}
            None => {
                return refuse(format!(
                    "the compiled calibration table overrides {class:?}; the geometry text does not"
                ));
            }
        }
        classes.insert(class.to_owned());
        // A class takes its calibrated value, else its base value, else the area default.
        let base = table.number(row, "Base Manning's n Value")?;
        allowed.push(match (compiled_n.is_nan(), base.is_nan()) {
            (false, _) => compiled_n as f32,
            (true, false) => base as f32,
            (true, true) => default,
        });
    }
    if let Some((class, _)) = regions
        .table
        .iter()
        .find(|(name, _)| !classes.contains(name))
    {
        return refuse(format!(
            "the calibration class {class:?} is not in the compiled geometry"
        ));
    }
    let polygon = compiled.points(&format!("{REGIONS}/Polygon Points"))?;
    same_line("the calibration region polygon", &regions.polygon, &polygon)?;
    let points = polygon.len() as i32;
    if compiled.i32s(&format!("{REGIONS}/Polygon Info"))? != [0, points, 0, 1]
        || compiled.i32s(&format!("{REGIONS}/Polygon Parts"))? != [0, points]
    {
        return refuse("the compiled calibration region polygon is inconsistent");
    }
    let cells = region_indexes(&get("Internal Cells")?, "Cell Index", mesh.cells)?;
    // Membership follows from the authored polygon: a cell by its center, a face by its cells.
    if let Some(cell) = (0..mesh.cells).find(|cell| members[*cell] != cells.contains(cell)) {
        return refuse(format!(
            "compiled cell {cell} is {} the calibration region, its center is {} the authored \
             polygon",
            if members[cell] { "not in" } else { "in" },
            if members[cell] { "inside" } else { "outside" },
        ));
    }
    if let Some(cell) = cells.iter().find(|cell| !allowed.contains(&values[**cell])) {
        return refuse(format!(
            "compiled cell {cell} has Manning's n {}, which is not in its calibration table",
            values[*cell]
        ));
    }
    let faces = mesh.face_cells.len();
    let inner = region_indexes(&get("Internal Faces")?, "Face Index", faces)?;
    let outer = region_indexes(&get("External Faces")?, "Face Index", faces)?;
    let wrong = mesh.face_cells.iter().enumerate().find(|(face, sides)| {
        let held = sides.iter().filter(|cell| cells.contains(cell)).count();
        inner.contains(face) != (held == 2) || outer.contains(face) != (held == 1)
    });
    if let Some((face, _)) = wrong {
        return refuse(format!(
            "compiled face {face} is on the wrong side of the calibration region outline"
        ));
    }
    if cells.is_empty() {
        return refuse("the calibration region holds no cell");
    }
    Ok(())
}
