//! Execution sidecar for the same-area 2D profiles (WA2 7.0.1, WA3 7.0.2).

use crate::{
    R,
    bald_eagle_g01_x::{
        AdjacentCells, WeirPoint, columns, fixed_values, station_text, station_text_702,
        write_connectivity_as,
    },
    bald_eagle_sidecar::{
        append_g01_702_execution_tail, append_synthetic_execution_tail, extend_lines, line,
    },
    bald_eagle_storage_x,
    geometry_source::{compound, trim_field},
    invalid,
    same_area::{self, Profile, Release, Sizes, WeirForms},
    source::ProjectSources,
    value,
};
use hdf5_reader::Hdf5File;
use std::fs;

const GEO: &str = "/Geometry";

struct Connection<'a> {
    name: &'a str,
    coefficient: &'a str,
    /// `Conn Weir WD`, as authored.
    width: &'a str,
    crest: Vec<[&'a str; 2]>,
}

fn connection<'a>(
    block: &'a str,
    name: Option<&str>,
    area: &str,
    forms: WeirForms,
) -> R<Connection<'a>> {
    let authored_name = block
        .split_once(',')
        .ok_or_else(|| invalid("missing same-area connection name"))?
        .0
        .trim();
    // The execution record stores the name in a sixteen-byte field.
    if name.is_some_and(|expected| expected != authored_name)
        || authored_name.is_empty()
        || authored_name.len() > 16
        || !authored_name.is_ascii()
        || value(block, "Connection Up SA")? != area
        || value(block, "Connection Dn SA")? != area
        || value(block, "Conn Routing Type")? != "1"
        || value(block, "Conn OverFlow Method 2D")? != "True"
        || value(block, "Conn Weir Is Ogee")? != "0"
        || block
            .lines()
            .any(|row| row.starts_with("Conn Gate Name ") || row.starts_with("Conn Culv "))
    {
        return Err(invalid("unsupported same-area weir arrangement").into());
    }
    let (family, width) = (
        value(block, "Conn Use RC Family")?,
        value(block, "Conn Weir WD")?,
    );
    let coefficient = value(block, "Conn Weir Coef")?;
    let coefficient_value: f32 = coefficient.parse()?;
    if !coefficient_value.is_finite() {
        return Err(invalid("invalid same-area weir coefficient").into());
    }
    // The rating-family arrangement leaves the width empty. The plain arrangement
    // carries a zero width and a zero coefficient.
    let plain = forms == WeirForms::RatingFamilyAndPlain
        && family == "False"
        && width == "0"
        && coefficient_value == 0.0;
    if !plain && (family != "True" || !width.is_empty()) {
        return Err(invalid("unsupported same-area weir arrangement").into());
    }
    let count = value(block, "Conn Weir SE")?.parse::<usize>()?;
    let rows = block
        .split_once("\nConn Weir SE=")
        .and_then(|(_, header)| header.split_once('\n'))
        .ok_or_else(|| invalid("missing authored crest rows"))?
        .1;
    let fields = fixed_values(
        rows,
        count
            .checked_mul(2)
            .ok_or_else(|| invalid("crest size overflow"))?,
    )?;
    let crest = fields.as_chunks::<2>().0.to_vec();
    Ok(Connection {
        name: authored_name,
        coefficient,
        width,
        crest,
    })
}

fn geometry_bindings(file: &Hdf5File, count: usize) -> R<Vec<[Vec<WeirPoint>; 2]>> {
    let dataset = file.dataset(&format!("{GEO}/Structures/Default Weir Connectivity"))?;
    let (size, sid_at, sid_width) = compound(&dataset, "SID")?;
    let (_, side_at, side_width) = compound(&dataset, "HW/TW")?;
    let (_, point_at, point_width) = compound(&dataset, "RS/FP")?;
    // The stock compound ends with one little-endian float32 station.
    if size != 20 || sid_width != 4 || side_width != 2 || point_at + point_width != 16 {
        return Err(invalid("unsupported default weir connectivity datatype").into());
    }
    let raw = dataset.read_raw_bytes()?;
    if !raw.len().is_multiple_of(size) {
        return Err(invalid("partial default weir connectivity row").into());
    }
    let mut bindings: Vec<[Vec<WeirPoint>; 2]> = vec![Default::default(); count];
    for row in raw.chunks_exact(size) {
        let sid = usize::try_from(i32::from_le_bytes(
            row[sid_at..sid_at + sid_width].try_into()?,
        ))?;
        let side = match &row[side_at..side_at + side_width] {
            b"HW" => 0,
            b"TW" => 1,
            _ => return Err(invalid("unsupported weir side").into()),
        };
        let id = trim_field(&row[point_at..point_at + point_width])?.parse()?;
        let station = f32::from_le_bytes(row[16..20].try_into()?);
        if id < 0 || !station.is_finite() {
            return Err(invalid("invalid compiled weir point").into());
        }
        bindings
            .get_mut(sid)
            .ok_or_else(|| invalid("unexpected structure index"))?[side]
            .push(WeirPoint { id, station });
    }
    Ok(bindings)
}

