//! The general 1D route on an invented river. No HEC-RAS file is involved.
//!
//! One reach has five cross sections, a lateral weir into a storage area, a road culvert, a
//! bridge with one pier and an inline structure with one gate. The compiled tables are generated
//! here, so a test can change one record or one value at a time and see what the route makes of
//! it.

use super::{Options, SHORT_ID, build_with, compiled::BANNER};
use crate::{
    Encoder, R,
    general_2d::{
        self, Refusal,
        tests::{Cell, N, S, Table, assert_refusal, numbers, writer},
    },
    group,
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path};

const STRUCTURES: &str = "/Geometry/Structures";
const ATTRIBUTES: &str = "/Geometry/Structures/Attributes";
const SECTIONS: &str = "/Geometry/Cross Sections/Attributes";
const NODES: &str = "/Geometry/GeomPreprocess/Node Info/Node Attributes";
const RUNTIME: &str = r"C:\Models\Fake.prj";
const STATIONS: [&str; 5] = ["500", "400", "300", "200", "100"];
const GROUND: [[f64; 2]; 6] = [
    [0., 20.],
    [20., 10.],
    [40., 0.],
    [60., 0.],
    [80., 10.],
    [100., 20.],
];
const ROUGHNESS: [[f64; 2]; 3] = [[0., 0.06], [20., 0.03], [80., 0.06]];
const SPILL: [[f64; 2]; 2] = [[0., 15.], [50., 15.]];
const WEIR: [[f64; 2]; 2] = [[0., 8.], [100., 8.]];
const CREST: [[f64; 2]; 2] = [[0., 18.], [100., 18.]];
const CHORD: [[f64; 2]; 2] = [[0., 12.], [100., 12.]];
const PIER: [[f64; 2]; 2] = [[2., -5.], [2., 30.]];

#[derive(Clone)]
struct Model {
    /// Text files by extension.
    text: BTreeMap<&'static str, String>,
    tables: BTreeMap<String, Table>,
    banner: &'static str,
    version: &'static str,
    /// `Plan ShortID` of a plan HDF next to the plan. An empty name leaves the attribute out.
    compiled_id: Option<&'static str>,
    /// Content of `flows.dss` in the project folder.
    dss: Option<Vec<u8>>,
    /// A file of the project that grows while the plan HDF is written.
    growing: Option<&'static str>,
    /// The plan HDF next to the plan is there but cannot be opened as a file.
    blocked: bool,
}

/// Compound rows by column name. A column a row does not name is blank.
fn compound(kind: &'static str, rows: &[Vec<(&str, Cell)>]) -> Table {
    let fields: Vec<_> = kind
        .split(',')
        .map(|f| f.rsplit_once(':').unwrap())
        .collect();
    let mut cells = Vec::new();
    for row in rows {
        for (name, _) in row {
            assert!(fields.iter().any(|(known, _)| known == name), "{name}");
        }
        for (name, kind) in &fields {
            let given = row.iter().find(|(key, _)| key == name);
            cells.push(match (given, *kind) {
                (Some((_, cell)), _) => cell.clone(),
                (None, "S") => S(""),
                (None, "f4") => N(f64::NAN),
                _ => N(0.),
            });
        }
    }
    Table {
        kind,
        columns: 0,
        cells,
        units: &[],
    }
}

fn plain(kind: &'static str, columns: usize, cells: Vec<Cell>) -> Table {
    Table {
        kind,
        columns,
        cells,
        units: &[],
    }
}

fn flat(points: &[[f64; 2]]) -> Vec<Cell> {
    numbers(points.as_flattened())
}

fn lift(station: usize) -> f64 {
    0.5 * (4 - station) as f64
}

fn ground(station: usize) -> Vec<[f64; 2]> {
    GROUND
        .iter()
        .map(|[x, z]| [*x, z + lift(station)])
        .collect()
}

