//! Rebuild external-boundary fractions from refreshed perimeter geometry.

use crate::{
    R,
    geometry_source::{compound, trim_field},
    invalid,
};
use hdf5_reader::{Dataset, H5Type, Hdf5File};
use std::collections::{BTreeMap, BTreeSet};

const LINES: &str = "/Geometry/Boundary Condition Lines";

pub(crate) struct Binding {
    pub(crate) faces: Vec<i32>,
    pub(crate) points: Vec<i32>,
    pub(crate) fractions: Vec<f32>,
}

fn matrix<T: H5Type + Copy, const WIDTH: usize>(dataset: Dataset) -> R<Vec<[T; WIDTH]>> {
    if !matches!(dataset.shape(), [_, columns] if *columns == WIDTH as u64) {
        return Err(invalid("unexpected mesh table dimensions").into());
    }
    let array = dataset.read_array::<T>()?;
    let (rows, trailing) = array
        .as_slice()
        .ok_or_else(|| invalid("noncontiguous mesh table"))?
        .as_chunks::<WIDTH>();
    if !trailing.is_empty() {
        return Err(invalid("incomplete mesh table row").into());
    }
    Ok(rows.to_vec())
}

struct Mesh {
    coordinates: Vec<[f64; 2]>,
    face_points: Vec<[i32; 2]>,
    perimeter_info: Vec<[i32; 2]>,
    perimeter_values: Vec<[f64; 2]>,
}

impl Mesh {
    fn read(file: &Hdf5File, area: &str) -> R<Self> {
        let get = |name| file.dataset(&format!("/Geometry/2D Flow Areas/{area}/{name}"));
        let mesh = Self {
            coordinates: matrix(get("FacePoints Coordinate")?)?,
            face_points: matrix(get("Faces FacePoint Indexes")?)?,
            perimeter_info: matrix(get("Faces Perimeter Info")?)?,
            perimeter_values: matrix(get("Faces Perimeter Values")?)?,
        };
        if mesh.face_points.len() != mesh.perimeter_info.len() {
            return Err(invalid("inconsistent mesh face and perimeter tables").into());
        }
        Ok(mesh)
    }

    fn validate_face(&self, face: [i32; 3]) -> R<bool> {
        let [id, start, end] = face;
        let points = self
            .face_points
            .get(usize::try_from(id)?)
            .ok_or_else(|| invalid("external face index out of range"))?;
        if start == end
            || usize::try_from(start)? >= self.coordinates.len()
            || usize::try_from(end)? >= self.coordinates.len()
        {
            return Err(invalid("invalid external face endpoints").into());
        }
        match *points {
            pair if pair == [start, end] => Ok(false),
            pair if pair == [end, start] => Ok(true),
            _ => Err(invalid("external face endpoints disagree with mesh").into()),
        }
    }

    /// The face as a polyline from `face[1]` to `face[2]`, through its perimeter vertices.
    fn chain(&self, face: [i32; 3]) -> R<Vec<[f64; 2]>> {
        let reverse = self.validate_face(face)?;
        let [id, start, end] = face;
        let [offset, count] = self.perimeter_info[id as usize];
        let start = self.coordinates[start as usize];
        let end = self.coordinates[end as usize];
        let mut chain = vec![start];
        if count != 0 {
            let offset = usize::try_from(offset)?;
            let limit = offset
                .checked_add(usize::try_from(count)?)
                .ok_or_else(|| invalid("face perimeter offset overflow"))?;
            let interior = self
                .perimeter_values
                .get(offset..limit)
                .ok_or_else(|| invalid("face perimeter offset out of range"))?;
            if reverse {
                chain.extend(interior.iter().rev().copied());
            } else {
                chain.extend(interior);
            }
        }
        chain.push(end);
        Ok(chain)
    }