fn adjacent_cells(file: &Hdf5File, area: &str) -> R<AdjacentCells> {
    let dataset = |name| file.dataset(&format!("{GEO}/2D Flow Areas/{area}/{name}"));
    let points = dataset("Faces FacePoint Indexes")?;
    let cells = dataset("Faces Cell Indexes")?;
    if points.shape() != cells.shape() || !matches!(points.shape(), [_, 2]) {
        return Err(invalid("inconsistent mesh faces").into());
    }
    let points = points.read_array::<i32>()?;
    let cells = cells.read_array::<i32>()?;
    let points = points
        .as_slice()
        .ok_or_else(|| invalid("noncontiguous face points"))?;
    let cells = cells
        .as_slice()
        .ok_or_else(|| invalid("noncontiguous face cells"))?;
    let mut index = AdjacentCells::with_capacity(points.len() / 2);
    for (&[a, b], &[left, right]) in points
        .as_chunks::<2>()
        .0
        .iter()
        .zip(cells.as_chunks::<2>().0)
    {
        let neighbors = if a < b { [right, left] } else { [left, right] };
        index
            .entry((a.min(b), a.max(b)))
            .and_modify(|previous| *previous = None)
            .or_insert(Some(neighbors));
    }
    Ok(index)
}

/// The solver node table the compiler reproduces: the area, one node per authored
/// connection in authored order, and two synthetic cross sections on a vestigial reach.
fn expected_nodes<'a>(area: &'a str, names: &[&'a str]) -> [(&'static str, Vec<&'a str>); 5] {
    let blanks = |tail: [&'a str; 2], middle: &'a str| {
        std::iter::once("")
            .chain(std::iter::repeat_n(middle, names.len()))
            .chain(tail)
            .collect::<Vec<_>>()
    };
    [
        (
            "Type",
            std::iter::once("2D Area")
                .chain(std::iter::repeat_n("SA 2D Conn", names.len()))
                .chain(["Cross Section"; 2])
                .collect(),
        ),
        (
            "Name",
            std::iter::once(area)
                .chain(names.iter().copied())
                .chain(["", ""])
                .collect(),
        ),
        ("River", blanks(["Fake River"; 2], "")),
        ("Reach", blanks(["Fake Reach"; 2], "")),
        ("Station", blanks(["100", "0"], "")),
    ]
}

fn validate_nodes(file: &Hdf5File, area: &str, names: &[&str]) -> R<()> {
    let dataset = file.dataset(&format!("{GEO}/GeomPreprocess/Node Info/Node Attributes"))?;
    let rows = dataset.read_raw_bytes()?;
    for (field, required) in expected_nodes(area, names) {
        let (size, offset, width) = compound(&dataset, field)?;
        let (observed, tail) = (rows.chunks_exact(size), rows.len() % size);
        if tail != 0 || observed.len() != required.len() {
            return Err(invalid("unsupported same-area solver node count").into());
        }
        for (row, expected) in observed.zip(required) {
            if trim_field(&row[offset..offset + width])? != expected {
                return Err(invalid("unsupported same-area solver node ordering").into());
            }
        }
    }
    let lengths = file
        .dataset(&format!("{GEO}/GeomPreprocess/XSEC Properties/SLGCH"))?
        .read_array::<f32>()?;
    if lengths.as_slice() != Some(&[100., 0.]) {
        return Err(invalid("unsupported synthetic reach lengths").into());
    }
    Ok(())
}

/// Station text of the target release.
fn formatter(release: Release) -> fn(f32) -> R<String> {
    match release {
        Release::V701 => station_text,
        Release::V66 | Release::V702 => station_text_702,
    }
}

/// Crest rows of a 7.0.1 connection: the authored rows from the compiled start, clipped
/// at the start only. The qualified WA2 pair never leaves the authored range.
fn crest_rows_701(connection: &Connection<'_>, start: f32, end: f32) -> R<Vec<[String; 2]>> {
    let stations = crest_stations(connection)?;
    let first = stations.partition_point(|station| *station <= start);
    if first == 0 || first >= stations.len() || stations.last() != Some(&end) {
        return Err(invalid("unsupported crest clipping limits").into());
    }
    let [za, zb] = [first - 1, first].map(|index| connection.crest[index][1]);
    let (za, zb) = (za.parse::<f32>()?, zb.parse::<f32>()?);
    let (a, b) = (stations[first - 1], stations[first]);
    let elevation = za + ((start - a) / (b - a)) * (zb - za);
    let mut crest = Vec::with_capacity(stations.len() - first + 1);
    crest.push([station_text(start)?, station_text(elevation)?]);
    crest.extend(
        connection.crest[first..]
            .iter()
            .map(|row| [row[0].to_owned(), row[1].to_owned()]),
    );
    Ok(crest)
}

fn crest_stations(connection: &Connection<'_>) -> R<Vec<f32>> {
    let stations: Vec<f32> = connection
        .crest
        .iter()
        .map(|row| row[0].parse())
        .collect::<Result<_, _>>()?;
    if stations.len() < 2 || stations.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(invalid("unsupported crest clipping limits").into());
    }
    Ok(stations)
}

