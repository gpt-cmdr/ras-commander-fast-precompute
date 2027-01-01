//! Geometry text admission.
//!
//! The compiled geometry supplies the numbers. The text is read to refuse records this route
//! does not know, for the few values native does not compile, and to prove that both describe
//! the same model.

use super::{
    BRIDGE, CROSS_SECTION, CULVERT, GEOMETRY, INLINE, LATERAL, STORAGE,
    compiled::{Compiled, Kind, Node, StorageArea, Structures},
    number, refuse_as,
    table::Table,
};
use crate::{R, general_2d::text::Document};
use std::collections::BTreeMap;

/// One face of a deck: station, crest and low chord rows as authored. NaN is a blank.
pub(super) type Deck = Vec<[f32; 3]>;

/// A river station of the text.
pub(super) struct Station {
    pub(super) kind: Kind,
    pub(super) id: [String; 3],
    pub(super) decks: Option<[Deck; 2]>,
    /// User hydraulic tables as authored: flow and elevation. Free flow comes first.
    pub(super) curves: Vec<Vec<[String; 2]>>,
    cut_line: bool,
    /// Ground points of a cross section, or the crest of an inline or lateral weir.
    profile: Vec<[f32; 2]>,
    /// What else the text states and native compiles unchanged. A blank is NaN.
    settings: Vec<(Setting, Vec<f32>)>,
}

/// A setting that both the text and the compiled geometry hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Setting {
    Lengths,
    Banks,
    Losses,
    UnsteadyLosses,
    Roughness,
    Levees,
    Ineffective,
    Obstructions,
    /// Distance, width and coefficient of a weir or a deck.
    Weir,
    Culvert,
    Gate,
}

impl Setting {
    const fn name(self) -> &'static str {
        match self {
            Self::Lengths => "reach lengths",
            Self::Banks => "bank stations",
            Self::Losses => "contraction and expansion coefficients",
            Self::UnsteadyLosses => "unsteady contraction and expansion coefficients",
            Self::Roughness => "roughness",
            Self::Levees => "levees",
            Self::Ineffective => "ineffective areas",
            Self::Obstructions => "obstructions",
            Self::Weir => "weir distance, width and coefficient",
            Self::Culvert => "culverts",
            Self::Gate => "gates",
        }
    }
}

#[derive(Default)]
pub(super) struct Junction {
    pub(super) name: String,
    pub(super) up: Vec<[String; 2]>,
    pub(super) down: Vec<[String; 2]>,
    /// Length and angle as authored, one per joining reach.
    pub(super) lengths: Vec<(f32, Option<f32>)>,
}

/// A storage area of the text.
#[derive(Default)]
struct Area {
    name: String,
    /// The volume curve is in use, not the area and the lowest elevation.
    by_curve: bool,
    size: Vec<f32>,
    curve: Vec<f32>,
}

pub(super) struct Authored {
    pub(super) version: String,
    pub(super) title: String,
    pub(super) stations: Vec<Station>,
    areas: Vec<Area>,
    pub(super) junctions: Vec<Junction>,
    pub(super) composite_slope: f32,
}

/// The records of one object: the text after `=`, then the lines without `=` that follow it.
struct Record<'a> {
    line: usize,
    key: &'a str,
    value: &'a str,
    rows: Vec<&'a str>,
}

