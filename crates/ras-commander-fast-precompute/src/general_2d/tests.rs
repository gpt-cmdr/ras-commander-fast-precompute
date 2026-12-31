//! The general route on an invented rectangular mesh. No HEC-RAS file is involved.
//!
//! The model is an 8 by 6 grid of 10-foot cells with an inflow on the west side, an outlet on
//! the east side and an internal inflow across the middle. Its tables are generated here, so a
//! test can break one relation at a time.

use super::{
    Release,
    boundaries::Faces,
    compiled::{Compiled, NODES},
    decks, emit,
    flow::{Flow, Forcing},
    geometry_text, plan,
    text::Document,
};
use crate::{Encoder, F32, I32, R, group};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path};

const NX: usize = 8;
const NY: usize = 6;
const AREA: &str = "/Geometry/2D Flow Areas/Demo Area";
const LINES: &str = "/Geometry/Boundary Condition Lines";
const REGIONS: &str = "/Geometry/Land Cover (Manning's n)";
const U8: &str = "0300100000000100000000000800";
const F64: &str = "030011203f000800000000004000340b0034ff030000";
const FACE_ROW: &str = "BC Line ID:i4,Face Index:i4,FP Start Index:i4,FP End Index:i4,\
                        Station Start:f4,Station End:f4";
const VELOCITY: &str = "/Geometry/Cross Sections/Flow Distribution/Flow Normalized Velocity Factor";
const RING: [[f64; 2]; 5] = [[0., 0.], [80., 0.], [80., 60.], [0., 60.], [0., 0.]];
const WEST: [[f64; 2]; 2] = [[-2., 15.], [-2., 45.]];
const EAST: [[f64; 2]; 2] = [[82., 15.], [82., 45.]];
const MIDDLE: [[f64; 2]; 2] = [[22., 32.], [58., 32.]];
const BREAK: [[f64; 2]; 2] = [[10., 50.], [70., 50.]];
/// The calibration polygon covers the three southern rows of cells.
const REGION: [[f64; 2]; 4] = [[0., 0.], [80., 0.], [80., 30.], [0., 30.]];

#[derive(Clone, Debug)]
pub(crate) enum Cell {
    N(f64),
    S(&'static str),
}
pub(crate) use Cell::{N, S};

/// A dataset: a scalar type with a column count (0 for a vector), or named fields.
#[derive(Clone)]
pub(crate) struct Table {
    pub(crate) kind: &'static str,
    pub(crate) columns: usize,
    pub(crate) cells: Vec<Cell>,
    /// The `Units` attribute.
    pub(crate) units: &'static [&'static str],
}

#[derive(Clone)]
struct Model {
    release: Release,
    plan: String,
    flow: String,
    geometry: String,
    tables: BTreeMap<String, Table>,
    /// Group attributes: type and values.
    attrs: BTreeMap<String, BTreeMap<String, Table>>,
}