/// The legacy same-area decks retain the source crest, extending it to
/// the mesh on either end. The two nearly coincident positive starts
/// replace the authored zero instead of introducing a duplicate knot.
/// The observed end-extension threshold is bracketed by 0.0000342 and
/// 0.0001172 ft. Limit this rule to the qualified, pinned 6.6 profiles.
fn crest_rows_66(connection: &Connection<'_>, start: f32, end: f32) -> R<Vec<[String; 2]>> {
    let stations = crest_stations(connection)?;
    let n = stations.len();
    let last = connection.crest[n - 1][0].parse::<f64>()?;
    // Compare to the original decimal. Narrowing the authored last station
    // to f32 first loses the small extension in a long crest.
    let gap = f64::from(end) - last;
    if stations[0] != 0. || start > 1e-6 || gap < -1e-4 || !start.is_finite() || !gap.is_finite() {
        return Err(invalid("unsupported legacy crest clipping limits").into());
    }
    let mut rows = Vec::with_capacity(n + 2);
    if start != 0. {
        rows.push([station_text_702(start)?, connection.crest[0][1].to_owned()]);
    }
    rows.extend(
        connection.crest[usize::from(start > 0.)..]
            .iter()
            .map(|r| [r[0].to_owned(), r[1].to_owned()]),
    );
    if gap > 1e-4 {
        rows.push([
            station_text_702(end)?,
            connection.crest[n - 1][1].to_owned(),
        ]);
    }
    Ok(rows)
}