/// Structure rows in river order: lateral weir, culvert, bridge, inline weir.
fn structures(add: &mut dyn FnMut(&str, Table)) {
    let kind = "Type:S,Mode:S,River:S,Reach:S,RS:S,Node Name:S,Connection:S,US SA/2D:S,DS Type:S,\
                DS SA/2D:S,Upstream Distance:f4,Weir Width:f4,Weir Max Submergence:f4,\
                Weir Min Elevation:f4,Weir Coef:f4,Weir Shape:S,Weir Design EG Head:f4,\
                Linear Routing Elevation:f4,LW HW Position:i4,LW HW Distance:f4,\
                LW Span Multiple:u1,Use 2D for Overflow:u1,Use Velocity into 2D:u1,\
                Hagers Weir Coef:f4,Use WS for Weir Reference:u1,Pilot Flow:f4,\
                Culvert Groups:i4,Culverts Flap Gates:i4,HTAB FF Points:i4,HTAB RC Count:i4,\
                HTAB RC Points:i4,HTAB HW Max:f4,HTAB TW Max:f4,HTAB Max Flow:f4,\
                Use Friction in Momentum:u1,Use Weight in Momentum:u1,Use Critical US:u1,\
                Use EG for Pressure Criteria:u1,Ice Option:i4,BR US Left Bank:f4,\
                BR US Right Bank:f4,BR DS Left Bank:f4,BR DS Right Bank:f4,\
                Use Override HW Connectivity:u1,Use Override TW Connectivity:u1,\
                Use Override HTabIBCurves:u1";
    let row = |name, station, width, coefficient, shape, more: Vec<(&'static str, Cell)>| {
        let mut row = vec![
            ("Type", S(name)),
            ("River", S("Fake River")),
            ("Reach", S("Fake Reach")),
            ("RS", S(station)),
            ("Weir Width", N(width)),
            ("Weir Coef", N(coefficient)),
            ("Weir Max Submergence", N(0.98)),
            ("Weir Shape", S(shape)),
        ];
        row.extend(more);
        row
    };
    let crossing = || {
        vec![
            ("Upstream Distance", N(20.)),
            ("HTAB FF Points", N(50.)),
            ("HTAB RC Count", N(50.)),
            ("HTAB RC Points", N(20.)),
            ("HTAB HW Max", N(25.)),
            ("Use Critical US", N(1.)),
        ]
    };
    let broad = "Broad Crested";
    let side = vec![
        ("Mode", S("Weir/Gate/Culverts")),
        ("DS Type", S("SA/2D")),
        ("DS SA/2D", S("Pool")),
        ("LW HW Distance", N(10.)),
        ("Use WS for Weir Reference", N(1.)),
    ];
    let mut pipe = crossing();
    pipe.push(("Culvert Groups", N(1.)));
    let dam = vec![("Upstream Distance", N(20.)), ("Pilot Flow", N(0.))];
    let rows = [
        row("Lateral", "450", 10., 2., broad, side),
        row("Culvert", "350", 30., 2.6, broad, pipe),
        row("Bridge", "250", 30., 2.6, broad, crossing()),
        row("Inline", "150", 10., 3., broad, dam),
    ];
    add(ATTRIBUTES, compound(kind, &rows));
    let kind = "Centerline Profile (Index):i4,Centerline Profile (Count):i4,\
                US BR Profile (Index):i4,US BR Profile (Count):i4,DS BR Profile (Index):i4,\
                DS BR Profile (Count):i4,US BR Mann (Index):i4,US BR Mann (Count):i4,\
                DS BR Mann (Index):i4,DS BR Mann (Count):i4,\
                US BR Weir Profile (Index):i4,US BR Weir Profile (Count):i4,\
                DS BR Weir Profile (Index):i4,DS BR Weir Profile (Count):i4,\
                US BR Lid Profile (Index):i4,US BR Lid Profile (Count):i4,\
                DS BR Lid Profile (Index):i4,DS BR Lid Profile (Count):i4";
    let line = |start: f64| {
        vec![
            ("Centerline Profile (Index)", N(start)),
            ("Centerline Profile (Count)", N(2.)),
        ]
    };
    let deck = |low: f64| {
        vec![
            ("US BR Weir Profile (Index)", N(4.)),
            ("US BR Weir Profile (Count)", N(2.)),
            ("DS BR Weir Profile (Index)", N(4.)),
            ("DS BR Weir Profile (Count)", N(2.)),
            ("US BR Lid Profile (Index)", N(6.)),
            ("US BR Lid Profile (Count)", N(low)),
            ("DS BR Lid Profile (Index)", N(6.)),
            ("DS BR Lid Profile (Count)", N(low)),
        ]
    };
    let rows = [line(0.), deck(0.), deck(2.), line(2.)];
    add("/Geometry/Structures/Table Info", compound(kind, &rows));
    let points = [SPILL, WEIR, CREST, CHORD].concat();
    add(
        "/Geometry/Structures/Profile Data",
        plain("f4", 2, flat(&points)),
    );

    let kind = "Structure ID:i4,Method:i4,Use WSPro:u1,Low Cord Weir Check:f4,\
                Submerged Inlet Cd:f4,Submerged Inlet-Outlet Cd:f4,Low Standard Step:u1,\
                Use High Standard Step:u1,Use Momentum:u1,Use Yarnell:u1,Yarnell K:f4,\
                Momentum Cd:f4";
    let row = vec![
        ("Structure ID", N(2.)),
        ("Submerged Inlet-Outlet Cd", N(0.8)),
        ("Low Standard Step", N(1.)),
        ("Use High Standard Step", N(1.)),
    ];
    let name = "/Geometry/Structures/Bridge Coefficient Attributes";
    add(name, compound(kind, &[row]));
    let kind = "Structure ID:i4,Use Debris:u1,US Station:f4,US Profile (Index):i4,\
                US Profile (Count):i4,DS Station:f4,DS Profile (Index):i4,DS Profile (Count):i4";
    let row = vec![
        ("Structure ID", N(2.)),
        ("US Station", N(50.)),
        ("US Profile (Count)", N(2.)),
        ("DS Station", N(50.)),
        ("DS Profile (Count)", N(2.)),
    ];
    add(
        "/Geometry/Structures/Pier Attributes",
        compound(kind, &[row]),
    );
    add(
        "/Geometry/Structures/Pier Data",
        plain("f4", 2, flat(&PIER)),
    );

    let kind = "Structure ID:i4,Name:S,Barrels:i4,Shape:i4,Rise:f4,Span:f4,Chart:i4,Scale:i4,\
                Length:f4,US Distance:f4,Mann Top:f4,Mann Bottom:f4,Depth for Bottom Mann:f4,\
                Depth Blocked:f4,Entrance Loss:f4,Exit Loss:f4,US Invert:f4,DS Invert:f4";
    let row = vec![
        ("Structure ID", N(1.)),
        ("Name", S("Pipe")),
        ("Barrels", N(2.)),
        ("Shape", N(1.)),
        ("Rise", N(5.)),
        ("Span", N(5.)),
        ("Chart", N(1.)),
        ("Scale", N(1.)),
        ("Length", N(40.)),
        ("US Distance", N(10.)),
        ("Mann Top", N(0.013)),
        ("Mann Bottom", N(0.013)),
        ("Depth for Bottom Mann", N(0.)),
        ("Depth Blocked", N(0.)),
        ("Entrance Loss", N(0.5)),
        ("Exit Loss", N(1.)),
        ("US Invert", N(1.5)),
        ("DS Invert", N(1.)),
    ];
    let name = "/Geometry/Structures/Culvert Groups/Attributes";
    add(name, compound(kind, &[row]));
    let kind = "Structure ID:i4,Culvert Group ID:i4,US Station:f4,DS Station:f4";
    let barrel = |x: f64| {
        vec![
            ("Structure ID", N(1.)),
            ("US Station", N(x)),
            ("DS Station", N(x)),
        ]
    };
    let name = "/Geometry/Structures/Culvert Groups/Barrels/Attributes";
    add(name, compound(kind, &[barrel(46.), barrel(54.)]));

    let kind = "Structure ID:i4,Name:S,Width:f4,Height:f4,Invert:f4,Sluice Coef:f4,\
                Radial Coef:f4,Weir Coef:f4,Spillway Shape:S,Openings:i4,Trunion Exponent:f4,\
                Open Exponent:f4,Head Exponent:f4,Trunion Height:f4,Head Reference:i4,\
                Orifice Coef:f4,Design Height:f4,Design Head:f4,Method:i4,User Curve Set:S";
    let row = vec![
        ("Structure ID", N(3.)),
        ("Name", S("Gate #1")),
        ("Width", N(10.)),
        ("Height", N(5.)),
        ("Invert", N(2.)),
        ("Sluice Coef", N(0.6)),
        ("Trunion Exponent", N(0.)),
        ("Open Exponent", N(1.)),
        ("Head Exponent", N(0.5)),
        ("Weir Coef", N(3.)),
        ("Spillway Shape", S(broad)),
        ("Openings", N(1.)),
        ("Orifice Coef", N(0.8)),
    ];
    let name = "/Geometry/Structures/Gate Groups/Attributes";
    add(name, compound(kind, &[row]));
    let kind = "Structure ID:i4,Gate Group ID:i4,Station:f4";
    let row = vec![("Structure ID", N(3.)), ("Station", N(50.))];
    let name = "/Geometry/Structures/Gate Groups/Openings/Attributes";
    add(name, compound(kind, &[row]));
}

