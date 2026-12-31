//! The compiled geometry: cross sections, structures, storage areas and their node numbers.

use super::{
    COMPILED,
    outline::height,
    table::{Table, rows, slice},
};
use crate::{
    R,
    bald_eagle_1d_execution::cutline_centroid,
    general_2d::text::number,
    junction_execution::{intersection, polylines},
};
use hdf5_reader::Hdf5File;
use std::path::Path;

const XS: &str = "/Geometry/Cross Sections";
const STRUCTURES: &str = "/Geometry/Structures";
const LINES: &str = "/Geometry/River Centerlines";
const AREAS: &str = "/Geometry/Storage Areas";
const NODES: &str = "/Geometry/GeomPreprocess/Node Info/Node Attributes";

pub(super) const BANNER: &str = "HEC-RAS 6.6 September 2024";
const GEOMETRY_VERSION: &str = "1.0.20 (20Sep2024)";

fn refuse<T>(detail: impl Into<String>) -> R<T> {
    super::refuse_as(COMPILED, detail)
}

/// Roughness of a section, by station or by station and elevation.
pub(super) enum Roughness {
    Stations(Vec<[f32; 2]>),
    Elevations {
        stations: Vec<f32>,
        elevations: Vec<f32>,
        /// One row per elevation, one value per station.
        values: Vec<Vec<f32>>,
    },
}

pub(super) struct CrossSection {
    pub(super) id: [String; 3],
    pub(super) name: String,
    /// Left overbank, channel and right overbank reach lengths.
    pub(super) lengths: [f32; 3],
    pub(super) banks: [f32; 2],
    /// Contraction and expansion, then the unsteady pair. NaN is a blank.
    pub(super) losses: [f32; 4],
    pub(super) minor_loss: f32,
    /// Left station and elevation, right station and elevation. NaN is no levee.
    pub(super) levees: [f32; 4],
    /// The left and the right levee are as high as the ground they stand on.
    pub(super) grounded: [bool; 2],
    pub(super) table: (f32, f32, i32),
    pub(super) ground: Vec<[f32; 2]>,
    pub(super) roughness: Roughness,
    /// Station and value of each row as authored.
    pub(super) authored_roughness: Vec<[f32; 2]>,
    /// Roughness rows as compiled, which native counts before it drops the repeated ones.
    pub(super) rows: usize,
    pub(super) obstructions: Vec<[f32; 3]>,
    pub(super) ineffective: Vec<([f32; 3], bool)>,
    pub(super) position: [f64; 2],
    pub(super) cut: Vec<[f64; 2]>,
    /// The text has a cut line. Native draws one for sections without it.
    pub(super) georeferenced: bool,
}

impl CrossSection {
    pub(super) fn low_point(&self) -> f32 {
        self.ground
            .iter()
            .map(|p| p[1])
            .fold(f32::INFINITY, f32::min)
    }
}

pub(super) struct StorageArea {
    pub(super) name: String,
    pub(super) area: f32,
    pub(super) low: f32,
    /// Elevation and volume.
    pub(super) curve: Vec<[f32; 2]>,
    pub(super) polygon: Vec<[f64; 2]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    CrossSection,
    Culvert,
    Bridge,
    MultipleOpening,
    Inline,
    Lateral,
}

/// A node of a reach. `at` indexes the cross sections or the structures.
pub(super) struct Node {
    pub(super) kind: Kind,
    pub(super) at: usize,
    /// One-based solver number.
    pub(super) number: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum End {
    External,
    Junction(String),
    StorageArea(String),
}

pub(super) struct Reach {
    pub(super) id: [String; 2],
    pub(super) up: End,
    pub(super) down: End,
    pub(super) nodes: Vec<Node>,
}

pub(super) struct Junction {
    pub(super) name: String,
    pub(super) momentum: bool,
    pub(super) energy: bool,
}

/// Tables below the structure group. Absent tables stay `None`.
pub(super) struct Structures {
    pub(super) attributes: Table,
    pub(super) info: Table,
    pub(super) profile: Vec<[f32; 2]>,
    pub(super) bridges: Option<Table>,
    pub(super) piers: Option<(Table, Vec<[f32; 2]>)>,
    pub(super) abutments: Option<(Table, Vec<[f32; 2]>)>,
    pub(super) culverts: Option<(Table, Table)>,
    pub(super) gates: Option<(Table, Table)>,
    pub(super) openings: Option<Table>,
    pub(super) curves: Option<(Table, Vec<[f32; 2]>)>,
    pub(super) roughness: Vec<[f32; 2]>,
}

impl Structures {
    /// Rows of a child table that belong to structure `id`.
    pub(super) fn owned(table: &Table, id: usize) -> R<Vec<usize>> {
        let mut found = Vec::new();
        for row in 0..table.len() {
            if table.count(row, "Structure ID")? == id {
                found.push(row);
            }
        }
        Ok(found)
    }