impl Record<'_> {
    fn fields(&self) -> Vec<&str> {
        self.value.split(',').map(str::trim).collect()
    }

    fn count(&self, scope: &'static str) -> R<usize> {
        let text = self
            .fields()
            .first()
            .copied()
            .unwrap_or_default()
            .to_owned();
        match text.parse() {
            Ok(count) => Ok(count),
            Err(_) => self.refuse(scope),
        }
    }

    fn refuse<T>(&self, scope: &'static str) -> R<T> {
        refuse_as(
            scope,
            format!(
                "geometry record {}={} on line {} is not supported",
                self.key,
                self.value.trim(),
                self.line + 1
            ),
        )
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Scope {
    File,
    Reach,
    Junction,
    Area,
    Connection,
    Node(Kind),
}

/// Records that start an object.
const STARTS: &[&str] = &[
    "River Reach",
    "Junct Name",
    "Storage Area",
    "Connection",
    "Type RM Length L Ch R",
];

/// Lines without `=` that head a table of their own.
const HEADERS: &[&str] = &[
    "Deck Dist Width WeirC",
    "IW Dist,WD,Coef",
    "IW Gate Name",
    "LW Gate Name",
    "Conn Gate Name",
    "Conn BR: Deck",
];

/// What a record may hold.
#[derive(Clone, Copy)]
enum Rule {
    /// The value reaches the solver through the compiled geometry, or not at all.
    Any,
    /// Off in every accepted model.
    Zero,
    Blank,
    /// The bridge of a connection. Only the empty one HEC-RAS writes by default.
    NoBridge,
}
use Rule::{Any, Blank, NoBridge, Zero};

const FILE: &[(&str, Rule)] = &[
    ("Geom Title", Any),
    ("Program Version", Any),
    ("Version", Any),
    ("Viewing Rectangle", Any),
    ("Chan Stop Cuts", Any),
    ("GIS Units", Any),
    ("GIS DTM Type", Any),
    ("GIS DTM", Any),
    ("GIS Stream Layer", Any),
    ("GIS Cross Section Layer", Any),
    ("GIS Map Projection", Any),
    ("GIS Projection Zone", Any),
    ("GIS Datum", Any),
    ("GIS Vertical Datum", Any),
    ("GIS Ratio Cuts To Invert", Any),
    ("GIS Limit At Bridges", Any),
    ("GIS Data Extents", Any),
    ("Geom Raster", Any),
    ("Use User Specified Reach Order", Zero),
    ("User Specified Reach Order", Any),
    ("Composite Channel Slope", Any),
    ("LCMann Time", Any),
    ("LCMann Region Time", Any),
    ("LCMann Table", Zero),
    ("Modified Puls Routing Source PlanID", Any),
    ("CM Template", Any),
    ("CM Simple Trapezoid", Any),
];
const REACH: &[(&str, Rule)] = &[
    ("River Reach", Any),
    ("Reach XY", Any),
    ("Rch Text X Y", Any),
    ("Reverse River Text", Any),
    ("Reach Upstream Storage Area", Any),
    ("Reach Downstream Storage Area", Any),
];
const JUNCTION: &[(&str, Rule)] = &[
    ("Junct Name", Any),
    ("Junct Desc", Any),
    ("Junct X Y & Text X Y", Any),
    ("Up River,Reach", Any),
    ("Dn River,Reach", Any),
    ("Junc L&A", Any),
];
const AREA: &[(&str, Rule)] = &[
    ("Storage Area", Any),
    ("Storage Area Surface Line", Any),
    ("Storage Area Type", Any),
    ("Storage Area Area", Any),
    ("Storage Area Min Elev", Any),
    ("Storage Area Vol Elev", Any),
    ("Storage Area Is2D", Zero),
    ("Storage Area Point Generation Data", Any),
    ("Storage Area 2D Points", Zero),
    ("Storage Area 2D PointsPerimeterTime", Any),
    ("Storage Area Mannings", Any),
    ("Storage Area 2D Breaklines", Zero),
    ("2D Cell Volume Filter Tolerance", Any),
    ("2D Cell Minimum Area Fraction", Any),
    ("2D Face Profile Filter Tolerance", Any),
    ("2D Face Area Elevation Profile Filter Tolerance", Any),
    ("2D Face Area Elevation Conveyance Ratio", Any),
    ("2D Face Min Length Ratio", Any),
    ("2D Face Area Laminar Depth", Any),
    ("2D Multiple Face Mann n", Any),
    ("2D Composite LC", Any),
];
const LINK: &[(&str, Rule)] = &[
    ("Connection", Any),
    ("Connection Desc", Any),
    ("Connection Line", Any),
    ("Connection Centerline Profile", Zero),
    ("Connection Last Edited Time", Any),
    ("Conn Near Repeats", Any),
    ("Connection Up SA", Any),
    ("Connection Dn SA", Any),
    ("Conn Routing Type", Any),
    ("Conn Use RC Family", Any),
    ("Conn OverFlow Method 2D", Any),
    ("Conn Weir WD", Any),
    ("Conn Weir Coef", Any),
    ("Conn Weir Is Ogee", Zero),
    ("Conn Simple Spill Pos Coef", Any),
    ("Conn Simple Spill Neg Coef", Any),
    ("Conn Simple Spill Elev", Any),
    ("Conn Weir SE", Any),
    ("Connection Culv", Any),
    ("Conn Culvert Barrel", Any),
    ("Conn Culv Bottom n", Any),
    ("Conn HTab HWMax", Any),
    ("Conn HTab TWMax", Any),
    ("Conn HTab MaxFlow", Any),
    ("Conn Outlet Rating Curve", Zero),
    ("Conn BR: Bridge", Any),
    ("Conn BR: Pressure-Weir", Any),
    ("Conn BR: Deck", NoBridge),
    ("Conn BR: BR SE", NoBridge),
    ("Conn BR: BR Bank Stations", NoBridge),
    ("Conn BR: BR Mann", NoBridge),
    ("Conn BR: BR Coef", Any),
    ("Conn BR: BR Skew", Zero),
    ("Conn BR: XS SE", NoBridge),
    ("Conn BR: XS Bank Stations", NoBridge),
    ("Conn BR: XS Mann", NoBridge),
];
const NODE: &[(&str, Rule)] = &[
    ("Type RM Length L Ch R", Any),
    ("Node Last Edited Time", Any),
    ("Node Name", Any),
    ("Node Photo", Any),
];
const SECTION: &[(&str, Rule)] = &[
    ("XS GIS Cut Line", Any),
    ("#Sta/Elev", Any),
    ("#Mann", Any),
    ("Bank Sta", Any),
    ("XS Rating Curve", Zero),
    ("XS HTab Starting El and Incr", Any),
    ("XS HTab Horizontal Distribution", Any),
    ("Exp/Cntr", Any),
    ("Exp/Cntr(USF)", Any),
    ("Minor Loss Coefficient", Any),
    ("Levee", Any),
    ("#XS Ineff", Any),
    ("Permanent Ineff", Any),
    ("#Block Obstruct", Any),
    ("Sediment Elevation", Zero),
    // The authored stations already hold the skew.
    ("Skew Angle", Any),
    ("Vertical n Elevations", Any),
    ("Vertical n for Station", Any),
    ("Vertical n Flow", Zero),
];
const CROSSING: &[(&str, Rule)] = &[
    ("Deck Dist Width WeirC", Any),
    ("Pier Skew, UpSta & Num, DnSta & Num", Any),
    ("Abutment Skew #Up #Dn", Any),
    ("BR Coef", Any),
    ("WSPro", Any),
    ("BC Design", Any),
    ("BC Mult", Any),
    ("BC HTab HWMax", Any),
    ("BC HTab TWMax", Any),
    ("BC HTab MaxFlow", Any),
    ("BC HTab FreeFlow Pts", Any),
    ("BC HTab Sub Flow Curves", Any),
    ("BC HTab Sub Flow Pts", Any),
    ("BC Use User HTab Curves", Any),
    ("BC User HTab FreeFlow(D)", Any),
    ("BC User HTab Sub Curve(D)", Any),
    ("BR U #Sta/Elev", Any),
    ("BR U #Mann", Any),
    ("BR U Banks", Any),
    ("BR D #Sta/Elev", Any),
    ("BR D #Mann", Any),
    ("BR D Banks", Any),
    ("Culvert", Any),
    ("Multiple Barrel Culv", Any),
    ("BC Culvert Barrel", Any),
    ("Culvert Bottom n", Any),
];
const DAM: &[(&str, Rule)] = &[
    ("IW Pilot Flow", Zero),
    ("#Inline Weir SE", Any),
    ("IW Dist,WD,Coef", Any),
    ("IW Gate Name", Any),
    ("IW Gate Opening", Any),
    ("Inline Weir Flap Gates", Zero),
    ("IW Outlet Rating Curve", Zero),
];
const SIDE: &[(&str, Rule)] = &[
    ("Lateral Weir Pos", Any),
    ("Lateral Weir End", Any),
    ("Lateral Weir Distance", Any),
    ("Lateral Weir TW Multiple XS", Zero),
    ("Lateral Weir WD", Any),
    ("Lateral Weir Coef", Any),
    ("Lateral Weir 2D Face", Zero),
    ("Lateral Weir WSCriteria", Any),
    ("Lateral Weir Flap Gates", Any),
    ("Lateral Weir Hagers EQN", Zero),
    ("Lateral Weir SS", Any),
    ("Lateral Weir Type", Zero),
    ("Lateral Weir Connection Pos and Dist", Any),
    ("Lateral Weir SE", Any),
    ("Lateral Weir Centerline", Zero),
    ("Lateral Weir Is Ogee", Zero),
    ("Lateral Weir HW RS Station", Any),
    ("Lateral Weir TW RS Station", Any),
    ("Lateral Weir Is ZeroHeight", Zero),
    ("Lateral Weir Is Sharp", Zero),
    ("Lateral Weir Design EG", Blank),
    ("Lateral Weir Design HT", Blank),
    ("LW OverFlow Method 2D", Zero),
    ("LW OverFlow Use Velocity Into 2D", Zero),
    ("LW Div RC", Zero),
    ("LW Gate Name", Any),
    ("LW Culv", Any),
    ("LW Culvert Barrel", Any),
    ("LW Culv Bottom n", Any),
];

fn key(kind: Kind) -> &'static str {
    match kind {
        Kind::CrossSection => CROSS_SECTION,
        Kind::Culvert => CULVERT,
        Kind::Bridge | Kind::MultipleOpening => BRIDGE,
        Kind::Inline => INLINE,
        Kind::Lateral => LATERAL,
    }
}