/// Crest rows of a 7.0.2 connection, extended or clipped to the compiled weir range.
///
/// Observed against the win702-b capture (17 connections):
/// - a compiled start below the first authored station adds one row at that station that
///   holds the first authored elevation; a start equal to it adds none;
/// - a compiled end beyond the last authored station adds one row there that holds the last
///   authored elevation;
/// - a compiled end equal to the last authored station repeats the last row when the
///   authored elevation rises into it (two connections of the capture) and adds nothing
///   when it falls (one connection). A level end is not covered by the capture and is
///   refused. This rule rests on those three connections only.
///
/// A compiled start inside the authored range and a compiled range that ends before the
/// last authored station are refused: neither is covered by the capture.
fn crest_rows_702(connection: &Connection<'_>, start: f32, end: f32) -> R<Vec<[String; 2]>> {
    let stations = crest_stations(connection)?;
    let elevations: Vec<f32> = connection
        .crest
        .iter()
        .map(|row| row[1].parse())
        .collect::<Result<_, _>>()?;
    let count = stations.len();
    let (first, last) = (stations[0], stations[count - 1]);
    if !(start < last && end >= last) {
        return Err(invalid("unsupported crest clipping limits").into());
    }
    let copy = |row: &[&str; 2]| [row[0].to_owned(), row[1].to_owned()];
    let mut crest: Vec<[String; 2]> = Vec::with_capacity(count + 2);
    if start < first {
        crest.push([station_text_702(start)?, connection.crest[0][1].to_owned()]);
        crest.extend(connection.crest.iter().map(copy));
    } else if start == first {
        crest.extend(connection.crest.iter().map(copy));
    } else {
        // Not covered by the capture: no connection starts inside its authored range.
        return Err(invalid("unsupported crest clipping limits").into());
    }
    if end > last {
        crest.push([
            station_text_702(end)?,
            connection.crest[count - 1][1].to_owned(),
        ]);
    } else {
        let (previous, final_elevation) = (elevations[count - 2], elevations[count - 1]);
        if final_elevation > previous {
            crest.push([
                station_text_702(end)?,
                connection.crest[count - 1][1].to_owned(),
            ]);
        } else if final_elevation == previous {
            return Err(invalid("unsupported crest clipping limits").into());
        }
    }
    Ok(crest)
}

fn write_connection(
    out: &mut String,
    connection: &Connection<'_>,
    [head, tail]: &[Vec<WeirPoint>; 2],
    cells: &AdjacentCells,
    release: Release,
) -> R<()> {
    if head.len() < 2
        || head.len() != tail.len()
        || head
            .iter()
            .zip(tail)
            .any(|(a, b)| a.id != b.id || a.station != b.station)
        || head
            .windows(2)
            .any(|pair| pair[0].station >= pair[1].station)
    {
        return Err(invalid("expected matching headwater and tailwater knots").into());
    }
    let start = head[0].station;
    let end = head.last().unwrap().station;
    let crest = match release {
        Release::V701 => crest_rows_701(connection, start, end)?,
        Release::V66 => crest_rows_66(connection, start, end)?,
        Release::V702 => crest_rows_702(connection, start, end)?,
    };

    let name = connection.name;
    let coef = connection.coefficient;
    line(out, &format!("Conn   6{:56}{name:<16}", ""));
    // The sixth field repeats the authored weir width (blank for a rating family, `0` for
    // the plain form) and the ninth is always set.
    columns(
        out,
        &[
            "F",
            coef,
            ".98",
            "F",
            "",
            connection.width,
            "F",
            "F",
            "T",
            "F",
        ],
    )?;
    columns(
        out,
        &[
            coef,
            &crest.len().to_string(),
            "T",
            "4",
            "",
            "F",
            "0",
            "F",
            ".02",
            "F",
            "F",
            "F",
            "F",
            "",
            "",
            connection.width,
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
            &head.len().to_string(),
            &tail.len().to_string(),
            "T",
        ],
    )?;
    let format = formatter(release);
    write_connectivity_as(out, head, 0, Some(cells), format)?;
    write_connectivity_as(out, tail, 1, Some(cells), format)?;
    for row in crest.chunks(5) {
        columns(
            out,
            &row.iter()
                .flat_map(|pair| pair.iter().map(String::as_str))
                .collect::<Vec<_>>(),
        )?;
    }
    extend_lines(out, &[" 3.4E+38", "Section - Gate Data"]);
    Ok(())
}

