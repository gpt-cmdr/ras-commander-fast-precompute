//! 7.0.2 execution records for the stock Bald Eagle p05 mesh bridges.

use crate::{
    R,
    bald_eagle_1d_execution::{self as bridge_geometry, Pier},
    bald_eagle_g01::Release,
    bald_eagle_g01_x::{AdjacentCells, WeirPoint},
    bald_eagle_p15::execution::profiles::{self, Point},
    bald_eagle_sidecar,
    geometry_source::{compound, trim_field},
    invalid,
    junction_execution::float_offset,
    junction_hdf,
    source::ProjectSources,
    stock_1d_execution::{columns, fixed_fields, numeric},
    value,
};
use hdf5_reader::{Dataset, H5Type, Hdf5File};
use std::{collections::HashMap, fmt::Write, fs};

const AREA: &str = "BaldEagleCr";
const STRUCTURES: &str = "/Geometry/Structures";
const MESH: &str = "/Geometry/2D Flow Areas/BaldEagleCr";
const NODE_INFO: &str = "/Geometry/GeomPreprocess/Node Info/Node Attributes";

fn matrix<T: H5Type + Copy, const W: usize>(dataset: Dataset) -> R<Vec<[T; W]>> {
    if !matches!(dataset.shape(),[_,width] if *width == W as u64) {
        return Err(invalid("invalid Bald Eagle p05 matrix dimensions").into());
    }
    let values = dataset.read_array::<T>()?;
    let (rows, tail) = values
        .as_slice()
        .ok_or_else(|| invalid("Bald Eagle p05 matrix is not contiguous"))?
        .as_chunks::<W>();
    if !tail.is_empty() {
        return Err(invalid("incomplete Bald Eagle p05 matrix row").into());
    }
    Ok(rows.to_vec())
}

struct RecordTable {
    dataset: Dataset,
    raw: Vec<u8>,
    stride: usize,
}

impl RecordTable {
    fn open(file: &Hdf5File, name: &str) -> R<Self> {
        let dataset = file.dataset(&format!("{STRUCTURES}/{name}"))?;
        let raw = dataset.read_raw_bytes()?;
        let stride = dataset.raw_element_size()?;
        if stride == 0 || !raw.len().is_multiple_of(stride) {
            return Err(invalid("incomplete Bald Eagle p05 compound row").into());
        }
        Ok(Self {
            dataset,
            raw,
            stride,
        })
    }

    fn row(&self, index: usize) -> R<&[u8]> {
        self.raw
            .chunks_exact(self.stride)
            .nth(index)
            .ok_or_else(|| invalid("unknown Bald Eagle p05 structure").into())
    }

    fn i32(&self, row: &[u8], field: &str) -> R<i32> {
        let (_, offset, size) = compound(&self.dataset, field)?;
        if size != 4 {
            return Err(invalid("unexpected Bald Eagle p05 integer field width").into());
        }
        Ok(i32::from_le_bytes(row[offset..offset + 4].try_into()?))
    }

    fn f32(&self, row: &[u8], field: &str) -> R<f32> {
        let offset = float_offset(&self.dataset, field)?;
        Ok(f32::from_le_bytes(row[offset..offset + 4].try_into()?))
    }

    fn text<'a>(&self, row: &'a [u8], field: &str) -> R<&'a str> {
        let (_, offset, width) = compound(&self.dataset, field)?;
        Ok(trim_field(&row[offset..offset + width])?)
    }
}

struct Cache {
    geometry: RecordTable,
    profiles: RecordTable,
    source_profiles: Vec<[f32; 2]>,
    roughness: Vec<[f32; 2]>,
    connections: Vec<[Vec<WeirPoint>; 2]>,
    face_points: Vec<[i32; 2]>,
    face_cells: Vec<[i32; 2]>,
    coordinates: Vec<[f64; 2]>,
    faces: HashMap<(i32, i32), Vec<usize>>,
    adjacency: AdjacentCells,
}