/// A face number and no rows, or a deck row that announces no points.
fn no_bridge(record: &Record<'_>) -> bool {
    let empty = |field: &str| matches!(field.trim(), "" | "0");
    match record.rows.as_slice() {
        [] => record.fields().iter().skip(1).all(|field| empty(field)),
        [deck] if record.key == "Conn BR: Deck" => {
            let mut counts = deck.split(',').skip(4).take(2);
            counts.clone().count() == 2 && counts.all(empty)
        }
        _ => false,
    }
}

fn admit(scope: Scope, record: &Record<'_>) -> R<()> {
    let (feature, tables): (&'static str, &[&[(&str, Rule)]]) = match scope {
        Scope::File => (GEOMETRY, &[FILE]),
        // File records follow the last object of any kind.
        Scope::Reach => (GEOMETRY, &[REACH, FILE]),
        Scope::Junction => (GEOMETRY, &[JUNCTION, FILE]),
        Scope::Area => (STORAGE, &[AREA, FILE]),
        Scope::Connection => (STORAGE, &[LINK, FILE]),
        Scope::Node(kind) => (
            key(kind),
            match kind {
                Kind::CrossSection => &[NODE, SECTION, FILE],
                Kind::Inline => &[NODE, DAM, FILE],
                Kind::Lateral => &[NODE, SIDE, FILE],
                _ => &[NODE, CROSSING, FILE],
            },
        ),
    };
    let rule = tables
        .iter()
        .flat_map(|table| table.iter())
        .find(|(name, _)| *name == record.key)
        .map(|(_, rule)| *rule);
    let first = record
        .fields()
        .first()
        .copied()
        .unwrap_or_default()
        .to_owned();
    let ok = match rule {
        Some(Any) => true,
        Some(Zero) => matches!(first.as_str(), "" | "0" | "False"),
        Some(Blank) => first.is_empty(),
        Some(NoBridge) => no_bridge(record),
        None => false,
    };
    if ok { Ok(()) } else { record.refuse(feature) }
}