fn tables() -> BTreeMap<String, Table> {
    let mut out = BTreeMap::new();
    let mut add = |name: &str, table| {
        out.insert(name.to_owned(), table);
    };
    // The river runs south along x = 50 and every cut line crosses it at a right angle.
    let kind = "River Name:S,Reach Name:S,US Type:S,US Name:S,DS Type:S,DS Name:S";
    let row = vec![
        ("River Name", S("Fake River")),
        ("Reach Name", S("Fake Reach")),
        ("US Type", S("External")),
        ("DS Type", S("External")),
    ];
    let lines = "/Geometry/River Centerlines";
    add(&format!("{lines}/Attributes"), compound(kind, &[row]));
    add(
        &format!("{lines}/Polyline Info"),
        plain("i4", 4, numbers(&[0, 2, 0, 1])),
    );
    let river = [[50., 520.], [50., 80.]];
    add(
        &format!("{lines}/Polyline Points"),
        plain("f8", 2, flat(&river)),
    );

    let kind = "River:S,Reach:S,RS:S,Name:S,Len Left:f4,Len Channel:f4,Len Right:f4,\
                Left Bank:f4,Right Bank:f4,Friction Mode:S,Contr:f4,Expan:f4,\
                Contr (USF):f4,Expan (USF):f4,\
                HP Start Elev:f4,HP Vert Incr:f4,HP Count:i4";
    let xs = "/Geometry/Cross Sections";
    let count = STATIONS.len();
    let rows: Vec<_> = STATIONS
        .iter()
        .enumerate()
        .map(|(i, station)| {
            let length = if i + 1 == count { 0. } else { 100. };
            vec![
                ("River", S("Fake River")),
                ("Reach", S("Fake Reach")),
                ("RS", S(station)),
                ("Len Left", N(length)),
                ("Len Channel", N(length)),
                ("Len Right", N(length)),
                ("Left Bank", N(20.)),
                ("Right Bank", N(80.)),
                ("Friction Mode", S("Basic Mann n")),
                ("Contr", N(0.1)),
                ("Expan", N(0.3)),
                ("HP Start Elev", N(lift(i) + 0.5)),
                ("HP Vert Incr", N(1.)),
                ("HP Count", N(20.)),
            ]
        })
        .collect();
    add(SECTIONS, compound(kind, &rows));
    let info = |size: usize| {
        let rows = (0..count).flat_map(|i| [N((i * size) as f64), N(size as f64)]);
        plain("i4", 2, rows.collect())
    };
    let all: Vec<_> = (0..count).flat_map(ground).collect();
    add(&format!("{xs}/Station Elevation Info"), info(GROUND.len()));
    add(
        &format!("{xs}/Station Elevation Values"),
        plain("f4", 2, flat(&all)),
    );
    add(&format!("{xs}/Manning's n Info"), info(ROUGHNESS.len()));
    let rows = ROUGHNESS.repeat(count);
    add(
        &format!("{xs}/Manning's n Values"),
        plain("f4", 2, flat(&rows)),
    );
    let cuts = (0..count).flat_map(|i| [2 * i, 2, i, 1]);
    let cuts = cuts.map(|v| N(v as f64)).collect();
    add(&format!("{xs}/Polyline Info"), plain("i4", 4, cuts));
    let cuts: Vec<_> = (0..count)
        .map(|i| 500. - 100. * i as f64)
        .flat_map(|y| [[0., y], [100., y]])
        .collect();
    add(
        &format!("{xs}/Polyline Points"),
        plain("f8", 2, flat(&cuts)),
    );

    let areas = "/Geometry/Storage Areas";
    let kind = "Name:S,Mode:S,Avg Area:f4,Min Elev:f4";
    let row = vec![("Name", S("Pool")), ("Mode", S("Elev Vol RC"))];
    add(&format!("{areas}/Attributes"), compound(kind, &[row]));
    add(
        &format!("{areas}/Polygon Info"),
        plain("i4", 4, numbers(&[0, 4, 0, 1])),
    );
    let ring = [[110., 400.], [200., 400.], [200., 500.], [110., 500.]];
    add(
        &format!("{areas}/Polygon Points"),
        plain("f8", 2, flat(&ring)),
    );
    add(
        &format!("{areas}/Volume Elevation Info"),
        plain("i4", 2, numbers(&[0, 2])),
    );
    let curve = [[0., 5.], [4., 25.]];
    add(
        &format!("{areas}/Volume Elevation Values"),
        plain("f4", 2, flat(&curve)),
    );

    let kind = "River:S,Reach:S,Station:S,Name:S,Type:S,Snet Type:i4";
    let mut rows = vec![vec![("Name", S("Pool")), ("Snet Type", N(8.))]];
    for (station, number) in [
        ("500", 1.),
        ("450", 6.),
        ("400", 1.),
        ("350", 2.),
        ("300", 1.),
        ("250", 3.),
        ("200", 1.),
        ("150", 5.),
        ("100", 1.),
    ] {
        rows.push(vec![
            ("River", S("Fake River")),
            ("Reach", S("Fake Reach")),
            ("Station", S(station)),
            ("Snet Type", N(number)),
        ]);
    }
    add(NODES, compound(kind, &rows));
    structures(&mut add);
    out
}

/// Fields of eight characters, ten to a row.
fn rows(points: &[[f64; 2]]) -> String {
    let fields: Vec<String> = points
        .as_flattened()
        .iter()
        .map(|v| format!("{v:>8}"))
        .collect();
    fields.chunks(10).map(|row| row.concat() + "\n").collect()
}

fn geometry_text() -> String {
    let mut out = "Geom Title=Fake geometry\nProgram Version=6.60\n\
                   River Reach=Fake River      ,Fake Reach      \nReach XY= 2 \n"
        .to_owned();
    out += "              50             520              50              80\n";
    let deck = "Bridge Culvert-0,0,-1,-1, 0 \n\
                Deck Dist Width WeirC Skew NumUp NumDn MinLoCord MaxHiCord MaxSubmerge Is_Ogee\n\
                20,30,2.6,0, 2, 2, , , 0.98, 0, 0,0,,\n";
    let face = |low: &str| format!("       0     100\n      18      18\n{low}\n");
    let node = |kind: usize, station: &str| {
        let length = if station == "100" { 0 } else { 100 };
        format!("Type RM Length L Ch R = {kind} ,{station:<8},{length},{length},{length}\n")
    };
    for (i, station) in STATIONS.iter().enumerate() {
        out += &node(1, station);
        out += "XS GIS Cut Line=2\n";
        out += &format!("#Sta/Elev= {} \n{}", GROUND.len(), rows(&ground(i)));
        out += &format!("#Mann= {} , 0 , 0 \n", ROUGHNESS.len());
        out += "       0     .06       0      20     .03       0      80     .06       0\n";
        out += "Bank Sta=20,80\nXS Rating Curve= 0 ,0\nExp/Cntr=0.3,0.1\n";
        match i {
            0 => {
                out += &node(6, "450");
                out += "Lateral Weir Pos= 0 \nLateral Weir End=                ,                ,\
                        ,Pool            \nLateral Weir Distance=10\n";
                out += "Lateral Weir WD=10\nLateral Weir Coef=2\n";
                out += &format!("Lateral Weir SE= 2 \n{}", rows(&SPILL));
            }
            1 => {
                out += &node(2, "350");
                out += deck;
                out += &(face("").repeat(2));
                out += "Culvert=1,5,,40,0.013,0.5,1,1,1,1.5,1, 2 ,Pipe        , 0 ,10\n";
            }
            2 => {
                out += &node(3, "250");
                out += deck;
                out += &(face("      12      12").repeat(2));
            }
            3 => {
                out += &node(5, "150");
                out += "IW Pilot Flow=0\n";
                out += "IW Dist,WD,Coef\n20,10,3\n";
                out += &format!("#Inline Weir SE= 2 \n{}", rows(&WEIR));
                out += "IW Gate Name,Wd,H,Inv,GCoef,Exp_T,Exp_O,Exp_H,Type,WCoef\n\
                        Gate #1     ,10,5,2,0.6,0,1,0.5,0,3\n";
            }
            _ => {}
        }
    }
    out + "Storage Area=Pool            ,150,450\nStorage Area Type= 1 \nStorage Area Is2D=0\n\
           Storage Area Vol Elev= 2 \n       5       0      25       4\n"
}