impl Cache {
    fn read(file: &Hdf5File) -> R<Self> {
        let geometry = RecordTable::open(file, "Attributes")?;
        let profiles = RecordTable::open(file, "Table Info")?;
        let source_profiles = matrix(file.dataset(&format!("{STRUCTURES}/Profile Data"))?)?;
        let roughness = matrix(file.dataset(&format!("{STRUCTURES}/Mannings Data"))?)?;
        let weirs = RecordTable::open(file, "Default Weir Connectivity")?;
        let mut connections = (0..geometry.raw.len() / geometry.stride)
            .map(|_| [Vec::new(), Vec::new()])
            .collect::<Vec<_>>();
        for r in weirs.raw.chunks_exact(weirs.stride) {
            let id = usize::try_from(weirs.i32(r, "SID")?)?;
            let side = match weirs.text(r, "HW/TW")? {
                "HW" => 0,
                "TW" => 1,
                _ => return Err(invalid("invalid Bald Eagle p05 weir side").into()),
            };
            let point = WeirPoint {
                id: weirs.text(r, "RS/FP")?.parse()?,
                station: weirs.f32(r, "Station")?,
            };
            if point.id < 0 || !point.station.is_finite() {
                return Err(invalid("invalid Bald Eagle p05 weir point").into());
            }
            connections
                .get_mut(id)
                .ok_or_else(|| invalid("unknown Bald Eagle p05 weir index"))?[side]
                .push(point);
        }
        let face_points: Vec<[i32; 2]> =
            matrix(file.dataset(&format!("{MESH}/Faces FacePoint Indexes"))?)?;
        let face_cells: Vec<[i32; 2]> =
            matrix(file.dataset(&format!("{MESH}/Faces Cell Indexes"))?)?;
        let coordinates = matrix(file.dataset(&format!("{MESH}/FacePoints Coordinate"))?)?;
        if face_points.len() != face_cells.len() {
            return Err(invalid("inconsistent Bald Eagle p05 face records").into());
        }
        let mut faces: HashMap<_, Vec<_>> = HashMap::new();
        let mut adjacency = AdjacentCells::new();
        for (i, ([a, b], mut cells)) in face_points
            .iter()
            .copied()
            .zip(face_cells.iter().copied())
            .enumerate()
        {
            if a < b {
                cells.swap(0, 1);
            }
            let key = (a.min(b), a.max(b));
            faces.entry(key).or_default().push(i);
            adjacency
                .entry(key)
                .and_modify(|v| {
                    if *v != Some(cells) {
                        *v = None;
                    }
                })
                .or_insert(Some(cells));
        }
        Ok(Self {
            geometry,
            profiles,
            source_profiles,
            roughness,
            connections,
            face_points,
            face_cells,
            coordinates,
            faces,
            adjacency,
        })
    }

    fn data(&self, index: usize, label: &str, manning: bool) -> R<&[[f32; 2]]> {
        let row = self.profiles.row(index)?;
        let at = usize::try_from(self.profiles.i32(row, &format!("{label} (Index)"))?)?;
        let len = usize::try_from(self.profiles.i32(row, &format!("{label} (Count)"))?)?;
        let src = if manning {
            &self.roughness
        } else {
            &self.source_profiles
        };
        src.get(
            at..at
                .checked_add(len)
                .ok_or_else(|| invalid("Bald Eagle p05 table size overflow"))?,
        )
        .ok_or_else(|| invalid("invalid Bald Eagle p05 profile extent").into())
    }

    fn profile(&self, index: usize, label: &str) -> R<Vec<Point>> {
        Ok(self
            .data(index, &format!("{label} Profile"), false)?
            .iter()
            .copied()
            .map(|[station, elevation]| Point { station, elevation })
            .collect())
    }
}

struct Connectivity {
    faces: Vec<i32>,
    points: Vec<i32>,
    up: Vec<i32>,
    down: Vec<i32>,
    face_stations: Vec<f32>,
    section_stations: Vec<f32>,
}

fn bridge_connectivity(cache: &Cache, index: usize) -> R<Connectivity> {
    let [points, tail] = &cache.connections[index];
    if points.len() < 2
        || points.len() != tail.len()
        || points.iter().zip(tail).any(|(a, b)| a.id != b.id)
    {
        return Err(invalid("Bald Eagle p05 bridge faces need one common trace").into());
    }
    let mut data = Connectivity {
        faces: Vec::new(),
        points: points.iter().map(|p| p.id).collect(),
        up: Vec::new(),
        down: Vec::new(),
        face_stations: vec![0.],
        section_stations: vec![0.],
    };
    let (mut face_station, mut coord_station) = (0_f32, 0_f64);
    for pair in points.windows(2) {
        let (a, b) = (pair[0].id, pair[1].id);
        let Some(faces) = cache.faces.get(&(a.min(b), a.max(b))) else {
            return Err(invalid("missing Bald Eagle p05 bridge face").into());
        };
        let &[face] = faces.as_slice() else {
            return Err(invalid("ambiguous Bald Eagle p05 bridge face").into());
        };
        data.faces.push(i32::try_from(face)?);
        let left = usize::from(cache.face_points[face][0] == a);
        let cells = cache.face_cells[face];
        data.up.push(cells[left]);
        data.down.push(cells[1 - left]);
        let [x, y] = cache.coordinates[usize::try_from(a)?];
        let [u, v] = cache.coordinates[usize::try_from(b)?];
        let length = (x - u).hypot(y - v);
        face_station = (f64::from(face_station) + length) as f32;
        data.face_stations.push(face_station);
        coord_station += length;
        data.section_stations.push(coord_station as f32);
    }
    Ok(data)
}

fn counted_rows<T>(out: &mut String, values: &[T], format: impl Fn(&T) -> R<String>) -> R<()> {
    columns(out, &[&values.len().to_string()])?;
    for row in values.chunks(10) {
        let fields = row.iter().map(&format).collect::<R<Vec<_>>>()?;
        columns(out, &fields.iter().map(String::as_str).collect::<Vec<_>>())?;
    }
    Ok(())
}

fn station_text(value: f32) -> R<String> {
    let mut field = crate::bald_eagle_g01_x::station_text(value)?;
    field.truncate(8);
    Ok(field)
}