    /// Fraction of the face length at the point nearest `query`, and the squared distance.
    fn project(&self, face: [i32; 3], query: [f64; 2]) -> R<(f64, f64)> {
        let chain = self.chain(face)?;
        let mut length = 0.;
        let mut nearest = f64::INFINITY;
        let mut station = 0.;
        for pair in chain.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let [dx, dy] = [b[0] - a[0], b[1] - a[1]];
            let squared = dx * dx + dy * dy;
            if !squared.is_finite() {
                return Err(invalid("nonfinite exterior perimeter segment").into());
            }
            if squared == 0. {
                continue;
            }
            let segment = squared.sqrt();
            let t = (((query[0] - a[0]) * dx + (query[1] - a[1]) * dy) / squared).clamp(0., 1.);
            let [ex, ey] = [a[0] + t * dx - query[0], a[1] + t * dy - query[1]];
            let distance = ex * ex + ey * ey;
            if distance < nearest {
                nearest = distance;
                station = length + t * segment;
            }
            length += segment;
        }
        if !nearest.is_finite() || !length.is_finite() || length == 0. {
            return Err(invalid("invalid boundary projection onto exterior perimeter").into());
        }
        Ok((station / length, nearest))
    }

    fn ratio(&self, face: [i32; 3], query: [f64; 2]) -> R<f64> {
        Ok(self.project(face, query)?.0)
    }

    fn length(&self, face: [i32; 3]) -> R<f64> {
        Ok(self
            .chain(face)?
            .windows(2)
            .map(|pair| (pair[1][0] - pair[0][0]).hypot(pair[1][1] - pair[0][1]))
            .sum())
    }
}

/// The perimeter faces an external boundary line covers when the geometry stores none.
///
/// Observed in the 7.0.2 capture: the geometry file lists no external faces for a boundary
/// line that spans most of the mesh perimeter, while the event handoff binds the line to the
/// perimeter chain between the faces nearest its two end points, in the direction whose
/// length matches the line. This reproduces that chain and refuses anything ambiguous:
/// the perimeter must be a closed ring of ghost-cell faces, each end point must have one
/// clearly nearest face, and exactly one walking direction may match the line length.
fn derive_chain(file: &Hdf5File, area: &str, mesh: &Mesh, line: &[[f64; 2]]) -> R<Vec<[i32; 3]>> {
    let area_path = format!("/Geometry/2D Flow Areas/{area}");
    let cells = matrix::<i32, 2>(file.dataset(&format!("{area_path}/Faces Cell Indexes"))?)?;
    let rows = |name: &str| -> R<u64> {
        match file.dataset(name)?.shape() {
            [rows, _] => Ok(*rows),
            _ => Err(invalid("unexpected mesh table dimensions").into()),
        }
    };
    // One area: the shared cell-point table holds that area's real cells.
    let real = rows("/Geometry/2D Flow Areas/Cell Points")?;
    let total = rows(&format!("{area_path}/Cells Center Coordinate"))?;
    let real = i32::try_from(real)?;
    let ghosts = usize::try_from(total)?
        .checked_sub(usize::try_from(real)?)
        .ok_or_else(|| invalid("inconsistent mesh cell counts"))?;
    if cells.len() != mesh.face_points.len() {
        return Err(invalid("inconsistent mesh face and cell tables").into());
    }
    let perimeter: Vec<usize> = (0..cells.len())
        .filter(|&face| cells[face].iter().any(|&cell| cell >= real))
        .collect();
    if perimeter.len() != ghosts || perimeter.is_empty() {
        return Err(invalid("perimeter faces disagree with the mesh ghost cells").into());
    }
    let mut at_point: BTreeMap<i32, Vec<usize>> = BTreeMap::new();
    for &face in &perimeter {
        for point in mesh.face_points[face] {
            at_point.entry(point).or_default().push(face);
        }
    }
    if at_point.values().any(|faces| faces.len() != 2) {
        return Err(invalid("the mesh perimeter is not a closed ring of faces").into());
    }

    let face_row = |face: usize| -> [i32; 3] {
        let [a, b] = mesh.face_points[face];
        [face as i32, a, b]
    };
    let nearest = |query: [f64; 2]| -> R<usize> {
        let mut best = (f64::INFINITY, usize::MAX);
        let mut second = f64::INFINITY;
        for &face in &perimeter {
            let (_, distance) = mesh.project(face_row(face), query)?;
            if distance < best.0 {
                second = best.0;
                best = (distance, face);
            } else if distance < second {
                second = distance;
            }
        }
        // The nearest face of a point on a shared vertex is not defined.
        if second - best.0 <= 1.0e-9 * best.0.max(1.0) {
            return Err(invalid("boundary end point has no unique nearest perimeter face").into());
        }
        Ok(best.1)
    };
    let first = nearest(line[0])?;
    let last = nearest(line[line.len() - 1])?;
    if first == last {
        return Err(invalid("boundary line starts and ends on one perimeter face").into());
    }

    let walk = |via: i32| -> R<Vec<[i32; 3]>> {
        let [a, b] = mesh.face_points[first];
        let mut chain = vec![[first as i32, if a == via { b } else { a }, via]];
        let (mut face, mut point) = (first, via);
        while face != last {
            if chain.len() > perimeter.len() {
                return Err(invalid("perimeter walk does not reach the boundary end").into());
            }
            let next = at_point[&point]
                .iter()
                .copied()
                .find(|&candidate| candidate != face)
                .ok_or_else(|| invalid("perimeter walk has no continuation"))?;
            let [a, b] = mesh.face_points[next];
            let other = if a == point { b } else { a };
            chain.push([next as i32, point, other]);
            (face, point) = (next, other);
        }
        Ok(chain)
    };
    let line_length: f64 = line
        .windows(2)
        .map(|pair| (pair[1][0] - pair[0][0]).hypot(pair[1][1] - pair[0][1]))
        .sum();
    let mut matching = Vec::new();
    for via in mesh.face_points[first] {
        let chain = walk(via)?;
        let length = chain
            .iter()
            .map(|&face| mesh.length(face))
            .sum::<R<f64>>()?;
        if (length - line_length).abs() <= 0.02 * line_length {
            matching.push(chain);
        }
    }
    match matching.len() {
        1 => Ok(matching.remove(0)),
        _ => Err(invalid("boundary line length selects no unique perimeter direction").into()),
    }
}

