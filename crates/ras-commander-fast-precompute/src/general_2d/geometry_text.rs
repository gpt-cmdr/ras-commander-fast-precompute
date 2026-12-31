//! Geometry text admission.
//!
//! The file is read as a sequence of blocks with a fixed record order: header, one 2D flow
//! area, breaklines, boundary lines, one Manning's n calibration region set, and the trailing
//! settings. Any other record, a repeated record or a counted table that does not hold exactly
//! its count is refused.

use super::{
    refuse,
    text::{Document, Record, count, decimal, fixed_rows, records},
};
use crate::R;
use chrono::NaiveDateTime;

pub(super) type Point = [f64; 2];

#[derive(Debug)]
pub(super) struct Geometry {
    pub(super) title: String,
    pub(super) version: String,
    /// Minimum x, maximum x, minimum y, maximum y.
    pub(super) extents: [f64; 4],
    pub(super) area: Area,
    pub(super) breaklines: Vec<Breakline>,
    pub(super) boundary_lines: Vec<BoundaryLine>,
    pub(super) regions: Option<Regions>,
}

#[derive(Debug)]
pub(super) struct Area {
    pub(super) name: String,
    pub(super) perimeter: Vec<Point>,
    pub(super) points: Vec<Point>,
    /// When the perimeter or the cell points last changed.
    pub(super) stamp: NaiveDateTime,
    /// Shift dx, shift dy, spacing dx, spacing dy. A blank field is `None`.
    pub(super) generation: [Option<f64>; 4],
    pub(super) mannings: f64,
    /// The seven `2D ...` table settings, in [`TABLE_SETTINGS`] order.
    pub(super) settings: [f64; 7],
    /// The text has no `2D Face Min Length Ratio=`, so the last setting is the default.
    pub(super) default_ratio: bool,
}

pub(super) const TABLE_SETTINGS: [&str; 7] = [
    "2D Cell Volume Filter Tolerance",
    "2D Cell Minimum Area Fraction",
    "2D Face Profile Filter Tolerance",
    "2D Face Area Elevation Profile Filter Tolerance",
    "2D Face Area Elevation Conveyance Ratio",
    "2D Face Area Laminar Depth",
    "2D Face Min Length Ratio",
];

/// What HEC-RAS 6.6 and 7.0.2 compile for text without `2D Face Min Length Ratio=`, as 6.3.1 saves it.
const MIN_LENGTH_RATIO: f64 = 0.05;

#[derive(Debug)]
pub(super) struct Breakline {
    pub(super) name: String,
    pub(super) near: Option<f64>,
    pub(super) far: Option<f64>,
    pub(super) repeats: i32,
    pub(super) protection: i32,
    pub(super) line: Vec<Point>,
}

#[derive(Debug)]
pub(super) struct BoundaryLine {
    pub(super) name: String,
    pub(super) line: Vec<Point>,
}

#[derive(Debug)]
pub(super) struct Regions {
    pub(super) name: String,
    pub(super) table: Vec<(String, f64)>,
    pub(super) polygon: Vec<Point>,
}

/// The mesh date spelling the geometry text and the compiled geometry share.
pub(super) fn mesh_date(text: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(text, "%d%b%Y %H:%M:%S").ok()
}

struct Reader<'a> {
    rows: Vec<Record<'a>>,
    at: usize,
}

impl<'a> Reader<'a> {
    fn blank_lines(&mut self) {
        while self
            .rows
            .get(self.at)
            .is_some_and(|r| r.text.trim().is_empty())
        {
            self.at += 1;
        }
    }