fn flow_text() -> String {
    let place = |station: &str| {
        format!(
            "Boundary Location=Fake River      ,Fake Reach      ,{station:<8},        ,\
                             ,                ,                ,                \n"
        )
    };
    [
        "Flow Title=Fake flow\nProgram Version=6.60\nUse Restart= 0 \n\
         Initial Flow Loc=Fake River      ,Fake Reach      ,500     ,100\n\
         Initial Storage Elev=Pool            ,6\n",
        &place("500"),
        "Interval=1HOUR\nFlow Hydrograph= 4 \n     100     200     150     100\n\
         Stage Hydrograph TW Check=0\nDSS Path=\nUse DSS=False\nUse Fixed Start Time=False\n",
        &place("150"),
        "Gate Name=Gate #1     \nGate DSS Path=\nGate Use DSS=False\nGate Time Interval=1HOUR\n\
         Gate Use Fixed Start Time=False\nGate Openings= 4 \n       1       1       2       2\n",
        &place("100"),
        "Friction Slope=0.001,0\n",
    ]
    .concat()
}

fn plan_text() -> String {
    "Plan Title=Fake plan
Program Version=6.60
Short Identifier=Fake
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
Computation Interval=1MIN
Output Interval=1HOUR
Instantaneous Interval=1HOUR
Mapping Interval=1HOUR
Run HTab=-1
Run UNet=-1
UNET Theta= 1
UNET Theta Warmup= 1
UNET ZTol= 0.02
UNET ZSATol= 0.1
UNET QTol=
UNET MxIter= 20
UNET MaxInSteps= 0
UNET DtIC= 0
UNET DtMin= 0
UNET MaxCRTS= 20
UNET WFStab= 2
UNET SFStab= 1
UNET WFX= 1
UNET SFX= 1
UNET 1D Methodology=Finite Difference
UNET DSS MLevel= 4
UNET Pardiso=0
UNET DZMax Abort= 100
UNET Froude Reduction=False
UNET Froude Limit= 1
UNET Froude Power= 10
UNET D1 Cores= 1
UNET D2 Coriolis=0
DSS File=dss
"
    .to_owned()
}

fn attribute(encoder: &mut Encoder<'_>, name: &str, text: &str) -> R<Value> {
    encoder.string(name, &[text], false)
}

/// Write an HDF5 file with the in-process writer.
fn hdf(
    path: &Path,
    attributes: &[(&str, &[(&str, &str)])],
    tables: &BTreeMap<String, Table>,
) -> R<()> {
    let dir = tempfile::tempdir()?;
    let mut encoder = Encoder {
        dir: dir.path(),
        next: 0,
    };
    let mut groups = Vec::new();
    for (name, items) in attributes {
        let items = items
            .iter()
            .map(|(key, text)| attribute(&mut encoder, key, text));
        groups.push(group(name, items.collect::<R<_>>()?));
    }
    // Every parent of a table is a group of its own.
    let mut parents: Vec<String> = Vec::new();
    for name in tables.keys() {
        for (at, _) in name.match_indices('/').skip(1) {
            let parent = &name[..at];
            let known = attributes.iter().any(|(group, _)| *group == parent);
            if !known && !parents.iter().any(|other| other == parent) {
                parents.push(parent.to_owned());
            }
        }
    }
    groups.extend(parents.iter().map(|name| group(name, vec![])));
    let mut datasets = Vec::new();
    for (name, table) in tables {
        let (dtype, size, shape, raw) = table.field();
        let item = encoder.data(name, shape, &dtype, size, &raw)?;
        datasets.push(crate::dataset(item, vec![]));
    }
    let schema = json!({"groups": groups, "datasets": datasets, "hard_links": []});
    let file = dir.path().join("schema.json");
    fs::write(&file, serde_json::to_vec(&schema)?)?;
    writer(&[&file, path])
}

/// A finished bundle: the files by name, and the plan HDF still on disk.
struct Bundle {
    dir: tempfile::TempDir,
}

impl Bundle {
    fn text(&self, name: &str) -> String {
        fs::read_to_string(self.dir.path().join("out").join(name)).unwrap()
    }

    fn receipt(&self) -> Value {
        serde_json::from_str(&self.text("build-receipt.json")).unwrap()
    }

    fn short_id(&self) -> String {
        let path = self.dir.path().join("out/Fake.p01.tmp.hdf");
        let file = hdf5_reader::Hdf5File::open(path).unwrap();
        let group = file.group("/Plan Data/Plan Information").unwrap();
        let text = group.attribute("Plan ShortID").unwrap();
        text.read_string().unwrap()
    }
}

impl Model {
    fn new() -> Self {
        let project = "Proj Title=Fake project\nCurrent Plan=p01\nDefault Exp/Contr=0.3,0.1\n\
                       English Units\nGeom File=g01\nUnsteady File=u01\nPlan File=p01\n";
        Self {
            text: BTreeMap::from([
                ("prj", project.to_owned()),
                ("p01", plan_text()),
                ("g01", geometry_text()),
                ("u01", flow_text()),
            ]),
            tables: tables(),
            banner: BANNER,
            version: "1.0.20 (20Sep2024)",
            compiled_id: None,
            dss: None,
            growing: None,
            blocked: false,
        }
    }

    /// Change one cell of a compound table.
    fn set(&mut self, table: &str, row: usize, column: &str, cell: Cell) {
        let table = self.tables.get_mut(table).unwrap();
        let mut columns = table.kind.split(',').map(|f| f.rsplit_once(':').unwrap().0);
        let at = columns.position(|name| name == column).unwrap();
        let width = table.kind.split(',').count();
        table.cells[row * width + at] = cell;
    }

    fn edit(&mut self, file: &str, from: &str, to: &str) {
        let text = self.text.get_mut(file).unwrap();
        assert!(text.contains(from), "{from:?} is not in the {file} text");
        *text = text.replacen(from, to, 1);
    }

    fn build(&self, options: &Options) -> R<Bundle> {
        let dir = tempfile::tempdir()?;
        let model = dir.path().join("model");
        fs::create_dir(&model)?;
        for (name, text) in &self.text {
            fs::write(
                model.join(format!("Fake.{name}")),
                text.replace('\n', "\r\n"),
            )?;
        }
        let geometry = [
            (
                "/",
                &[
                    ("File Type", "HEC-RAS Geometry"),
                    ("File Version", self.banner),
                    ("Units System", "US Customary"),
                ][..],
            ),
            (
                "/Geometry",
                &[
                    ("Complete Geometry", "True"),
                    ("Title", "Fake geometry"),
                    ("Version", self.version),
                ],
            ),
        ];
        hdf(&model.join("Fake.g01.hdf"), &geometry, &self.tables)?;
        if let Some(raw) = &self.dss {
            fs::write(model.join("flows.dss"), raw)?;
        }
        if let Some(name) = self.compiled_id {
            let id = [("Plan ShortID", name)];
            let id: &[_] = if name.is_empty() { &[] } else { &id };
            let groups = [
                ("/", &[][..]),
                ("/Plan Data", &[]),
                ("/Plan Data/Plan Information", id),
            ];
            hdf(&model.join("Fake.p01.hdf"), &groups, &BTreeMap::new())?;
        }
        if self.blocked {
            fs::create_dir(model.join("Fake.p01.hdf"))?;
        }
        let read = || -> R<Vec<_>> {
            let files = fs::read_dir(&model)?.map(|entry| {
                let path = entry?.path();
                let raw = if path.is_dir() {
                    Vec::new()
                } else {
                    fs::read(&path)?
                };
                Ok((path, raw))
            });
            files.collect()
        };
        let before = read()?;
        let out = dir.path().join("out");
        // A 6.6 project path is a Windows path, whatever system builds the bundle.
        let runtime = |_: &Path| Ok(RUNTIME.to_owned());
        let project = model.join("Fake.prj");
        let writer = |args: &[&Path]| -> R<()> {
            if let Some(name) = self.growing {
                let path = model.join(name);
                let mut raw = fs::read(&path).unwrap_or_default();
                raw.push(0);
                fs::write(path, raw)?;
            }
            writer(args)
        };
        let built = build_with(&project, "p01", &writer, &runtime, &out, options);
        if self.growing.is_none() {
            assert_eq!(read()?, before, "the build changed an input");
        }
        assert_eq!(out.exists(), built.is_ok());
        built.map(|()| Bundle { dir })
    }