fn external_faces(dataset: Dataset) -> R<BTreeMap<i32, Vec<[i32; 3]>>> {
    let field = |name| -> R<usize> {
        let (_, offset, width) = compound(&dataset, name)?;
        if width != 4 {
            return Err(invalid("expected four-byte external face fields").into());
        }
        Ok(offset)
    };
    let line = field("BC Line ID")?;
    let face = field("Face Index")?;
    let start = field("FP Start Index")?;
    let end = field("FP End Index")?;
    let width = dataset.raw_element_size()?;
    let raw = dataset.read_raw_bytes()?;
    if !matches!(dataset.shape(), [_]) || !raw.len().is_multiple_of(width) {
        return Err(invalid("incomplete external face data").into());
    }
    let mut by_line: BTreeMap<i32, Vec<[i32; 3]>> = BTreeMap::new();
    for row in raw.chunks_exact(width) {
        let read = |at| -> R<i32> { Ok(i32::from_le_bytes(row[at..at + 4].try_into()?)) };
        by_line
            .entry(read(line)?)
            .or_default()
            .push([read(face)?, read(start)?, read(end)?]);
    }
    Ok(by_line)
}

pub(crate) fn read(file: &Hdf5File, area: &str) -> R<BTreeMap<String, Binding>> {
    read_bindings(file, area, false, false)
}

/// Like [`read`], but an external line with no stored faces is bound by walking the mesh
/// perimeter (see [`derive_chain`]).
#[cfg_attr(not(feature = "dss"), allow(dead_code))]
pub(crate) fn read_deriving_missing(file: &Hdf5File, area: &str) -> R<BTreeMap<String, Binding>> {
    read_bindings(file, area, false, true)
}

/// Some boundary tables include a terminal face beyond an exact shared endpoint.
pub(crate) fn read_clipped(file: &Hdf5File, area: &str) -> R<BTreeMap<String, Binding>> {
    read_bindings(file, area, true, false)
}