fn records(doc: &Document) -> R<Vec<Record<'_>>> {
    let mut out: Vec<Record<'_>> = Vec::new();
    let mut description = false;
    for (line, text) in doc.lines.iter().enumerate() {
        match text.trim() {
            "BEGIN DESCRIPTION:" if !description => description = true,
            "END DESCRIPTION:" if description => description = false,
            "BEGIN DESCRIPTION:" | "END DESCRIPTION:" => {
                return refuse_as(
                    GEOMETRY,
                    format!("geometry line {}: unmatched description", line + 1),
                );
            }
            _ if description => {}
            _ if !text.is_ascii() => {
                return refuse_as(GEOMETRY, format!("geometry line {} is not ASCII", line + 1));
            }
            // A deck without a low chord has blank rows.
            "" => {
                if let Some(deck) = out.last_mut().filter(|r| r.key.starts_with("Deck Dist")) {
                    deck.rows.push(text);
                }
            }
            body => {
                if let Some(header) = HEADERS.iter().find(|h| body.starts_with(**h)) {
                    out.push(Record {
                        line,
                        key: header,
                        value: "",
                        rows: Vec::new(),
                    });
                } else if let Some(rest) = body.strip_prefix("Bridge Culvert-") {
                    // The compiled structure holds these switches.
                    let known = rest.split(',').all(|v| matches!(v.trim(), "0" | "-1"));
                    if !known {
                        return refuse_as(
                            BRIDGE,
                            format!("geometry line {}: {body:?} is not supported", line + 1),
                        );
                    }
                } else if let Some((key, value)) = text.split_once('=') {
                    out.push(Record {
                        line,
                        key: key.trim(),
                        value,
                        rows: Vec::new(),
                    });
                } else if let Some(last) = out.last_mut() {
                    last.rows.push(text);
                } else {
                    return refuse_as(
                        GEOMETRY,
                        format!("geometry line {}: unexpected {body:?}", line + 1),
                    );
                }
            }
        }
    }
    if description {
        return refuse_as(GEOMETRY, "a geometry description does not end");
    }
    Ok(out)
}

/// `count` fields of eight characters, ten to a row. Trailing blanks may be cut off.
fn wide_row(scope: &'static str, record: &Record<'_>, rows: &[&str], count: usize) -> R<Vec<f32>> {
    wide_rows(scope, record, rows, count, 10)
}

fn wide_rows(
    scope: &'static str,
    record: &Record<'_>,
    rows: &[&str],
    count: usize,
    width: usize,
) -> R<Vec<f32>> {
    let mut out = Vec::with_capacity(count);
    for (index, row) in rows.iter().take(count.div_ceil(width)).enumerate() {
        for column in 0..(count - index * width).min(width) {
            let end = ((column + 1) * 8).min(row.len());
            let text = row.get(column * 8..end).unwrap_or_default().trim();
            match (text.is_empty(), number(text)) {
                (true, _) => out.push(f32::NAN),
                (false, Some(value)) => out.push(value),
                _ => {
                    return refuse_as(
                        scope,
                        format!(
                            "geometry table after line {}: {text:?} is not a number",
                            record.line + 1
                        ),
                    );
                }
            }
        }
    }
    Ok(out)
}

/// Rows of three values, three rows to a line.
fn triples(scope: &'static str, record: &Record<'_>) -> R<Vec<[f32; 3]>> {
    let count = record.count(scope)? * 3;
    let values = wide_rows(scope, record, &record.rows, count, 9)?;
    if values.len() != count {
        return record.refuse(scope);
    }
    Ok(values.as_chunks::<3>().0.to_vec())
}