    #[track_caller]
    fn refused(&self, key: &str, wanted: &str) {
        self.refused_with(&Options::default(), key, wanted);
    }

    #[track_caller]
    fn refused_with(&self, options: &Options, key: &str, wanted: &str) {
        match self.build(options) {
            Ok(_) => panic!("built; expected a refusal with {wanted:?}"),
            Err(error) => {
                assert_refusal(&*error, wanted);
                assert_eq!(error.downcast_ref::<Refusal>().unwrap().key, key);
            }
        }
    }
}

/// Whether `text` holds these lines in a row, up to blanks at their ends.
#[track_caller]
fn has(text: &str, wanted: &str) {
    let clean = |text: &str| -> String {
        let lines = text.lines().map(|line| line.trim_end().to_owned() + "\n");
        lines.collect()
    };
    let (text, wanted) = (clean(text), clean(wanted));
    assert!(text.contains(&wanted), "{wanted}is not in\n{text}");
}

fn from_hdf() -> Options {
    Options {
        short_id_from_hdf: true,
        ..Options::default()
    }
}

#[test]
fn a_reach_with_every_kind_of_structure_becomes_a_bundle() {
    let model = Model::new();
    let bundle = model.build(&Options::default()).unwrap();
    let [boundary, execution] = ["Fake.b01", "Fake.x01"].map(|name| bundle.text(name));
    for text in [&boundary, &execution] {
        assert_eq!(text.matches('\n').count(), text.matches("\r\n").count());
        assert_eq!(text.lines().filter(|line| line.trim() == "Fake").count(), 1);
    }
    assert_eq!(bundle.short_id(), "Fake");
    assert_eq!(
        bundle.text("Fake.p01"),
        model.text["p01"].replace('\n', "\r\n")
    );
    let receipt = bundle.receipt();
    assert_eq!(receipt["profile"], "general-1d-6.6");
    assert_eq!(receipt["hec_ras_version"], BANNER);
    assert_eq!(receipt["cores"]["1d"], 1);
    assert_eq!(receipt["short_id_override"], Value::Null);

    // A storage area: elevation and volume rows, then its outline.
    has(
        &execution,
        "       0       5       2       4       F\n       5       0      25       4\n",
    );
    // A lateral weir spills into area 1 from nodes 2 and 4, ten feet past the first.
    has(
        &execution,
        "       T       1       F       0       F       F       F       0       0       T       2       0       F\n       2     -10       4      90\n       0      15      50      15\n 3.4E+38\n",
    );
    // A culvert road is as long as the pipe, not as wide as the deck.
    has(
        &execution,
        "       1      50      40      10       F       F       F     1.5       1\n",
    );
    has(&execution, "      46      46      54      54\n       F\n");
    // The pier cuts the bed of the upstream opening and reaches the low chord.
    has(
        &execution,
        "      10\n      18      12      20      11      40       1      49       1      49      12\n      51      12      51       1      60       1      80      11      82      12\n       1\n      49      51\n       2\n      18      12      82      12\n",
    );
    // An inline weir crest stands on the ground of the section above it.
    has(
        &execution,
        "       6\n       0    20.5      20    10.5      25       8      75       8      80    10.5\n     100    20.5\n",
    );
    has(
        &execution,
        "Gate #1                5      10       2      .8       F       1       F\n",
    );
    has(&boundary, "C:\\Models\\Fake.dss\n");
    // The flow series in hours.
    has(
        &boundary,
        "       0     100       1     200       2     150       3     100\n",
    );
}

#[test]
fn a_renamed_plan_is_refused_with_both_short_identifiers() {
    let mut model = Model::new();
    model.compiled_id = Some("Older name");
    for wanted in [
        "Short Identifier=\"Fake\"",
        "Fake.p01.hdf has Plan ShortID \"Older name\"",
        "--short-id-from-hdf",
    ] {
        model.refused(SHORT_ID, wanted);
    }
    // The flag settles it in every file a solver compares.
    let bundle = model.build(&from_hdf()).unwrap();
    for name in ["Fake.b01", "Fake.x01"] {
        let text = bundle.text(name);
        assert_eq!(
            text.lines().filter(|l| l.trim() == "Older name").count(),
            1,
            "{name}"
        );
        assert!(text.lines().all(|line| line.trim() != "Fake"), "{name}");
    }
    assert_eq!(bundle.short_id(), "Older name");
    let wanted = model.text["p01"].replace(
        "Short Identifier=Fake\n",
        &format!("Short Identifier={:<64}\n", "Older name"),
    );
    assert_eq!(bundle.text("Fake.p01"), wanted.replace('\n', "\r\n"));
    let used = json!({"plan_text": "Fake", "plan_hdf": "Fake.p01.hdf", "used": "Older name"});
    assert_eq!(bundle.receipt()["short_id_override"], used);
}

#[test]
fn a_plan_hdf_with_the_same_short_identifier_changes_nothing() {
    let mut model = Model::new();
    let plain = model.build(&Options::default()).unwrap();
    model.edit("p01", "Identifier=Fake\n", "Identifier=Fake            \n");
    model.compiled_id = Some("Fake   ");
    for options in [Options::default(), from_hdf()] {
        let bundle = model.build(&options).unwrap();
        for name in ["Fake.b01", "Fake.x01"] {
            assert_eq!(bundle.text(name), plain.text(name));
        }
        assert_eq!(
            bundle.text("Fake.p01"),
            model.text["p01"].replace('\n', "\r\n")
        );
        assert_eq!(bundle.receipt()["short_id_override"], Value::Null);
    }
}

#[test]
fn an_earlier_plan_hdf_that_changes_during_the_build_is_refused() {
    let wanted = "the inputs changed during the build";
    let mut model = Model::new();
    model.growing = Some("Fake.p01.hdf");
    model.refused("general_1d.input", wanted);
    model.compiled_id = Some("Fake");
    model.refused("general_1d.input", wanted);
}

#[test]
fn a_short_identifier_that_cannot_be_read_is_refused() {
    let mut model = Model::new();
    model.refused_with(&from_hdf(), SHORT_ID, "needs the plan HDF next to the plan");
    model.compiled_id = Some("");
    for options in [Options::default(), from_hdf()] {
        model.refused_with(&options, SHORT_ID, "no readable Plan ShortID");
    }
    // A folder of that name exists, and reading it as a file is an I/O error on every system.
    model.compiled_id = None;
    model.blocked = true;
    for options in [Options::default(), from_hdf()] {
        let wanted = "Fake.p01.hdf has no readable Plan ShortID";
        model.refused_with(&options, SHORT_ID, wanted);
    }
}