fn weir_connectivity(
    out: &mut String,
    points: &[WeirPoint],
    side: usize,
    adjacency: &AdjacentCells,
) -> R<()> {
    for row in points.chunks(5) {
        let mut fields = Vec::with_capacity(row.len() * 2);
        for point in row {
            fields.push(point.id.to_string());
            fields.push(station_text(point.station)?);
        }
        columns(out, &fields.iter().map(String::as_str).collect::<Vec<_>>())?;
    }
    let cells = points
        .windows(2)
        .map(|pair| {
            let (a, b) = (pair[0].id, pair[1].id);
            let ids = adjacency
                .get(&(a.min(b), a.max(b)))
                .and_then(|ids| *ids)
                .ok_or_else(|| invalid("missing or ambiguous Bald Eagle p05 adjacent face"))?;
            let cell = ids[if a < b { side } else { 1 - side }];
            if cell < 0 {
                return Err(invalid("Bald Eagle p05 weir face has no adjacent cell").into());
            }
            Ok(cell.to_string())
        })
        .collect::<R<Vec<_>>>()?;
    for row in cells.chunks(10) {
        columns(out, &row.iter().map(String::as_str).collect::<Vec<_>>())?;
    }
    Ok(())
}

fn with_connectivity(out: &mut String, data: &Connectivity) -> R<()> {
    writeln!(
        out,
        "Mesh Connectivity - Faces, FacePoints, Cells US, Cells DS"
    )?;
    for array in [&data.faces, &data.points, &data.up, &data.down] {
        counted_rows(out, array, |value| Ok(value.to_string()))?;
    }
    Ok(())
}

fn with_stations(out: &mut String, data: &Connectivity) -> R<()> {
    writeln!(
        out,
        "Connectivity Stationing Maps - Face Stationing, XSUS Stationing, BRUS Stationing, BRDS Stationing, XSDS Stationing"
    )?;
    for stations in [
        &data.face_stations[..],
        &data.section_stations[1..],
        &data.section_stations[..],
        &data.section_stations[..],
        &data.section_stations[1..],
    ] {
        counted_rows(out, stations, |s| station_text(*s))?;
    }
    Ok(())
}

fn bounds(profile: &[Point]) -> R<[f32; 2]> {
    if profile.is_empty() {
        return Err(invalid("empty Bald Eagle p05 bridge profile").into());
    }
    Ok([
        profile
            .iter()
            .map(|p| p.elevation)
            .fold(f32::INFINITY, f32::min),
        profile
            .iter()
            .map(|p| p.elevation)
            .fold(f32::NEG_INFINITY, f32::max),
    ])
}