/// The chosen comma-separated fields as numbers. A blank is NaN.
fn numbers(scope: &'static str, record: &Record<'_>, text: &str, chosen: &[usize]) -> R<Vec<f32>> {
    let fields: Vec<&str> = text.split(',').map(str::trim).collect();
    let mut out = Vec::with_capacity(chosen.len());
    for &at in chosen {
        let field = fields.get(at).copied().unwrap_or_default();
        match (field.is_empty(), number(field)) {
            (true, _) => out.push(f32::NAN),
            (false, Some(value)) => out.push(value),
            _ => return record.refuse(scope),
        }
    }
    Ok(out)
}

/// The settings a record of a river station states.
fn setting(kind: Kind, record: &Record<'_>) -> R<Option<(Setting, Vec<f32>)>> {
    let scope = key(kind);
    let first = record.rows.first().copied().unwrap_or_default();
    let own = |chosen: &[usize]| numbers(scope, record, record.value, chosen);
    let row = |chosen: &[usize]| numbers(scope, record, first, chosen);
    let section = kind == Kind::CrossSection;
    Ok(Some(match record.key {
        "Type RM Length L Ch R" if section => (Setting::Lengths, own(&[2, 3, 4])?),
        "Bank Sta" => (Setting::Banks, own(&[0, 1])?),
        // The text has the expansion first, the compiled table the contraction.
        "Exp/Cntr" => (Setting::Losses, own(&[1, 0])?),
        "Exp/Cntr(USF)" => (Setting::UnsteadyLosses, own(&[1, 0])?),
        "Levee" => {
            let mut values = own(&[1, 2, 4, 5])?;
            for (side, flag) in own(&[0, 3])?.into_iter().enumerate() {
                if flag.is_nan() || flag == 0.0 {
                    values[side * 2..side * 2 + 2].fill(f32::NAN);
                }
            }
            (Setting::Levees, values)
        }
        "#Mann" => {
            let rows = triples(scope, record)?;
            let pairs = rows.iter().flat_map(|row| [row[0], row[1]]);
            (Setting::Roughness, pairs.collect())
        }
        "#XS Ineff" => {
            let rows = triples(scope, record)?;
            // A left and a right area reach to the ends of the ground line, whatever the text
            // says there. Blocks (-1) stand as written. A row without an elevation is not used.
            let pair = own(&[1])? == [0.0];
            if pair && rows.len() != 2 {
                return record.refuse(scope);
            }
            let mut values = Vec::new();
            for (at, [left, right, level]) in rows.into_iter().enumerate() {
                match pair {
                    _ if level.is_nan() => {}
                    true if at == 0 => values.extend([f32::NEG_INFINITY, right, level]),
                    true => values.extend([left, f32::INFINITY, level]),
                    false => values.extend([left, right, level]),
                }
            }
            (Setting::Ineffective, values)
        }
        "#Block Obstruct" => {
            let mut rows = triples(scope, record)?;
            rows.retain(|row| !row[2].is_nan());
            (Setting::Obstructions, rows.concat())
        }
        "Deck Dist Width WeirC" | "IW Dist,WD,Coef" => (Setting::Weir, row(&[0, 1, 2])?),
        "Lateral Weir Distance" | "Lateral Weir WD" | "Lateral Weir Coef" => {
            (Setting::Weir, own(&[0])?)
        }
        "Culvert" | "Multiple Barrel Culv" | "LW Culv" => {
            let mut values = own(&[0, 1, 2, 3, 4, 5, 6, 7, 8])?;
            // A circular culvert has only a rise.
            if values[0] == 1.0 && values[2].is_nan() {
                values[2] = values[1];
            }
            (Setting::Culvert, values)
        }
        "IW Gate Name" | "LW Gate Name" => (Setting::Gate, row(&[1, 2, 3, 4, 5, 6, 7, 8, 9])?),
        _ => return Ok(None),
    }))
}

/// Pairs of sixteen-column fields, five fields to a row. Native copies them digit for digit.
fn curve(record: &Record<'_>) -> R<Vec<[String; 2]>> {
    let count = record.count(BRIDGE)? * 2;
    let mut fields = Vec::with_capacity(count);
    for row in &record.rows {
        for field in row.as_bytes().chunks(16) {
            let text = std::str::from_utf8(field)?.trim();
            if text.is_empty() {
                continue;
            }
            if number(text).is_none() {
                return record.refuse(BRIDGE);
            }
            fields.push(text.to_owned());
        }
    }
    if fields.len() != count {
        return record.refuse(BRIDGE);
    }
    Ok(fields
        .as_chunks::<2>()
        .0
        .iter()
        .map(|[flow, level]| [flow.clone(), level.clone()])
        .collect())
}

