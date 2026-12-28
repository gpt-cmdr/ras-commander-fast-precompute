//! The positional execution sidecar for the guarded Bald Eagle g01 inputs.

use crate::{
    R, bald_eagle_g01::Release, bald_eagle_sidecar, bald_eagle_storage_x,
    geometry_source::trim_field, invalid, source_payload, value,
};
use serde_json::Value;
use std::{collections::HashMap, fmt::Write, path::Path};

const AREA: &str = "/Geometry/2D Flow Areas/BaldEagleCr";
const CONNECTIVITY: &str = "/Geometry/Structures/Default Weir Connectivity";

// Fixed solver layout and synthetic 1D scaffold for the pinned g01 topology.
// Connection geometry, endpoints and gate records are generated separately.
#[derive(Clone, Copy)]
pub(crate) enum Layout {
    G01,
    G11,
    G12,
    G13,
}

impl Layout {
    fn connections(self) -> &'static [&'static str] {
        match self {
            Self::G01 | Self::G13 => &["Dam", "Lower Levee", "Middle Levee", "Upper Levee"],
            Self::G11 | Self::G12 => &["Dam"],
        }
    }

    fn write_header(self, out: &mut String, release: Release) -> R<()> {
        let (first_section, last_section, arrays, size, roughness, placements) = match self {
            Self::G01 => ("7", "8", "22", "658", "20", "4"),
            Self::G11 | Self::G12 => ("4", "5", "7", "20", "8", "1"),
            Self::G13 => ("7", "8", "22", "670", "20", "4"),
        };
        columns(out, &["1", "1", "0", arrays, size, "F"])?;
        columns(
            out,
            &[
                last_section,
                roughness,
                "0",
                placements,
                "0",
                "0",
                placements,
                "0",
            ],
        )?;
        columns(
            out,
            &[
                "0", placements, "0", "F", "T", placements, "0", "0", "2", "0", "0", "0",
            ],
        )?;
        columns(
            out,
            &[placements, "0", "F", "F", "0", "0", "0", "F", "0", "0", "F"],
        )?;
        columns(out, &["0"])?;
        let (calibration, extra_losses) = match release {
            Release::V701 => ("T", "T"),
            Release::V702 => ("F", "F"),
        };
        columns(
            out,
            &[
                "1",
                "1",
                "0",
                "F",
                "T",
                "F",
                "0",
                last_section,
                "30",
                calibration,
                extra_losses,
                "F",
                "0",
            ],
        )?;
        columns(
            out,
            &[
                "0", ".01", "F", ".01", "20", ".3", ".01", "T", "5", "T", "F",
            ],
        )?;
        bald_eagle_sidecar::line(out, "Section - Expansion and Contraction Coefficients");
        match release {
            Release::V701 => {
                columns(out, &["0", "0", first_section])?;
                bald_eagle_sidecar::extend_lines(
                    out,
                    &[
                        "Section - Expansion and Contraction Coefficients (Unsteady)",
                        "       2",
                        "       0       0       0       0",
                        "Section - Minor Loss Coefficients (Geometry)",
                        "       2",
                        "       0       0",
                    ],
                );
            }
            Release::V702 => columns(out, &[".1", ".3", first_section])?,
        }
        bald_eagle_sidecar::extend_lines(
            out,
            &[
                "Section - Job Control",
                "       1       1       1       F       F       1",
                "Section - Junction Information",
                "Section - Reach Boundaries",
            ],
        );
        writeln!(
            out,
            "       T       T{first_section:>8}{last_section:>8}        Fake River             F       F\r"
        )?;
        bald_eagle_sidecar::extend_lines(
            out,
            &[
                "Section - Encroachment Data",
                "Section - Observed Water Surface Data",
                "Section - Roughness Change Factors",
                "Section - Breach Data",
            ],
        );
        Ok(())
    }
}

pub(crate) type AdjacentCells = HashMap<(i32, i32), Option<[i32; 2]>>;

#[derive(Clone, Copy)]
pub(crate) struct WeirPoint {
    pub(crate) id: i32,
    pub(crate) station: f32,
}