/// Everything before the storage-area records. The positional controls follow the
/// validated one-area synthetic reach. The counts that scale with the connection list come
/// from [`Sizes`].
fn write_header(
    out: &mut String,
    profile: &Profile,
    short: &str,
    sizes: &Sizes,
    wfx: &str,
    sfx: &str,
) -> R<()> {
    let (first, last, placements) = (
        sizes.first_section().to_string(),
        sizes.nodes.to_string(),
        sizes.connections.to_string(),
    );
    let (first, last, placements) = (first.as_str(), last.as_str(), placements.as_str());
    let v701 = matches!(profile.release, Release::V66 | Release::V701);
    line(out, profile.release.banner());
    line(out, "Section - Arrays Sizes");
    line(out, &format!("{short:<64}"));
    // Header storage includes the untrimmed crest ordinates.
    columns(
        out,
        &[
            "1",
            "1",
            "0",
            &sizes.arrays().to_string(),
            &sizes.profile_fields().to_string(),
            "F",
        ],
    )?;
    columns(
        out,
        &[
            last,
            profile.roughness_slots,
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
            "0", placements, "0", "F", "T", placements, "0", "0", "1", "0", "0", "0",
        ],
    )?;
    columns(
        out,
        &[placements, "0", "F", "F", "0", "0", "0", "F", "0", "0", "F"],
    )?;
    columns(out, &["0"])?;
    let calibration = if v701 { "T" } else { "F" };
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
            last,
            "30",
            calibration,
            calibration,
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
    line(out, "Section - Expansion and Contraction Coefficients");
    if v701 {
        columns(out, &["0", "0", first])?;
        extend_lines(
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
    } else {
        columns(out, &[".1", ".3", first])?;
    }
    line(out, "Section - Job Control");
    columns(out, &["1", wfx, sfx, "F", "F", "1"])?;
    extend_lines(
        out,
        &[
            "Section - Junction Information",
            "Section - Reach Boundaries",
            &format!("       T       T{first:>8}{last:>8}        Fake River             F       F"),
            "Section - Encroachment Data",
            "Section - Observed Water Surface Data",
            "Section - Roughness Change Factors",
            "Section - Breach Data",
        ],
    );
    Ok(())
}

/// Validate the sources and render the execution sidecar, without the capture gate.
fn render(
    sources: &ProjectSources,
    profile: &Profile,
    legacy: Option<(&serde_json::Value, &std::path::Path)>,
) -> R<Vec<u8>> {
    if !sources.english
        || sources.sediment_active
        || sources.plan_number != "01"
        || sources.geometry_number != "01"
        || sources.project.file_name().and_then(|name| name.to_str()) != Some(profile.project_file)
        || sources.unsteady.extension().and_then(|name| name.to_str()) != Some("u01")
    {
        return Err(invalid(&format!("expected {} p01/g01/u01", profile.name)).into());
    }
    let geometry = fs::read_to_string(&sources.geometry)?;
    let plan = fs::read_to_string(&sources.plan)?;
    let short = value(&plan, "Short Identifier")?;
    if short.is_empty() || short.len() > 64 || !short.is_ascii() {
        return Err(invalid("invalid plan short identifier").into());
    }
    let area = same_area::area_name(&geometry, profile)?;
    let blocks: Vec<_> = geometry.split("\nConnection=").skip(1).collect();
    let structures = match profile.connections {
        same_area::Connections::Named(names) => {
            if blocks.len() != names.len() {
                return Err(invalid("unexpected authored connection count").into());
            }
            blocks
                .iter()
                .zip(names)
                .map(|(block, name)| connection(block, Some(*name), &area, profile.weir_forms))
                .collect::<R<Vec<_>>>()?
        }
        same_area::Connections::Authored => {
            if blocks.is_empty() {
                return Err(invalid("expected at least one authored connection").into());
            }
            let structures = blocks
                .iter()
                .map(|block| connection(block, None, &area, profile.weir_forms))
                .collect::<R<Vec<_>>>()?;
            let mut names: Vec<_> = structures.iter().map(|item| item.name).collect();
            names.sort_unstable();
            if names.windows(2).any(|pair| pair[0] == pair[1]) {
                return Err(invalid("duplicate authored connection name").into());
            }
            structures
        }
    };
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let version = file.root_group()?.attribute("File Version")?;
    if !trim_field(&version.raw_data)?.starts_with(profile.release.banner()) {
        return Err(invalid(&format!(
            "{} requires refreshed {} geometry",
            profile.name,
            profile.release.banner()
        ))
        .into());
    }
    let names: Vec<_> = structures.iter().map(|item| item.name).collect();
    validate_nodes(&file, &area, &names)?;
    let bindings = match (profile.release, legacy) {
        (Release::V66, Some((schema, dir))) => {
            let sizes = structures.iter().map(|s| s.crest.len()).collect::<Vec<_>>();
            crate::legacy66_sidecars::regional_bindings(schema, dir, &area, &sizes)?
        }
        (Release::V701 | Release::V702, None) => geometry_bindings(&file, structures.len())?,
        _ => return Err(invalid("wrong weir binding source for release").into()),
    };
    let cells = adjacent_cells(&file, &area)?;
    let profile_pairs: usize = structures
        .iter()
        .map(|structure| structure.crest.len())
        .sum();
    if file
        .dataset(&format!("{GEO}/Structures/Profile Data"))?
        .shape()
        != [u64::try_from(profile_pairs)?, 2]
    {
        return Err(invalid("authored and compiled crest inventories differ").into());
    }
    let sizes = Sizes {
        nodes: structures.len() + 3,
        profile_pairs,
        connections: structures.len(),
    };
    let wfx = station_text(value(&plan, "UNET WFX")?.parse()?)?;
    let sfx = station_text(value(&plan, "UNET SFX")?.parse()?)?;

    let mut out = String::new();
    write_header(&mut out, profile, short, &sizes, &wfx, &sfx)?;
    out.push_str(&bald_eagle_storage_x::encode(&geometry).map_err(|error| invalid(&error))?);
    line(&mut out, "Section - Storage Area Connection Data");
    for (structure, points) in structures.iter().zip(&bindings) {
        write_connection(&mut out, structure, points, &cells, profile.release)?;
    }
    match profile.release {
        Release::V66 | Release::V701 => append_synthetic_execution_tail(&mut out),
        Release::V702 => append_g01_702_execution_tail(&mut out),
    }
    Ok(out.into_bytes())
}

pub(crate) fn compile_66(
    sources: &ProjectSources,
    profile: &Profile,
    schema: &serde_json::Value,
    dir: &std::path::Path,
) -> R<Vec<u8>> {
    let bytes = render(sources, profile, Some((schema, dir)))?;
    same_area::refuse_pending(profile)?;
    Ok(bytes)
}

pub(crate) fn compile(sources: &ProjectSources, profile: &Profile) -> R<Vec<u8>> {
    let bytes = render(sources, profile, None)?;
    // Unresolved capture facts refuse only after every other check has passed.
    same_area::refuse_pending(profile)?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(name: &str, family: &str, width: &str, coefficient: &str) -> String {
        format!(
            "\nConnection={name} ,1,2,3,4\nConnection Up SA=AREA\nConnection Dn SA=AREA\n\
             Conn Routing Type= 1 \nConn OverFlow Method 2D=True\nConn Weir Is Ogee=0\n\
             Conn Use RC Family={family}\nConn Weir WD={width}\nConn Weir Coef={coefficient}\n\
             Conn Weir SE=2\n       0       5     100       6\n"
        )
    }

    #[test]
    fn rating_family_form_is_the_only_wa2_arrangement() {
        let text = block("W1", "True", "", "2.6");
        let found = connection(
            text.split("\nConnection=").nth(1).unwrap(),
            Some("W1"),
            "AREA",
            WeirForms::RatingFamily,
        )
        .unwrap();
        assert!(found.width.is_empty());
        assert_eq!(found.crest, vec![["0", "5"], ["100", "6"]]);
        let plain = block("W1", "False", "0", "0");
        assert!(
            connection(
                plain.split("\nConnection=").nth(1).unwrap(),
                Some("W1"),
                "AREA",
                WeirForms::RatingFamily,
            )
            .is_err()
        );
    }

    #[test]
    fn plain_form_needs_zero_width_and_zero_coefficient() {
        // Returns the parsed `(coefficient, width)` so the borrowed block can stay local.
        let accept = |family, width, coefficient, name: Option<&str>| {
            let text = block("W1", family, width, coefficient);
            connection(
                text.split("\nConnection=").nth(1).unwrap(),
                name,
                "AREA",
                WeirForms::RatingFamilyAndPlain,
            )
            .map(|found| (found.coefficient.to_owned(), found.width.to_owned()))
        };
        assert_eq!(
            accept("False", "0", "0", None).unwrap(),
            ("0".into(), "0".into())
        );
        assert_eq!(
            accept("True", "", "2.6", None).unwrap(),
            ("2.6".into(), String::new())
        );
        for (family, width, coefficient) in [
            ("False", "0", "2.6"),
            ("False", "", "0"),
            ("False", "5", "0"),
            ("True", "0", "2.6"),
        ] {
            assert!(accept(family, width, coefficient, None).is_err());
        }
        assert!(accept("True", "", "2.6", Some("OTHER")).is_err());
    }

    #[test]
    fn connection_names_must_fit_the_execution_record() {
        let long = block("ABCDEFGHIJKLMNOPQ", "True", "", "2.6");
        assert!(
            connection(
                long.split("\nConnection=").nth(1).unwrap(),
                None,
                "AREA",
                WeirForms::RatingFamily,
            )
            .is_err()
        );
    }

    #[test]
    fn node_table_grows_with_the_connection_list() {
        let table = expected_nodes("WA3", &["A", "B", "C"]);
        let column = |field: &str| {
            table
                .iter()
                .find(|(name, _)| *name == field)
                .map(|(_, values)| values.clone())
                .unwrap()
        };
        assert_eq!(
            column("Type"),
            [
                "2D Area",
                "SA 2D Conn",
                "SA 2D Conn",
                "SA 2D Conn",
                "Cross Section",
                "Cross Section"
            ]
        );
        assert_eq!(column("Name"), ["WA3", "A", "B", "C", "", ""]);
        assert_eq!(
            column("River"),
            ["", "", "", "", "Fake River", "Fake River"]
        );
        assert_eq!(column("Station"), ["", "", "", "", "100", "0"]);
        // The qualified WA2 table has five rows.
        assert_eq!(expected_nodes("WA2", &["X", "Y"])[0].1.len(), 5);
    }

    fn header(profile: &Profile, connections: usize, pairs: usize) -> String {
        let sizes = Sizes {
            nodes: connections + 3,
            profile_pairs: pairs,
            connections,
        };
        let mut out = String::new();
        write_header(&mut out, profile, "SHORT", &sizes, "1", "1").unwrap();
        out
    }

    #[test]
    fn wa2_header_matches_the_qualified_literal_layout() {
        let expected = [
            "HEC-RAS 7.0.1 June 2026",
            "Section - Arrays Sizes",
            &format!("{:<64}", "SHORT"),
            "       1       1       0      12      28       F",
            "       5      11       0       2       0       0       2       0",
            "       0       2       0       F       T       2       0       0       1       0       0       0",
            "       2       0       F       F       0       0       0       F       0       0       F",
            "       0",
            "       1       1       0       F       T       F       0       5      30       T       T       F       0",
            "       0     .01       F     .01      20      .3     .01       T       5       T       F",
            "Section - Expansion and Contraction Coefficients",
            "       0       0       4",
            "Section - Expansion and Contraction Coefficients (Unsteady)",
            "       2",
            "       0       0       0       0",
            "Section - Minor Loss Coefficients (Geometry)",
            "       2",
            "       0       0",
            "Section - Job Control",
            "       1       1       1       F       F       1",
            "Section - Junction Information",
            "Section - Reach Boundaries",
            "       T       T       4       5        Fake River             F       F",
            "Section - Encroachment Data",
            "Section - Observed Water Surface Data",
            "Section - Roughness Change Factors",
            "Section - Breach Data",
            "",
        ]
        .join("\r\n");
        assert_eq!(header(&same_area::WA2, 2, 10), expected);
    }

    #[test]
    fn release_702_header_uses_the_qualified_702_layout() {
        let text = header(&same_area::WA3, 17, 3258);
        let lines: Vec<_> = text.split("\r\n").collect();
        assert_eq!(lines[0], "HEC-RAS 7.0.2 October 2026");
        // 5N + 2 arrays, 2P + 8 profile fields, and the node-derived section limits.
        assert_eq!(lines[3], "       1       1       0      87    6524       F");
        assert_eq!(
            lines[4],
            "      20      71       0      17       0       0      17       0"
        );
        assert_eq!(
            lines[8],
            "       1       1       0       F       T       F       0      20      30       F       F       F       0"
        );
        assert_eq!(lines[11], "      .1      .3      19");
        assert_eq!(lines[12], "Section - Job Control");
        assert!(text.contains("       T       T      19      20        Fake River"));
        assert!(!text.contains("Minor Loss"));
    }
    fn crest(rows: &[[&'static str; 2]]) -> Connection<'static> {
        Connection {
            name: "W",
            coefficient: "0",
            width: "0",
            crest: rows.to_vec(),
        }
    }

    fn pairs(rows: &[[&str; 2]]) -> Vec<[String; 2]> {
        rows.iter()
            .map(|row| [row[0].to_owned(), row[1].to_owned()])
            .collect()
    }

    #[test]
    fn release_66_clips_only_nearly_coincident_starts() -> R<()> {
        let connection = crest(&[["0", "1"], ["5", "2"], ["9", "3"]]);
        let near = 4.74e-10;
        let rows = crest_rows_66(&connection, near, 9.)?;
        assert_eq!(rows, pairs(&[["4.74E-10", "1"], ["5", "2"], ["9", "3"]]));
        assert!(crest_rows_66(&connection, 1., 9.).is_err());
        assert!(crest_rows_66(&connection, 0., 8.).is_err());
        assert!(crest_rows_66(&connection, f32::NAN, 9.).is_err());
        Ok(())
    }

    #[test]
    fn release_66_extends_from_the_authored_decimal_station() -> R<()> {
        let connection = crest(&[["0", "1"], ["2000", "2"], ["3012.37", "3"]]);
        let end = "3012.37".parse()?;
        let rows = crest_rows_66(&connection, -1., end)?;
        assert_eq!(
            rows,
            pairs(&[
                ["-1", "1"],
                ["0", "1"],
                ["2000", "2"],
                ["3012.37", "3"],
                ["3012.37", "3"]
            ])
        );
        Ok(())
    }

    #[test]
    fn release_702_crest_extends_below_the_first_station_and_beyond_the_last() {
        let connection = crest(&[["0", "10.5"], ["5", "11"], ["9", "12"]]);
        // A start below the first station repeats the first elevation there; an end beyond
        // the last station repeats the last elevation.
        assert_eq!(
            crest_rows_702(&connection, -2.5, 11.25).unwrap(),
            pairs(&[
                ["-2.5", "10.5"],
                ["0", "10.5"],
                ["5", "11"],
                ["9", "12"],
                ["11.25", "12"]
            ])
        );
        // A start on the first station adds no row.
        assert_eq!(
            crest_rows_702(&connection, 0., 11.).unwrap(),
            pairs(&[["0", "10.5"], ["5", "11"], ["9", "12"], ["11", "12"]])
        );
    }

    #[test]
    fn release_702_crest_repeats_a_rising_last_row_on_the_last_station() {
        let rising = crest(&[["0", "1"], ["4", "2"], ["9", "4"]]);
        assert_eq!(
            crest_rows_702(&rising, 0., 9.).unwrap(),
            pairs(&[["0", "1"], ["4", "2"], ["9", "4"], ["9", "4"]])
        );
        // A falling last row adds nothing; a level one is not covered and is refused.
        let falling = crest(&[["0", "1"], ["4", "5"], ["9", "4"]]);
        assert_eq!(crest_rows_702(&falling, 0., 9.).unwrap().len(), 3);
        let level = crest(&[["0", "1"], ["4", "4"], ["9", "4"]]);
        assert!(crest_rows_702(&level, 0., 9.).is_err());
    }

    #[test]
    fn release_702_crest_refuses_ranges_outside_the_observed_cases() {
        let connection = crest(&[["0", "10.5"], ["5", "11"], ["9", "12"]]);
        // The compiled range ends before the last authored station.
        assert!(crest_rows_702(&connection, 0., 8.).is_err());
        // The compiled range starts inside the authored range.
        assert!(crest_rows_702(&connection, 2., 11.).is_err());
        // The compiled range starts at or after the last authored station.
        assert!(crest_rows_702(&connection, 9., 12.).is_err());
        // A single-row or unordered crest.
        assert!(crest_rows_702(&crest(&[["0", "1"]]), 0., 1.).is_err());
        assert!(crest_rows_702(&crest(&[["0", "1"], ["0", "2"]]), 0., 1.).is_err());
    }

    #[test]
    fn release_701_crest_clips_the_start_like_the_qualified_pair() {
        let connection = crest(&[["0", "10"], ["10", "20"], ["20", "30"]]);
        assert_eq!(
            crest_rows_701(&connection, 5., 20.).unwrap(),
            pairs(&[["5", "15"], ["10", "20"], ["20", "30"]])
        );
        // Anything outside the authored range is refused for 7.0.1.
        assert!(crest_rows_701(&connection, -1., 20.).is_err());
        assert!(crest_rows_701(&connection, 5., 25.).is_err());
    }
}