fn decks(record: &Record<'_>) -> R<[Deck; 2]> {
    let bad = |what: &str| {
        refuse_as(
            BRIDGE,
            format!("deck record on line {}: {what}", record.line + 1),
        )
    };
    let Some(settings) = record.rows.first() else {
        return bad("no settings");
    };
    let fields: Vec<&str> = settings.split(',').map(str::trim).collect();
    let count = |at: usize| fields.get(at).and_then(|text| text.parse::<usize>().ok());
    let (Some(up), Some(down)) = (count(4), count(5)) else {
        return bad("no point counts");
    };
    let mut rest = &record.rows[1..];
    let mut faces = [Vec::new(), Vec::new()];
    for (face, count) in faces.iter_mut().zip([up, down]) {
        let mut columns = Vec::new();
        for _ in 0..3 {
            let Some((rows, after)) = rest.split_at_checked(count.div_ceil(10)) else {
                return bad("a table is too short");
            };
            columns.push(wide_row(BRIDGE, record, rows, count)?);
            rest = after;
        }
        *face = (0..count)
            .map(|i| [columns[0][i], columns[1][i], columns[2][i]])
            .collect();
        if face.iter().any(|row| row[0].is_nan() || row[1].is_nan()) {
            return bad("a station or crest is blank");
        }
    }
    Ok(faces)
}

fn reach(record: &Record<'_>) -> R<[String; 2]> {
    match record.fields().as_slice() {
        [river, reach] if !river.is_empty() && !reach.is_empty() => {
            Ok([(*river).to_owned(), (*reach).to_owned()])
        }
        _ => record.refuse(GEOMETRY),
    }
}

pub(super) fn parse(doc: &Document) -> R<Authored> {
    let records = records(doc)?;
    let mut scope = Scope::File;
    let mut current: Option<[String; 2]> = None;
    let mut stations: Vec<Station> = Vec::new();
    let mut areas: Vec<Area> = Vec::new();
    let mut junctions: Vec<Junction> = Vec::new();
    let mut single: BTreeMap<&str, &str> = BTreeMap::new();
    for record in &records {
        if STARTS.contains(&record.key) {
            scope = match record.key {
                "River Reach" => {
                    current = Some(reach(record)?);
                    Scope::Reach
                }
                "Junct Name" => {
                    junctions.push(Junction {
                        name: record.value.trim().to_owned(),
                        ..Junction::default()
                    });
                    Scope::Junction
                }
                "Storage Area" => {
                    let name = record.fields().first().copied().unwrap_or_default();
                    areas.push(Area {
                        name: name.to_owned(),
                        ..Area::default()
                    });
                    Scope::Area
                }
                "Connection" => Scope::Connection,
                _ => {
                    let fields = record.fields();
                    let kind = match fields.first().copied() {
                        Some("1") => Kind::CrossSection,
                        Some("2") => Kind::Culvert,
                        Some("3") => Kind::Bridge,
                        Some("4") => Kind::MultipleOpening,
                        Some("5") => Kind::Inline,
                        Some("6") => Kind::Lateral,
                        _ => return record.refuse(GEOMETRY),
                    };
                    let (Some([river, reach]), Some(station)) = (&current, fields.get(1)) else {
                        return record.refuse(GEOMETRY);
                    };
                    stations.push(Station {
                        kind,
                        id: [river.clone(), reach.clone(), (*station).to_owned()],
                        decks: None,
                        curves: Vec::new(),
                        cut_line: false,
                        profile: Vec::new(),
                        settings: Vec::new(),
                    });
                    Scope::Node(kind)
                }
            };
        }
        admit(scope, record)?;
        match (scope, record.key) {
            (_, "Geom Title" | "Program Version" | "Composite Channel Slope") => {
                if single.insert(record.key, record.value.trim()).is_some() {
                    return record.refuse(GEOMETRY);
                }
            }
            (Scope::Area, name) => {
                let Some(area) = areas.last_mut() else {
                    continue;
                };
                match name {
                    "Storage Area Type" => {
                        area.by_curve = match record.value.trim() {
                            "0" => false,
                            "1" => true,
                            _ => return record.refuse(STORAGE),
                        };
                    }
                    "Storage Area Area" | "Storage Area Min Elev" => {
                        area.size
                            .extend(numbers(STORAGE, record, record.value, &[0])?);
                    }
                    "Storage Area Vol Elev" => {
                        let count = record.count(STORAGE)? * 2;
                        area.curve = wide_row(STORAGE, record, &record.rows, count)?;
                    }
                    _ => {}
                }
            }
            (Scope::Junction, name) => {
                let Some(junction) = junctions.last_mut() else {
                    continue;
                };
                match name {
                    "Up River,Reach" => junction.up.push(reach(record)?),
                    "Dn River,Reach" => junction.down.push(reach(record)?),
                    "Junc L&A" => {
                        let fields = record.fields();
                        let length = fields.first().and_then(|t| number(t));
                        let angle = match fields.get(1).copied().unwrap_or_default() {
                            "" => Some(None),
                            text => number(text).map(Some),
                        };
                        let (Some(length), Some(angle)) = (length, angle) else {
                            return record.refuse(GEOMETRY);
                        };
                        junction.lengths.push((length, angle));
                    }
                    _ => {}
                }
            }
            (Scope::Node(kind), name) => {
                let Some(station) = stations.last_mut() else {
                    continue;
                };
                if let Some(found) = setting(kind, record)? {
                    station.settings.push(found);
                }
                match name {
                    "#Sta/Elev" | "#Inline Weir SE" | "Lateral Weir SE" => {
                        let count = record.count(key(kind))? * 2;
                        let Some(rows) = record.rows.get(..count.div_ceil(10)) else {
                            return record.refuse(key(kind));
                        };
                        let values = wide_row(key(kind), record, rows, count)?;
                        station.profile = values.as_chunks::<2>().0.to_vec();
                    }
                    "XS GIS Cut Line" => station.cut_line = true,
                    "BC User HTab FreeFlow(D)" | "BC User HTab Sub Curve(D)" => {
                        station.curves.push(curve(record)?);
                    }
                    "Deck Dist Width WeirC" => station.decks = Some(decks(record)?),
                    _ => {}
                }
            }
            _ => {}
        }
    }
    let slope = single
        .get("Composite Channel Slope")
        .copied()
        .unwrap_or("5");
    let Some(slope) = number(slope).filter(|n| *n >= 0.0) else {
        return refuse_as(
            GEOMETRY,
            format!("geometry record Composite Channel Slope={slope} is not a number"),
        );
    };
    Ok(Authored {
        version: single
            .get("Program Version")
            .copied()
            .unwrap_or_default()
            .to_owned(),
        title: single
            .get("Geom Title")
            .copied()
            .unwrap_or_default()
            .to_owned(),
        stations,
        areas,
        junctions,
        composite_slope: slope,
    })
}