    /// One of the profiles of structure `id`, such as `US BR Weir Profile`.
    pub(super) fn points(&self, id: usize, name: &str) -> R<&[[f32; 2]]> {
        slice(
            name,
            &self.profile,
            self.info.i32(id, &format!("{name} (Index)"))?,
            self.info.i32(id, &format!("{name} (Count)"))?,
        )
    }

    pub(super) fn label(&self, id: usize) -> String {
        let text = |column| self.attributes.text(id, column).unwrap_or_default();
        match text("RS") {
            "" => format!("connection {}", text("Connection")),
            station => format!("{} {} {station}", text("River"), text("Reach")),
        }
    }
}

pub(super) struct Compiled {
    pub(super) title: String,
    pub(super) sections: Vec<CrossSection>,
    pub(super) reaches: Vec<Reach>,
    pub(super) junctions: Vec<Junction>,
    pub(super) areas: Vec<StorageArea>,
    pub(super) structures: Option<Structures>,
    /// Solver nodes: storage areas, connections and everything on the reaches.
    pub(super) node_count: usize,
    /// Structure rows of the storage area connections, in node order.
    pub(super) connections: Vec<usize>,
}

fn optional(file: &Hdf5File, path: &str) -> R<Option<Table>> {
    if file.dataset(path).is_ok() {
        Table::read(file, path).map(Some)
    } else {
        Ok(None)
    }
}

/// Attribute table and point table that exist together or not at all.
fn paired(file: &Hdf5File, table: &str, points: &str) -> R<Option<(Table, Vec<[f32; 2]>)>> {
    match optional(file, table)? {
        Some(table) => Ok(Some((table, rows::<2, f32>(file, points)?))),
        None => Ok(None),
    }
}

fn nested(file: &Hdf5File, group: &str, child: &str) -> R<Option<(Table, Table)>> {
    match optional(file, &format!("{group}/Attributes"))? {
        Some(table) => Ok(Some((
            table,
            Table::read(file, &format!("{group}/{child}/Attributes"))?,
        ))),
        None => Ok(None),
    }
}

fn structures(file: &Hdf5File) -> R<Option<Structures>> {
    let Some(attributes) = optional(file, &format!("{STRUCTURES}/Attributes"))? else {
        return Ok(None);
    };
    let at = |name: &str| format!("{STRUCTURES}/{name}");
    let points = |name: &str| -> R<Vec<[f32; 2]>> {
        if file.dataset(&at(name)).is_ok() {
            rows::<2, f32>(file, &at(name))
        } else {
            Ok(Vec::new())
        }
    };
    let found = Structures {
        info: Table::read(file, &at("Table Info"))?,
        profile: points("Profile Data")?,
        bridges: optional(file, &at("Bridge Coefficient Attributes"))?,
        piers: paired(file, &at("Pier Attributes"), &at("Pier Data"))?,
        abutments: paired(file, &at("Abutment Attributes"), &at("Abutment Data"))?,
        culverts: nested(file, &at("Culvert Groups"), "Barrels")?,
        gates: nested(file, &at("Gate Groups"), "Openings")?,
        openings: optional(file, &at("Multiple Opening Attributes"))?,
        curves: paired(file, &at("User Curves Attributes"), &at("User Curves Data"))?,
        roughness: points("Mannings Data")?,
        attributes,
    };
    if found.info.len() != found.attributes.len() {
        return refuse("the structure tables differ in length");
    }
    Ok(Some(found))
}

/// Native drops an earlier row when a later one repeats its station, and sorts what is left.
/// A row without a value is not a row, and neither is one beyond the end of the ground line.
pub(super) fn last_by_station(values: &[[f32; 2]], ground: &[[f32; 2]]) -> Vec<[f32; 2]> {
    let mut kept: Vec<[f32; 2]> = Vec::with_capacity(values.len());
    let end = ground.last().map_or(f32::INFINITY, |p| p[0]);
    let used = |row: &&[f32; 2]| row[0] <= end && row[1] > 0.0;
    for &row in values.iter().filter(used) {
        match kept.iter_mut().find(|old| old[0] == row[0]) {
            Some(old) => *old = row,
            None => kept.push(row),
        }
    }
    kept.sort_by(|a, b| a[0].total_cmp(&b[0]));
    kept
}

fn by_elevation(file: &Hdf5File, path: &str) -> R<Roughness> {
    let Ok(data) = file.dataset(path) else {
        return refuse(format!("missing geometry table {path}"));
    };
    let list = |name: &str| -> R<Vec<f32>> {
        let raw = data.attribute(name)?.raw_data.clone();
        Ok(raw
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect())
    };
    let (stations, elevations) = (list("Stations")?, list("Elevations")?);
    let array = data.read_array::<f32>()?;
    if array.shape() != [elevations.len(), stations.len()] || stations.is_empty() {
        return refuse(format!("{path} has an invalid shape"));
    }
    let flat: Vec<f32> = array.iter().copied().collect();
    Ok(Roughness::Elevations {
        values: flat.chunks(stations.len()).map(<[f32]>::to_vec).collect(),
        stations,
        elevations,
    })
}

fn roughness(
    file: &Hdf5File,
    id: &[String; 3],
    mode: &str,
    values: &[[f32; 2]],
    ground: &[[f32; 2]],
) -> R<Roughness> {
    let path = format!(
        "{XS}/Vertical Mannings Data/{}, {} ({})",
        id[0], id[1], id[2]
    );
    // The mode of most sections with a table by elevation still reads as horizontal.
    if file.dataset(&path).is_ok() && matches!(mode, "Horiz Mann n" | "Mann n by Elev") {
        return by_elevation(file, &path);
    }
    match mode {
        "Horiz Mann n" | "Basic Mann n" => Ok(Roughness::Stations(last_by_station(values, ground))),
        _ => refuse(format!(
            "cross section {} {} {} uses the roughness method {mode:?}",
            id[0], id[1], id[2]
        )),
    }
}

/// Blocks and their owner rows. The group is absent when no section has one.
fn blocks(file: &Hdf5File, name: &str) -> R<Option<(Vec<[i32; 2]>, Table)>> {
    match optional(file, &format!("{XS}/{name} Blocks"))? {
        Some(table) => Ok(Some((
            rows::<2, i32>(file, &format!("{XS}/{name} Info"))?,
            table,
        ))),
        None => Ok(None),
    }
}

fn block_rows(table: &Option<(Vec<[i32; 2]>, Table)>, at: usize) -> R<Vec<usize>> {
    let Some((info, table)) = table else {
        return Ok(Vec::new());
    };
    let all: Vec<usize> = (0..table.len()).collect();
    match info.get(at) {
        Some(row) => Ok(slice("cross-section block", &all, row[0], row[1])?.to_vec()),
        None => refuse("a cross-section block table is too short"),
    }
}

fn sections(file: &Hdf5File, lines: &[([String; 2], Vec<[f64; 2]>)]) -> R<Vec<CrossSection>> {
    let table = Table::read(file, &format!("{XS}/Attributes"))?;
    let ground_info = rows::<2, i32>(file, &format!("{XS}/Station Elevation Info"))?;
    let ground = rows::<2, f32>(file, &format!("{XS}/Station Elevation Values"))?;
    let mann_info = rows::<2, i32>(file, &format!("{XS}/Manning's n Info"))?;
    let mann = rows::<2, f32>(file, &format!("{XS}/Manning's n Values"))?;
    let ineffective = blocks(file, "Ineffective")?;
    let obstructions = blocks(file, "Obstruction")?;
    let cuts = polylines(file, XS, table.len())?;
    if ground_info.len() != table.len() || mann_info.len() != table.len() {
        return refuse("the cross-section tables differ in length");
    }
    let mut out = Vec::with_capacity(table.len());
    for row in 0..table.len() {
        let id = [
            table.text(row, "River")?.to_owned(),
            table.text(row, "Reach")?.to_owned(),
            table.text(row, "RS")?.to_owned(),
        ];
        let Some((_, line)) = lines.iter().find(|(reach, _)| reach[..] == id[..2]) else {
            return refuse(format!("reach {} {} has no centerline", id[0], id[1]));
        };
        let position = match intersection(&cuts[row], line) {
            Ok(position) => position,
            // Native uses the middle of a cut line that misses the centerline.
            Err(error) if error.to_string().starts_with("missing") => cutline_centroid(&cuts[row])?,
            Err(error) => {
                return refuse(format!(
                    "cross section {} {} {}: {error}",
                    id[0], id[1], id[2]
                ));
            }
        };
        let mut blocked = Vec::new();
        for at in block_rows(&obstructions, row)? {
            let (_, t) = obstructions.as_ref().ok_or("missing obstruction table")?;
            blocked.push([
                t.f32(at, "Left Sta")?,
                t.f32(at, "Right Sta")?,
                t.f32(at, "Elevation")?,
            ]);
        }
        let mut still = Vec::new();
        for at in block_rows(&ineffective, row)? {
            let (_, t) = ineffective.as_ref().ok_or("missing ineffective table")?;
            still.push((
                [
                    t.f32(at, "Left Sta")?,
                    t.f32(at, "Right Sta")?,
                    t.f32(at, "Elevation")?,
                ],
                t.flag(at, "Permanent")?,
            ));
        }
        let [start, count] = mann_info[row];
        let points = slice(
            "station elevation",
            &ground,
            ground_info[row][0],
            ground_info[row][1],
        )?;
        if points.len() < 2 || points.iter().flatten().any(|v| !v.is_finite()) {
            return refuse(format!(
                "cross section {} {} {} has no usable ground line",
                id[0], id[1], id[2]
            ));
        }
        let roughness = roughness(
            file,
            &id,
            table.text(row, "Friction Mode")?,
            slice("roughness", &mann, start, count)?,
            points,
        )?;
        let levee = |side: &str| -> R<([f32; 2], bool)> {
            let station = table.f32_or_blank(row, &format!("{side} Levee Sta"))?;
            let top = table.f32_or_blank(row, &format!("{side} Levee Elev"))?;
            // A levee without a height is as high as the ground it stands on.
            let ground = height(points, station).unwrap_or(f32::NAN);
            Ok(if top.is_nan() {
                ([station, ground], true)
            } else {
                ([station, top], false)
            })
        };
        let (([a, b], left), ([c, d], right)) = (levee("Left")?, levee("Right")?);
        out.push(CrossSection {
            name: table.text(row, "Name")?.to_owned(),
            lengths: [
                table.f32(row, "Len Left")?,
                table.f32(row, "Len Channel")?,
                table.f32(row, "Len Right")?,
            ],
            banks: [table.f32(row, "Left Bank")?, table.f32(row, "Right Bank")?],
            losses: [
                table.f32(row, "Contr")?,
                table.f32(row, "Expan")?,
                table.f32_or_blank(row, "Contr (USF)")?,
                table.f32_or_blank(row, "Expan (USF)")?,
            ],
            minor_loss: table.f32_or_blank(row, "Minor Loss")?,
            levees: [a, b, c, d],
            grounded: [left, right],
            table: (
                table.f32(row, "HP Start Elev")?,
                table.f32(row, "HP Vert Incr")?,
                table.i32(row, "HP Count")?,
            ),
            ground: points.to_vec(),
            rows: match &roughness {
                Roughness::Stations(_) => mann_info[row][1].unsigned_abs() as usize,
                Roughness::Elevations { stations, .. } => stations.len(),
            },
            roughness,
            authored_roughness: slice("roughness", &mann, start, count)?.to_vec(),
            obstructions: blocked,
            ineffective: still,
            position,
            cut: cuts[row].clone(),
            georeferenced: false,
            id,
        });
    }
    Ok(out)
}

fn areas(file: &Hdf5File) -> R<Vec<StorageArea>> {
    let Some(table) = optional(file, &format!("{AREAS}/Attributes"))? else {
        return Ok(Vec::new());
    };
    let info = rows::<4, i32>(file, &format!("{AREAS}/Polygon Info"))?;
    let points = rows::<2, f64>(file, &format!("{AREAS}/Polygon Points"))?;
    let curve_info = if file
        .dataset(&format!("{AREAS}/Volume Elevation Info"))
        .is_ok()
    {
        Some((
            rows::<2, i32>(file, &format!("{AREAS}/Volume Elevation Info"))?,
            rows::<2, f32>(file, &format!("{AREAS}/Volume Elevation Values"))?,
        ))
    } else {
        None
    };
    if info.len() != table.len() {
        return refuse("the storage area tables differ in length");
    }
    let mut out = Vec::new();
    for (row, &[start, count, _, parts]) in info.iter().enumerate() {
        let name = table.text(row, "Name")?.to_owned();
        if parts != 1 {
            return refuse(format!("storage area {name} has more than one outline"));
        }
        let (area, low, curve) = match table.text(row, "Mode")? {
            "Elev Vol RC" => {
                let Some((rows, values)) = &curve_info else {
                    return refuse(format!("storage area {name} has no volume curve"));
                };
                let Some(at) = rows.get(row) else {
                    return refuse("the storage curve table is too short");
                };
                let curve: Vec<[f32; 2]> = slice("storage curve", values, at[0], at[1])?
                    .iter()
                    .map(|[volume, elevation]| [*elevation, *volume])
                    .collect();
                let Some(first) = curve.first() else {
                    return refuse(format!("storage area {name} has no volume curve"));
                };
                (0.0, first[0], curve)
            }
            "Simple Area" => (
                table.f32(row, "Avg Area")?,
                table.f32(row, "Min Elev")?,
                Vec::new(),
            ),
            mode => return refuse(format!("storage area {name} uses the method {mode:?}")),
        };
        out.push(StorageArea {
            name,
            area,
            low,
            curve,
            polygon: slice("storage outline", &points, start, count)?.to_vec(),
        });
    }
    Ok(out)
}

fn end(table: &Table, row: usize, side: &str) -> R<End> {
    let name = table.text(row, &format!("{side} Name"))?.to_owned();
    match table.text(row, &format!("{side} Type"))? {
        "External" => Ok(End::External),
        "Junction" => Ok(End::Junction(name)),
        "Storage Area" | "SA/2D" | "SA" => Ok(End::StorageArea(name)),
        kind => refuse(format!("a reach ends at an unknown object {kind:?}")),
    }
}

fn junctions(file: &Hdf5File) -> R<Vec<Junction>> {
    let Some(table) = optional(file, "/Geometry/Junctions/Attributes")? else {
        return Ok(Vec::new());
    };
    (0..table.len())
        .map(|row| {
            let on = |column: &str| table.flag(row, column);
            let name = table.text(row, "Name")?.to_owned();
            // The two momentum options do nothing for the energy method.
            Ok(Junction {
                momentum: on("Momentum")?,
                energy: on("Unsteady Energy")?,
                name,
            })
        })
        .collect()
}

impl Compiled {
    pub(super) fn read(path: &Path) -> R<Self> {
        let file = Hdf5File::open(path)?;
        let text = |group: &str, name: &str| -> R<String> {
            let found = file
                .group(group)
                .and_then(|g| g.attribute(name)?.read_string());
            match found {
                Ok(text) => Ok(text.trim_end_matches([' ', '\0']).to_owned()),
                Err(_) => refuse(format!("the compiled geometry has no {name}")),
            }
        };
        let banner = text("/", "File Version")?;
        if banner != BANNER {
            return refuse(format!(
                "the geometry was compiled by {banner:?}; this route needs {BANNER:?}"
            ));
        }
        let version = text("/Geometry", "Version")?;
        if version != GEOMETRY_VERSION {
            return refuse(format!(
                "the compiled geometry has layout {version:?}, not {GEOMETRY_VERSION:?}"
            ));
        }
        if text("/Geometry", "Complete Geometry")? != "True" {
            return refuse("the geometry was not completely compiled");
        }
        if file.dataset("/Geometry/2D Flow Areas/Attributes").is_ok() {
            return refuse("the geometry has a 2D flow area");
        }
        if file.dataset("/Geometry/Pump Stations/Attributes").is_ok() {
            return refuse("the geometry has a pump station");
        }

        let lines = Table::read(&file, &format!("{LINES}/Attributes"))?;
        let shapes = polylines(&file, LINES, lines.len())?;
        let mut centerlines = Vec::new();
        for (row, shape) in shapes.into_iter().enumerate() {
            centerlines.push((
                [
                    lines.text(row, "River Name")?.to_owned(),
                    lines.text(row, "Reach Name")?.to_owned(),
                ],
                shape,
            ));
        }
        let sections = sections(&file, &centerlines)?;
        let areas = areas(&file)?;
        let structures = structures(&file)?;

        let nodes = Table::read(&file, NODES)?;
        let mut reaches: Vec<Reach> = Vec::new();
        let mut connections = Vec::new();
        let (mut section, mut structure, mut area) = (0, 0, 0);
        for row in 0..nodes.len() {
            let kind = match nodes.i32(row, "Snet Type")? {
                1 => Kind::CrossSection,
                2 => Kind::Culvert,
                3 => Kind::Bridge,
                4 => Kind::MultipleOpening,
                5 => Kind::Inline,
                6 => Kind::Lateral,
                8 => {
                    if areas.get(area).map(|a| a.name.as_str()) != Some(nodes.text(row, "Name")?) {
                        return refuse("the storage areas and solver nodes differ in order");
                    }
                    area += 1;
                    continue;
                }
                10 | 11 => {
                    connections.push(nodes.text(row, "Name")?.to_owned());
                    continue;
                }
                other => {
                    return refuse(format!(
                        "solver node {} has the unsupported type {} ({other})",
                        row + 1,
                        nodes.text(row, "Type")?
                    ));
                }
            };
            let id = [
                nodes.text(row, "River")?.to_owned(),
                nodes.text(row, "Reach")?.to_owned(),
            ];
            let station = nodes.text(row, "Station")?;
            let at = if kind == Kind::CrossSection {
                let found = sections
                    .get(section)
                    .is_some_and(|s| s.id[..2] == id && s.id[2] == station);
                if !found {
                    return refuse("the cross sections and solver nodes differ in order");
                }
                section += 1;
                section - 1
            } else {
                let expected = match kind {
                    Kind::Culvert => "Culvert",
                    Kind::Bridge => "Bridge",
                    Kind::MultipleOpening => "Multiple Opening",
                    Kind::Inline => "Inline",
                    _ => "Lateral",
                };
                let table = match &structures {
                    Some(found) if structure < found.attributes.len() => &found.attributes,
                    _ => return refuse("a structure node has no compiled structure"),
                };
                if table.text(structure, "Type")? != expected
                    || table.text(structure, "River")? != id[0]
                    || table.text(structure, "Reach")? != id[1]
                    || table.text(structure, "RS")? != station
                {
                    return refuse("the structures and solver nodes differ in order");
                }
                structure += 1;
                structure - 1
            };
            if reaches.last().is_none_or(|reach| reach.id != id) {
                let row = reaches.len();
                if centerlines.get(row).is_none_or(|(line, _)| *line != id) {
                    return refuse("the reaches and solver nodes differ in order");
                }
                reaches.push(Reach {
                    id,
                    up: end(&lines, row, "US")?,
                    down: end(&lines, row, "DS")?,
                    nodes: Vec::new(),
                });
            }
            if let Some(reach) = reaches.last_mut() {
                reach.nodes.push(Node {
                    kind,
                    at,
                    number: row + 1,
                });
            }
        }
        if section != sections.len() || area != areas.len() || reaches.len() != centerlines.len() {
            return refuse("the solver nodes do not cover the geometry");
        }
        let mut connected = Vec::new();
        for name in connections {
            let found = structures.as_ref().and_then(|s| {
                (structure..s.attributes.len()).find(|&row| {
                    s.attributes
                        .text(row, "Type")
                        .is_ok_and(|t| t == "Connection")
                        && s.attributes
                            .text(row, "Connection")
                            .is_ok_and(|t| t == name)
                })
            });
            match found {
                Some(row) => connected.push(row),
                None => return refuse(format!("connection {name} has no compiled structure")),
            }
        }
        if structures.as_ref().map_or(0, |s| s.attributes.len()) != structure + connected.len() {
            return refuse("the solver nodes do not cover the structures");
        }
        for reach in &reaches {
            let first = reach.nodes.first().map(|n| n.kind);
            let last = reach.nodes.last().map(|n| n.kind);
            if first != Some(Kind::CrossSection) || last != Some(Kind::CrossSection) {
                return refuse(format!(
                    "reach {} {} does not begin and end with a cross section",
                    reach.id[0], reach.id[1]
                ));
            }
        }
        Ok(Self {
            title: text("/Geometry", "Title")?,
            sections,
            reaches,
            junctions: junctions(&file)?,
            areas,
            structures,
            node_count: nodes.len(),
            connections: connected,
        })
    }