pub(crate) fn numbers<T: Copy + Into<f64>>(values: &[T]) -> Vec<Cell> {
    values.iter().map(|v| N((*v).into())).collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Datatype message without the header, and the width.
fn scalar(kind: &str) -> (String, usize) {
    match kind {
        "i4" => (I32[4..].to_owned(), 4),
        "f4" => (F32[4..].to_owned(), 4),
        "f8" => (F64[4..].to_owned(), 8),
        "u1" => (U8[4..].to_owned(), 1),
        // Padded with spaces, as in the native cross-section tables.
        "P" => ("1302000020000000".to_owned(), 32),
        _ => ("1300000020000000".to_owned(), 32),
    }
}

impl Table {
    pub(crate) fn field(&self) -> (String, usize, Option<Vec<usize>>, Vec<u8>) {
        let mut kinds = vec![self.kind];
        let (mut dtype, mut size) = scalar(self.kind);
        let mut shape = match self.columns {
            0 => vec![self.cells.len()],
            n => vec![self.cells.len() / n, n],
        };
        if self.kind.contains(':') {
            let fields: Vec<_> = self
                .kind
                .split(',')
                .map(|f| f.rsplit_once(':').unwrap())
                .collect();
            kinds = fields.iter().map(|(_, kind)| *kind).collect();
            // Member offsets take as many bytes as the row size needs.
            let total: usize = kinds.iter().map(|kind| scalar(kind).1).sum();
            let wide = if total < 256 { 1 } else { 2 };
            size = 0;
            let mut members = String::new();
            for (name, kind) in &fields {
                let (member, width) = scalar(kind);
                let offset = hex(&(size as u16).to_le_bytes()[..wide]);
                members += &format!("{}00{offset}{member}", hex(name.as_bytes()));
                size += width;
            }
            let count = hex(&(fields.len() as u16).to_le_bytes());
            dtype = format!("36{count}00{}{members}", hex(&(size as u32).to_le_bytes()));
            shape = vec![self.cells.len() / fields.len()];
        }
        let mut raw = Vec::new();
        for (cell, kind) in self.cells.iter().zip(kinds.iter().cycle()) {
            match (cell, *kind) {
                (N(v), "i4") => raw.extend((*v as i32).to_le_bytes()),
                (N(v), "f4") => raw.extend((*v as f32).to_le_bytes()),
                (N(v), "f8") => raw.extend(v.to_le_bytes()),
                (N(v), _) => raw.push(*v as u8),
                (S(text), kind) => {
                    raw.extend(text.bytes());
                    let padding = if kind == "P" { b' ' } else { 0 };
                    raw.resize(raw.len() + 32 - text.len(), padding);
                }
            }
        }
        (format!("0300{dtype}"), size, Some(shape), raw)
    }
}

/// `KEY=count` and 16-character coordinates.
fn coordinates(key: &str, points: &[[f64; 2]], per_row: usize) -> String {
    let mut text = format!("{key}= {} \r\n", points.len());
    for row in points.chunks(per_row) {
        for value in row.iter().flatten() {
            text += &format!("{value:>16}");
        }
        text += "\r\n";
    }
    text
}

fn centers() -> Vec<[f64; 2]> {
    (0..NX * NY)
        .map(|c| [(c % NX) as f64 * 10. + 5., (c / NX) as f64 * 10. + 5.])
        .collect()
}

fn geometry_text() -> String {
    let mut text = "Geom Title=Demo geometry\r\nProgram Version=6.60\r\n\
                    Viewing Rectangle= 0 , 80 , 60 , 0 \r\n\r\nStorage Area=Demo Area,,\r\n"
        .to_owned();
    text += &coordinates("Storage Area Surface Line", &RING, 1);
    text += "Storage Area Type= 1 \r\nStorage Area Area=\r\nStorage Area Min Elev=\r\n\
             Storage Area Is2D=-1\r\nStorage Area Point Generation Data=,,10,10\r\n";
    text += &coordinates("Storage Area 2D Points", &centers(), 2);
    text += "Storage Area 2D PointsPerimeterTime=01Jan2026 00:00:00\r\n\
             Storage Area Mannings=0.06\r\n2D Cell Volume Filter Tolerance=0.01\r\n\
             2D Cell Minimum Area Fraction=0.01\r\n2D Face Profile Filter Tolerance=0.01\r\n\
             2D Face Area Elevation Profile Filter Tolerance=0.01\r\n\
             2D Face Area Elevation Conveyance Ratio=0.02\r\n2D Face Area Laminar Depth=0.2\r\n\
             2D Face Min Length Ratio=0.05\r\n\r\nBreakLine Name=Ridge\r\n\
             BreakLine CellSize Min=10\r\nBreakLine CellSize Max=\r\nBreakLine Near Repeats=0\r\n\
             BreakLine Protection Radius=0\r\n";
    text += &coordinates("BreakLine Polyline", &BREAK, 2);
    for (name, line) in [("West", WEST), ("East", EAST), ("Middle", MIDDLE)] {
        let [[a, b], [c, d]] = line;
        text += &format!(
            "BC Line Name={name}\r\nBC Line Storage Area=Demo Area\r\n\
             BC Line Start Position= {a} , {b} \r\nBC Line Middle Position= {a} , {b} \r\n\
             BC Line End Position= {c} , {d} \r\n"
        );
        text += &coordinates("BC Line Arc", &line, 2);
        text += "BC Line Text Position= 1.79769313486232E+308 , 1.79769313486232E+308 \r\n";
    }
    text += "\r\nLCMann Time=Jan/01/2026 00:00:00\r\nLCMann Region Time=Jan/01/2026 00:00:00\r\n\
             LCMann Table=0\r\nLCMann Region Name=Reach\r\nLCMann Region Table=1\r\nWoods,0.1\r\n";
    text += &coordinates("LCMann Region Polygon", &REGION, 2);
    text += "\r\nChan Stop Cuts=-1 \r\n\r\nUse User Specified Reach Order=0\r\n\
             GIS Ratio Cuts To Invert=-1\r\nGIS Limit At Bridges=0\r\nComposite Channel Slope= 5 \r\n";
    text
}

fn plan_text() -> String {
    let text = "Plan Title=Demo plan
Program Version=6.60
Short Identifier=Demo
Simulation Date=01JAN2020,0000,01JAN2020,0300
Geom File=g01
Flow File=u01
Subcritical Flow
K Sum by GR= 0
Std Step Tol= 0.01
Critical Tol= 0.01
Num of Std Step Trials= 20
Max Error Tol= 0.3
Flow Tol Ratio= 0.001
Split Flow NTrial= 30
Split Flow Tol= 0.02
Split Flow Ratio= 0.02
Friction Slope Method= 1
Unsteady Friction Slope Method= 2
Unsteady Bridges Friction Slope Method= 1
Parabolic Critical Depth
Computation Interval=1MIN
Output Interval=1HOUR
Instantaneous Interval=1HOUR
Mapping Interval=1HOUR
Computation Time Step Use Courant=-1
Computation Time Step Max Courant=1
Computation Time Step Min Courant=0.4
Computation Time Step Count To Double=5
Computation Time Step Max Doubling=2
Computation Time Step Max Halving=3
Run HTab=-1
Run UNet=-1
Run Sediment= 0
Run WQNet= 0
UNET Theta= 1
UNET Theta Warmup= 1
UNET ZTol= 0.02
UNET ZSATol= 0.02
UNET QTol=
UNET MxIter= 20
UNET Max Iter WO Improvement= 0
UNET MaxInSteps= 0
UNET DtIC= 0
UNET DtMin= 0
UNET MaxCRTS= 20
UNET WFStab= 2
UNET SFStab= 1
UNET WFX= 1
UNET SFX= 1
UNET Gravity= 32.17405
UNET 1D Methodology=Finite Difference
UNET DSS MLevel= 4
UNET Pardiso=0
UNET DZMax Abort= 100
UNET Froude Reduction=False
UNET Froude Limit= 0.8
UNET Froude Power= 4
UNET D1 Cores= 0
UNET D2 Cores= 0
UNET D2 Coriolis=0
UNET D2 Theta= 1
UNET D2 Theta Warmup= 1
UNET D2 Z Tol= 0.01
UNET D2 Volume Tol= 0.01
UNET D2 Max Iterations= 20
UNET D2 Equation= 0
UNET D2 TotalICTime=1
UNET D2 RampUpFraction=0.5
UNET D2 TimeSlices= 1
UNET D2 Turbulence Formulation=None
UNET D2 BCVolumeCheck=0
UNET D2 Latitude=
UNET D2 SolverType=PARDISO (Direct)
UNET D1D2 MaxIter= 0
UNET D1D2 ZTol= 0.01
UNET D1D2 QTol= 0.1
UNET D1D2 MinQTol= 1
UNET D2 Name=Demo Area
UNET D2 Cores= 0
DSS File=dss
HDF Write Warmup=0
HDF Write Time Slices=0
HDF Flush=0
HDF Compression= 1
HDF Chunk Size= 1
HDF Spatial Parts= 1
HDF Use Max Rows=0
HDF Fixed Rows= 1
Calibration Window=,,,
";
    text.replace('\n', "\r\n")
}

fn block(name: &str, body: &str) -> String {
    format!(
        "Boundary Location=                ,                ,        ,        ,                ,\
         Demo Area       ,                ,{name:<32}\r\n{body}"
    )
}

fn flow_text() -> String {
    let flow = "Interval=1HOUR\r\nFlow Hydrograph= 4 \r\n     100     200     150     100\r\n\
                Stage Hydrograph TW Check=0\r\nFlow Hydrograph Slope= 0.001 \r\nDSS Path=\r\n\
                Use DSS=False\r\nUse Fixed Start Time=False\r\nFixed Start Date/Time=,\r\n\
                Is Critical Boundary=False\r\nCritical Boundary Flow=\r\n";
    [
        "Flow Title=Demo flow\r\nProgram Version=6.60\r\nUse Restart= 0 \r\n",
        &block("West", flow),
        &block("East", "Friction Slope=0.002,0\r\n"),
        &block("Middle", flow),
        "Precipitation Mode=Disable\r\nMet BC=Precipitation|Mode=None\r\nTemperature=1300\r\n",
    ]
    .concat()
}

/// The outlet as a stage hydrograph with a constant stage.
fn stage_flow(tail: &str) -> String {
    let stage = format!(
        "Interval=1HOUR\r\nStage Hydrograph= 4 \r\n    11.5    11.5    11.5    11.5\r\n{tail}\
         Use DSS=False\r\n"
    );
    flow_text().replace("Friction Slope=0.002,0\r\n", &stage)
}

/// Faces in counter-clockwise order around each cell; the first cell to list one owns it.
struct Grid {
    points: Vec<[f64; 2]>,
    faces: Vec<[usize; 2]>,
    cells: Vec<[usize; 2]>,
    rings: Vec<Vec<(usize, i32)>>,
}

fn grid() -> Grid {
    let at = |x: usize, y: usize| y * (NX + 1) + x;
    let points = (0..(NX + 1) * (NY + 1))
        .map(|p| [(p % (NX + 1)) as f64 * 10., (p / (NX + 1)) as f64 * 10.])
        .collect();
    let (mut faces, mut cells) = (Vec::new(), Vec::new());
    let mut rings = Vec::new();
    for cell in 0..NX * NY {
        let (x, y) = (cell % NX, cell / NX);
        let corners = [at(x, y), at(x + 1, y), at(x + 1, y + 1), at(x, y + 1)];
        let mut ring = Vec::new();
        for side in 0..4 {
            let edge = [corners[side], corners[(side + 1) % 4]];
            match faces.iter().position(|f| *f == [edge[1], edge[0]]) {
                Some(face) => {
                    let sides: &mut [usize; 2] = &mut cells[face];
                    sides[1] = cell;
                    ring.push((face, -1));
                }
                None => {
                    ring.push((faces.len(), 1));
                    faces.push(edge);
                    cells.push([cell, usize::MAX]);
                }
            }
        }
        rings.push(ring);
    }
    for (face, sides) in cells.iter_mut().enumerate() {
        if sides[1] == usize::MAX {
            sides[1] = rings.len();
            rings.push(vec![(face, -1)]);
        }
    }
    Grid {
        points,
        faces,
        cells,
        rings,
    }
}

impl Grid {
    /// Rows of `External Faces` or `Internal Faces` for a chain of grid points.
    fn chain(&self, line: f64, points: &[[f64; 2]], stations: Option<f64>) -> Vec<Cell> {
        let mut out = Vec::new();
        let index = |p: &[f64; 2]| self.points.iter().position(|q| q == p).unwrap();
        for (at, pair) in points.windows(2).enumerate() {
            let [a, b] = [index(&pair[0]), index(&pair[1])];
            let face = self
                .faces
                .iter()
                .position(|f| *f == [a, b] || *f == [b, a])
                .unwrap();
            let start = stations.map_or(f64::NAN, |s| s + 10. * at as f64);
            out.extend([line, face as f64, a as f64, b as f64, start, start + 10.].map(N));
        }
        out
    }
}

/// `start, count` rows and the flattened values.
fn listed(rows: &[Vec<Vec<f64>>]) -> (Vec<Cell>, Vec<Cell>) {
    let (mut info, mut values, mut next) = (Vec::new(), Vec::new(), 0);
    for row in rows {
        info.extend([N(next as f64), N(row.len() as f64)]);
        next += row.len();
        values.extend(row.iter().flatten().map(|v| N(*v)));
    }
    (info, values)
}

fn tables(release: Release) -> BTreeMap<String, Table> {
    let mesh = grid();
    let (total, cells) = (mesh.rings.len(), NX * NY);
    let bottom = |c: usize| 7. + (c % NX) as f64 * -0.25;
    let mut out = BTreeMap::new();
    let mut add = |name: String, kind: &'static str, columns: usize, cells: Vec<Cell>| {
        out.insert(
            name,
            Table {
                kind,
                columns,
                cells,
                units: &[],
            },
        );
    };
    let shared = |name: &str| format!("/Geometry/2D Flow Areas/{name}");
    let area = |name: &str| format!("{AREA}/{name}");
    let flat = |points: &[[f64; 2]]| numbers(points.as_flattened());
    let pairs = |rows: &[[usize; 2]]| -> Vec<Cell> {
        rows.iter().flatten().map(|v| N(*v as f64)).collect()
    };

    add(
        shared("Attributes"),
        "Name:S,Locked:u1,Mann:f4,Multiple Face Mann n:u1,Composite LC:u1,Cell Vol Tol:f4,\
         Cell Min Area Fraction:f4,Face Profile Tol:f4,Face Area Tol:f4,Face Conv Ratio:f4,\
         Laminar Depth:f4,Min Face Length Ratio:f4,Spacing dx:f4,Spacing dy:f4,Shift dx:f4,\
         Shift dy:f4,Cell Count:i4",
        0,
        [
            vec![S("Demo Area")],
            numbers(&[0., 0.06, 0., 0., 0.01, 0.01, 0.01, 0.01, 0.02, 0.2, 0.05]),
            numbers(&[10., 10., f64::NAN, f64::NAN, cells as f64]),
        ]
        .concat(),
    );
    add(shared("Cell Info"), "i4", 2, numbers(&[0, cells as i32]));
    add(shared("Cell Points"), "f8", 2, flat(&centers()));
    add(shared("Polygon Info"), "i4", 4, numbers(&[0, 5, 0, 1]));
    add(shared("Polygon Parts"), "i4", 2, numbers(&[0, 5]));
    let reversed: Vec<[f64; 2]> = RING.iter().rev().copied().collect();
    add(shared("Polygon Points"), "f8", 2, flat(&reversed));

    // Cells. Ghost cells follow the real ones.
    let mut middle = centers();
    for face in mesh.rings[cells..].iter().map(|ring| ring[0].0) {
        let [a, b] = mesh.faces[face].map(|p| mesh.points[p]);
        middle.push([(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.]);
    }
    add(area("Cells Center Coordinate"), "f8", 2, flat(&middle));
    add(
        area("Cells Center Manning's n"),
        "f4",
        0,
        (0..total)
            .map(|c| N(if c < 24 { [0.1, 0.05][c % 2] } else { 0.07 }))
            .collect(),
    );
    let rings: Vec<_> = mesh
        .rings
        .iter()
        .map(|ring| {
            ring.iter()
                .map(|(f, o)| vec![*f as f64, f64::from(*o)])
                .collect()
        })
        .collect();
    let (info, values) = listed(&rings);
    add(area("Cells Face and Orientation Info"), "i4", 2, info);
    add(area("Cells Face and Orientation Values"), "i4", 2, values);
    let mut corners = Vec::new();
    for ring in &mesh.rings {
        let mut row: Vec<f64> = match ring.as_slice() {
            [(face, _)] => mesh.faces[*face].map(|p| p as f64).to_vec(),
            ring => ring
                .iter()
                .map(|(f, o)| mesh.faces[*f][usize::from(*o < 0)] as f64)
                .collect(),
        };
        row.resize(4, -1.);
        corners.extend(numbers(&row));
    }
    add(area("Cells FacePoint Indexes"), "i4", 4, corners);
    let real = |value: f64, c: usize| N(if c < cells { value } else { f64::NAN });
    let bottoms = (0..total).map(|c| real(bottom(c), c)).collect();
    add(area("Cells Minimum Elevation"), "f4", 0, bottoms);
    let areas = (0..total)
        .map(|c| N(if c < cells { 100. } else { 0. }))
        .collect();
    add(area("Cells Surface Area"), "f4", 0, areas);
    let volumes: Vec<_> = (0..total)
        .map(|c| match c < cells {
            true => vec![vec![bottom(c), 0.], vec![bottom(c) + 1., 100.]],
            false => vec![],
        })
        .collect();
    let (info, values) = listed(&volumes);
    add(area("Cells Volume Elevation Info"), "i4", 2, info);
    add(area("Cells Volume Elevation Values"), "f4", 2, values);

    // Face points.
    let (mut at_faces, mut at_cells, mut edge) = (Vec::new(), Vec::new(), Vec::new());
    for point in 0..mesh.points.len() {
        let mut faces = Vec::new();
        let mut owners = std::collections::BTreeSet::new();
        for (face, ends) in mesh.faces.iter().enumerate() {
            if let Some(end) = ends.iter().position(|p| *p == point) {
                faces.push(vec![face as f64, [-1., 1.][end]]);
                owners.extend(mesh.cells[face]);
            }
        }
        edge.push(N(if owners.iter().any(|c| *c >= cells) {
            -1.
        } else {
            0.
        }));
        at_faces.push(faces);
        at_cells.push(owners.iter().map(|c| vec![*c as f64]).collect());
    }
    let (info, values) = listed(&at_faces);
    let name = "FacePoints Face and Orientation";
    add(area(&format!("{name} Info")), "i4", 2, info);
    add(area(&format!("{name} Values")), "i4", 2, values);
    let (info, values) = listed(&at_cells);
    add(area("FacePoints Cell Info"), "i4", 2, info);
    add(area("FacePoints Cell Index Values"), "i4", 0, values);
    add(area("FacePoints Coordinate"), "f8", 2, flat(&mesh.points));
    add(area("FacePoints Is Perimeter"), "i4", 0, edge);

    // Faces. The last one holds a middle vertex.
    let faces = mesh.faces.len();
    let curves = vec![vec![vec![9., 0., 0., 0.06], vec![10., 10., 12., 0.06]]; faces];
    let (info, values) = listed(&curves);
    add(area("Faces Area Elevation Info"), "i4", 2, info);
    add(area("Faces Area Elevation Values"), "f4", 4, values);
    add(area("Faces Cell Indexes"), "i4", 2, pairs(&mesh.cells));
    add(area("Faces FacePoint Indexes"), "i4", 2, pairs(&mesh.faces));
    let level = vec![N(9.); faces];
    add(area("Faces Low Elevation Centroid"), "f4", 0, level.clone());
    add(area("Faces Minimum Elevation"), "f4", 0, level);
    let mut normals = Vec::new();
    for ends in &mesh.faces {
        let [a, b] = ends.map(|p| mesh.points[p]);
        normals.extend([(b[1] - a[1]) / 10., -(b[0] - a[0]) / 10., 10.].map(N));
    }
    let name = "Faces NormalUnitVector and Length";
    add(area(name), "f4", 3, normals);
    let mut vertices = vec![vec![]; faces];
    let [a, b] = mesh.faces[faces - 1].map(|p| mesh.points[p]);
    vertices[faces - 1] = vec![vec![(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.]];
    let (info, values) = listed(&vertices);
    add(area("Faces Perimeter Info"), "i4", 2, info);
    add(area("Faces Perimeter Values"), "f8", 2, values);
    add(area("Perimeter"), "f8", 2, flat(&RING));
    if release == Release::V702 {
        let level = vec![N(9.); mesh.points.len()];
        add(area("FacePoints Elevation"), "f4", 0, level);
        let (info, values) = listed(&vec![vec![vec![0., 9.], vec![10., 9.]]; faces]);
        add(area("Faces Profile Info"), "i4", 2, info);
        add(area("Faces Profile Values"), "f4", 2, values);
    }

    // Feature lines.
    let mut polylines = |root: &str, lines: &[[[f64; 2]; 2]]| {
        let rows = |f: fn(f64) -> Vec<f64>| -> Vec<Cell> {
            (0..lines.len())
                .flat_map(|l| numbers(&f(l as f64)))
                .collect()
        };
        let (info, parts) = (rows(|l| vec![2. * l, 2., l, 1.]), rows(|_| vec![0., 2.]));
        add(format!("{root}/Polyline Info"), "i4", 4, info);
        add(format!("{root}/Polyline Parts"), "i4", 2, parts);
        let points = flat(lines.as_flattened());
        add(format!("{root}/Polyline Points"), "f8", 2, points);
    };
    let ridges = "/Geometry/2D Flow Area Break Lines";
    polylines(ridges, &[BREAK]);
    polylines(LINES, &[WEST, EAST, MIDDLE]);
    let ridge = [vec![S("Ridge")], numbers(&[10., f64::NAN, 0., 0.])].concat();
    let kind =
        "Name:S,Cell Spacing Near:f4,Cell Spacing Far:f4,Near Repeats:i4,Protection Radius:u1";
    add(format!("{ridges}/Attributes"), kind, 0, ridge);
    let mut lines = Vec::new();
    for (name, kind, length) in [
        ("West", "External", 30.),
        ("East", "External", 30.),
        ("Middle", "Internal", 36.),
    ] {
        lines.extend([S(name), S("Demo Area"), S(kind), N(length)]);
    }
    let kind = "Name:S,SA-2D:S,Type:S,Length:f4";
    add(format!("{LINES}/Attributes"), kind, 0, lines);
    let side = |x: f64| [10., 20., 30., 40., 50.].map(|y| [x, y]);
    let outer = [
        mesh.chain(0., &side(0.), Some(-5.)),
        mesh.chain(1., &side(80.), Some(-5.)),
    ];
    add(
        format!("{LINES}/External Faces"),
        FACE_ROW,
        0,
        outer.concat(),
    );
    let row = [20., 30., 40., 50., 60.].map(|x| [x, 30.]);
    let inner = mesh.chain(2., &row, None);
    add(format!("{LINES}/Internal Faces"), FACE_ROW, 0, inner);
    let crossed = [(26, 0., 8.), (27, 8., 18.), (28, 18., 28.), (29, 28., 36.)]
        .iter()
        .flat_map(|&(cell, start, end)| numbers(&[2., f64::from(cell), start, end]))
        .collect();
    let kind = "BC Line ID:i4,Cell Index:i4,Station Start:f4,Station End:f4";
    add(format!("{LINES}/Internal Cells"), kind, 0, crossed);

    // One calibration region.
    let region = |name: &str| format!("{REGIONS}/{name}");
    let name = vec![S("Reach"), S("Demo Area")];
    add(region("Attributes"), "Name:S,2D Area Name:S", 0, name);
    add(
        region("Calibration Table"),
        "Land Cover Name:S,Base Manning's n Value:f4,Reach:f4",
        0,
        vec![
            S("Woods"),
            N(0.12),
            N(0.1),
            S("Grass"),
            N(0.05),
            N(f64::NAN),
        ],
    );
    let of = |items: Vec<usize>| items.iter().flat_map(|i| [N(0.), N(*i as f64)]).collect();
    let held = |f: &usize| mesh.cells[*f].iter().filter(|c| **c < 24).count();
    let sides = |count| (0..faces).filter(|f| held(f) == count).collect();
    let (outer, inner) = (sides(1), sides(2));
    let kind = "Region ID:i4,Face Index:i4";
    add(region("External Faces"), kind, 0, of(outer));
    add(region("Internal Faces"), kind, 0, of(inner));
    let kind = "Region ID:i4,Cell Index:i4";
    add(region("Internal Cells"), kind, 0, of((0..24).collect()));
    add(region("Polygon Info"), "i4", 4, numbers(&[0, 4, 0, 1]));
    add(region("Polygon Parts"), "i4", 2, numbers(&[0, 4]));
    add(region("Polygon Points"), "f8", 2, flat(&REGION));

    add(VELOCITY.to_owned(), "f4", 0, vec![N(0.01); 2]);
    let mut nodes = [S(""), S(""), S(""), S("Demo Area"), S("2D Area"), N(8.)].to_vec();
    for station in ["100", "0"] {
        let reach = [S("Fake River"), S("Fake Reach"), S(station), S("")];
        nodes.extend(reach);
        nodes.extend([S("Cross Section"), N(1.)]);
    }
    let kind = "River:S,Reach:S,Station:S,Name:S,Type:S,Snet Type:i4";
    add(NODES.to_owned(), kind, 0, nodes);
    out.get_mut(VELOCITY).unwrap().units = &["1/ft^2"];
    for (name, units) in [
        ("Cells Volume Elevation Values", &["ft", "ft^3"][..]),
        (
            "Faces Area Elevation Values",
            &["ft", "ft^2", "ft", "s/m^(1/3)"],
        ),
        ("Faces Profile Values", &["ft", "ft"]),
    ] {
        if let Some(table) = out.get_mut(&format!("{AREA}/{name}")) {
            table.units = units;
        }
    }
    out
}

fn attributes(release: Release) -> BTreeMap<String, BTreeMap<String, Table>> {
    let value = |kind, cells| Table {
        kind,
        columns: 0,
        cells,
        units: &[],
    };
    let text = |text| value("S", vec![S(text)]);
    let mut out: BTreeMap<String, BTreeMap<String, Table>> = BTreeMap::new();
    let mut add = |group: &str, items: Vec<(&str, Table)>| {
        let items = items.into_iter().map(|(name, v)| (name.to_owned(), v));
        out.entry(group.to_owned()).or_default().extend(items);
    };
    add(
        "/",
        vec![
            ("File Type", text("HEC-RAS Results")),
            ("File Version", text(release.banner())),
            ("Units System", text("US Customary")),
        ],
    );
    let extents = || value("f8", numbers(&[0., 80., 0., 60.]));
    add(
        "/Geometry",
        vec![
            ("Complete Geometry", text("True")),
            ("Extents", extents()),
            ("Geometry Time", text("01Jan2026 00:00:00")),
            ("SI Units", text("False")),
            ("Title", text("Demo geometry")),
            ("Version", text(release.geometry_version())),
            ("Land Cover Filename", text("cover.hdf")),
        ],
    );
    let empty = crate::from_hex("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    let hash = || value("u1", numbers(empty.as_ref().unwrap()));
    let f4 = |v: f64| value("f4", vec![N(v)]);
    add(
        AREA,
        vec![
            ("Cell Average Size", f4(100.)),
            ("Cell Maximum Index", value("i4", numbers(&[47]))),
            ("Cell Maximum Size", f4(100.)),
            ("Cell Minimum Area Fraction", f4(0.01)),
            ("Cell Minimum Size", f4(100.)),
            ("Cell Volume Tolerance", f4(0.01)),
            ("Composite LC", value("u1", numbers(&[0]))),
            ("Connection Profile Hash", hash()),
            ("Data Date", text("01Jan2026 00:00:00")),
            ("Extents", extents()),
            ("Face Area Conveyance Ratio", f4(0.02)),
            ("Face Area Elevation Tolerance", f4(0.01)),
            ("Face Profile Tolerance", f4(0.01)),
            ("Infiltration Override Table Hash", hash()),
            ("Laminar Depth", f4(0.2)),
            ("Manning's n", f4(0.06)),
            ("Min Face Length Ratio", f4(0.05)),
            ("Multiple Face Mann n", value("u1", numbers(&[0]))),
            ("Property Tables LC Hash", hash()),
            ("Property Tables Last Computed", text("01JAN2026 02:00:00")),
            ("Version", text("1.0")),
        ],
    );
    if release == Release::V702 {
        add(
            AREA,
            vec![("Percent Impervious Override Table Hash", hash())],
        );
    }
    let count = |v: i32| value("i4", numbers(&[v]));
    for (group, items) in [
        ("2D Flow Areas", &[][..]),
        ("2D Flow Area Break Lines", &[]),
        ("Boundary Condition Lines", &[]),
        ("Land Cover (Manning's n)", &[]),
        ("Cross Sections", &[]),
        ("Cross Sections/Flow Distribution", &[]),
        ("Cross Sections/Property Tables", &[]),
        ("GeomPreprocess", &[]),
        ("GeomPreprocess/IBC_CON", &[("MSP", 0), ("NIBC", 0)]),
        ("GeomPreprocess/NODE2ICS", &[("NUM", 3)]),
        ("GeomPreprocess/Node Info", &[]),
        (
            "GeomPreprocess/Reach Connections",
            &[("NRCH", 1), ("NROW", 4)],
        ),
        ("GeomPreprocess/Skyline", &[("NROW", 4)]),
        ("GeomPreprocess/Storage Areas", &[]),
        ("GeomPreprocess/XSEC Properties", &[("ICS", 2)]),
        (
            "Structures",
            &[
                ("Bridge/Culvert Count", 0),
                ("Connection Count", 0),
                ("Has Bridge Opening (2D)", 0),
                ("Inline Structure Count", 0),
                ("Lateral Structure Count", 0),
            ],
        ),
        ("Structures/Property Tables", &[("NRCF", 0)]),
    ] {
        let items = items.iter().map(|(name, v)| (*name, count(*v))).collect();
        add(&format!("/Geometry/{group}"), items);
    }
    out
}

/// Everything the route derives from an admitted model.
struct Admitted {
    plan: plan::Plan,
    flow: Flow,
    faces: Vec<Option<Faces>>,
    schema: Value,
    dir: tempfile::TempDir,
}

impl Model {
    fn new(release: Release) -> Self {
        Self {
            release,
            plan: plan_text(),
            flow: flow_text(),
            geometry: geometry_text(),
            tables: tables(release),
            attrs: attributes(release),
        }
    }

    fn table(&mut self, name: &str) -> &mut Table {
        self.tables.get_mut(name).unwrap()
    }

    fn attr(&mut self, group: &str, name: &str, kind: &'static str, cells: Vec<Cell>) {
        let value = Table {
            kind,
            columns: 0,
            cells,
            units: &[],
        };
        let group = self.attrs.entry(group.to_owned()).or_default();
        group.insert(name.to_owned(), value);
    }

    /// Name an infiltration layer and add its tables. Returns their names.
    fn infiltration(&mut self) -> [&'static str; 6] {
        for name in ["/Geometry", AREA] {
            self.attr(name, "Infiltration Layername", "S", vec![S("Soils")]);
        }
        let group = format!("{AREA}/Infiltration");
        self.attrs.insert(group.clone(), BTreeMap::new());
        [
            ("Abstraction Ratio", "f4", NX * NY),
            ("Cell Center Classifications", "i4", NX * NY),
            ("Curve Number", "f4", NX * NY),
            ("Face Center Classifications", "i4", grid().faces.len()),
            ("Minimum Infiltration Rate", "f4", NX * NY),
            ("Properties", "Name:S,Value:f4", 0),
        ]
        .map(|(name, kind, count)| {
            let cells = match count {
                0 => vec![S("Abstraction"), N(0.2)],
                n => vec![N(1.); n],
            };
            let table = Table {
                kind,
                columns: 0,
                cells,
                units: &[],
            };
            self.tables.insert(format!("{group}/{name}"), table);
            name
        })
    }

    /// Write the model as HDF5, read it back and run every admission check.
    fn admit(&self) -> R<Admitted> {
        let document =
            |role, text: &str| Document::decode(role, text.replace('\0', "\r").into_bytes());
        let plan = plan::parse(&document("plan", &self.plan)?)?;
        let geometry = geometry_text::parse(&document("geometry", &self.geometry)?)?;
        let temp = tempfile::tempdir()?;
        let source = temp.path().join("source");
        fs::create_dir(&source)?;
        let mut encoder = Encoder {
            dir: &source,
            next: 0,
        };
        let mut encode = |name: &str, table: &Table| -> R<Value> {
            let (dtype, size, shape, raw) = table.field();
            encoder.data(name, shape, &dtype, size, &raw)
        };
        let mut groups = Vec::new();
        for (name, attrs) in &self.attrs {
            let attrs = attrs.iter().map(|(name, value)| encode(name, value));
            groups.push(group(name, attrs.collect::<R<_>>()?));
        }
        let mut datasets = Vec::new();
        for (name, table) in &self.tables {
            let mut attrs = Vec::new();
            if !table.units.is_empty() {
                let units = Table {
                    kind: if name == VELOCITY { "P" } else { "S" },
                    columns: 0,
                    cells: table.units.iter().map(|unit| S(unit)).collect(),
                    units: &[],
                };
                attrs.push(encode("Units", &units)?);
            }
            datasets.push(crate::dataset(encode(name, table)?, attrs));
        }
        let schema = json!({"groups": groups, "datasets": datasets, "hard_links": [[
            "/Geometry/GeomPreprocess/Property Tables", "/Geometry/Cross Sections/Property Tables"
        ]]});
        fs::write(source.join("s.json"), serde_json::to_vec(&schema)?)?;
        let (hdf, dir) = (temp.path().join("g.hdf"), temp.path().join("schema"));
        writer(&[&source.join("s.json"), &hdf])?;
        writer(&[Path::new("export"), &hdf, &dir])?;
        let schema = serde_json::from_slice(&fs::read(dir.join("schema.json"))?)?;
        let compiled = Compiled::read(&schema, &dir, &hdf, &geometry.area.name)?;
        assert_eq!(compiled.release, self.release);
        let (flow, faces) =
            super::admit(&compiled, &plan, &geometry, &document("flow", &self.flow)?)?;
        // The grid has no synthetic reach, which only a real preprocessor writes.
        let missing = compiled.synthetic_reach().unwrap_err().to_string();
        assert!(missing.contains("synthetic-reach tables"), "{missing}");
        Ok(Admitted {
            plan,
            flow,
            faces,
            schema,
            dir: temp,
        })
    }

    #[track_caller]
    fn refused(&self, wanted: &str) {
        match self.admit() {
            Ok(_) => panic!("admitted; expected a refusal with {wanted:?}"),
            Err(error) => assert_refusal(&*error, wanted),
        }
    }
}

#[track_caller]
pub(crate) fn assert_refusal(error: &(dyn std::error::Error + 'static), wanted: &str) {
    let found = error.to_string();
    assert!(error.is::<super::Refusal>(), "not a typed refusal: {found}");
    assert!(found.contains(wanted), "{found:?} lacks {wanted:?}");
}

pub(crate) fn writer(args: &[&Path]) -> R<()> {
    let args = args.iter().map(|arg| arg.as_os_str().to_owned());
    ras_commander_fast_precompute_writer::run(args).map_err(|error| error.to_string().into())
}

fn parse_plan(text: &str) -> R<plan::Plan> {
    plan::parse(&Document::decode("plan", text.as_bytes().to_vec())?)
}

/// One mutation of the 7.0.2 model per row, each refused with the given words.
#[track_caller]
fn refuse_each(cases: &[(&str, &dyn Fn(&mut Model))]) {
    let model = Model::new(Release::V702);
    for (wanted, change) in cases {
        let mut changed = model.clone();
        change(&mut changed);
        changed.refused(wanted);
    }
}

#[test]
fn both_releases_admit_the_demo_model_and_bind_its_lines() {
    for release in [Release::V702, Release::V66] {
        let found = Model::new(release).admit().unwrap();
        assert_eq!(found.flow.hydrographs(), 2);
        for faces in &found.faces[..2] {
            let faces = faces.as_ref().unwrap();
            assert_eq!(faces.faces.len(), 4);
            assert_eq!(faces.points.len(), 5);
            assert_eq!(faces.fractions, [0.5, 1., 1., 0.5]);
        }
        assert_ne!(found.faces[0], found.faces[1]);
        // The geometry alone binds an internal line.
        assert_eq!(found.faces[2], None);
    }
}

#[test]
fn external_faces_must_lie_on_their_authored_line() {
    let rows = format!("{LINES}/External Faces");
    let line = |m: &mut Model, row: usize, id: f64| m.table(&rows).cells[6 * row] = N(id);
    refuse_each(&[
        // The two lines exchange their whole face groups.
        ("not the perimeter face at the end", &|m| {
            m.table(&rows).cells.rotate_left(24);
            (0..8).for_each(|row| line(m, row, (row / 4) as f64));
        }),
        // Only the line numbers are exchanged.
        ("not grouped by line", &|m| {
            (0..8).for_each(|row| line(m, row, 1. - (row / 4) as f64));
        }),
        ("is not a mesh face", &|m| line(m, 7, 99.)),
        ("more than one external boundary row", &|m| {
            let last = m.table(&rows).cells[42..].to_vec();
            m.table(&rows).cells.extend(last);
        }),
        ("not the perimeter face at the end", &|m| {
            m.table(&rows).cells.drain(..6);
        }),
        ("does not continue the line", &|m| {
            m.table(&rows).cells.drain(6..12);
        }),
        ("fewer than two perimeter faces", &|m| {
            m.table(&rows).cells.drain(24..);
        }),
        ("does not continue the line", &|m| {
            m.table(&rows).cells[5] = N(7.);
        }),
        ("starts at station", &|m| {
            for row in 0..4 {
                for column in [4, 5] {
                    let station = 10. * (row + column) as f64 - 43.;
                    m.table(&rows).cells[6 * row + column] = N(station);
                }
            }
        }),
        // A face inside the mesh.
        ("not on the perimeter", &|m| {
            let points = [20., 30., 40.].map(|x| [x, 30.]);
            let chain = grid().chain(0., &points, Some(-5.));
            m.table(&rows).cells.splice(..24, chain);
        }),
        // The authored line moves to another side.
        ("point 1 differs", &|m| {
            m.geometry = m.geometry.replace("              -2", "              -3");
            m.geometry = m.geometry.replace("Position= -2 ", "Position= -3 ");
        }),
    ]);
}

#[test]
fn internal_lines_must_cross_their_cells() {
    let cells = format!("{LINES}/Internal Cells");
    let faces = format!("{LINES}/Internal Faces");
    let kind = format!("{LINES}/Attributes");
    let missing = format!("has no {cells}");
    let set = |m: &mut Model, at: usize, value: f64| m.table(&cells).cells[at] = N(value);
    refuse_each(&[
        ("does not cross compiled cell 0", &|m| {
            (0..4).for_each(|row| set(m, 4 * row + 1, 0.));
        }),
        ("does not cross compiled cell 34", &|m| set(m, 1, 34.)),
        ("does not continue the line", &|m| set(m, 5, 48.)),
        ("36 long but its cells cover 30", &|m| set(m, 15, 30.)),
        ("does not continue the line", &|m| {
            m.table(&cells).cells.drain(4..8);
        }),
        (&missing, &|m| {
            m.tables.remove(&cells);
        }),
        ("is not beside the line", &|m| {
            let points = [20., 30., 40.].map(|x| [x, 10.]);
            m.table(&faces).cells = grid().chain(2., &points, None);
        }),
        ("face chain does not end at the line", &|m| {
            m.table(&faces).cells.truncate(18);
        }),
        // An internal line relabelled as an external one, and the reverse.
        ("has internal cells or faces", &|m| {
            m.table(&kind).cells[10] = S("External");
        }),
        ("has external faces", &|m| {
            m.table(&kind).cells[2] = S("Internal");
        }),
        ("unknown type", &|m| m.table(&kind).cells[10] = S("Other")),
        ("supports a flow hydrograph only", &|m| {
            let at = m.flow.find("Boundary Location").unwrap();
            let end = m.flow.find("Precipitation Mode").unwrap();
            let flow = &flow_text()[at..];
            let flow = &flow[..flow[1..].find("Boundary Location").unwrap() + 1];
            let blocks = [
                flow,
                &flow.replace("West  ", "East  "),
                &block("Middle", "Friction Slope=0.002,0\r\n"),
            ];
            m.flow.replace_range(at..end, &blocks.concat());
        }),
    ]);
}

#[test]
fn compiled_tables_must_match_the_geometry_text() {
    let area = |name: &str| format!("{AREA}/{name}");
    let values = area("Cells Volume Elevation Values");
    let info = area("Cells Volume Elevation Info");
    let missing = format!("has no {values}");
    let settings = "/Geometry/2D Flow Areas/Attributes";
    let infiltration = area("Infiltration");
    let curve = format!("has no {infiltration}/Abstraction Ratio");
    refuse_each(&[
        (&missing, &|m| {
            m.tables.remove(&values);
        }),
        ("volume table of cell 0", &|m| {
            m.table(&info).cells[1] = N(0.);
            m.table(&values).cells.drain(..4);
            for at in (2..96).step_by(2) {
                m.table(&info).cells[at] = N((at - 2) as f64);
            }
        }),
        ("Values holds a nonfinite value in row 6", &|m| {
            m.table(&values).cells[13] = N(f64::NAN);
        }),
        ("cell centers point 1 differs", &|m| {
            m.table(&area("Cells Center Coordinate")).cells[0] = N(6.);
        }),
        ("cell points point 2 differs", &|m| {
            m.table("/Geometry/2D Flow Areas/Cell Points").cells[2] = N(0.);
        }),
        ("Multiple Face Mann n on", &|m| {
            m.table(settings).cells[3] = N(1.);
        }),
        ("Composite LC on", &|m| {
            m.attr(AREA, "Composite LC", "u1", vec![N(1.)]);
        }),
        (&curve, &|m| {
            m.attrs.insert(infiltration.clone(), BTreeMap::new());
            m.attr(AREA, "Infiltration Layername", "S", vec![S("Soils")]);
        }),
        ("records an override table", &|m| {
            let hash = vec![N(7.); 32];
            m.attr(AREA, "Infiltration Override Table Hash", "u1", hash);
        }),
        ("default Manning's n is 0.09", &|m| {
            m.geometry = m.geometry.replace("Mannings=0.06", "Mannings=0.09");
        }),
        ("Manning's n of \"Woods\"", &|m| {
            m.geometry = m.geometry.replace("Woods,0.1", "Woods,0.2");
        }),
        ("not in its calibration table", &|m| {
            m.table(&area("Cells Center Manning's n")).cells[5] = N(0.5);
        }),
        ("Spacing dx is 20", &|m| {
            m.geometry = m.geometry.replace("Data=,,10,10", "Data=,,20,10");
        }),
        ("breakline 1 (\"Ridge\") differs", &|m| {
            m.geometry = m.geometry.replace("CellSize Min=10", "CellSize Min=5");
        }),
        ("unexpected Snet Type", &|m| m.table(NODES).cells[5] = N(1.)),
        ("does not own face", &|m| {
            m.table(&area("Cells Face and Orientation Values")).cells[0] = N(1.);
        }),
        ("has surface area", &|m| {
            m.table(&area("Cells Surface Area")).cells[4] = N(90.);
        }),
        ("profile of face 2", &|m| {
            m.table(&area("Faces Profile Values")).cells[9] = N(8.);
        }),
        ("unknown dataset /Geometry/Pumps", &|m| {
            let pumps = m.tables[&info].clone();
            m.tables.insert("/Geometry/Pumps".into(), pumps);
        }),
        ("unknown group /Geometry/Pipes", &|m| {
            m.attrs.insert("/Geometry/Pipes".into(), BTreeMap::new());
        }),
        ("unknown attribute /Geometry @Later", &|m| {
            m.attr("/Geometry", "Later", "i4", vec![N(1.)]);
        }),
        ("unknown preprocessing marker", &|m| {
            let name = crate::geometry_source::FAST_PREPROCESS_PRODUCER;
            m.attr("/", name, "S", vec![S("other tool")]);
        }),
        ("the compiled geometry is from", &|m| {
            m.attr("/", "File Version", "S", vec![S("HEC-RAS 7.0.1 June 2026")]);
        }),
    ]);
}

#[test]
fn hidden_and_repeated_records_are_refused() {
    // A NUL stands for a bare carriage return, so the fixture stays readable.
    refuse_each(&[
        ("plan text line 89 holds a bare carriage return", &|m| {
            m.plan = m.plan.replace(",,,", ",,,\0UNET D2 Theta=0.6");
        }),
        ("holds a bare carriage return", &|m| {
            m.flow = m.flow.replace("=1300", "=1300\0Use Restart=1");
        }),
        ("holds a bare carriage return", &|m| {
            m.geometry = m.geometry.replace("=0.06", "=0.06\0Pump Station=P");
        }),
        ("duplicate plan record UNET Theta=", &|m| {
            m.plan += "UNET Theta=0.6\r\n";
        }),
        ("duplicate 2D area plan record UNET D2 Cores=", &|m| {
            m.plan += "UNET D2 Cores = 0\r\n";
        }),
        ("duplicate boundary East record Friction Slope=", &|m| {
            let card = "Friction Slope=0.002,0\r\n";
            m.flow = m.flow.replace(card, &card.repeat(2));
        }),
        ("boundary West is defined more than once", &|m| {
            m.flow += &block("West", "Friction Slope=0.002,0\r\n");
        }),
        ("expected BC Line Middle Position=", &|m| {
            let card = "BC Line Start Position= -2 , 15 \r\n";
            m.geometry = m.geometry.replace(card, &card.repeat(2));
        }),
        ("boundary line East is repeated", &|m| {
            m.geometry = m.geometry.replace("Name=West", "Name=East");
        }),
        ("unmatched description delimiter", &|m| {
            m.plan += "BEGIN GEOM DESCRIPTION:\r\nPS Cores=1\r\nEND DESCRIPTION:\r\n";
        }),
        ("description has no END DESCRIPTION:", &|m| {
            m.plan += "BEGIN DESCRIPTION:\r\nUNET D2 Theta=0.6\r\n";
        }),
    ]);
}

#[test]
fn unknown_records_and_unsupported_values_are_refused_by_name() {
    refuse_each(&[
        ("unknown plan record Later= on line 90", &|m| {
            m.plan += "Later=0\r\n";
        }),
        ("unknown plan record \"Mixed Flow\"", &|m| {
            m.plan += "Mixed Flow\r\n";
        }),
        ("unknown flow record Later=", &|m| m.flow += "Later=0\r\n"),
        ("unknown geometry record \"Later=0\"", &|m| {
            m.geometry += "Later=0\r\n";
        }),
        ("LCMann Table=1 is not supported", &|m| {
            m.geometry = m.geometry.replace("LCMann Table=0", "LCMann Table=1");
        }),
        ("UNET D2 Equation=1 is not supported", &|m| {
            m.plan = m.plan.replace("D2 Equation= 0", "D2 Equation= 1");
        }),
        ("Run Sediment=-1 is not supported", &|m| {
            m.plan = m.plan.replace("Run Sediment= 0", "Run Sediment=-1");
        }),
        ("Mapping Interval=60MIN is not a standard", &|m| {
            m.plan = m
                .plan
                .replace("Mapping Interval=1HOUR", "Mapping Interval=60MIN");
        }),
        ("ends at or before its start", &|m| {
            m.plan = m.plan.replace("0300", "0000");
        }),
        ("Precipitation Mode=Enable", &|m| {
            m.flow = m.flow.replace("Mode=Disable", "Mode=Enable");
        }),
        ("Use DSS=True", &|m| {
            m.flow = m.flow.replacen("Use DSS=False", "Use DSS=True", 1);
        }),
        ("is not a plain decimal number", &|m| {
            m.flow = m.flow.replacen("     100", "   1e-99", 1);
        }),
        ("ordinate -100 is out of range", &|m| {
            m.flow = m.flow.replacen("     100", "    -100", 1);
        }),
        ("not a slope between 0 and 1", &|m| {
            m.flow = m.flow.replace("0.002,0", "1.00000001,0");
        }),
        ("do not cover the simulation window", &|m| {
            m.plan = m.plan.replace("0300", "0400");
        }),
        ("has no boundary line in the geometry", &|m| {
            m.flow = m.flow.replace("East  ", "Else  ");
        }),
        ("Middle has no flow boundary", &|m| {
            let at = m.flow.rfind("Boundary Location").unwrap();
            let end = m.flow.find("Precipitation").unwrap();
            m.flow.replace_range(at..end, "");
        }),
    ]);
}

#[test]
fn titles_cannot_pose_as_sidecar_sections() {
    for title in [
        "Computational Time Window",
        "hydrograph data",
        "Breach Data x",
    ] {
        let text = plan_text().replace("Title=Demo plan", &format!("Title={title}"));
        assert_refusal(
            &*parse_plan(&text).unwrap_err(),
            "collides with the sidecar",
        );
        let text = plan_text().replace("Identifier=Demo", &format!("Identifier={title}"));
        assert_refusal(
            &*parse_plan(&text).unwrap_err(),
            "collides with the sidecar",
        );
        let project = format!("Proj Title={title}\nEnglish Units\nDefault Exp/Contr=0.3,0.1\n");
        let project = Document::decode("project", project.into_bytes()).unwrap();
        let error = super::project(&project, &[]).err().unwrap();
        assert_refusal(&*error, "collides with the sidecar");
    }
}

#[test]
fn project_records_are_on_the_known_list() {
    let read = |tail: &str| {
        let text = format!("Proj Title=Demo\nDefault Exp/Contr=0.3,0.1\nGeom File=g01\n{tail}");
        super::project(
            &Document::decode("project", text.into_bytes()).unwrap(),
            &[],
        )
    };
    let project = read("English Units\n").unwrap();
    assert_eq!(project.losses, ("0.3".to_owned(), "0.1".to_owned()));
    for (tail, wanted) in [
        ("SI Units\n", "unknown project record"),
        ("", "US Customary"),
        ("English Units\nLater=1\n", "unknown project record"),
        (
            "English Units\nProj Title=Two\n",
            "duplicate project record",
        ),
    ] {
        assert_refusal(&*read(tail).err().unwrap(), wanted);
    }
}

#[test]
fn core_counts_agree_between_the_staged_plan_and_the_hdf() {
    let text = plan_text();
    let cores = |text: &str, release, requested, host| {
        parse_plan(text).unwrap().cores(release, requested, host)
    };
    // An automatic card resolves to the target host in 7.0.2 and stays automatic in 6.6.
    for host in [1, 6, 96] {
        let found = cores(&text, Release::V702, None, host).unwrap();
        assert_eq!((found.one_d, found.mesh), (host as i32, host as i32));
        assert_eq!(found.rewrite, None);
    }
    let found = cores(&text, Release::V66, None, 12).unwrap();
    assert_eq!((found.one_d, found.mesh), (0, 0));

    // An explicit card is written as authored, or refused.
    let two = text.replace("Cores= 0", "Cores= 2");
    let found = cores(&two, Release::V702, None, 4).unwrap();
    assert_eq!((found.one_d, found.mesh), (2, 2));
    for (text, release, requested, host) in [
        (&two, Release::V702, None, 1),
        (&two, Release::V66, None, 8),
        (&text, Release::V702, Some(9), 8),
        (&text, Release::V66, Some(2), 8),
    ] {
        let error = cores(text, release, requested, host).unwrap_err();
        let refusal = error.downcast_ref::<super::Refusal>().unwrap();
        assert_eq!(refusal.key, "host.processors");
    }
    let split = text.replacen("UNET D2 Cores= 0", "UNET D2 Cores= 3", 1);
    assert_refusal(&*parse_plan(&split).unwrap_err(), "disagree");

    // An override reaches every spelling of the card.
    let spaced = text.replacen("UNET D2 Cores= 0", "UNET D2 Cores =0", 1);
    for count in [1, 5] {
        let plan = parse_plan(&spaced).unwrap();
        let found = plan.cores(Release::V702, Some(count), 8).unwrap();
        let staged = plan::staged(&plan, spaced.as_bytes(), found.rewrite).unwrap();
        let staged = String::from_utf8(staged).unwrap();
        assert_eq!(staged.matches(&format!("= {count} \r\n")).count(), 3);
        assert!(staged.contains("UNET D2 Cores = "));
        let copy = parse_plan(&staged).unwrap();
        assert_eq!((copy.d1_cores, copy.d2_cores), (found.one_d, found.mesh));
    }
    let plan = parse_plan(&text).unwrap();
    let staged = plan::staged(&plan, text.as_bytes(), None).unwrap();
    assert_eq!(staged, text.as_bytes());
}

#[test]
fn sidecars_use_native_line_ends_and_layouts() {
    let plan = parse_plan(&plan_text()).unwrap();
    for (release, lines, flags) in [
        (Release::V702, 49, "       F       F       F"),
        (Release::V66, 59, ""),
    ] {
        let deck = decks::execution(release, &plan, 5, ("0.3", "0.1")).unwrap();
        let deck = String::from_utf8(deck).unwrap();
        assert_eq!(deck.matches("\r\n").count(), lines);
        assert_eq!(deck.matches('\n').count(), lines);
        assert_eq!(deck.matches('\r').count(), lines);
        assert!(deck.starts_with(release.banner()) && deck.contains(flags));

        let text = decks::boundary(release, &plan, "Demo", "Demo.dss", 2);
        let text = String::from_utf8(text).unwrap();
        assert!(text.starts_with(&format!("{}\r\n", release.banner())));
        assert_eq!(text.matches('\n').count(), text.matches("\r\n").count());
        assert_eq!(text.matches('\r').count(), text.matches("\r\n").count());
        assert!(text.contains("\r\nDemo.dss\r\nComputational Time Window\r\n"));
        assert!(text.contains("\r\nHydrograph Data\r\n       3\r\n"));
    }
}

/// Compile the plan HDF of an admitted model and open it.
fn compiled_plan(model: &Model, cores: plan::Cores) -> (tempfile::TempDir, hdf5_reader::Hdf5File) {
    let mut found = model.admit().unwrap();
    let dir = found.dir.path().join("schema");
    let labels = emit::Labels {
        project_title: "Demo".into(),
        project_path: "/home/user/two words/Demo.prj".into(),
        plan_file: "Demo.p01".into(),
        geometry_file: "Demo.g01".into(),
        geometry_title: "Demo geometry".into(),
        flow_file: "Demo.u01".into(),
    };
    emit::append(
        &mut Encoder { dir: &dir, next: 0 },
        &mut found.schema,
        model.release,
        &found.plan,
        cores,
        &found.flow,
        &found.faces,
        &labels,
    )
    .unwrap();
    let hdf = found.dir.path().join("p.hdf");
    fs::write(dir.join("plan.json"), found.schema.to_string()).unwrap();
    writer(&[&dir.join("plan.json"), &hdf]).unwrap();
    super::read_back(&hdf, model.release, cores).unwrap();
    let wrong = plan::Cores {
        mesh: cores.mesh + 1,
        ..cores
    };
    assert!(super::read_back(&hdf, model.release, wrong).is_err());
    let file = hdf5_reader::Hdf5File::open(&hdf).unwrap();
    (found.dir, file)
}

#[test]
fn stage_outlets_replace_normal_depth_on_the_same_faces() {
    const CONDITIONS: &str = "/Event Conditions/Unsteady/Boundary Conditions";
    let cores = plan::Cores {
        one_d: 1,
        mesh: 1,
        rewrite: None,
    };
    let east = "2D: Demo Area BCLine: East";
    let explicit = "Stage Hydrograph Use Initial Stage=";
    for (release, tail, wanted) in [
        (Release::V702, String::new(), "True"),
        (Release::V702, format!("{explicit}-1\r\n"), "True"),
        (Release::V66, String::new(), "True"),
        (Release::V66, format!("{explicit}-1\r\n"), "True"),
        (Release::V66, format!("{explicit}0\r\n"), "False"),
    ] {
        let depth = Model::new(release);
        let mut stage = depth.clone();
        stage.flow = stage_flow(&tail);
        assert_eq!(stage.admit().unwrap().flow.hydrographs(), 3);
        let (_keep, a) = compiled_plan(&depth, cores);
        let (_keep_too, b) = compiled_plan(&stage, cores);
        let old = a
            .dataset(&format!("{CONDITIONS}/Normal Depths/{east}"))
            .unwrap();
        let new = b
            .dataset(&format!("{CONDITIONS}/Stage Hydrographs/{east}"))
            .unwrap();
        assert!(b.group(&format!("{CONDITIONS}/Normal Depths")).is_err());
        for name in ["Face Fraction", "Face Indexes", "Face Point Indexes"] {
            let raw = |d: &hdf5_reader::Dataset| d.attribute(name).unwrap().raw_data.clone();
            assert_eq!(raw(&old), raw(&new), "{name}");
        }
        let text = |name: &str| new.attribute(name).unwrap().read_string().unwrap();
        assert_eq!(text("Use Initial Stage"), wanted);
        assert_eq!(text("Data Type"), "INST-VAL");
        assert_eq!(new.shape(), [4, 2]);
        // Only 6.6 labels the water surface of a normal-depth line.
        assert_eq!(old.attribute("BC Line WS").is_ok(), release == Release::V66);

        let parameters = b.group("/Plan Data/Plan Parameters").unwrap();
        let mode = parameters.attribute("Reproducibility Mode");
        match release {
            Release::V702 => assert_eq!(mode.unwrap().raw_data, 0_i32.to_le_bytes()),
            Release::V66 => assert!(mode.is_err()),
        }
        let middle = format!("{CONDITIONS}/Flow Hydrographs/2D: Demo Area BCLine: Middle");
        assert!(
            b.dataset(&middle)
                .unwrap()
                .attribute("Face Indexes")
                .is_err()
        );
    }
}

#[test]
fn stage_outlets_outside_the_native_evidence_are_refused() {
    let mut model = Model::new(Release::V702);
    model.flow = stage_flow("Stage Hydrograph Use Initial Stage=0\r\n");
    model.refused("no HEC-RAS 7.0.2 evidence");
    model.flow = stage_flow("Stage Hydrograph Use Initial Stage=2\r\n");
    model.refused("Use Initial Stage=2");
    model.flow = stage_flow("Friction Slope=0.002,0\r\n");
    model.refused("Friction Slope= is combined");
    model.flow = stage_flow("Stage Hydrograph TW Check=1\r\n");
    model.refused("TW Check=1");
    model.flow = stage_flow("").replace("    11.5    11.5", "    11.5        ");
    model.refused("is not a plain decimal number");
    // A second outlet beside the stage outlet.
    let flow = stage_flow("");
    let at = flow.rfind("Boundary Location").unwrap();
    let end = flow.find("Precipitation Mode").unwrap();
    let mut two = flow.clone();
    two.replace_range(at..end, &block("Middle", "Friction Slope=0.002,0\r\n"));
    model.flow = two;
    model.refused("only as the single outlet");
    // Only a constant stage has a 7.0.2 capture. A varying one has several in 6.6.
    let varying = stage_flow("").replacen("    11.5", "    -1.5", 1);
    model.flow = varying.clone();
    model.refused("a varying Stage Hydrograph= has no HEC-RAS 7.0.2 evidence");
    // A stage below the datum is a stage in both releases; a negative inflow is not an inflow.
    model.flow = stage_flow("").replace("    11.5", "    -1.5");
    model.admit().unwrap();
    let mut model = Model::new(Release::V66);
    model.flow = varying;
    let found = model.admit().unwrap();
    let Forcing::Stage { rows, .. } = &found.flow.boundaries[1].forcing else {
        panic!("East is not a stage outlet");
    };
    assert_eq!(rows[..4], [0., -1.5, 3600. / 86_400., 11.5]);
}

#[test]
fn project_paths_keep_spaces_and_posix_separators() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("two words").join("Demo.prj");
    let found = super::runtime_project(Release::V702, &project).unwrap();
    assert!(found.ends_with("Demo.prj") && found.contains("two words"));
    assert_eq!(Path::new(&found), std::path::absolute(&project).unwrap());
    let accented = dir.path().join("caf\u{e9}").join("Demo.prj");
    let error = super::runtime_project(Release::V702, &accented).unwrap_err();
    assert_refusal(&*error, "not printable ASCII");
}

/// The west line and its compiled copy at another distance from the perimeter.
fn move_west(m: &mut Model, x: f64) {
    for (from, to) in [
        ("              -2", format!("{x:>16}")),
        ("Position= -2 ", format!("Position= {x} ")),
    ] {
        assert!(m.geometry.contains(from));
        m.geometry = m.geometry.replace(from, &to);
    }
    let points = &mut m.table(&format!("{LINES}/Polyline Points")).cells;
    (points[0], points[2]) = (N(x), N(x));
}

#[test]
fn an_external_line_must_run_along_the_perimeter() {
    // The text and the compiled geometry agree, and the faces are still the nearest ones.
    refuse_each(&[
        ("West runs inside the 2D flow area", &|m| move_west(m, 4.)),
        ("West runs inside the 2D flow area", &|m| move_west(m, 0.5)),
        ("West runs 3.000 from the perimeter", &|m| move_west(m, -3.)),
        ("West runs 1000.000 from", &|m| move_west(m, -1000.)),
    ]);
    for x in [-1., 0.] {
        let mut model = Model::new(Release::V702);
        move_west(&mut model, x);
        model.admit().unwrap();
    }
}

#[test]
fn an_internal_line_visits_each_cell_and_face_once_and_in_order() {
    let cells = format!("{LINES}/Internal Cells");
    let faces = format!("{LINES}/Internal Faces");
    refuse_each(&[
        // Forward, backward and forward again over the first face.
        ("lists face", &|m| {
            let table = m.table(&faces);
            let first = table.cells[..6].to_vec();
            let mut back = first.clone();
            back.swap(2, 3);
            table.cells.splice(..0, [first, back].concat());
        }),
        // Around a cell and back to a face point already met.
        ("face chain turns back", &|m| {
            let points = [
                [20., 30.],
                [30., 30.],
                [40., 30.],
                [40., 40.],
                [30., 40.],
                [30., 30.],
            ];
            m.table(&faces).cells = grid().chain(2., &points, None);
        }),
        // A step against the direction of the line.
        ("face chain turns back", &|m| {
            let points = [[20., 30.], [30., 30.], [40., 30.], [40., 40.], [30., 40.]];
            m.table(&faces).cells = grid().chain(2., &points, None);
        }),
        ("nonfinite Station End in row 3", &|m| {
            m.table(&cells).cells[15] = N(f64::NAN);
        }),
        ("nonfinite Station Start in row 0", &|m| {
            m.table(&cells).cells[2] = N(f64::NAN);
        }),
        // One crossing written as two rows.
        ("lists cell 26 more than once", &|m| {
            let table = m.table(&cells);
            let mut first = table.cells[..4].to_vec();
            first[3] = N(4.);
            table.cells[2] = N(4.);
            table.cells.splice(..0, first);
        }),
        // The station of one crossing moves in both cells, by a foot and by less than an inch.
        ("does not cross compiled cell 26", &|m| {
            m.table(&cells).cells[3] = N(9.);
            m.table(&cells).cells[6] = N(9.);
        }),
        (
            "does not pass from cell 26 to cell 27 at station 7.94",
            &|m| {
                m.table(&cells).cells[3] = N(7.95);
                m.table(&cells).cells[6] = N(7.95);
            },
        ),
        // The last 0.05 of the interval is in the next cell.
        (
            "does not cross compiled cell 26 at stations 0 to 8.05",
            &|m| {
                m.table(&cells).cells[3] = N(8.05);
                m.table(&cells).cells[6] = N(8.05);
            },
        ),
    ]);
}

/// Records as HEC-RAS 6.3.1 saves them, from a public HEC example: surface line rows padded to 48
/// characters, no minimum length ratio, and the face roughness switch written out.
fn saved_by_631(text: &str) -> String {
    let surface = coordinates("Storage Area Surface Line", &RING, 1);
    let padded: String = surface
        .split_inclusive("\r\n")
        .map(|line| match line.strip_suffix("\r\n") {
            Some(row) if !row.contains('=') => format!("{row:<48}\r\n"),
            _ => line.to_owned(),
        })
        .collect();
    let (ratio, switch) = (
        "2D Face Min Length Ratio=0.05\r\n",
        "2D Multiple Face Mann n=0\r\n",
    );
    for part in [&surface, ratio] {
        assert_eq!(text.matches(part).count(), 1, "{part}");
    }
    text.replace(&surface, &padded).replace(ratio, switch)
}

#[test]
fn geometry_text_saved_by_631_is_read_as_it_stands() {
    for release in [Release::V702, Release::V66] {
        let mut model = Model::new(release);
        model.geometry = saved_by_631(&model.geometry);
        model.admit().unwrap();
    }
}

#[test]
fn a_surface_line_row_may_end_in_spaces_only() {
    // The rows as the file holds them, spaces included.
    let row = "              0.              1.                ";
    let head =
        "Storage Area Surface Line= 4 \r\n              0.              0.                \r\n";
    let tail = "              1.              1.                \r\n              1.              0.                \r\n";
    let read = |row: &str| -> R<Vec<f64>> {
        let text = format!("{head}{row}\r\n{tail}");
        let document = Document::decode("geometry", text.into_bytes())?;
        let rows = super::text::records(&document, "BEGIN", "END")?;
        super::text::fixed_rows("record", &rows, &mut 1, 8, 16, 2, true)
    };
    let points = [0., 0., 0., 1., 1., 1., 1., 0.];
    assert_eq!(read(row).unwrap(), points);
    assert_eq!(read(&row[..32]).unwrap(), points);
    for broken in [
        "              0.              1.               7",
        "              0.              1.      1.        ",
        "              0.              1.               \u{a0}",
        // A row cut inside its last field, and one with a blank last field.
        "              0.              ",
        "              0.                                ",
    ] {
        let error = read(broken).unwrap_err();
        assert!(error.is::<super::Refusal>(), "{broken:?}: {error}");
    }
    // Tabs are control characters, and flow ordinates have no padding in native files.
    assert_refusal(
        &*read(&format!("{}\t", &row[..47])).unwrap_err(),
        "control character",
    );
    let mut model = Model::new(Release::V702);
    model.flow = model
        .flow
        .replacen("     100\r\n", "     100        \r\n", 1);
    model.refused("expected 4 fields of 8 characters");
}

#[test]
fn absent_or_zero_area_records_must_agree_with_the_compiled_geometry() {
    let mut base = Model::new(Release::V702);
    base.geometry = saved_by_631(&base.geometry);
    let settings = "/Geometry/2D Flow Areas/Attributes";
    let ratio = "2D Face Min Length Ratio (no record, so the default) is 0.05";
    let changes: [(&str, &dyn Fn(&mut Model)); 6] = [
        (ratio, &|m| {
            m.table(settings).cells[11] = N(0.1);
        }),
        (ratio, &|m| {
            m.attr(AREA, "Min Face Length Ratio", "f4", vec![N(0.1)]);
        }),
        ("Multiple Face Mann n on", &|m| {
            m.table(settings).cells[3] = N(1.);
        }),
        ("Multiple Face Mann n on", &|m| {
            m.attr(AREA, "Multiple Face Mann n", "u1", vec![N(1.)]);
        }),
        ("2D Multiple Face Mann n=-1 is not supported", &|m| {
            m.geometry = m.geometry.replace("Face Mann n=0", "Face Mann n=-1");
        }),
        ("found \"2D Multiple Face Mann n=0\"", &|m| {
            let card = "2D Multiple Face Mann n=0\r\n";
            m.geometry = m.geometry.replace(card, &card.repeat(2));
        }),
    ];
    for (wanted, change) in changes {
        let mut model = base.clone();
        change(&mut model);
        model.refused(wanted);
    }
    // Each record stands on its own.
    for (from, to) in [
        ("2D Multiple Face Mann n=0\r\n", ""),
        (
            "2D Multiple Face Mann n=0\r\n",
            "2D Face Min Length Ratio=0.05\r\n2D Multiple Face Mann n=0\r\n",
        ),
    ] {
        let mut model = base.clone();
        model.geometry = model.geometry.replace(from, to);
        model.admit().unwrap();
    }
}

#[test]
fn the_post_processor_switch_changes_no_solver_input() {
    // The records as HEC-RAS writes them, with their trailing spaces.
    let text = |card: &str| {
        let base = plan_text();
        let found = base.replace(
            "Run Sediment= 0\r\n",
            &format!("{card}\r\nRun Sediment= 0\r\n"),
        );
        assert_ne!(base, found);
        found
    };
    let (off, on) = (text("Run PostProcess= 0 "), text("Run PostProcess=-1 "));
    let outputs = |text: &str| {
        let plan = parse_plan(text).unwrap();
        let sidecars = [Release::V702, Release::V66].map(|release| {
            (
                decks::execution(release, &plan, 5, ("0.3", "0.1")).unwrap(),
                decks::boundary(release, &plan, "Demo", "Demo.dss", 2),
            )
        });
        // The plan HDF is written from this structure alone. It also holds the lines of the core cards.
        (format!("{plan:?}"), sidecars)
    };
    assert_eq!(outputs(&off).1, outputs(&plan_text()).1);
    assert_eq!(outputs(&on), outputs(&off));
    // The plan copy keeps the author's record.
    let copy = plan::staged(&parse_plan(&on).unwrap(), on.as_bytes(), None).unwrap();
    assert_eq!(copy, on.as_bytes());

    for release in [Release::V702, Release::V66] {
        let mut model = Model::new(release);
        model.plan = on.clone();
        model.admit().unwrap();
        for value in ["1", "-2", "True", ""] {
            model.plan = text(&format!("Run PostProcess={value}"));
            model.refused("Run PostProcess=");
        }
    }
}

#[test]
fn a_hydrograph_that_misses_the_window_is_reported_in_hours() {
    let mut model = Model::new(Release::V702);
    model.plan = model.plan.replace("01JAN2020,0300", "01JAN2020,2400");
    model.refused("Flow Hydrograph=4 ordinates do not cover the simulation window exactly: at Interval=1HOUR they span 3 hours, the window is 24 hours");
    for (seconds, text) in [(0, "0"), (1800, "0.5"), (8400, "2.333"), (36_000, "10")] {
        assert_eq!(super::flow::hours(seconds), text);
    }
}

/// Give the internal line another course, other cells with their end stations, and a face chain.
fn move_middle(line: &[[f64; 2]], cells: &[(i32, f64)], chain: &[[f64; 2]]) -> Model {
    let mut m = Model::new(Release::V702);
    let arc = |line: &[[f64; 2]]| coordinates("BC Line Arc", line, 2);
    let mut texts = vec![(arc(&MIDDLE), arc(line))];
    let last = line.len() - 1;
    for (key, end, new) in [("Start", 0, 0), ("Middle", 0, 0), ("End", 1, last)] {
        let card = |p: [f64; 2]| format!("BC Line {key} Position= {} , {} ", p[0], p[1]);
        texts.push((card(MIDDLE[end]), card(line[new])));
    }
    for (old, new) in texts {
        assert_eq!(m.geometry.matches(&old).count(), 1, "{old}");
        m.geometry = m.geometry.replace(&old, &new);
    }
    let points = &mut m.table(&format!("{LINES}/Polyline Points")).cells;
    points.truncate(8);
    points.extend(numbers(line.as_flattened()));
    let count = line.len() as f64;
    m.table(&format!("{LINES}/Polyline Info")).cells[9] = N(count);
    m.table(&format!("{LINES}/Polyline Parts")).cells[5] = N(count);
    let end = cells[cells.len() - 1].1;
    m.table(&format!("{LINES}/Attributes")).cells[11] = N(end);
    let (mut rows, mut start) = (Vec::new(), 0.);
    for &(cell, end) in cells {
        rows.extend(numbers(&[2., f64::from(cell), start, end]));
        start = end;
    }
    m.table(&format!("{LINES}/Internal Cells")).cells = rows;
    m.table(&format!("{LINES}/Internal Faces")).cells = grid().chain(2., chain, None);
    m
}

#[test]
fn an_internal_face_chain_has_a_face_of_every_crossed_cell() {
    // The line ends 2 past the corner between the last two cells. The chain stops at that corner
    // and has no face of the last cell, as in the native capture.
    let line = [[22., 32.], [52., 32.]];
    let cells = [(26, 8.), (27, 18.), (28, 28.), (29, 30.)];
    let row = [20., 30., 40., 50.].map(|x| [x, 30.]);
    move_middle(&line, &cells, &row).admit().unwrap();

    // A diagonal line clips a corner of cell 27 on its way from cell 26 to cell 35.
    let line = [[22., 31.], [39., 49.]];
    let total = 17_f64.hypot(18.);
    let cells = [(26, total * 8. / 17.), (27, total / 2.), (35, total)];
    let below = [[20., 30.], [30., 30.], [30., 40.], [30., 50.], [40., 50.]];
    move_middle(&line, &cells, &below).admit().unwrap();
    // This chain keeps to the other side: joined, advancing, with the same ends, and each of its
    // faces borders a crossed cell. It meets cell 27 at a corner only.
    let above = [[20., 30.], [20., 40.], [30., 40.], [30., 50.], [40., 50.]];
    move_middle(&line, &cells, &above).refused("its face chain has no face of crossed cell 27");
}

#[test]
fn a_line_may_cross_several_cells_around_the_point_where_its_chain_stops() {
    // Past the chain's last point (50, 30) the line crosses cell 21 and then cell 29. Both have that
    // point as a corner and neither has a face of the chain. Native HEC-RAS 7.0.2 and 6.6 write
    // such ends, with up to three cells.
    let line = [[22., 26.], [54., 30.4]];
    let total = 32_f64.hypot(4.4);
    let at = |x: f64| total * (x - 22.) / 32.;
    let crossing = 22. + 32. * 4. / 4.4;
    let ends = [at(30.), at(40.), at(50.), at(crossing), total];
    let cells: Vec<(i32, f64)> = [18, 19, 20, 21, 29].into_iter().zip(ends).collect();
    let mut row = [20., 30., 40., 50.].map(|x| [x, 30.]);
    move_middle(&line, &cells, &row).admit().unwrap();

    // The same line drawn the other way starts with the two cells.
    let stations = [0., ends[0], ends[1], ends[2], ends[3]];
    let turned: Vec<(i32, f64)> = [29, 21, 20, 19, 18]
        .into_iter()
        .zip(stations.into_iter().rev().map(|station| total - station))
        .collect();
    row.reverse();
    move_middle(&[line[1], line[0]], &turned, &row)
        .admit()
        .unwrap();

    // The run ends at the first cell without the point. This line crosses cells 35, 36 and 44 around
    // (40, 50), after clipping cell 27, which needs a face of the chain.
    let line = [[22., 31.], [43., 52.]];
    let cells = [(26, 8.), (27, 9.), (35, 18.), (36, 19.), (44, 21.)];
    let cells = cells.map(|(cell, x)| (cell, x * 2_f64.sqrt()));
    let below = [[20., 30.], [30., 30.], [30., 40.], [30., 50.], [40., 50.]];
    move_middle(&line, &cells, &below).admit().unwrap();
    let above = [[20., 30.], [20., 40.], [30., 40.], [30., 50.], [40., 50.]];
    move_middle(&line, &cells, &above).refused("its face chain has no face of crossed cell 27");
}

#[test]
fn stretches_of_a_line_apart_from_another_are_found_exactly() {
    let apart = |line: &[[f64; 2]], other: &[[f64; 2]], limit| {
        super::mesh::apart(line, other, limit)
            .iter()
            .map(|point| point.map(|v| (v * 1000.).round() / 1000.))
            .collect::<Vec<_>>()
    };
    let base = [[0., 0.], [10., 0.]];
    let none: [[f64; 2]; 0] = [];
    // Parallel, on the limit and past it.
    assert_eq!(apart(&[[1., 1.], [9., 1.]], &base, 1.), none);
    assert_eq!(apart(&[[1., 1.1], [9., 1.1]], &base, 1.), [[5., 1.1]]);
    // Round the end of the edge: 3 past it at a height of 4 is 5 away.
    assert_eq!(apart(&[[5., 4.], [13., 4.]], &base, 5.), none);
    assert_eq!(apart(&[[5., 4.], [15., 4.]], &base, 5.), [[14., 4.]]);
    // Across the edge: one stretch on each side of it.
    assert_eq!(
        apart(&[[5., -3.], [5., 3.]], &base, 1.),
        [[5., -2.], [5., 2.]]
    );
    // Two edges with a gap of 0.2 between their ranges, and none.
    let pair = |x: f64| [[0., 0.], [4., 0.], [4., 90.], [x, 90.], [x, 0.], [20., 0.]];
    assert_eq!(
        apart(&[[1., -1.], [19., -1.]], &pair(6.2), 1.4),
        [[5.1, -1.]]
    );
    assert_eq!(apart(&[[1., -1.], [19., -1.]], &pair(5.), 1.4), none);
    // A repeated vertex adds nothing, and a value that is not a number is never near.
    assert_eq!(apart(&[[1., 0.], [1., 0.], [2., 0.]], &base, 1.), none);
    assert_eq!(
        super::mesh::apart(&[[1., 0.], [f64::NAN, 0.]], &base, 1.).len(),
        1
    );
}

#[test]
fn an_internal_line_stays_inside_each_listed_cell() {
    // Cells 26 and 27 lie below y = 40, cell 34 above cell 26.
    let row = [20., 30., 40.].map(|x| [x, 40.]);
    let run = |line: &[[f64; 2]]| {
        let steps = line.windows(2);
        let total: f64 = steps
            .map(|s| (s[1][0] - s[0][0]).hypot(s[1][1] - s[0][1]))
            .sum();
        // The line is level where it passes from cell 26 to cell 27 and at its end.
        move_middle(line, &[(26, total - 8.), (27, total)], &row)
    };
    run(&[[22., 39.9], [38., 39.9]]).admit().unwrap();
    // A detour inside cell 26, and one that only touches its edge.
    for y in [39.5, 40.] {
        let line = [
            [22., 39.9],
            [22.5, 39.9],
            [23., y],
            [23.5, 39.9],
            [38., 39.9],
        ];
        run(&line).admit().unwrap();
    }
    // A short excursion into cell 34, between stations 0.6 and 1.9.
    let detour = [
        [22., 39.9],
        [22.5, 39.9],
        [23., 40.5],
        [23.5, 39.9],
        [38., 39.9],
    ];
    run(&detour).refused("Middle does not cross compiled cell 26 at stations 0 to 8.56");
    // Two vertices past the edge, and one far out of a long cell interval.
    let detour = [
        [22., 39.9],
        [25., 39.9],
        [25., 40.1],
        [25.1, 40.1],
        [25.1, 39.9],
        [38., 39.9],
    ];
    run(&detour).refused("Middle does not cross compiled cell 26");
}

#[test]
fn an_external_line_meets_no_narrow_spur_or_notch_of_the_perimeter() {
    let document = Document::decode("geometry", geometry_text().into_bytes()).unwrap();
    let mut text = geometry_text::parse(&document).unwrap();
    let along = |text: &geometry_text::Geometry, x: f64| {
        super::boundaries::along_perimeter("West", &[[x, 15.], [x, 45.]], text)
    };
    along(&text, -1.).unwrap();
    // The area reaches 3 out between y = 30.1 and 30.3. No even step along the line falls there.
    let spur = |depth: f64| {
        let mut ring = RING.to_vec();
        ring.splice(
            4..4,
            [[0., 30.3], [-depth, 30.3], [-depth, 30.1], [0., 30.1]],
        );
        ring
    };
    text.area.perimeter = spur(3.);
    let error = along(&text, -1.).unwrap_err();
    assert_refusal(&*error, "West runs inside the 2D flow area");
    // A shorter spur stays clear of the line.
    text.area.perimeter = spur(0.5);
    along(&text, -1.).unwrap();

    // The perimeter withdraws 5 between the same heights. The line passes the narrow mouth on the
    // perimeter, so only the faces are far from it.
    let line = [[0., 45.], [0., 15.]];
    let follow = |depth: f64| {
        let mut path = spur(-depth)[3..9].to_vec();
        path[0] = line[0];
        path[5] = line[1];
        super::boundaries::follow(&path, &line, 2.)
    };
    assert!(follow(0.));
    assert!(follow(1.9));
    assert!(!follow(5.));
}

#[test]
fn an_internal_face_chain_may_stop_level_with_the_end_of_the_line() {
    // (60, 40) is nearer to the end (58, 36), but (60, 30) is already level with it.
    let line = [[22., 33.], [58., 36.]];
    let total = 36_f64.hypot(3.);
    let at = |x: f64| total * (x - 22.) / 36.;
    let cells = [(26, at(30.)), (27, at(40.)), (28, at(50.)), (29, total)];
    let mut row = [20., 30., 40., 50., 60.].map(|x| [x, 30.]);
    move_middle(&line, &cells, &row).admit().unwrap();
    move_middle(&line, &cells, &row[..4]).refused("face chain does not end at the line");

    // It stops at the first such point. This chain goes on from (60, 30), which is both level with
    // the end and nearest to it, to (60, 40).
    let beyond = [&row[..], &[[60., 40.]]].concat();
    let level = [[22., 32.], [58., 32.]];
    let even = [(26, 8.), (27, 18.), (28, 28.), (29, 36.)];
    move_middle(&level, &even, &row).admit().unwrap();
    move_middle(&level, &even, &beyond).refused("face chain does not end at the line");

    // No native chain starts that way.
    let turned = [
        (29, total - at(50.)),
        (28, total - at(40.)),
        (27, total - at(30.)),
        (26, total),
    ];
    row.reverse();
    move_middle(&[line[1], line[0]], &turned, &row).refused("face chain does not end at the line");
}

#[test]
fn a_nonfinite_field_is_refused_unless_native_files_leave_it_blank() {
    let properties = format!("{AREA}/Infiltration/Properties");
    let mut base = Model::new(Release::V702);
    base.infiltration();
    base.admit().unwrap();
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let mut model = base.clone();
        model.table(&properties).cells[1] = N(value);
        model.refused(&format!("{properties} holds a nonfinite Value in row 0"));
    }
    // A blank is a NaN, never an infinity.
    for (table, at, field) in [
        ("/Geometry/2D Flow Areas/Attributes", 14, "Shift dx"),
        (
            "/Geometry/2D Flow Area Break Lines/Attributes",
            2,
            "Cell Spacing Far",
        ),
        (&format!("{LINES}/Internal Faces"), 4, "Station Start"),
        (&format!("{REGIONS}/Calibration Table"), 5, "Reach"),
    ] {
        let mut model = base.clone();
        let cell = &mut model.table(table).cells[at];
        assert!(matches!(cell, N(v) if v.is_nan()), "{table}");
        *cell = N(f64::INFINITY);
        model.refused(&format!("{table} holds a nonfinite {field}"));
    }
}

#[test]
fn a_nonfinite_number_in_any_table_is_refused() {
    let model = Model::new(Release::V702);
    let mut checked = 0;
    for (name, table) in &model.tables {
        let scalar = matches!(table.kind, "f4" | "f8") && name != VELOCITY;
        if !scalar {
            continue;
        }
        for value in [f64::NAN, f64::INFINITY] {
            let mut changed = model.clone();
            changed.table(name).cells[0] = N(value);
            let error = changed.admit().err().expect(name).to_string();
            assert!(
                error.contains(name) && error.contains("nonfinite"),
                "{error}"
            );
            checked += 1;
        }
    }
    // The normals, coordinates, elevations and hydraulic tables are all among them.
    assert!(checked >= 30, "{checked}");
    // Ghost cells have no bottom, as in native files.
    let bottoms = &model.tables[&format!("{AREA}/Cells Minimum Elevation")];
    assert!(matches!(bottoms.cells.last(), Some(N(v)) if v.is_nan()));
    // A blank is a NaN. An infinity is refused at every cell, also after a permitted NaN.
    let name = format!("{AREA}/Cells Minimum Elevation");
    let (first, last) = (48, bottoms.cells.len() - 1);
    assert!(matches!(bottoms.cells[first], N(v) if v.is_nan()));
    for at in [0, first, last] {
        for value in [f64::INFINITY, f64::NEG_INFINITY] {
            let mut changed = model.clone();
            changed.table(&name).cells[at] = N(value);
            changed.refused(&format!("{name} holds a nonfinite value in row {at}"));
        }
    }
    let mut changed = model.clone();
    changed.table(&name).cells[47] = N(f64::NAN);
    changed.refused(&format!("{name} holds a nonfinite value in row 47"));
}

#[test]
fn hydraulic_tables_start_empty_and_agree_with_the_terrain_profile() {
    let area = |name: &str| format!("{AREA}/{name}");
    let volumes = area("Cells Volume Elevation Values");
    refuse_each(&[
        // The same amount on every row keeps the table rising.
        ("volume table of cell 0 is missing or inconsistent", &|m| {
            m.table(&volumes).cells[1] = N(1.0e6);
            m.table(&volumes).cells[3] = N(1.0e6 + 100.);
        }),
        ("cell 0 grows faster than its surface area", &|m| {
            m.table(&volumes).cells[3] = N(1.0e6);
        }),
        ("volume table of cell 0 is missing or inconsistent", &|m| {
            m.table(&volumes).cells[3] = N(-1.);
        }),
        ("volume table of cell 0 is missing or inconsistent", &|m| {
            m.table(&volumes).cells[0] = N(6.);
        }),
        ("area table of face 0 is missing or inconsistent", &|m| {
            m.table(&area("Faces Area Elevation Values")).cells[1] = N(1.);
        }),
        ("area table of face 0 is missing or inconsistent", &|m| {
            m.table(&area("Faces Area Elevation Values")).cells[2] = N(20.);
        }),
        // Flat tables: nothing stored, or no way through, at any elevation.
        ("volume table of cell 0 is missing or inconsistent", &|m| {
            m.table(&volumes).cells[3] = N(0.);
        }),
        ("area table of face 0 is missing or inconsistent", &|m| {
            m.table(&area("Faces Area Elevation Values")).cells[5] = N(0.);
        }),
        // The demo faces are 10 long and their tables 1 deep.
        ("face 0 holds more than its length and depth", &|m| {
            m.table(&area("Faces Area Elevation Values")).cells[5] = N(1.0e6);
        }),
        ("face 0 holds more than its length and depth", &|m| {
            m.table(&area("Faces Area Elevation Values")).cells[5] = N(10.1);
        }),
        ("face point 0 has elevation 10009, the profile of", &|m| {
            m.table(&area("FacePoints Elevation")).cells[0] = N(10_009.);
        }),
        ("lower than the minimum elevation of its cell 0", &|m| {
            m.table(&volumes).cells[0] = N(9.5);
            m.table(&volumes).cells[2] = N(10.5);
            m.table(&area("Cells Minimum Elevation")).cells[0] = N(9.5);
        }),
    ]);
}

#[test]
fn table_units_must_be_us_customary() {
    let area = |name: &str| format!("{AREA}/{name}");
    refuse_each(&[
        ("Volume Elevation Values has Units [\"m\", \"m^3\"]", &|m| {
            m.table(&area("Cells Volume Elevation Values")).units = &["m", "m^3"];
        }),
        ("Volume Elevation Values has Units []", &|m| {
            m.table(&area("Cells Volume Elevation Values")).units = &[];
        }),
        ("Area Elevation Values has Units", &|m| {
            m.table(&area("Faces Area Elevation Values")).units = &["ft", "m^2", "ft", "s/m^(1/3)"];
        }),
        ("Profile Values has Units", &|m| {
            m.table(&area("Faces Profile Values")).units = &["ft", "m"];
        }),
        ("Velocity Factor has Units [\"1/m^2\"]", &|m| {
            m.table(VELOCITY).units = &["1/m^2"];
        }),
        ("Surface Area has Units [\"m^2\"], expected []", &|m| {
            m.table(&area("Cells Surface Area")).units = &["m^2"];
        }),
    ]);
}

#[test]
fn an_infiltration_layer_comes_with_all_of_its_tables() {
    let group = format!("{AREA}/Infiltration");
    let layer = |m: &mut Model| {
        for name in ["/Geometry", AREA] {
            m.attr(name, "Infiltration Layername", "S", vec![S("Soils")]);
        }
    };
    let mut model = Model::new(Release::V702);
    layer(&mut model);
    model.refused("names an infiltration layer but has no");
    let tables = model.infiltration();
    model.admit().unwrap();
    for name in tables {
        let mut changed = model.clone();
        changed.tables.remove(&format!("{group}/{name}"));
        changed.refused(&format!("has no {group}/{name}"));
    }
    // One reference is enough to require the tables, and the tables require a reference.
    let mut changed = Model::new(Release::V702);
    changed.attr("/Geometry", "Infiltration Filename", "S", vec![S("s.hdf")]);
    changed.refused("names an infiltration layer but has no");
    let mut changed = Model::new(Release::V702);
    changed.attrs.insert(group, BTreeMap::new());
    changed.refused("names no infiltration layer");
}

#[test]
fn calibration_membership_and_roughness_follow_the_authored_region() {
    let region = |name: &str| format!("{REGIONS}/{name}");
    let roughness = format!("{AREA}/Cells Center Manning's n");
    refuse_each(&[
        // The region shrinks to one cell, and a cell it covered gets another value.
        ("cell 0 is not in the calibration region", &|m| {
            let cells = &mut m.table(&region("Internal Cells")).cells;
            cells.drain(..cells.len() - 2);
            m.table(&roughness).cells[0] = N(4.);
        }),
        ("cell 24 is in the calibration region", &|m| {
            let cells = [N(0.), N(24.)];
            m.table(&region("Internal Cells")).cells.extend(cells);
        }),
        ("cell 0 has Manning's n 4, which is not in", &|m| {
            m.table(&roughness).cells[0] = N(4.);
        }),
        // The base value of an overridden class, and the area default.
        ("cell 0 has Manning's n 0.12", &|m| {
            m.table(&roughness).cells[0] = N(0.12);
        }),
        ("cell 0 has Manning's n 0.06", &|m| {
            m.table(&roughness).cells[0] = N(0.06);
        }),
        ("wrong side of the calibration region", &|m| {
            m.table(&region("Internal Faces")).cells.drain(..2);
        }),
        ("wrong side of the calibration region", &|m| {
            m.table(&region("External Faces")).cells.drain(..2);
        }),
        // Outside the region a value only has to be a roughness, unless there is no layer.
        ("differs from the default Manning's n", &|m| {
            let attrs = m.attrs.get_mut("/Geometry").unwrap();
            attrs.remove("Land Cover Filename");
        }),
        ("Manning's n holds an invalid value", &|m| {
            m.table(&roughness).cells[30] = N(0.);
        }),
    ]);
}

#[test]
fn the_compiled_mesh_must_not_be_older_than_the_text() {
    let dated = |release, date: &'static str| {
        let mut model = Model::new(release);
        model.attr(AREA, "Data Date", "S", vec![S(date)]);
        model
    };
    // 7.0.2 writes the time of its refresh. 6.6 copies the date of the text.
    dated(Release::V702, "01Jan2026 01:32:51").admit().unwrap();
    for (release, date) in [
        (Release::V702, "01Jan1900 00:00:00"),
        (Release::V702, "31Dec2025 23:59:59"),
        (Release::V702, "yesterday"),
        (Release::V66, "01Jan1900 00:00:00"),
        (Release::V66, "01Jan2026 00:00:01"),
    ] {
        dated(release, date).refused(&format!("mesh has Data Date \"{date}\""));
    }
}

#[test]
fn the_property_tables_must_not_be_older_than_the_mesh() {
    let mut model = Model::new(Release::V702);
    model.attr(AREA, "Data Date", "S", vec![S("01Jan2026 02:00:00")]);
    model.admit().unwrap();
    model.attr(AREA, "Data Date", "S", vec![S("01Jan2099 00:00:00")]);
    model.refused("its property tables were last computed at \"01JAN2026 02:00:00\"");
    for release in [Release::V702, Release::V66] {
        for date in ["31DEC2025 23:59:59", "later"] {
            let mut model = Model::new(release);
            model.attr(AREA, "Property Tables Last Computed", "S", vec![S(date)]);
            model.refused(&format!("last computed at \"{date}\""));
        }
    }
}

#[test]
fn a_cell_corner_table_without_columns_is_refused() {
    let mut model = Model::new(Release::V702);
    let corners = model.table(&format!("{AREA}/Cells FacePoint Indexes"));
    let kept = corners.cells.iter().step_by(4).cloned().collect();
    (corners.columns, corners.cells) = (1, kept);
    model.refused("has no room for cell corners");
}

#[test]
fn the_project_must_declare_the_selected_files_once_and_outside_its_description() {
    let plan = parse_plan(&plan_text()).unwrap();
    let head = "Proj Title=Demo\nEnglish Units\nDefault Exp/Contr=0.3,0.1\n";
    let files = "Geom File=g01\nUnsteady File=u01\nPlan File=p01\nPlan File=p02\n";
    let declares = |tail: &str| -> R<()> {
        let text = format!("{head}DSS File=dss\nDSS File=Demo.dss\n{tail}");
        let project = super::project(&Document::decode("project", text.into_bytes())?, &[])?;
        project.declares("p01", &plan.geometry, &plan.flow)
    };
    declares(files).unwrap();
    for card in ["Geom File=g01", "Unsteady File=u01", "Plan File=p01"] {
        let missing = format!("the project has no record {card}");
        let without = files.replace(&format!("{card}\n"), "");
        assert_refusal(&*declares(&without).unwrap_err(), &missing);
        // Prose in the description declares nothing.
        let hidden = format!("{without}BEGIN DESCRIPTION:\n{card}\nEND DESCRIPTION:\n");
        assert_refusal(&*declares(&hidden).unwrap_err(), &missing);
        for repeated in [card.to_owned(), card.replace('=', " = ")] {
            let twice = format!("{files}{repeated}\n");
            let wanted = format!("duplicate project record {card}");
            assert_refusal(&*declares(&twice).unwrap_err(), &wanted);
        }
    }
}

#[test]
fn mesh_settings_are_checked_in_both_scopes_and_never_round_to_zero() {
    let head = "UNET D2 TotalICTime=1\n".replace('\n', "\r\n");
    let refused = |text: String, wanted: &str| {
        assert_refusal(&*parse_plan(&text).unwrap_err(), wanted);
    };
    // Each of these but the last three reads as zero in binary32, and most in binary64 too.
    let long = format!("0.{}1", "0".repeat(400));
    for value in [
        "1e-99",
        "1e-40",
        "1e-999",
        "2.5E-400",
        "0.01e-999",
        &long,
        "-1",
        "nan",
        "10001",
    ] {
        let text = plan_text().replace(&head, &format!("UNET D2 TotalICTime={value}\r\n"));
        refused(
            text,
            &format!("UNET D2 TotalICTime={value} is not a number"),
        );
    }
    // A written zero stays one, whatever its exponent.
    for zero in ["0", "0.0", "0e-999", "0.00E+05"] {
        let text = plan_text().replace(&head, &format!("UNET D2 TotalICTime={zero}\r\n"));
        assert_eq!(parse_plan(&text).unwrap().d2_warmup_hours, 0.);
    }
    for (key, global, area) in [
        ("Theta", " 1", "0.6"),
        ("Theta Warmup", " 1", "0.6"),
        ("Z Tol", " 0.01", "0.02"),
        ("Volume Tol", " 0.01", "0.02"),
        ("Max Iterations", " 20", "30"),
        ("RampUpFraction", "0.5", "0.1"),
        ("TotalICTime", "1", "2"),
    ] {
        let local = format!("{}UNET D2 {key}={area}\r\n", plan_text());
        parse_plan(&local).unwrap();
        // The area value is in force, and the global one is still read.
        let card = format!("UNET D2 {key}={global}\r\n");
        assert!(local.contains(&card), "{card}");
        let broken = local.replace(&card, &format!("UNET D2 {key}=garbage\r\n"));
        refused(broken, &format!("plan record UNET D2 {key}=garbage"));
        let broken = format!("{}UNET D2 {key}=garbage\r\n", plan_text());
        refused(
            broken,
            &format!("2D area plan record UNET D2 {key}=garbage"),
        );
    }
}

#[test]
fn a_carriage_return_ends_a_line_only_before_a_line_feed() {
    let decode = |text: &str| Document::decode("flow", text.as_bytes().to_vec());
    for text in ["A=1\r\nB=2\r\n", "A=1\nB=2\n", "A=1\r\nB=2"] {
        assert_eq!(decode(text).unwrap().lines, ["A=1", "B=2"]);
    }
    assert_eq!(decode("A=1\n\n").unwrap().lines, ["A=1", ""]);
    for text in ["A=1\r\nB=2\r", "A=1\r\nB=2\r\n\r", "A=1\r\r\n", "\r"] {
        let error = decode(text).err().unwrap();
        assert_refusal(&*error, "a bare carriage return");
    }
}

#[test]
fn only_the_last_project_extension_is_removed() {
    let dss = super::dss_name;
    assert_eq!(
        dss(Release::V702, "East River.prj", ""),
        "East River.prj.dss"
    );
    let path = r"C:\two words\East River.prj.prj";
    assert_eq!(
        dss(Release::V66, "East River.prj", path),
        r"C:\two words\East River.prj.dss"
    );
}

#[test]
fn a_zero_core_request_is_refused() {
    let plan = parse_plan(&plan_text()).unwrap();
    for release in [Release::V702, Release::V66] {
        let error = plan.cores(release, Some(0), 8).unwrap_err();
        let refusal = error.downcast_ref::<super::Refusal>().unwrap();
        assert_eq!(refusal.key, "host.processors");
    }
}

const PROJECT: &str = "Proj Title=Demo\r\nEnglish Units\r\nDefault Exp/Contr=0.3,0.1\r\n\
                       Geom File=g01\r\nUnsteady File=u01\r\nPlan File=p01\r\n";

/// The text files of the demo model, with a compiled geometry that is not HDF.
fn authored_model() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (name, text) in [
        ("Demo.prj", PROJECT.to_owned()),
        ("Demo.p01", plan_text()),
        ("Demo.g01", geometry_text()),
        ("Demo.u01", flow_text()),
        ("Demo.g01.hdf", "not HDF".to_owned()),
    ] {
        fs::write(dir.path().join(name), text).unwrap();
    }
    dir
}