/// Equal values. Native compiles a blank as a blank or as zero.
fn agree(text: &[f32], compiled: &[f32]) -> bool {
    text.len() == compiled.len()
        && text
            .iter()
            .zip(compiled)
            .all(|(a, b)| a == b || (a.is_nan() && (b.is_nan() || *b == 0.0)))
}

impl Station {
    /// The first setting that has another value in the compiled geometry.
    fn differs(&self, compiled: &Compiled, node: &Node) -> R<Option<Setting>> {
        let stated = |setting: Setting| {
            let found = self
                .settings
                .iter()
                .filter(move |(what, _)| *what == setting);
            found.map(|(_, values)| values.as_slice())
        };
        let ground = |point: Option<&[f32; 2]>| point.map_or(f32::NAN, |point| point[0]);
        let (start, end) = (ground(self.profile.first()), ground(self.profile.last()));
        let mut pairs: Vec<(Setting, Vec<f32>, Vec<f32>)> = Vec::new();
        let mut pair = |what: Setting, values: Vec<f32>| {
            let mut text = stated(what).collect::<Vec<_>>().concat();
            for value in &mut text {
                if value.is_infinite() {
                    *value = if *value < 0.0 { start } else { end };
                }
            }
            if matches!(what, Setting::Ineffective | Setting::Obstructions) {
                // Native sorts the blocks by station.
                let rows = text.as_chunks_mut::<3>().0;
                rows.sort_by(|a, b| a[0].total_cmp(&b[0]));
            }
            pairs.push((what, text, values));
        };
        if self.kind == Kind::CrossSection {
            let section = &compiled.sections[node.at];
            pair(Setting::Lengths, section.lengths.to_vec());
            pair(Setting::Banks, section.banks.to_vec());
            pair(Setting::Losses, section.losses[..2].to_vec());
            let unsteady = &section.losses[2..];
            if stated(Setting::UnsteadyLosses).next().is_some()
                || unsteady.iter().any(|value| !value.is_nan())
            {
                pair(Setting::UnsteadyLosses, unsteady.to_vec());
            }
            pair(Setting::Roughness, section.authored_roughness.concat());
            pair(Setting::Obstructions, section.obstructions.concat());
            let blocks: Vec<_> = section.ineffective.iter().map(|(row, _)| *row).collect();
            pair(Setting::Ineffective, blocks.concat());
            let mut levees = section.levees;
            for (side, grounded) in section.grounded.into_iter().enumerate() {
                if grounded {
                    levees[side * 2 + 1] = f32::NAN;
                }
            }
            if stated(Setting::Levees).next().is_some()
                || !levees[0].is_nan()
                || !levees[2].is_nan()
            {
                pair(Setting::Levees, levees.to_vec());
            }
        } else if let Some(found) = &compiled.structures {
            let cells = |table: &Table, row: usize, columns: &[&str]| -> R<Vec<f32>> {
                columns
                    .iter()
                    .map(|name| table.f32_or_blank(row, name))
                    .collect()
            };
            if stated(Setting::Weir).next().is_some() {
                let distance = match self.kind {
                    Kind::Lateral => "LW HW Distance",
                    _ => "Upstream Distance",
                };
                let columns = [distance, "Weir Width", "Weir Coef"];
                pair(Setting::Weir, cells(&found.attributes, node.at, &columns)?);
            }
            let mut values = Vec::new();
            if let Some((groups, _)) = &found.culverts {
                for row in Structures::owned(groups, node.at)? {
                    let whole = |name| groups.i32(row, name).map(|n| n as f32);
                    values.push(whole("Shape")?);
                    let columns = [
                        "Rise",
                        "Span",
                        "Length",
                        "Mann Top",
                        "Entrance Loss",
                        "Exit Loss",
                    ];
                    values.extend(cells(groups, row, &columns)?);
                    values.extend([whole("Chart")?, whole("Scale")?]);
                }
            }
            pair(Setting::Culvert, values);
            let mut values = Vec::new();
            if let Some((groups, _)) = &found.gates {
                for row in Structures::owned(groups, node.at)? {
                    let method = groups.i32(row, "Method")?;
                    let coefficient = match method {
                        1 => "Radial Coef",
                        _ => "Sluice Coef",
                    };
                    let columns = [
                        "Width",
                        "Height",
                        "Invert",
                        coefficient,
                        "Trunion Exponent",
                        "Open Exponent",
                        "Head Exponent",
                    ];
                    values.extend(cells(groups, row, &columns)?);
                    values.extend([method as f32, groups.f32_or_blank(row, "Weir Coef")?]);
                }
            }
            pair(Setting::Gate, values);
        }
        let other = pairs
            .into_iter()
            .find(|(_, text, values)| !agree(text, values));
        Ok(other.map(|(what, _, _)| what))
    }
}