    fn peek(&self) -> Option<&'a str> {
        self.rows
            .get(self.at)
            .map(|r| r.card().map_or(r.text.trim(), |(key, _)| key))
    }

    /// The raw value of the next record, which must be `key`.
    fn take(&mut self, key: &str) -> R<&'a str> {
        let Some(row) = self.rows.get(self.at) else {
            return refuse(format!("geometry text ends before the record {key}="));
        };
        match row.card() {
            Some((found, value)) if found == key => {
                self.at += 1;
                Ok(value)
            }
            _ => refuse(format!(
                "geometry text line {}: expected {key}=, found {:?}",
                row.line + 1,
                row.text.trim().chars().take(60).collect::<String>()
            )),
        }
    }

    fn exact(&mut self, key: &str, allowed: &[&str]) -> R<()> {
        let value = self.take(key)?.trim();
        if allowed.contains(&value) {
            return Ok(());
        }
        refuse(format!("geometry record {key}={value} is not supported"))
    }

    fn number(&mut self, key: &str, low: f64, high: f64) -> R<f64> {
        let text = self.take(key)?.trim();
        match decimal(text).filter(|value| (low..=high).contains(value)) {
            Some(value) => Ok(value),
            None => refuse(format!(
                "geometry record {key}={text} is not a number from {low} to {high}"
            )),
        }
    }

    fn numbers<const N: usize>(&mut self, key: &str, allow_blank: bool) -> R<[Option<f64>; N]> {
        let text = self.take(key)?;
        let mut out = [None; N];
        let fields: Vec<&str> = text.split(',').map(str::trim).collect();
        let mut supported = fields.len() == N;
        for (slot, field) in out.iter_mut().zip(&fields) {
            *slot = decimal(field);
            supported &= slot.is_some() || (allow_blank && field.is_empty());
        }
        if supported {
            Ok(out)
        } else {
            refuse(format!(
                "geometry record {key}={} is not {N} numbers",
                text.trim()
            ))
        }
    }

    fn pair(&mut self, key: &str) -> R<Point> {
        let [x, y] = self.numbers::<2>(key, false)?;
        Ok([x.unwrap_or_default(), y.unwrap_or_default()])
    }

    /// `KEY=count`, then that many points in 16-character fields.
    fn points(&mut self, key: &str, points_per_row: usize, least: usize) -> R<Vec<Point>> {
        let n = count("geometry record", key, self.take(key)?)?;
        if n < least {
            return refuse(format!(
                "geometry record {key}={n}: expected at least {least}"
            ));
        }
        let scope = format!("geometry record {key}");
        let values = fixed_rows(
            &scope,
            &self.rows,
            &mut self.at,
            2 * n,
            16,
            2 * points_per_row,
            true, // HEC-RAS 5.0 to 6.7 pad `Storage Area Surface Line` rows to 48 characters.
        )?;
        Ok(values.as_chunks::<2>().0.to_vec())
    }
}

/// Names become fixed-width HDF fields, HDF object names and sidecar fields.
fn name(what: &str, text: &str, width: usize) -> R<String> {
    let text = text.trim();
    let supported = !text.is_empty()
        && text.len() <= width
        && text
            .bytes()
            .all(|b| (b' '..=b'~').contains(&b) && !matches!(b, b'/' | b','));
    if supported {
        Ok(text.to_owned())
    } else {
        refuse(format!(
            "{what} {text:?} must be 1 to {width} printable ASCII characters without / or ,"
        ))
    }
}

fn blank_or_number(reader: &mut Reader<'_>, key: &str) -> R<Option<f64>> {
    let [value] = reader.numbers::<1>(key, true)?;
    match value {
        Some(v) if !(v > 0.0 && v < 1.0e6) => refuse(format!(
            "geometry record {key}={v} is not a positive spacing"
        )),
        value => Ok(value),
    }
}