fn read_i32(bytes: &[u8], offset: usize) -> i32 {
    i32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

pub(crate) fn adjacent_cells(schema: &Value, directory: &Path) -> R<AdjacentCells> {
    let endpoints = source_payload(
        schema,
        directory,
        &format!("{AREA}/Faces FacePoint Indexes"),
    )?;
    let cells = source_payload(schema, directory, &format!("{AREA}/Faces Cell Indexes"))?;
    if endpoints.len() != cells.len() || !endpoints.len().is_multiple_of(8) {
        return Err(invalid("invalid g01 face records").into());
    }
    let mut result = HashMap::with_capacity(endpoints.len() / 8);
    for (face, cells) in endpoints
        .as_chunks::<8>()
        .0
        .iter()
        .zip(cells.as_chunks::<8>().0)
    {
        let (p1, p2) = (read_i32(face, 0), read_i32(face, 4));
        let mut neighbors = [read_i32(cells, 0), read_i32(cells, 4)];
        if p1 < p2 {
            neighbors.swap(0, 1);
        }
        result
            .entry((p1.min(p2), p1.max(p2)))
            .and_modify(|slot| *slot = None)
            .or_insert(Some(neighbors));
    }
    Ok(result)
}

fn read_weir_points(
    schema: &Value,
    directory: &Path,
    structures: usize,
    layout: Layout,
) -> R<Vec<[Vec<WeirPoint>; 2]>> {
    let raw = source_payload(schema, directory, CONNECTIVITY)?;
    let (rows, remaining) = raw.as_chunks::<20>();
    if !remaining.is_empty() {
        return Err(invalid("invalid g01 weir connectivity records").into());
    }
    let mut connections = vec![[Vec::new(), Vec::new()]; structures];
    for row in rows {
        let index = usize::try_from(read_i32(row, 0))?;
        let side = match &row[4..6] {
            b"HW" => 0,
            b"TW" => 1,
            _ => return Err(invalid("invalid g01 weir side").into()),
        };
        let id = trim_field(&row[6..16])?.parse()?;
        let station = f32::from_bits(read_i32(row, 16) as u32);
        if id < 0 || !station.is_finite() || (station < 0. && !matches!(layout, Layout::G11)) {
            return Err(invalid("invalid g01 weir point or station").into());
        }
        let sides = connections
            .get_mut(index)
            .ok_or_else(|| invalid("unexpected g01 structure index"))?;
        sides[side].push(WeirPoint { id, station });
    }
    Ok(connections)
}

pub(crate) fn columns(out: &mut String, fields: &[&str]) -> R<()> {
    for field in fields {
        if field.len() > 8 || !field.is_ascii() || field.contains(['\r', '\n']) {
            return Err(invalid(&format!(
                "Bald Eagle execution field exceeds eight bytes: {field:?}"
            ))
            .into());
        }
        write!(out, "{field:>8}")?;
    }
    out.push_str("\r\n");
    Ok(())
}

/// Native station records use seven significant digits in decimal notation.
/// The eight-character scientific field retains the leading mantissa digits.
pub(crate) fn station_text(value: f32) -> R<String> {
    if !value.is_finite() {
        return Err(invalid("nonfinite g01 execution station").into());
    }
    if value == 0.0 {
        return Ok("0".to_owned());
    }
    let value = f64::from(value);
    let scientific = format!("{value:.6e}");
    let (mantissa, exponent) = scientific
        .split_once('e')
        .ok_or_else(|| invalid("invalid g01 station exponent"))?;
    let exponent: i32 = exponent.parse()?;
    if !(-1..=6).contains(&exponent) {
        let power = format!(
            "E{}{:02}",
            if exponent < 0 { '-' } else { '+' },
            exponent.abs()
        );
        let width = 8 - power.len();
        return Ok(format!(
            "{}{power}",
            mantissa[..width.min(mantissa.len())].trim_end_matches('.')
        ));
    }
    let places = usize::try_from(6 - exponent)?;
    let decimal = format!("{value:.places$}");
    let without_trailing = match decimal.split_once('.') {
        Some(_) => decimal.trim_end_matches('0').trim_end_matches('.'),
        None => &decimal,
    };
    Ok(if without_trailing.starts_with("0.") {
        without_trailing[1..].to_owned()
    } else if let Some(tail) = without_trailing.strip_prefix("-0.") {
        format!("-.{tail}")
    } else {
        without_trailing.to_owned()
    })
}

/// Station text as the 7.0.2 execution writer produces it: seven significant digits with
/// exact ties rounded away from zero, and text that outgrows the eight-byte field keeps its
/// leading characters. [`station_text`] differs only on exact decimal ties and on text wider
/// than the field.
pub(crate) fn station_text_702(value: f32) -> R<String> {
    if !value.is_finite() {
        return Err(invalid("nonfinite g01 execution station").into());
    }
    if value == 0.0 {
        return Ok("0".to_owned());
    }
    let negative = value < 0.0;
    // The expansion of an f32 is finite, so forty digits expose every exact tie.
    let exact = format!("{:.40e}", f64::from(value).abs());
    let (mantissa, exponent) = exact
        .split_once('e')
        .ok_or_else(|| invalid("invalid g01 station exponent"))?;
    let mut exponent: i32 = exponent.parse()?;
    let all: Vec<u8> = mantissa
        .bytes()
        .filter(u8::is_ascii_digit)
        .map(|d| d - b'0')
        .collect();
    let mut digits: Vec<u8> = all[..7].to_vec();
    if all[7] >= 5 {
        let mut place = 7;
        loop {
            if place == 0 {
                // 9999999 rounded up: one more integer digit.
                digits = vec![1, 0, 0, 0, 0, 0, 0];
                exponent += 1;
                break;
            }
            place -= 1;
            if digits[place] == 9 {
                digits[place] = 0;
            } else {
                digits[place] += 1;
                break;
            }
        }
    }
    let text = |slice: &[u8]| {
        slice
            .iter()
            .map(|d| char::from(b'0' + d))
            .collect::<String>()
    };
    let sign = if negative { "-" } else { "" };
    if !(-1..=6).contains(&exponent) {
        let power = format!(
            "E{}{:02}",
            if exponent < 0 { '-' } else { '+' },
            exponent.abs()
        );
        let width = 8 - power.len();
        let mantissa = format!("{sign}{}.{}", text(&digits[..1]), text(&digits[1..]));
        return Ok(format!(
            "{}{power}",
            mantissa[..width.min(mantissa.len())].trim_end_matches('.')
        ));
    }
    let (whole, fraction) = if exponent >= 0 {
        let at = usize::try_from(exponent)? + 1;
        (text(&digits[..at]), text(&digits[at..]))
    } else {
        ("0".to_owned(), text(&digits))
    };
    let fraction = fraction.trim_end_matches('0');
    let mut result = if fraction.is_empty() {
        format!("{sign}{whole}")
    } else if whole == "0" {
        format!("{sign}.{fraction}")
    } else {
        format!("{sign}{whole}.{fraction}")
    };
    result.truncate(8);
    Ok(result)
}

pub(crate) fn write_connectivity(
    out: &mut String,
    points: &[WeirPoint],
    side: usize,
    cells: Option<&AdjacentCells>,
) -> R<()> {
    write_connectivity_as(out, points, side, cells, station_text)
}

/// [`write_connectivity`] with the station formatter of the target release.
pub(crate) fn write_connectivity_as(
    out: &mut String,
    points: &[WeirPoint],
    side: usize,
    cells: Option<&AdjacentCells>,
    format: fn(f32) -> R<String>,
) -> R<()> {
    for row in points.chunks(5) {
        let mut fields = Vec::with_capacity(row.len() * 2);
        for point in row {
            fields.push(point.id.to_string());
            fields.push(format(point.station)?);
        }
        columns(out, &fields.iter().map(String::as_str).collect::<Vec<_>>())?;
    }
    if let Some(cells) = cells {
        let mut values = Vec::new();
        for pair in points.windows(2) {
            let (a, b) = (pair[0].id, pair[1].id);
            let ids = cells
                .get(&(a.min(b), a.max(b)))
                .and_then(|ids| *ids)
                .ok_or_else(|| invalid("missing or ambiguous g01 adjacent face"))?;
            let cell = ids[if a < b { side } else { 1 - side }];
            if cell < 0 {
                return Err(invalid("g01 weir face has no adjacent cell").into());
            }
            values.push(cell.to_string());
        }
        for row in values.chunks(10) {
            columns(out, &row.iter().map(String::as_str).collect::<Vec<_>>())?;
        }
    }
    Ok(())
}

pub(crate) fn fixed_values(text: &str, count: usize) -> R<Vec<&str>> {
    let mut values = Vec::with_capacity(count);
    for line in text.lines() {
        if values.len() >= count {
            break;
        }
        if !line.is_ascii() || !line.len().is_multiple_of(8) {
            return Err(invalid("invalid g01 authored geometry row").into());
        }
        for raw in line.as_bytes().as_chunks::<8>().0 {
            let token = std::str::from_utf8(raw)?.trim();
            let number: f32 = token.parse()?;
            if !number.is_finite() {
                return Err(invalid("nonfinite g01 authored geometry field").into());
            }
            values.push(token);
        }
    }
    if values.len() != count {
        return Err(invalid("g01 authored geometry count differs from its header").into());
    }
    Ok(values)
}

fn crest_rows(
    block: &str,
    name: &str,
    points: &[WeirPoint],
    clip: bool,
    layout: Layout,
) -> R<Vec<[String; 2]>> {
    let (_, tail) = block
        .split_once("\nConn Weir SE=")
        .ok_or_else(|| invalid("missing g01 authored weir crest"))?;
    let (count, rows) = tail
        .split_once('\n')
        .ok_or_else(|| invalid("g01 crest missing ordinates"))?;
    let count: usize = count.trim().parse()?;
    let source = fixed_values(
        rows,
        count
            .checked_mul(2)
            .ok_or_else(|| invalid("g01 crest count overflow"))?,
    )?;
    let mut crest: Vec<_> = source
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| [pair[0].to_owned(), pair[1].to_owned()])
        .collect();
    if clip {
        let first = points
            .first()
            .ok_or_else(|| invalid("missing g01 crest start point"))?;
        let last = points
            .last()
            .ok_or_else(|| invalid("missing g01 crest end point"))?;
        let last_start = crest
            .windows(2)
            .position(|pair| {
                let a = pair[0][0].parse::<f32>().expect("validated crest station");
                let b = pair[1][0].parse::<f32>().expect("validated crest station");
                a <= first.station && first.station < b
            })
            .ok_or_else(|| invalid("Bald Eagle weir start is outside the authored crest"))?;
        crest.drain(..last_start);
        let [start, next, ..] = crest.as_slice() else {
            return Err(invalid("Bald Eagle clipped crest needs two elevations").into());
        };
        let (a, b, za, zb) = (
            start[0].parse::<f32>()?,
            next[0].parse::<f32>()?,
            start[1].parse::<f32>()?,
            next[1].parse::<f32>()?,
        );
        let elevation = za + ((first.station - a) / (b - a)) * (zb - za);
        crest[0] = [station_text(first.station)?, station_text(elevation)?];
        let end = crest
            .last()
            .ok_or_else(|| invalid("missing Bald Eagle crest endpoint"))?;
        let last_station = end[0].parse::<f32>()?;
        // The qualified g01 Lower Levee repeats its terminal point at the same
        // compiled station. g13 only appends a point past the authored crest.
        let repeat_lower = matches!(layout, Layout::G01) && name == "Lower Levee";
        if repeat_lower && last_station.to_bits() != last.station.to_bits() {
            return Err(invalid("g01 Lower Levee terminal stations differ").into());
        }
        if repeat_lower || last.station > last_station {
            crest.push([station_text(last.station)?, end[1].clone()]);
        }
    }
    Ok(crest)
}