impl Authored {
    /// The compiled geometry must hold the same river stations as the text, in the same order.
    pub(super) fn matches(&self, compiled: &mut Compiled) -> R<()> {
        let stale = |what: &str| {
            refuse_as(
                super::COMPILED,
                format!("the compiled geometry does not match the geometry text: {what}"),
            )
        };
        if self.title != compiled.title {
            return stale("the titles differ");
        }
        let nodes: Vec<_> = compiled.nodes().collect();
        if nodes.len() != self.stations.len() {
            return stale("the number of river stations differs");
        }
        // Text reaches may stand in another order than compiled ones; stations may not.
        for ((reach, node), station) in nodes.iter().zip(&self.stations) {
            let id = match node.kind {
                Kind::CrossSection => compiled.sections[node.at].id[2].as_str(),
                _ => match &compiled.structures {
                    Some(found) => found.attributes.text(node.at, "RS")?,
                    None => "",
                },
            };
            if node.kind != station.kind || reach.id != station.id[..2] || id != station.id[2] {
                return stale(&format!(
                    "river station {} {} {}",
                    station.id[0], station.id[1], station.id[2]
                ));
            }
            let profile = match (node.kind, &compiled.structures) {
                (Kind::CrossSection, _) => compiled.sections[node.at].ground.as_slice(),
                (Kind::Inline | Kind::Lateral, Some(found)) => {
                    found.points(node.at, "Centerline Profile")?
                }
                _ => continue,
            };
            if profile != station.profile {
                return stale(&format!(
                    "the profile of {} {} {}",
                    station.id[0], station.id[1], station.id[2]
                ));
            }
        }
        for ((_, node), station) in nodes.iter().zip(&self.stations) {
            if let Some(what) = station.differs(compiled, node)? {
                return stale(&format!(
                    "the {} of {} {} {}",
                    what.name(),
                    station.id[0],
                    station.id[1],
                    station.id[2]
                ));
            }
        }
        let same = |(text, area): (&Area, &StorageArea)| {
            let values = if text.by_curve {
                agree(&text.curve, area.curve.as_flattened())
            } else {
                agree(&text.size, &[area.area, area.low])
            };
            text.name == area.name && values
        };
        if self.areas.len() != compiled.areas.len()
            || !self.areas.iter().zip(&compiled.areas).all(same)
        {
            return stale("the storage areas differ");
        }
        if self.junctions.len() != compiled.junctions.len()
            || self
                .junctions
                .iter()
                .zip(&compiled.junctions)
                .any(|(a, b)| a.name != b.name)
        {
            return stale("the junctions differ");
        }
        let georeferenced: Vec<usize> = nodes
            .iter()
            .zip(&self.stations)
            .filter(|(_, station)| station.cut_line)
            .map(|((_, node), _)| node.at)
            .collect();
        for at in georeferenced {
            compiled.sections[at].georeferenced = true;
        }
        Ok(())
    }
}