#[test]
fn a_stage_hydrograph_is_read_from_the_text_and_never_from_dss() {
    let inline = "Interval=1HOUR\nStage Hydrograph= 4 \n       6       7       8       9\n";
    let mut model = Model::new();
    model.edit("u01", "Friction Slope=0.001,0\n", inline);
    let bundle = model.build(&Options::default()).unwrap();
    has(
        &bundle.text("Fake.b01"),
        "       0       6       1       7       2       8       3       9\n",
    );
    let given = "Interval=1HOUR\nStage Hydrograph= 0 \nDSS File=flows.dss\n\
                 DSS Path=//FAKE/FLOW/01JAN2020/30MIN/RUN/\nUse DSS=True\n";
    model.edit("u01", inline, given);
    model.refused("general_1d.flow", "a stage hydrograph from DSS");
}

#[test]
fn unsteady_losses_must_match_the_compiled_ones() {
    let mut model = Model::new();
    for row in 0..STATIONS.len() {
        model.set(SECTIONS, row, "Contr (USF)", N(0.1));
        model.set(SECTIONS, row, "Expan (USF)", N(0.5));
    }
    let text = model.text.get_mut("g01").unwrap();
    *text = text.replace(
        "Exp/Cntr=0.3,0.1\n",
        "Exp/Cntr(USF)=0.5,0.1\nExp/Cntr=0.3,0.1\n",
    );
    model.build(&Options::default()).unwrap();
    let wanted = "unsteady contraction and expansion coefficients of Fake River Fake Reach 500";
    for other in ["Exp/Cntr(USF)=0.6,0.1\n", "Exp/Cntr(USF)=0.5,0.2\n", ""] {
        let mut model = model.clone();
        model.edit("g01", "Exp/Cntr(USF)=0.5,0.1\n", other);
        model.refused("general_1d.compiled_geometry", wanted);
    }
}

#[test]
fn a_core_request_reaches_the_plan_copy_and_the_hdf() {
    let options = Options {
        cores: Some(3),
        host_processors: Some(8),
        ..Options::default()
    };
    let bundle = Model::new().build(&options).unwrap();
    has(&bundle.text("Fake.p01"), "UNET D1 Cores= 3\n");
    let path = bundle.dir.path().join("out/Fake.p01.tmp.hdf");
    let file = hdf5_reader::Hdf5File::open(path).unwrap();
    let group = file.group("/Plan Data/Plan Parameters").unwrap();
    let cores = group.attribute("1D Cores").unwrap();
    assert_eq!(cores.raw_data, 3_i32.to_le_bytes());
    let few = Options {
        host_processors: Some(2),
        ..options
    };
    Model::new().refused_with(&few, "host.processors", "above the 2 processors");
}

#[test]
fn authored_curves_are_copied_as_text_and_must_match_the_compiled_ones() {
    let mut model = Model::new();
    model.set(ATTRIBUTES, 2, "Use Override HTabIBCurves", N(1.));
    let record = "BC Use User HTab Curves=-1\n\
                  BC User HTab FreeFlow(D)= 2 \n              0.               1            \
                  50.0             4.5\n\
                  BC User HTab Sub Curve(D)= 2 \n               0               3              \
                  40             5.5\n";
    let next = "Type RM Length L Ch R = 1 ,200     ";
    model.edit("g01", next, &format!("{record}{next}"));
    model.refused("general_1d.bridge", "user hydraulic table rows are missing");
    let kind = "Structure ID:i4,RC (Index):i4,RC (Count):i4";
    let row = |at: f64| {
        vec![
            ("Structure ID", N(2.)),
            ("RC (Index)", N(at)),
            ("RC (Count)", N(2.)),
        ]
    };
    let table = compound(kind, &[row(0.), row(2.)]);
    let name = format!("{STRUCTURES}/User Curves Attributes");
    model.tables.insert(name, table);
    let points = [[0., 1.], [50., 4.5], [0., 3.], [40., 5.5]];
    let name = format!("{STRUCTURES}/User Curves Data");
    model
        .tables
        .insert(name.clone(), plain("f4", 2, flat(&points)));
    let bundle = model.build(&Options::default()).unwrap();
    has(
        &bundle.text("Fake.x01"),
        "       2       1\n       0       0               1               1\n               1              0.             4.5            50.0\n       2               3\n               3               0             5.5              40\n",
    );
    model.tables.get_mut(&name).unwrap().cells[3] = N(4.6);
    model.refused("general_1d.bridge", "rows differ between the geometry text");
}

#[cfg(feature = "dss")]
#[test]
fn a_dss_boundary_takes_its_interval_from_the_pathname() {
    use dss_core::dss7::write::{RtsInput, RtsValues, WriteOptions, create_dss7, write_rts};
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("flows.dss");
    create_dss7(&file).unwrap();
    let start = chrono::NaiveDate::from_ymd_opt(2020, 1, 1).unwrap()
        - chrono::NaiveDate::from_ymd_opt(1899, 12, 31).unwrap();
    let values: Vec<f32> = (0..7).map(|at| 100. + at as f32).collect();
    let input = RtsInput::new(
        b"//FAKE/FLOW//30Minute/RUN/",
        start.num_seconds(),
        RtsValues::F32(&values),
        b"CFS",
        b"INST-VAL",
    );
    write_rts(&file, &input, &WriteOptions::default()).unwrap();

    let mut model = Model::new();
    let text = "DSS Path=\nUse DSS=False\n";
    let path = "//FAKE/FLOW/01JAN2020/30MIN/RUN/";
    let given = format!(
        "DSS File={}\nDSS Path={path}\nUse DSS=True\n",
        file.display()
    );
    model.edit("u01", text, &given);
    model.refused("general_1d.flow", "DSS file");
    // The reference must stay inside the project folder.
    model.edit("u01", &file.display().to_string(), "flows.dss");
    model.dss = Some(fs::read(&file).unwrap());
    model.growing = Some("flows.dss");
    model.refused("general_1d.input", "the inputs changed during the build");
    model.growing = None;
    let bundle = model.build(&Options::default()).unwrap();
    has(
        &bundle.text("Fake.b01"),
        "       0     100      .5     101       1     102     1.5     103       2     104\n     2.5     105       3     106\n",
    );
    assert_eq!(
        bundle.receipt()["boundary_dss"].as_array().unwrap().len(),
        1
    );
    model.edit("p01", "01JAN2020,0300", "01JAN2020,0600");
    model.refused("general_1d.flow", "does not cover the simulation window");
}