fn xs_properties(
    cache: &Cache,
    index: usize,
    side: &str,
    kind: &str,
    terrain: &[Point],
) -> R<String> {
    let attrs = cache.geometry.row(index)?;
    let bank_key = if kind == "BR" {
        format!("BR {side}")
    } else {
        format!("XS {side}")
    };
    let [left, right] = ["Left", "Right"].map(|name| {
        cache
            .geometry
            .f32(attrs, &format!("{bank_key} {name} Bank"))
    });
    let (left, right) = (station_text(left?)?, station_text(right?)?);
    let coeff_a = station_text(cache.geometry.f32(attrs, "BR Contraction")?)?;
    let coeff_b = station_text(cache.geometry.f32(attrs, "BR Expansion")?)?;
    let rough = cache.data(index, &format!("{side} {kind} Mann"), true)?;
    let mut out = String::from("Section - XS Manning's/Roughness Data\n");
    columns(&mut out, &[&rough.len().to_string(), "F", "F", "0"])?;
    for row in rough.chunks(5) {
        let fields = row
            .iter()
            .flatten()
            .map(|v| profiles::number(*v))
            .collect::<Vec<_>>();
        columns(
            &mut out,
            &fields.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    columns(
        &mut out,
        &[
            "", "", "", "", "F", "F", &left, &right, "F", "F", &coeff_a, &coeff_b, "", "",
        ],
    )?;
    out.push_str("       0       0       F\n       0       F\n");
    let [min, max] = bounds(terrain)?;
    let start = min + 0.5;
    let span = max - start;
    let step = (span / 20.).min(1.);
    let count = (span.round_ties_even() as i32).max(20);
    let text = |z: f32| -> String {
        let fixed = format!("{z:.2}");
        numeric(fixed.trim_end_matches('0').trim_end_matches('.')).to_owned()
    };
    columns(&mut out, &[&text(start), &text(step), &count.to_string()])?;
    Ok(out)
}

fn xs(out: &mut String, profile: &[Point], properties: &str) -> R<()> {
    out.push_str("       1       F\n");
    profiles::profile(out, profile)?;
    out.push_str(properties);
    Ok(())
}

fn last_lowest(points: &[Point]) -> R<Point> {
    points
        .iter()
        .copied()
        .rev()
        .min_by(|a, b| a.elevation.total_cmp(&b.elevation))
        .ok_or_else(|| invalid("empty Bald Eagle p05 alignment profile").into())
}

fn corresponding_station(station: f32, own: [f32; 3], other: [f32; 3]) -> f64 {
    let i = usize::from(station > own[1]);
    let [lo, hi, start, end] = [own[i], own[i + 1], other[i], other[i + 1]].map(f64::from);
    let station = f64::from(station);
    if station == lo {
        return start;
    }
    start + (station - lo) / (hi - lo) * (end - start)
}

fn mean_profile(up: &[Point], down: &[Point], last_minimum: bool) -> R<Vec<Point>> {
    let pivot = |points: &[Point]| -> R<f32> {
        if last_minimum {
            return Ok(last_lowest(points)?.station);
        }
        Ok(points
            .iter()
            .min_by(|a, b| a.elevation.total_cmp(&b.elevation))
            .ok_or_else(|| invalid("empty Bald Eagle p05 bridge profile"))?
            .station)
    };
    let pivots = [pivot(up)?, pivot(down)?];
    let up_axis = [up[0].station, pivots[0], up[up.len() - 1].station];
    let down_axis = [down[0].station, pivots[1], down[down.len() - 1].station];
    let mut points = Vec::with_capacity(up.len() + down.len());
    for (own, other, a, b) in [
        (up, down, up_axis, down_axis),
        (down, up, down_axis, up_axis),
    ] {
        for point in own {
            let adjacent_station = corresponding_station(point.station, a, b);
            points.push(Point {
                station: (point.station + adjacent_station as f32) * 0.5,
                elevation: (point.elevation + height(other, adjacent_station)?) * 0.5,
            });
        }
    }
    points.sort_by(|a, b| a.station.total_cmp(&b.station));
    points.dedup_by(|a, b| a.station == b.station);
    Ok(points)
}

fn height(points: &[Point], station: f64) -> R<f32> {
    if let Some(first) = points.first().filter(|p| station <= f64::from(p.station)) {
        return Ok(first.elevation);
    }
    if let Some(last) = points.last().filter(|p| station >= f64::from(p.station)) {
        return Ok(last.elevation);
    }
    points
        .windows(2)
        .find_map(|pair| {
            let [a, b] = pair else { unreachable!() };
            let [x1, x2, y1, y2] = [a.station, b.station, a.elevation, b.elevation].map(f64::from);
            (x1 < x2 && (x1..=x2).contains(&station))
                .then(|| (y1 + (station - x1) / (x2 - x1) * (y2 - y1)) as f32)
        })
        .ok_or_else(|| invalid("missing Bald Eagle p05 interpolated profile elevation").into())
}

fn mesh_envelope(bed: &[Point], crest: &[Point], [left, right]: [f32; 2]) -> R<Vec<Point>> {
    let mut output = crest
        .iter()
        .copied()
        .filter(|p| p.station < left)
        .collect::<Vec<_>>();
    output.extend([
        Point {
            station: left,
            elevation: height(crest, f64::from(left))?,
        },
        Point {
            station: left,
            elevation: profiles::height(bed, left)
                .ok_or_else(|| invalid("missing left Bald Eagle p05 bridge bed limit"))?,
        },
    ]);
    output.extend(
        bed.iter()
            .copied()
            .filter(|p| left < p.station && p.station < right),
    );
    output.extend([
        Point {
            station: right,
            elevation: profiles::height(bed, right)
                .ok_or_else(|| invalid("missing right Bald Eagle p05 bridge bed limit"))?,
        },
        Point {
            station: right,
            elevation: height(crest, f64::from(right))?,
        },
    ]);
    output.extend(crest.iter().copied().filter(|p| p.station > right));
    Ok(output)
}

fn mesh_profile(out: &mut String, points: &[Point]) -> R<()> {
    let field = |value: f32| -> String {
        if value == 0. {
            return "0".to_owned();
        }
        let places = (6 - value.abs().log10().floor() as i32).clamp(0, 4) as usize;
        let fixed = format!("{value:.places$}");
        if fixed.contains('.') {
            numeric(fixed.trim_end_matches('0').trim_end_matches('.')).to_owned()
        } else {
            fixed
        }
    };
    columns(out, &[&points.len().to_string()])?;
    for row in points.chunks(5) {
        let values = row
            .iter()
            .flat_map(|p| [field(p.station), field(p.elevation)])
            .collect::<Vec<_>>();
        columns(out, &values.iter().map(String::as_str).collect::<Vec<_>>())?;
    }
    Ok(())
}

fn four_decimals(value: f32) -> f32 {
    ((f64::from(value) * 10000.0).round() / 10000.0) as f32
}

fn four_decimal_profile(points: impl IntoIterator<Item = Point>) -> Vec<Point> {
    points
        .into_iter()
        .map(|p| Point {
            station: four_decimals(p.station),
            elevation: four_decimals(p.elevation),
        })
        .collect()
}

fn effective_lid(points: &[Point]) -> Vec<Point> {
    let mut lid = Vec::<Point>::new();
    for &point in points {
        if let Some(previous) = lid.last_mut().filter(|p| p.station == point.station) {
            previous.elevation = previous.elevation.max(point.elevation);
        } else {
            lid.push(point);
        }
    }
    lid
}

struct BridgeFace {
    approach: Vec<Point>,
    ground: Vec<Point>,
    crest: Vec<Point>,
    floor: Vec<Point>,
    lid: Vec<Point>,
    blocked: Vec<String>,
    approach_properties: String,
    bridge_properties: String,
}

impl BridgeFace {
    fn read(cache: &Cache, index: usize, side: &str) -> R<Self> {
        let approach = cache.profile(index, &format!("{side} XS"))?;
        let ground = cache.profile(index, &format!("{side} BR"))?;
        let weir = cache.profile(index, &format!("{side} BR Weir"))?;
        let chord = cache.profile(index, &format!("{side} BR Lid"))?;
        let mut crest = bridge_geometry::approach_profile(&ground, &weir)?;
        crest.extend(chord.iter().filter_map(|p| {
            let elevation = profiles::height(&weir, p.station)?;
            let bed = profiles::height(&ground, p.station)?;
            (elevation >= bed).then_some(Point {
                station: p.station,
                elevation,
            })
        }));
        crest.sort_by(|a, b| a.station.total_cmp(&b.station));
        crest.dedup();
        let (floor, lid, blocked) = bridge_openings(&ground, &chord)?;
        let approach_properties = xs_properties(cache, index, side, "XS", &approach)?;
        let bridge_properties = xs_properties(cache, index, side, "BR", &ground)?;
        Ok(Self {
            approach,
            ground,
            crest,
            floor,
            lid,
            blocked,
            approach_properties,
            bridge_properties,
        })
    }
}

fn bridge_openings(ground: &[Point], chord: &[Point]) -> R<(Vec<Point>, Vec<Point>, Vec<String>)> {
    let crossings = bridge_geometry::intersections(ground, chord);
    if crossings.len() == 2 {
        let (floor, lid) = bridge_geometry::opening(ground, chord)?;
        return Ok((floor, lid, Vec::new()));
    }
    if crossings.len() < 2 || !crossings.len().is_multiple_of(2) {
        return Err(invalid("unpaired Bald Eagle p05 bridge openings").into());
    }
    let mut floor = Vec::new();
    let mut lid = crossings.clone();
    for [left, right] in crossings.as_chunks::<2>().0 {
        floor.push(*left);
        floor.extend(
            ground
                .iter()
                .copied()
                .filter(|p| left.station < p.station && p.station < right.station),
        );
        floor.push(*right);
        lid.extend(
            chord
                .iter()
                .copied()
                .filter(|p| left.station < p.station && p.station < right.station),
        );
    }
    lid.sort_by(|a, b| a.station.total_cmp(&b.station));
    let blocked = crossings[1..crossings.len() - 1]
        .iter()
        .map(|p| profiles::number(p.station))
        .collect();
    Ok((floor, lid, blocked))
}

fn bridge_profile_with_piers(
    out: &mut String,
    face: &BridgeFace,
    piers: &[Pier<'_>],
    side: usize,
) -> R<()> {
    xs(out, &face.floor, &face.bridge_properties)?;
    columns(out, &[&(face.blocked.len() / 2).to_string()])?;
    for row in face.blocked.chunks(10) {
        columns(out, &row.iter().map(String::as_str).collect::<Vec<_>>())?;
    }
    if !piers.is_empty() {
        let (mut points, edges) =
            bridge_geometry::merge_piers(&face.floor, &face.lid, piers, side)?;
        precise_vertical_pier_tops(&mut points, &face.lid, piers, side)?;
        bridge_geometry::pier_profile(out, &points)?;
        columns(out, &[&(piers.len() + face.blocked.len() / 2).to_string()])?;
        let mut barriers = face.blocked.clone();
        barriers.extend(edges);
        for row in barriers.chunks(10) {
            columns(out, &row.iter().map(String::as_str).collect::<Vec<_>>())?;
        }
    }
    profiles::profile(out, &face.lid)
}

fn precise_vertical_pier_tops(
    profile: &mut [Point],
    roof: &[Point],
    piers: &[Pier<'_>],
    face: usize,
) -> R<()> {
    for pier in piers {
        let width: f32 = pier.width[face][0].parse()?;
        if width != pier.width[face][1].parse::<f32>()? {
            continue;
        }
        let center: f32 = pier.center[face].parse()?;
        let ceiling: f32 = pier.elevation[face][1].parse()?;
        for station in [center - width / 2.0, center + width / 2.0] {
            let top = profile
                .iter_mut()
                .filter(|p| p.station == station)
                .max_by(|a, b| a.elevation.total_cmp(&b.elevation))
                .ok_or_else(|| invalid("missing Bald Eagle p05 pier top"))?;
            top.elevation = height(roof, f64::from(station))?.min(ceiling);
        }
    }
    Ok(())
}

fn explain_mesh_profiles(out: &mut String, faces: &[BridgeFace; 2], piers: &[Pier<'_>]) -> R<()> {
    let [up, down] = faces;
    let bound = [
        (up.floor[0].station + down.floor[0].station) * 0.5,
        (up.floor[up.floor.len() - 1].station + down.floor[down.floor.len() - 1].station) * 0.5,
    ]
    .map(four_decimals);
    let center = four_decimal_profile(mean_profile(&up.ground, &down.ground, false)?);
    let crest = four_decimal_profile(mean_profile(&up.crest, &down.crest, true)?);
    writeln!(out, "Mesh centerline profile (with bridge opening)")?;
    mesh_profile(out, &mesh_envelope(&center, &crest, bound)?)?;
    writeln!(
        out,
        "Mesh centerline profile (with bridge opening and Piers)"
    )?;
    if piers.is_empty() {
        return columns(out, &["0"]);
    }
    let positions = piers
        .iter()
        .map(|pier| {
            Ok(profiles::number(
                (pier.center[0].parse::<f32>()? + pier.center[1].parse::<f32>()?) * 0.5,
            ))
        })
        .collect::<R<Vec<_>>>()?;
    let center_piers = positions
        .iter()
        .zip(piers)
        .map(|(name, pier)| {
            if pier.width[0] != pier.width[1] || pier.elevation[0] != pier.elevation[1] {
                return Err(invalid("different Bald Eagle p05 pier profiles per face").into());
            }
            Ok(Pier {
                center: [name, name],
                width: pier.width,
                elevation: pier.elevation,
            })
        })
        .collect::<R<Vec<_>>>()?;
    let chord = four_decimal_profile(mean_profile(
        &effective_lid(&up.lid),
        &effective_lid(&down.lid),
        true,
    )?);
    let (bed, _) = bridge_geometry::merge_piers(&center, &chord, &center_piers, 0)?;
    bridge_geometry::pier_profile(out, &mesh_envelope(&bed, &crest, bound)?)
}

fn bridge(
    out: &mut String,
    cache: &Cache,
    index: usize,
    name: &str,
    body: &str,
    plan: &str,
) -> R<()> {
    let faces = [
        BridgeFace::read(cache, index, "US")?,
        BridgeFace::read(cache, index, "DS")?,
    ];
    let data = bridge_connectivity(cache, index)?;
    let bridge_body = body
        .lines()
        .map(|r| r.strip_prefix("Conn BR: ").unwrap_or(r))
        .collect::<Vec<_>>()
        .join("\n");
    let piers = bridge_geometry::piers(&bridge_body)?;
    let deck = bridge_body
        .lines()
        .skip_while(|r| !r.starts_with("Deck Dist Width WeirC"))
        .nth(1)
        .ok_or_else(|| invalid("missing Bald Eagle p05 bridge deck controls"))?;
    let deck = bridge_geometry::fields(deck);
    let &[
        distance,
        width,
        coef,
        "0",
        _,
        _,
        "",
        "",
        submerged,
        "0",
        "0",
        "0",
        "",
        "",
    ] = deck.as_slice()
    else {
        return Err(invalid("unsupported Bald Eagle p05 bridge deck settings").into());
    };
    let br_coef = bridge_geometry::fields(value(&bridge_body, "BR Coef")?);
    let &[
        "1" | "-1",
        "0",
        "0",
        "",
        "",
        pressure,
        energy @ ("0" | "-1"),
        "",
        mode @ ("0" | "1"),
        "",
    ] = br_coef.as_slice()
    else {
        return Err(invalid("unsupported Bald Eagle p05 bridge coefficients").into());
    };
    writeln!(out, "Conn  32{:56}{name:<16}", "")?;
    columns(out, &["1"])?;
    with_connectivity(out, &data)?;
    explain_mesh_profiles(out, &faces, &piers)?;
    with_stations(out, &data)?;
    writeln!(out, "US XS")?;
    xs(out, &faces[0].approach, &faces[0].approach_properties)?;
    let settings = [
        ("Conn HTab FreeFlow Pts", "50"),
        ("Conn HTab Sub Flow Curves", "50"),
        ("Conn HTab Sub Flow Pts", "20"),
    ]
    .map(|(key, default)| value(body, key).unwrap_or(default));
    writeln!(out, "Bridge Hydraulic Table Parameters")?;
    columns(
        out,
        &[
            settings[0],
            settings[1],
            settings[2],
            value(body, "Conn HTab HWMax")?,
            "",
            "0",
            "",
        ],
    )?;
    columns(out, &["T", "F", "F", "F"])?;
    for face in &faces {
        writeln!(out, "Bridge Weir XS")?;
        xs(out, &face.crest, &face.bridge_properties)?;
    }
    writeln!(out, "Weir Coefficients")?;
    columns(
        out,
        &[
            "F",
            coef,
            numeric(submerged),
            "F",
            "",
            "",
            "F",
            "F",
            "T",
            "F",
        ],
    )?;
    writeln!(out, "Bridge Data")?;
    let max_cord = faces
        .iter()
        .flat_map(|face| face.lid.iter())
        .map(|p| p.elevation)
        .fold(f32::NEG_INFINITY, f32::max);
    columns(
        out,
        &[
            if piers.is_empty() { "F" } else { "T" },
            mode,
            &profiles::number(max_cord),
            numeric(pressure),
            "",
            "T",
            numeric(value(plan, "Std Step Tol")?),
            numeric(value(plan, "Flow Tol Ratio")?),
            value(plan, "Num of Std Step Trials")?,
        ],
    )?;
    columns(
        out,
        &[
            "T",
            "F",
            "F",
            if energy == "-1" { "T" } else { "F" },
            "F",
            "1",
            "F",
        ],
    )?;
    columns(out, &[distance, width, distance, "T", "F", "T"])?;
    if !piers.is_empty() {
        columns(out, &["", "", "F", "F"])?;
    }
    for (side, face) in faces.iter().enumerate() {
        bridge_profile_with_piers(out, face, &piers, side)?;
    }
    columns(out, &[&piers.len().to_string()])?;
    for pier in &piers {
        for (side, center) in pier.center.iter().enumerate() {
            columns(out, &["2", center])?;
            let w = pier.width[side];
            let z = pier.elevation[side];
            columns(out, &[w[0], z[0], w[1], z[1]])?;
        }
    }
    writeln!(out, "DS XS")?;
    xs(out, &faces[1].approach, &faces[1].approach_properties)
}

fn connection_crest(body: &str, points: &[WeirPoint], gated: bool) -> R<Vec<[String; 2]>> {
    let count: usize = value(body, "Conn Weir SE")?.parse()?;
    let ordinates = fixed_fields(body, "Conn Weir SE", count * 2, 10, 8)?;
    let mut rows = ordinates
        .chunks_exact(2)
        .map(|p| [p[0].to_owned(), p[1].to_owned()])
        .collect::<Vec<_>>();
    let geometry = profiles::points(&ordinates)?;
    if geometry.len() < 2 || points.len() < 2 {
        return Err(invalid("incomplete Bald Eagle p05 weir crest").into());
    }
    let (start, end) = (points[0].station, points[points.len() - 1].station);
    if start < geometry[0].station {
        rows.insert(0, [station_text(start)?, rows[0][1].clone()]);
    } else if start > geometry[0].station {
        let end_of_segment = geometry.partition_point(|p| p.station <= start);
        if end_of_segment == 0 || end_of_segment == geometry.len() {
            return Err(invalid("Bald Eagle p05 weir station outside crest").into());
        }
        let a = geometry[end_of_segment - 1];
        let b = geometry[end_of_segment];
        let elevation = a.elevation
            + (start - a.station) / (b.station - a.station) * (b.elevation - a.elevation);
        rows.drain(..end_of_segment - 1);
        rows[0] = [station_text(start)?, station_text(elevation)?];
    }
    if end > geometry[geometry.len() - 1].station {
        rows.push([station_text(end)?, rows[rows.len() - 1][1].clone()]);
    } else if gated && end < geometry[geometry.len() - 1].station {
        let last = rows
            .last_mut()
            .ok_or_else(|| invalid("empty Bald Eagle p05 dam crest"))?;
        last[0] = station_text(end)?;
    }
    Ok(rows)
}

fn weir(out: &mut String, cache: &Cache, index: usize, name: &str, body: &str) -> R<()> {
    use crate::bald_eagle_g01_x::{gate_row, write_gate};
    if value(body, "Conn Weir Is Ogee")? != "0" || value(body, "Conn Use RC Family")? != "False" {
        return Err(invalid("unsupported p05 weir crest or rating controls").into());
    }
    let mesh_overflow = match value(body, "Conn OverFlow Method 2D")? {
        "True" => "T",
        "False" => "F",
        _ => return Err(invalid("invalid Bald Eagle p05 mesh overflow flag").into()),
    };
    let coefficient = numeric(value(body, "Conn Weir Coef")?);
    let points = &cache.connections[index];
    let gate = gate_row(body)?;
    let crest = connection_crest(body, &points[1], gate.is_some())?;
    let [gated, gate_count] = if gate.is_some() {
        ["T", "1"]
    } else {
        ["F", "0"]
    };
    writeln!(out, "Conn   6{:56}{name:<16}", "")?;
    columns(
        out,
        &["F", coefficient, ".98", "F", "", "", "F", "F", "T", "F"],
    )?;
    columns(
        out,
        &[
            coefficient,
            &crest.len().to_string(),
            "T",
            "4",
            "",
            gated,
            gate_count,
            "F",
            ".02",
            "F",
            "F",
            "F",
            "F",
            "",
            "",
            value(body, "Conn Weir WD")?,
            "",
            "F",
            "T",
            "1",
        ],
    )?;
    columns(
        out,
        &[
            "T",
            "1",
            "F",
            "0",
            "F",
            "F",
            "F",
            "0",
            "0",
            "F",
            &points[0].len().to_string(),
            &points[1].len().to_string(),
            mesh_overflow,
        ],
    )?;
    for (side, row) in points.iter().enumerate() {
        weir_connectivity(out, row, side, &cache.adjacency)?;
    }
    for row in crest.chunks(5) {
        columns(
            out,
            &row.iter().flatten().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    out.push_str(" 3.4E+38\nSection - Gate Data\n");
    if let Some((record, openings)) = gate {
        write_gate(out, record, openings)?;
    }
    Ok(())
}

pub(crate) fn compile(sources: &ProjectSources) -> R<Vec<u8>> {
    if sources.plan_number != "05"
        || sources.geometry_number != "03"
        || !sources.english
        || sources.sediment_active
    {
        return Err(invalid("unqualified Bald Eagle 7.0.2 p05 execution layout").into());
    }
    let plan = fs::read_to_string(&sources.plan)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let cache = Cache::read(&file)?;
    let first = geometry
        .split("\nConnection=")
        .next()
        .ok_or_else(|| invalid("missing Bald Eagle p05 area"))?;
    if !value(first, "Storage Area")?.starts_with(AREA)
        || value(first, "Storage Area Is2D")? != "-1"
        || cache.connections.len() != 11
    {
        return Err(invalid("invalid Bald Eagle p05 area or structure count").into());
    }
    let node_table = file.dataset(NODE_INFO)?;
    let up = junction_hdf::node_index(&node_table, ["Fake River", "Fake Reach", "100"])?;
    let down = junction_hdf::node_index(&node_table, ["Fake River", "Fake Reach", "0"])?;
    let mut out = format!(
        "{}\nSection - Arrays Sizes\n{:<64}\n",
        Release::V702.banner(),
        value(&plan, "Short Identifier")?
    );
    // Stock g03 allocates synthetic 1D work rows for its one mesh and eleven structures.
    columns(&mut out, &["1", "1", "0", "57", "496", "F"])?;
    columns(
        &mut out,
        &[&down.to_string(), "47", "0", "11", "0", "0", "11", "0"],
    )?;
    columns(
        &mut out,
        &["0", "11", "0", "F", "T", "11", "0", "0", "1", "0", "0", "0"],
    )?;
    columns(
        &mut out,
        &["11", "0", "F", "F", "0", "0", "0", "F", "0", "0", "F"],
    )?;
    columns(&mut out, &["0"])?;
    columns(
        &mut out,
        &[
            "1",
            "1",
            "0",
            "F",
            "T",
            "F",
            "0",
            &down.to_string(),
            value(&plan, "Split Flow NTrial")?,
            "F",
            "F",
            "F",
            "0",
        ],
    )?;
    columns(
        &mut out,
        &[
            value(&plan, "K Sum by GR")?,
            numeric(value(&plan, "Std Step Tol")?),
            "F",
            numeric(value(&plan, "Critical Tol")?),
            value(&plan, "Num of Std Step Trials")?,
            numeric(value(&plan, "Max Error Tol")?),
            ".01",
            "T",
            value(&geometry, "Composite Channel Slope").unwrap_or("5"),
            "T",
            "F",
        ],
    )?;
    out.push_str("Section - Expansion and Contraction Coefficients\n");
    columns(&mut out, &[".1", ".3", &up.to_string()])?;
    out.push_str("Section - Job Control\n       1       1       1       F       F       1\nSection - Junction Information\nSection - Reach Boundaries\n");
    write!(
        out,
        "       T       T{up:>8}{down:>8}{:8}{:<16}",
        "", "Fake River"
    )?;
    columns(&mut out, &["F", "F"])?;
    out.push_str("Section - Encroachment Data\nSection - Observed Water Surface Data\nSection - Roughness Change Factors\nSection - Breach Data\nSection - Storage Area Data\n");
    writeln!(out, "SA     8{:56}{AREA:<16}", "")?;
    columns(
        &mut out,
        &[
            "0",
            "0",
            "0",
            value(first, "Storage Area Surface Line")?,
            "T",
        ],
    )?;
    out.push_str("Section - Storage Area Connection Data\n");
    let mut count = 0;
    for (index, raw) in geometry.split("\nConnection=").skip(1).enumerate() {
        let (header, body) = raw
            .split_once('\n')
            .ok_or_else(|| invalid("incomplete Bald Eagle p05 connection"))?;
        let (name, _) = header
            .split_once(',')
            .ok_or_else(|| invalid("missing Bald Eagle p05 connection name"))?;
        let name = name.trim();
        if cache
            .geometry
            .text(cache.geometry.row(index)?, "Connection")?
            != name
            || value(body, "Connection Up SA")? != AREA
            || value(body, "Connection Dn SA")? != AREA
        {
            return Err(
                invalid("Bald Eagle p05 connection geometry does not match its cache").into(),
            );
        }
        let result = match value(body, "Conn Routing Type")? {
            "32" => bridge(&mut out, &cache, index, name, body, &plan),
            "1" => weir(&mut out, &cache, index, name, body),
            _ => Err(invalid("unsupported Bald Eagle p05 connection routing type").into()),
        };
        result.map_err(|error| invalid(&format!("Bald Eagle p05 {name}: {error}")))?;
        count += 1;
    }
    if count != cache.connections.len() {
        return Err(invalid("missing authored Bald Eagle p05 structures").into());
    }
    bald_eagle_sidecar::append_g01_702_execution_tail(&mut out);
    Ok(out.replace("\r\n", "\n").replace('\n', "\r\n").into_bytes())
}