fn area(reader: &mut Reader<'_>) -> R<Area> {
    let header = reader.take("Storage Area")?;
    let fields: Vec<&str> = header.split(',').collect();
    // The two trailing fields place the label on the schematic.
    if fields.len() != 3
        || fields[1..]
            .iter()
            .any(|f| !f.trim().is_empty() && decimal(f.trim()).is_none())
    {
        return refuse(format!(
            "geometry record Storage Area={header} is not supported"
        ));
    }
    let name = name("2D flow area", fields[0], 16)?;
    let perimeter = reader.points("Storage Area Surface Line", 1, 4)?;
    reader.exact("Storage Area Type", &["1"])?;
    reader.exact("Storage Area Area", &[""])?;
    reader.exact("Storage Area Min Elev", &[""])?;
    reader.exact("Storage Area Is2D", &["-1"])?;
    let generation = reader.numbers::<4>("Storage Area Point Generation Data", true)?;
    if generation[2..].iter().any(|v| v.is_none_or(|v| v <= 0.0)) {
        return refuse(
            "geometry record Storage Area Point Generation Data= has no positive spacing",
        );
    }
    let points = reader.points("Storage Area 2D Points", 2, 1)?;
    let text = reader.take("Storage Area 2D PointsPerimeterTime")?.trim();
    let Some(stamp) = mesh_date(text) else {
        return refuse(format!(
            "geometry record Storage Area 2D PointsPerimeterTime={text} is not a mesh date"
        ));
    };
    let mannings = reader.number("Storage Area Mannings", 0.001, 10.0)?;
    let mut settings = [MIN_LENGTH_RATIO; 7];
    for (slot, key) in settings.iter_mut().zip(TABLE_SETTINGS).take(6) {
        *slot = reader.number(key, 0.0, 100.0)?;
    }
    let default_ratio = reader.peek() != Some(TABLE_SETTINGS[6]);
    if !default_ratio {
        settings[6] = reader.number(TABLE_SETTINGS[6], 0.0, 100.0)?;
    }
    // Written as 0 by some releases and left out by others. Checked against the compiled switch.
    const MULTIPLE: &str = "2D Multiple Face Mann n";
    if reader.peek() == Some(MULTIPLE) {
        reader.exact(MULTIPLE, &["0"])?;
    }
    Ok(Area {
        name,
        perimeter,
        points,
        stamp,
        generation,
        mannings,
        settings,
        default_ratio,
    })
}

fn breakline(reader: &mut Reader<'_>) -> R<Breakline> {
    let title = reader.take("BreakLine Name")?;
    let name = if title.trim().is_empty() {
        String::new()
    } else {
        name("breakline", &title.replace([',', '/'], " "), 32).map(|_| title.trim().to_owned())?
    };
    let near = blank_or_number(reader, "BreakLine CellSize Min")?;
    let far = blank_or_number(reader, "BreakLine CellSize Max")?;
    let repeats = reader.number("BreakLine Near Repeats", 0.0, 1000.0)?;
    let protection = reader.number("BreakLine Protection Radius", -1.0, 1.0)?;
    if repeats.fract() != 0.0 || protection.fract() != 0.0 {
        return refuse(format!("breakline {name:?} has a fractional count or flag"));
    }
    Ok(Breakline {
        name,
        near,
        far,
        repeats: repeats as i32,
        protection: protection as i32,
        line: reader.points("BreakLine Polyline", 2, 2)?,
    })
}

fn boundary_line(reader: &mut Reader<'_>, area: &str) -> R<BoundaryLine> {
    let name = name("boundary line", reader.take("BC Line Name")?, 32)?;
    let owner = reader.take("BC Line Storage Area")?.trim();
    if owner != area {
        return refuse(format!(
            "boundary line {name} belongs to {owner:?}, not to the 2D flow area {area}"
        ));
    }
    let start = reader.pair("BC Line Start Position")?;
    reader.pair("BC Line Middle Position")?;
    let end = reader.pair("BC Line End Position")?;
    let line = reader.points("BC Line Arc", 2, 2)?;
    // Arc fields round to 16 characters. The end positions carry every digit.
    for (what, wanted, found) in [
        ("Start", start, line[0]),
        ("End", end, line[line.len() - 1]),
    ] {
        if super::mesh::distance(wanted, found) > 0.02 {
            return refuse(format!(
                "boundary line {name}: BC Line {what} Position= is not the arc end point"
            ));
        }
    }
    // The label position. The unplaced default rounds up past the largest binary64 number.
    const UNPLACED: &str = "1.79769313486232E+308";
    let text = reader.take("BC Line Text Position")?;
    let fields: Vec<&str> = text.split(',').map(str::trim).collect();
    let placed = |f: &&str| **f == *UNPLACED || super::text::number(f).is_some();
    if fields.len() != 2 || !fields.iter().all(placed) {
        return refuse(format!(
            "boundary line {name}: BC Line Text Position={text} is not two numbers"
        ));
    }
    Ok(BoundaryLine { name, line })
}