#[test]
fn text_outside_the_feature_set_is_refused_by_name() {
    let river = "Fake River      ,Fake Reach      ";
    let breach = format!("DSS File=dss\nBreach Loc={river},150     ,True,");
    for (file, from, to, key, wanted) in [
        (
            "p01",
            "Version=6.60",
            "Version=7.00",
            "plan",
            "Program Version=7.00",
        ),
        ("p01", "UNET DtIC= 0", "UNET DtIC= 5", "plan", "UNET DtIC=5"),
        ("p01", "UNET QTol=", "UNET QTol=1", "plan", "UNET QTol=1"),
        (
            "p01",
            "DSS File=dss",
            "DSS File=dss\nLater=1",
            "plan",
            "unknown plan record Later=",
        ),
        (
            "p01",
            "DSS File=dss",
            breach.as_str(),
            "breach",
            "defines a breach",
        ),
        (
            "p01",
            "Finite Difference",
            "Finite Volume",
            "plan",
            "Finite Volume",
        ),
        ("prj", "English Units", "SI Units", "input", "SI Units"),
        (
            "g01",
            "Geom Title=Fake geometry",
            "Geom Title=Other",
            "compiled_geometry",
            "titles",
        ),
        (
            "g01",
            "       0      22",
            "       0      23",
            "compiled_geometry",
            "the profile of",
        ),
        (
            "g01",
            "IW Pilot Flow=0",
            "IW Culv=1,5",
            "inline_structure",
            "IW Culv=",
        ),
        (
            "g01",
            "Rating Curve= 0 ,0",
            "Rating Curve= 1 ,0",
            "cross_section",
            "XS Rating Curve=",
        ),
        (
            "g01",
            "Lateral Weir Distance=10",
            "Lateral Weir Centerline=1",
            "lateral_structure",
            "Centerline",
        ),
        (
            "g01",
            "Storage Area Is2D=0",
            "Storage Area Is2D=-1",
            "storage_area",
            "Is2D=-1",
        ),
        (
            "g01",
            "Storage Area Is2D=0",
            "Pump Station=Pumps",
            "storage_area",
            "Pump Station=",
        ),
        (
            "u01",
            "Use Restart= 0",
            "Use Restart=-1",
            "flow",
            "Use Restart=",
        ),
        (
            "u01",
            "Gate Name=Gate #1     ",
            "Elev Controlled Gate=1",
            "flow",
            "Elev Controlled Gate=",
        ),
        (
            "u01",
            "Gate Name=Gate #1 ",
            "Gate Name=Gate #2 ",
            "gate",
            "Gate #1 has no openings",
        ),
        (
            "u01",
            "Friction Slope=0.001,0",
            "Friction Slope=0,0",
            "flow",
            "is not a slope",
        ),
        (
            "u01",
            "Friction Slope=0.001,0\n",
            "Friction Slope=0.001,0\n\
             Boundary Location=Fake River      ,Fake Reach      ,300     ,        ,,,,\n\
             Friction Slope=0.001,0\n",
            "flow",
            "internal boundary condition at Fake River Fake Reach 300",
        ),
        (
            "u01",
            "Friction Slope=0.001,0\n",
            "Friction Slope=0.001,0\n\
             Boundary Location=Fake River      ,Fake Reach      ,300     ,        ,,,,\n\
             Rating Curve= 2 \n       5       0      20     500\n",
            "flow",
            "internal boundary condition at Fake River Fake Reach 300",
        ),
        (
            "u01",
            "500     ,100\n",
            "500     ,1e100\n",
            "flow",
            "Initial Flow Loc=",
        ),
        (
            "u01",
            "Elev=Pool            ,6",
            "Elev=Pool            ,1e100",
            "flow",
            "Initial Storage Elev=",
        ),
        (
            "u01",
            "Initial Storage Elev=Pool",
            "Initial Storage Elev=Pond",
            "storage_area",
            "Pool does not have one",
        ),
        (
            "u01",
            "Flow Hydrograph= 4 \n     100",
            "Flow Hydrograph= 3 \n",
            "flow",
            "needs 4",
        ),
        (
            "u01",
            ",150     ,",
            ",250     ,",
            "gate",
            "does not have one set of openings",
        ),
    ] {
        let mut model = Model::new();
        model.edit(file, from, to);
        model.refused(&format!("general_1d.{key}"), wanted);
    }
}

#[test]
fn a_deck_newer_than_the_compiled_geometry_is_refused() {
    let wanted = "does not match the geometry text: the US deck of Fake River Fake Reach 250";
    for (from, to) in [
        ("      12      12", "      12    12.5"),
        ("      18      18\n      12", "      18      19\n      12"),
        ("      12      12", "      12        "),
    ] {
        let mut model = Model::new();
        model.edit("g01", from, to);
        model.refused("general_1d.compiled_geometry", wanted);
    }
}

#[test]
fn a_setting_newer_than_the_compiled_geometry_is_refused() {
    for (from, to, wanted) in [
        (
            "500     ,100,100",
            "500     ,100,120",
            "reach lengths of Fake River Fake Reach 500",
        ),
        ("Bank Sta=20,80", "Bank Sta=20,60", "bank stations"),
        (
            "Exp/Cntr=0.3,0.1",
            "Exp/Cntr=0.5,0.1",
            "contraction and expansion",
        ),
        (
            "20     .03",
            "20    .035",
            "roughness of Fake River Fake Reach 500",
        ),
        (
            "Bank Sta=20,80",
            "Levee=-1,20,12,0,,\nBank Sta=20,80",
            "levees",
        ),
        (
            "Bank Sta=20,80",
            "#XS Ineff= 1 ,-1 \n       0      10      15\nBank Sta=20,80",
            "ineffective areas",
        ),
        (
            "Bank Sta=20,80",
            "#Block Obstruct= 1 ,-1 \n       0      10      15\nBank Sta=20,80",
            "obstructions",
        ),
        (
            "Lateral Weir Coef=2",
            "Lateral Weir Coef=1.5",
            "Fake Reach 450",
        ),
        (
            "20,30,2.6,",
            "20,30,2.8,",
            "weir distance, width and coefficient",
        ),
        (
            "40,0.013,",
            "40,0.024,",
            "culverts of Fake River Fake Reach 350",
        ),
        (
            "Pipe        , 0 ,10\n",
            "Pipe        , 0 ,10\nCulvert=1,5,,40,0.013,0.5,1,1,1\n",
            "culverts",
        ),
        (
            ",10,5,2,0.6,",
            ",12,5,2,0.6,",
            "gates of Fake River Fake Reach 150",
        ),
        (
            ",0.5,0,3\n",
            ",0.5,1,3\n",
            "gates of Fake River Fake Reach 150",
        ),
        (
            ",0.5,0,3\n",
            ",0.5,0,4\n",
            "gates of Fake River Fake Reach 150",
        ),
        (
            ",0.6,0,1,0.5",
            ",0.6,0,1,0.6",
            "gates of Fake River Fake Reach 150",
        ),
        (
            "Exp/Cntr=0.3,0.1",
            "Exp/Cntr(USF)=0.5,0.1\nExp/Cntr=0.3,0.1",
            "unsteady contraction and expansion",
        ),
        ("25       4", "25       6", "storage areas"),
        ("Area Type= 1", "Area Type= 0", "storage areas"),
    ] {
        let mut model = Model::new();
        model.edit("g01", from, to);
        model.refused("general_1d.compiled_geometry", wanted);
    }
}