fn read_bindings(
    file: &Hdf5File,
    area: &str,
    trim_zero_faces: bool,
    derive_missing: bool,
) -> R<BTreeMap<String, Binding>> {
    let get = |name| file.dataset(&format!("{LINES}/{name}"));
    let attributes = get("Attributes")?;
    let (width, name_at, name_width) = compound(&attributes, "Name")?;
    let (_, area_at, area_width) = compound(&attributes, "SA-2D")?;
    let (_, kind_at, kind_width) = compound(&attributes, "Type")?;
    let raw = attributes.read_raw_bytes()?;
    let polyline_info = matrix::<i32, 4>(get("Polyline Info")?)?;
    let parts = matrix::<i32, 2>(get("Polyline Parts")?)?;
    let coordinates = matrix::<f64, 2>(get("Polyline Points")?)?;
    if !raw.len().is_multiple_of(width) || raw.len() / width != polyline_info.len() {
        return Err(invalid("inconsistent boundary line and attribute tables").into());
    }
    let mut face_chains = external_faces(get("External Faces")?)?;
    let mesh = Mesh::read(file, area)?;
    let mut bindings = BTreeMap::new();
    for (index, row) in raw.chunks_exact(width).enumerate() {
        if trim_field(&row[kind_at..kind_at + kind_width])? != "External"
            || trim_field(&row[area_at..area_at + area_width])? != area
        {
            continue;
        }
        let name = trim_field(&row[name_at..name_at + name_width])?;
        let [point_offset, point_count, part_offset, part_count] = polyline_info[index];
        let point_offset = usize::try_from(point_offset)?;
        let point_end = point_offset
            .checked_add(usize::try_from(point_count)?)
            .ok_or_else(|| invalid("boundary polyline offset overflow"))?;
        if point_count < 2
            || part_count != 1
            || parts.get(usize::try_from(part_offset)?) != Some(&[0, point_count])
        {
            return Err(invalid("boundary must have one continuous polyline part").into());
        }
        let line = coordinates
            .get(point_offset..point_end)
            .ok_or_else(|| invalid("boundary polyline point offset out of range"))?;
        let chain = match face_chains.remove(&i32::try_from(index)?) {
            Some(chain) => chain,
            None if derive_missing => derive_chain(file, area, &mesh, line)?,
            None => return Err(invalid("external boundary has no faces").into()),
        };
        if chain.len() < 2 || chain.windows(2).any(|pair| pair[0][2] != pair[1][1]) {
            return Err(invalid("external boundary faces do not form a continuous chain").into());
        }
        let mut unique_faces = BTreeSet::new();
        for face in &chain {
            mesh.validate_face(*face)?;
            if !unique_faces.insert(face[0]) {
                return Err(invalid("repeated external boundary face").into());
            }
        }

        // Use the compiled line endpoints and all perimeter vertices to
        // reconstruct terminal overlap before rounding any station to f32.
        // Complete interior faces contribute their entire length.
        let (first, last) = (0, chain.len() - 1);
        let mut fractions = vec![1.; chain.len()];
        fractions[first] = (1. - mesh.ratio(chain[first], line[0])?) as f32;
        fractions[last] = mesh.ratio(chain[last], line[line.len() - 1])? as f32;
        let first = usize::from(fractions[first] == 0.0 && trim_zero_faces);
        let end = chain.len() - usize::from(fractions[last] == 0.0 && trim_zero_faces);
        if first == end
            || fractions[first..end]
                .iter()
                .any(|&fraction| fraction <= 0.0)
        {
            return Err(invalid("terminal face has no boundary overlap").into());
        }
        let chain = &chain[first..end];
        let faces = chain.iter().map(|face| face[0]).collect();
        let mut points: Vec<i32> = chain.iter().map(|face| face[1]).collect();
        points.push(chain[chain.len() - 1][2]);
        let fractions = fractions[first..end].to_vec();
        if bindings
            .insert(
                name.to_owned(),
                Binding {
                    faces,
                    points,
                    fractions,
                },
            )
            .is_some()
        {
            return Err(invalid("duplicated boundary line name").into());
        }
    }
    if bindings.is_empty() {
        return Err(invalid("no external boundaries found in compiled geometry").into());
    }
    Ok(bindings)
}