    /// One-based storage area number.
    pub(super) fn area(&self, name: &str) -> R<usize> {
        match self.areas.iter().position(|area| area.name == name) {
            Some(at) => Ok(at + 1),
            None => refuse(format!("there is no storage area {name:?}")),
        }
    }

    pub(super) fn nodes(&self) -> impl Iterator<Item = (&Reach, &Node)> {
        self.reaches
            .iter()
            .flat_map(|reach| reach.nodes.iter().map(move |node| (reach, node)))
    }

    /// Solver number of a cross section.
    pub(super) fn section_number(&self, id: [&str; 3]) -> Option<usize> {
        self.nodes()
            .find(|(_, node)| {
                node.kind == Kind::CrossSection && {
                    let own = &self.sections[node.at].id;
                    own[..2] == id[..2] && same_station(&own[2], id[2])
                }
            })
            .map(|(_, node)| node.number)
    }

    /// Solver numbers of the sections native always reports: the ends of each reach and both
    /// neighbours of a crossing or an inline structure.
    pub(super) fn control_sections(&self) -> Vec<usize> {
        let mut found = Vec::new();
        for reach in &self.reaches {
            let mut last = None;
            let mut crossed = true;
            for node in &reach.nodes {
                match node.kind {
                    Kind::CrossSection => {
                        if crossed {
                            found.push(node.number);
                        }
                        (last, crossed) = (Some(node.number), false);
                    }
                    Kind::Lateral => {}
                    _ => {
                        found.extend(last);
                        crossed = true;
                    }
                }
            }
            found.extend(last);
        }
        found
    }
}

/// Station names are fields of eight columns that hold a number, with `*` after an
/// interpolated one. Files spell the number differently and drop the mark.
fn same_station(a: &str, b: &str) -> bool {
    fn field(name: &str) -> &str {
        let field = name.get(..8).unwrap_or(name).trim();
        field.strip_suffix('*').unwrap_or(field)
    }
    match (number(field(a)), number(field(b))) {
        (Some(a), Some(b)) => a == b,
        _ => field(a) == field(b),
    }
}

#[cfg(test)]
mod tests {
    use super::{last_by_station, same_station};

    #[test]
    fn a_repeated_roughness_station_keeps_its_last_value() {
        let rows = [
            [210.0, 0.07],
            [f32::NAN, 0.0],
            [260.0, 0.05],
            [210.0, 0.08],
            [260.0, 0.04],
            [270.0, f32::NAN],
            [300.0, 0.06],
        ];
        let ground = [[200.0, 5.0], [280.0, 4.0]];
        assert_eq!(
            last_by_station(&rows, &ground),
            [[210.0, 0.08], [260.0, 0.04]]
        );
    }

    #[test]
    fn a_station_matches_by_value_in_its_eight_columns() {
        for (a, b, same) in [
            ("0.19218*", ".19218*", true),
            ("81849.4", "81849.41", false),
            ("66041", "66041     Gage", true),
            ("10", "10*", true),
            ("10A", "10A", true),
            ("10A", "10B", false),
        ] {
            assert_eq!(same_station(a, b), same, "{a} {b}");
        }
    }
}