#[test]
fn block_rows_are_compared_as_native_compiles_them() {
    // Unused rows are blank, the outer ends of a pair are open, and the text order is free.
    for text in [
        "#XS Ineff= 2 , 0 \n       0      10      15      90       0      15\n",
        "#XS Ineff= 2 , 0 \n              10      15      90              15\n",
        "#XS Ineff= 2 ,-1 \n      90     100      15       0      10      15\n",
        "#XS Ineff= 3 ,-1 \n       0      10      15      90     100      15\n",
    ] {
        let mut model = Model::new();
        model.edit("g01", "Bank Sta=20,80", &format!("{text}Bank Sta=20,80"));
        let blocks = [("Left Sta", 0., 10.), ("Right Sta", 90., 100.)];
        let rows: Vec<_> = blocks
            .iter()
            .map(|&(_, left, right)| {
                vec![
                    ("Left Sta", N(left)),
                    ("Right Sta", N(right)),
                    ("Elevation", N(15.)),
                ]
            })
            .collect();
        let xs = "/Geometry/Cross Sections";
        let kind = "Left Sta:f4,Right Sta:f4,Elevation:f4,Permanent:u1";
        model
            .tables
            .insert(format!("{xs}/Ineffective Blocks"), compound(kind, &rows));
        let info = numbers(&[0, 2, 0, 0, 0, 0, 0, 0, 0, 0]);
        model
            .tables
            .insert(format!("{xs}/Ineffective Info"), plain("i4", 2, info));
        model.build(&Options::default()).unwrap();
    }
}

#[test]
fn only_the_empty_bridge_of_a_connection_is_admitted() {
    let empty = "Connection=Link            ,150,450\nConn BR: Bridge=-1,0,-1,-1, 0 ,0.3,0.5\n\
                 Conn BR: Deck Dist Width WeirC Skew NumUp NumDn MinLoCord MaxHiCord\n\
                 ,10,3,0, 0, 0, , , 0.98, 0, 0,0,,\nConn BR: BR SE=1,0\n\
                 Conn BR: BR Bank Stations=1,,\nConn BR: BR Mann=1,0\n";
    let parse = |text: &str| {
        let doc = general_2d::text::Document::decode("geometry", text.as_bytes().to_vec())?;
        super::authored::parse(&doc).map(|_| ())
    };
    parse(empty).unwrap();
    for (from, to, wanted) in [
        ("0, 0, 0, , ,", "0, 2, 2, , ,", "Conn BR: Deck"),
        ("BR SE=1,0", "BR SE=1,4", "Conn BR: BR SE=1,4"),
        (
            "Stations=1,,",
            "Stations=1,20,80",
            "Conn BR: BR Bank Stations",
        ),
        ("Mann=1,0", "Mann=1,3", "Conn BR: BR Mann=1,3"),
    ] {
        assert!(empty.contains(from));
        assert_refusal(&*parse(&empty.replace(from, to)).unwrap_err(), wanted);
    }
}

#[test]
fn compiled_structures_outside_the_feature_set_are_refused() {
    let bridge = format!("{STRUCTURES}/Bridge Coefficient Attributes");
    let pier = format!("{STRUCTURES}/Pier Attributes");
    let pipe = format!("{STRUCTURES}/Culvert Groups/Attributes");
    let gate = format!("{STRUCTURES}/Gate Groups/Attributes");
    let all = ATTRIBUTES.to_owned();
    for (table, row, column, cell, key, wanted) in [
        (&bridge, 0, "Use WSPro", N(1.), "bridge", "WSPRO"),
        (
            &bridge,
            0,
            "Low Standard Step",
            N(0.),
            "bridge",
            "energy method is off",
        ),
        (
            &bridge,
            0,
            "Low Cord Weir Check",
            N(9.),
            "bridge",
            "low chord weir check",
        ),
        (&pier, 0, "Use Debris", N(1.), "bridge", "pier debris"),
        (
            &pier,
            0,
            "US Station",
            N(5.),
            "bridge",
            "does not stand in its opening",
        ),
        (&all, 2, "Ice Option", N(1.), "bridge", "ice cover"),
        (
            &all,
            2,
            "BR US Left Bank",
            N(30.),
            "bridge",
            "bank stations inside the bridge",
        ),
        (&pipe, 0, "Depth Blocked", N(1.), "culvert", "blocked"),
        (
            &pipe,
            0,
            "Barrels",
            N(3.),
            "culvert",
            "barrel stations are missing",
        ),
        (&gate, 0, "Head Reference", N(2.), "gate", "head reference"),
        (
            &all,
            3,
            "Pilot Flow",
            N(5.),
            "inline_structure",
            "pilot flow",
        ),
        (
            &all,
            3,
            "Culvert Groups",
            N(1.),
            "inline_structure",
            "inline culverts",
        ),
        (
            &all,
            0,
            "DS Type",
            S("XS"),
            "lateral_structure",
            "to XS is not supported",
        ),
        (
            &all,
            0,
            "Hagers Weir Coef",
            N(1.),
            "lateral_structure",
            "Hager",
        ),
        (
            &all,
            0,
            "Use Override HW Connectivity",
            N(1.),
            "lateral_structure",
            "headwater",
        ),
        (
            &all,
            0,
            "Use WS for Weir Reference",
            N(0.),
            "lateral_structure",
            "Weir Reference",
        ),
        (
            &all,
            0,
            "RS",
            S("440"),
            "compiled_geometry",
            "differ in order",
        ),
    ] {
        let mut model = Model::new();
        model.set(table, row, column, cell);
        model.refused(&format!("general_1d.{key}"), wanted);
    }
    // The text states the gate type as well.
    let mut model = Model::new();
    model.edit("g01", ",0.5,0,3\n", ",0.5,2,3\n");
    model.set(&gate, 0, "Method", N(2.));
    model.refused("general_1d.gate", "only sluice and radial gates");
}

#[test]
fn only_circular_and_box_culverts_are_admitted() {
    let table = format!("{STRUCTURES}/Culvert Groups/Attributes");
    for shape in 1..=9 {
        let mut model = Model::new();
        model.edit("g01", "Culvert=1,5,", &format!("Culvert={shape},5,5"));
        model.set(&table, 0, "Shape", N(f64::from(shape)));
        if shape <= 2 {
            model.build(&Options::default()).unwrap();
        } else {
            let wanted = format!("only circular and box culverts are supported, not shape {shape}");
            model.refused("general_1d.culvert", &wanted);
        }
    }
}

#[test]
fn a_geometry_that_is_incomplete_or_of_another_release_is_refused() {
    let key = "general_1d.compiled_geometry";
    let mut model = Model::new();
    model.banner = "HEC-RAS 7.0.2 April 2026";
    model.refused(key, "was compiled by \"HEC-RAS 7.0.2 April 2026\"");
    let mut model = Model::new();
    model.version = "1.0.21 (01Jan2026)";
    model.refused(key, "layout");
    for name in [
        SECTIONS,
        NODES,
        "/Geometry/Cross Sections/Manning's n Values",
        "/Geometry/Structures/Table Info",
        "/Geometry/River Centerlines/Attributes",
    ] {
        let mut model = Model::new();
        model.tables.remove(name).unwrap();
        model.refused(key, &format!("missing geometry table {name}"));
    }
    for (name, wanted) in [
        ("/Geometry/2D Flow Areas/Attributes", "2D flow area"),
        ("/Geometry/Pump Stations/Attributes", "pump station"),
    ] {
        let mut model = Model::new();
        let table = compound("Name:S", &[vec![("Name", S("Extra"))]]);
        model.tables.insert(name.to_owned(), table);
        model.refused(key, wanted);
    }
}