pub(crate) fn gate_row(block: &str) -> R<Option<(&str, &str)>> {
    let Some((_, tail)) = block.split_once("\nConn Gate Name ") else {
        return Ok(None);
    };
    let (_, records) = tail
        .split_once('\n')
        .ok_or_else(|| invalid("empty g01 gate section"))?;
    let (record, openings) = records
        .split_once('\n')
        .ok_or_else(|| invalid("missing g01 gate openings"))?;
    Ok(Some((record, openings)))
}

pub(crate) fn write_gate(out: &mut String, record: &str, openings: &str) -> R<()> {
    let fields: Vec<_> = record.split(',').map(str::trim).collect();
    if fields.len() != 23
        || fields[0].is_empty()
        || fields[0].len() > 16
        || !fields[0].is_ascii()
        || fields[8] != "0"
    {
        return Err(invalid("unsupported g01 gate format").into());
    }
    let count: usize = fields[13].parse()?;
    let centers = fixed_values(openings, count)?;
    let number = |i: usize| -> R<String> { station_text(fields[i].parse()?) };
    write!(out, "{:<16}", fields[0])?;
    columns(
        out,
        &[
            &number(2)?,
            &number(1)?,
            &number(3)?,
            &number(15)?,
            "F",
            fields[13],
            "F",
            "F",
        ],
    )?;
    bald_eagle_sidecar::line(out, "Section - Hydraulic Gate Computation Data");
    columns(
        out,
        &[
            fields[8],
            &number(4)?,
            &number(5)?,
            &number(6)?,
            &number(7)?,
            &number(9)?,
            "",
            "F",
            "F",
            "F",
        ],
    )?;
    columns(out, &["F", "F", "F", "1", ""])?;
    bald_eagle_sidecar::line(out, "Section - Gate Opening Data");
    columns(out, &[fields[13], fields[2]])?;
    bald_eagle_sidecar::line(out, "Section - Gate Centerline Data");
    columns(out, &[fields[13]])?;
    for row in centers.chunks(10) {
        columns(out, row)?;
    }
    Ok(())
}