#[test]
fn descriptions_neither_declare_nor_disturb_file_references() {
    let dir = authored_model();
    let path = |name: &str| dir.path().join(name);
    let prose = |text: &str| format!("BEGIN DESCRIPTION:\r\n{text}\r\nEND DESCRIPTION:\r\n");
    let resolve = || super::resolve(&path("Demo.prj"), "01");
    // Records quoted in prose change nothing.
    let quoted = prose("Geom File=g99\r\nFlow File=u99\r\nPlan File=p01\r\nSI Units");
    fs::write(path("Demo.prj"), format!("{PROJECT}{quoted}")).unwrap();
    fs::write(path("Demo.p01"), format!("{quoted}{}", plan_text())).unwrap();
    let found = resolve().unwrap();
    assert_eq!(
        (found.geometry, found.unsteady),
        (path("Demo.g01"), path("Demo.u01"))
    );
    // A declaration in prose is none.
    let project = PROJECT.replace("Plan File=p01\r\n", &prose("Plan File=p01"));
    fs::write(path("Demo.prj"), project).unwrap();
    let error = resolve().err().unwrap().to_string();
    assert!(
        error.contains("p01 is not declared by the project"),
        "{error}"
    );
}

#[test]
fn a_writer_that_cannot_run_is_not_a_refusal() {
    let dir = authored_model();
    let work = tempfile::tempdir().unwrap();
    // A directory exists but cannot be started.
    let error = super::build_general_2d(
        &dir.path().join("Demo.prj"),
        "01",
        work.path(),
        &work.path().join("bundle"),
        &super::Options::default(),
    )
    .unwrap_err();
    assert!(error.is::<std::io::Error>(), "{error}");
    assert!(!work.path().join("bundle").exists());
}

#[test]
fn a_writer_that_fails_is_not_a_refusal() {
    let dir = authored_model();
    let work = tempfile::tempdir().unwrap();
    let writer = if cfg!(windows) {
        let script = work.path().join("fails.cmd");
        fs::write(&script, "@exit /b 3\r\n").unwrap();
        script
    } else {
        "/bin/false".into()
    };
    let error = super::build_general_2d(
        &dir.path().join("Demo.prj"),
        "01",
        &writer,
        &work.path().join("bundle"),
        &super::Options::default(),
    )
    .unwrap_err();
    let failure = error
        .downcast_ref::<std::io::Error>()
        .expect("an I/O error");
    assert!(failure.to_string().contains("HDF writer failed with"));
    assert!(!work.path().join("bundle").exists());
}