fn regions(reader: &mut Reader<'_>) -> R<Option<Regions>> {
    if reader.peek() != Some("LCMann Time") {
        return Ok(None);
    }
    reader.take("LCMann Time")?;
    reader.take("LCMann Region Time")?;
    // A nonzero count adds base overrides, which no capture covers.
    reader.exact("LCMann Table", &["0"])?;
    if reader.peek() != Some("LCMann Region Name") {
        return Ok(None);
    }
    let name = name("calibration region", reader.take("LCMann Region Name")?, 32)?;
    let rows = count(
        "geometry record",
        "LCMann Region Table",
        reader.take("LCMann Region Table")?,
    )?;
    let mut table: Vec<(String, f64)> = Vec::new();
    for _ in 0..rows {
        let Some(row) = reader.rows.get(reader.at) else {
            return refuse("geometry record LCMann Region Table= ends early");
        };
        // Class names may hold commas; the value is the last field.
        let parsed = row.text.rsplit_once(',').and_then(|(class, value)| {
            let value = decimal(value.trim()).filter(|n| (0.001..=10.0).contains(n))?;
            (!class.trim().is_empty() && !class.contains('=')).then(|| (class.trim(), value))
        });
        let Some((class, value)) = parsed else {
            return refuse(format!(
                "geometry text line {}: {:?} is not a class and Manning's n",
                row.line + 1,
                row.text.trim()
            ));
        };
        if table.iter().any(|(known, _)| known == class) {
            return refuse(format!(
                "calibration region {name}: class {class:?} is repeated"
            ));
        }
        table.push((class.to_owned(), value));
        reader.at += 1;
    }
    let polygon = reader.points("LCMann Region Polygon", 2, 3)?;
    Ok(Some(Regions {
        name,
        table,
        polygon,
    }))
}

pub(super) fn parse(doc: &Document) -> R<Geometry> {
    let mut reader = Reader {
        rows: records(doc, "BEGIN GEOM DESCRIPTION:", "END GEOM DESCRIPTION:")?,
        at: 0,
    };
    let title = super::plan::title("geometry title", reader.take("Geom Title")?.trim(), 80)?;
    let version = reader.take("Program Version")?.trim().to_owned();
    if !super::TEXT_VERSIONS.contains(&version.as_str()) {
        return refuse(format!(
            "geometry record Program Version={version} is not supported"
        ));
    }
    let view = reader
        .numbers::<4>("Viewing Rectangle", false)?
        .map(Option::unwrap_or_default);
    let extents = [
        view[0].min(view[1]),
        view[0].max(view[1]),
        view[2].min(view[3]),
        view[2].max(view[3]),
    ];
    reader.blank_lines();
    let area = area(&mut reader)?;
    reader.blank_lines();

    let mut breaklines = Vec::new();
    while reader.peek() == Some("BreakLine Name") {
        breaklines.push(breakline(&mut reader)?);
        reader.blank_lines();
    }
    let mut boundary_lines: Vec<BoundaryLine> = Vec::new();
    while reader.peek() == Some("BC Line Name") {
        let line = boundary_line(&mut reader, &area.name)?;
        if boundary_lines.iter().any(|known| known.name == line.name) {
            return refuse(format!("boundary line {} is repeated", line.name));
        }
        boundary_lines.push(line);
        reader.blank_lines();
    }
    let regions = regions(&mut reader)?;
    reader.blank_lines();

    for (key, value) in [
        ("Chan Stop Cuts", "-1"),
        ("Use User Specified Reach Order", "0"),
        ("GIS Ratio Cuts To Invert", "-1"),
        ("GIS Limit At Bridges", "0"),
        ("Composite Channel Slope", "5"),
    ] {
        reader.exact(key, &[value])?;
        reader.blank_lines();
    }
    if let Some(row) = reader.rows.get(reader.at) {
        return refuse(format!(
            "unknown geometry record {:?} on line {}",
            row.text.trim().chars().take(60).collect::<String>(),
            row.line + 1
        ));
    }
    Ok(Geometry {
        title,
        version,
        extents,
        area,
        breaklines,
        boundary_lines,
        regions,
    })
}