fn write_connection(
    out: &mut String,
    name: &str,
    block: &str,
    points: &[Vec<WeirPoint>; 2],
    cells: &AdjacentCells,
    layout: Layout,
) -> R<()> {
    let headwater = value(block, "Connection Up SA")?;
    let two_sided = headwater == "BaldEagleCr";
    let different_areas = matches!(layout, Layout::G11) && headwater == "Upper 2D Area";
    if value(block, "Connection Dn SA")? != "BaldEagleCr"
        || value(block, "Conn Routing Type")? != if different_areas { "2" } else { "1" }
        || value(block, "Conn OverFlow Method 2D")? != "True"
        || points[1].is_empty()
        || points[0].is_empty() == (two_sided || different_areas)
    {
        return Err(invalid("unexpected g01 connection topology").into());
    }
    let flag = |key| -> R<&str> {
        match value(block, key)? {
            "True" | "-1" => Ok("T"),
            "False" | "0" => Ok("F"),
            _ => Err(invalid("unsupported g01 connection flag").into()),
        }
    };
    let authored_family = flag("Conn Use RC Family")?;
    let family = if different_areas {
        "F"
    } else {
        authored_family
    };
    let ogee = flag("Conn Weir Is Ogee")?;
    let head = if ogee == "T" {
        value(block, "Conn Weir Design EG")?
    } else {
        ""
    };
    let coefficient = value(block, "Conn Weir Coef")?;
    let width = value(block, "Conn Weir WD")?;
    let crest = crest_rows(block, name, &points[1], two_sided, layout)?;
    let gate = gate_row(block)?;
    let (gated, gate_count) = if gate.is_some() {
        ("T", "1")
    } else {
        ("F", "0")
    };

    bald_eagle_sidecar::line(out, &format!("Conn   6{:56}{name:<16}", ""));
    columns(
        out,
        &[
            ogee,
            coefficient,
            ".98",
            "F",
            "",
            head,
            "F",
            "F",
            family,
            "F",
        ],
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
            width,
            "",
            "F",
            "T",
            if two_sided { "1" } else { "2" },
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
            if two_sided { "T" } else { "F" },
        ],
    )?;
    for (side, points) in points.iter().enumerate() {
        write_connectivity(out, points, side, two_sided.then_some(cells))?;
    }
    for row in crest.chunks(5) {
        columns(
            out,
            &row.iter().flatten().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    bald_eagle_sidecar::line(out, " 3.4E+38");
    bald_eagle_sidecar::line(out, "Section - Gate Data");
    if let Some((record, openings)) = gate {
        write_gate(out, record, openings)?;
    }
    Ok(())
}

pub(crate) fn compile(
    schema: &Value,
    directory: &Path,
    plan: &str,
    geometry: &str,
    release: Release,
    layout: Layout,
) -> R<Vec<u8>> {
    let bindings = read_weir_points(schema, directory, layout.connections().len(), layout)?;
    let cells = adjacent_cells(schema, directory)?;
    compile_bound(plan, geometry, release, layout, bindings, &cells)
}

/// Emit from geometry-derived bindings when the HDF layout does not store a weir table.
pub(crate) fn compile_bound(
    plan: &str,
    geometry: &str,
    release: Release,
    layout: Layout,
    bindings: Vec<[Vec<WeirPoint>; 2]>,
    cells: &AdjacentCells,
) -> R<Vec<u8>> {
    let short_id = value(plan, "Short Identifier")?;
    if short_id.is_empty() || short_id.len() > 64 || !short_id.is_ascii() {
        return Err(invalid("unsupported g01 short identifier").into());
    }
    let names = layout.connections();
    if bindings.len() != names.len() {
        return Err(invalid("unexpected number of connection bindings").into());
    }
    let mut connections = geometry.split("\nConnection=").skip(1);
    let mut out = String::new();
    bald_eagle_sidecar::line(&mut out, release.banner());
    bald_eagle_sidecar::line(&mut out, "Section - Arrays Sizes");
    bald_eagle_sidecar::line(&mut out, &format!("{short_id:<64}"));
    layout.write_header(&mut out, release)?;
    let storage = bald_eagle_storage_x::encode(geometry).map_err(|err| invalid(&err))?;
    out.push_str(&storage);
    bald_eagle_sidecar::line(&mut out, "Section - Storage Area Connection Data");
    for (&name, points) in names.iter().zip(bindings) {
        let block = connections
            .next()
            .ok_or_else(|| invalid("missing g01 authored connection"))?;
        let (actual_name, _) = block
            .split_once(',')
            .ok_or_else(|| invalid("missing g01 connection name"))?;
        if actual_name.trim() != name {
            return Err(invalid("unexpected g01 compiled connection order").into());
        }
        write_connection(&mut out, name, block, &points, cells, layout)?;
    }
    if connections.next().is_some() {
        return Err(invalid("unexpected additional g01 connection").into());
    }
    match release {
        Release::V701 => bald_eagle_sidecar::append_synthetic_execution_tail(&mut out),
        Release::V702 => bald_eagle_sidecar::append_g01_702_execution_tail(&mut out),
    }
    Ok(out.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eight_character_stations_preserve_native_rounding() {
        assert_eq!(station_text(0.).unwrap(), "0");
        assert_eq!(station_text(0.12643225).unwrap(), ".1264323");
        assert_eq!(station_text(49.85294).unwrap(), "49.85294");
        assert_eq!(station_text(2.0595043e-9).unwrap(), "2.05E-09");
        assert_eq!(station_text(0.07157365).unwrap(), "7.15E-02");
    }
    #[test]
    fn release_702_stations_round_ties_away_and_keep_the_field_width() {
        // Exact binary ties: the shared formatter rounds half to even, the 7.0.2 writer away.
        assert_eq!(station_text(717.65625).unwrap(), "717.6562");
        assert_eq!(station_text_702(717.65625).unwrap(), "717.6563");
        assert_eq!(station_text_702(1435.3125).unwrap(), "1435.313");
        assert_eq!(station_text_702(-717.65625).unwrap(), "-717.656");
        // A negative seven-digit station is wider than the field: leading characters stay.
        assert_eq!(station_text_702(-19.891_08).unwrap(), "-19.8910");
        assert_eq!(station_text_702(-19.748_896).unwrap(), "-19.7489");
        assert_eq!(station_text_702(-20.295_244).unwrap(), "-20.2952");
        // Everything else matches the shared formatter.
        for value in [
            0.,
            0.12643225,
            49.85294,
            2.0595043e-9,
            0.07157365,
            5559.087,
            907.62,
            161.18,
            9_999_999.,
            12_345_678.,
        ] {
            assert_eq!(
                station_text_702(value).unwrap(),
                station_text(value).unwrap(),
                "{value}"
            );
        }
        assert_eq!(station_text_702(9_999_999.5).unwrap(), "1.00E+07");
    }
}
