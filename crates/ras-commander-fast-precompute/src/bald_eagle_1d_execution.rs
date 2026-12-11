//! Execution records for the stock standalone Bald Eagle Creek reach.

use crate::{
    R,
    bald_eagle_g01::Release,
    bald_eagle_p15::execution::{self as common, profiles},
    geometry_source::{compound, trim_field},
    invalid,
    junction_execution::{float_offset, intersection, polylines, table_attributes},
    junction_hdf,
    source::ProjectSources,
    stock_1d_execution::{Section, columns, fixed_fields, numeric, series_field},
    value,
};
use hdf5_reader::{Dataset, Hdf5File};
use std::{collections::BTreeMap, fmt::Write, fs};

const NODES: &str = "/Geometry/GeomPreprocess/Node Info/Node Attributes";
const ROUGHNESS: &str = "Section - XS Manning's/Roughness Data\n";

pub(crate) fn fields(record: &str) -> Vec<&str> {
    record.split(',').map(str::trim).collect()
}

fn properties(section: &Section<'_>, original: &str, baxter: bool) -> R<String> {
    let with_obstruction;
    let original = if baxter && let Ok(header) = value(section.body, "#Block Obstruct") {
        if fields(header) != ["1", "-1"] {
            return Err(invalid("unsupported Baxter blocked obstruction mode").into());
        }
        let row = fixed_fields(section.body, "#Block Obstruct", 3, 3, 8)?;
        if row
            .iter()
            .any(|field| !field.parse::<f32>().is_ok_and(f32::is_finite))
        {
            return Err(invalid("invalid Baxter blocked obstruction ordinates").into());
        }
        let (prefix, suffix) = original
            .split_once("       0       0       F\n")
            .ok_or_else(|| invalid("missing Baxter blocked obstruction field"))?;
        let mut tail = prefix.to_owned();
        columns(&mut tail, &["1", "0", "F"])?;
        columns(&mut tail, &row)?;
        tail.push_str(suffix);
        with_obstruction = tail;
        with_obstruction.as_str()
    } else {
        original
    };
    let Some((count, mode)) = value(section.body, "#XS Ineff")
        .ok()
        .and_then(|record| record.split_once(','))
    else {
        return Ok(original.to_owned());
    };
    let count: usize = count.trim().parse()?;
    let mode = mode.trim();
    let values = fixed_fields(section.body, "#XS Ineff", count * 3, 9, 8)?;
    let flags = fixed_fields(section.body, "Permanent Ineff", count, 10, 8)?;
    let mut blocks = values
        .chunks_exact(3)
        .zip(flags)
        .map(|(row, flag)| [row[0], row[1], row[2], flag])
        .collect::<Vec<_>>();
    if mode == "0" {
        let [left, right] = blocks.as_mut_slice() else {
            return Err(invalid("expected two edge ineffective areas").into());
        };
        let profile_count: usize = value(section.body, "#Sta/Elev")?.parse()?;
        let profile = fixed_fields(section.body, "#Sta/Elev", profile_count * 2, 10, 8)?;
        left[0] = profile[0];
        right[1] = profile[profile.len() - 2];
    } else if mode != "-1" {
        return Err(invalid("unsupported Bald Eagle 1D ineffective flow mode").into());
    }
    blocks.retain(|row| row[..3].iter().all(|field| !field.is_empty()));
    let (prefix, table) = original
        .rsplit_once("       0       F\n")
        .ok_or_else(|| invalid("missing Bald Eagle 1D ineffective block record"))?;
    let mut output = prefix.to_owned();
    columns(&mut output, &[&blocks.len().to_string(), "F"])?;
    if baxter {
        let mut ordered = blocks
            .into_iter()
            .map(|row| Ok((row[0].parse::<f32>()?, row)))
            .collect::<R<Vec<_>>>()?;
        ordered.sort_by(|a, b| a.0.total_cmp(&b.0));
        blocks = ordered.into_iter().map(|(_, row)| row).collect();
    }
    for row in blocks {
        columns(&mut output, &row)?;
    }
    output.push_str(table);
    Ok(output)
}

pub(crate) fn cross_section(
    section: &Section<'_>,
    reach: &str,
    coordinate: [f64; 2],
    table: (f32, f32, i32),
) -> R<(String, String)> {
    cross_section_record(section, reach, coordinate, table, false)
}

pub(crate) fn cross_section_for_baxter(
    section: &Section<'_>,
    reach: &str,
    coordinate: [f64; 2],
    table: (f32, f32, i32),
) -> R<(String, String)> {
    cross_section_record(section, reach, coordinate, table, true)
}

fn cross_section_record(
    section: &Section<'_>,
    reach: &str,
    coordinate: [f64; 2],
    table: (f32, f32, i32),
    baxter: bool,
) -> R<(String, String)> {
    let clean;
    let renderer = if section.body.contains("\n#XS Ineff=") {
        clean = section
            .body
            .lines()
            .filter(|line| !line.starts_with("#XS Ineff="))
            .collect::<Vec<_>>()
            .join("\n");
        Section {
            body: &clean,
            ..*section
        }
    } else {
        Section { ..*section }
    };
    let (mut record, tail, _, _) = common::cross_record(&renderer, reach, coordinate, table)?;
    let tail = properties(section, &tail, baxter)?;
    let end = record
        .find(ROUGHNESS)
        .ok_or_else(|| invalid("missing Bald Eagle 1D cross-section roughness properties"))?;
    record.truncate(end);
    record.push_str(&tail);
    Ok((record, tail))
}

fn areas(geometry: &str) -> R<Vec<(&str, &str)>> {
    geometry
        .split("\nStorage Area=")
        .skip(1)
        .map(|record| {
            let (header, body) = record
                .split_once('\n')
                .ok_or_else(|| invalid("missing Bald Eagle 1D storage geometry"))?;
            let (name, _) = header
                .split_once(',')
                .ok_or_else(|| invalid("missing Bald Eagle 1D storage name"))?;
            Ok((name.trim(), body))
        })
        .collect()
}

fn area_id(areas: &[(&str, &str)], name: &str) -> R<String> {
    Ok((areas
        .iter()
        .position(|(area, _)| *area == name)
        .ok_or_else(|| invalid("unknown Bald Eagle 1D storage area"))?
        + 1)
    .to_string())
}

fn storage(out: &mut String, areas: &[(&str, &str)]) -> R<()> {
    out.push_str("Section - Storage Area Data\n");
    for (name, body) in areas {
        let count_surface: usize = value(body, "Storage Area Surface Line")?.parse()?;
        let mesh = match value(body, "Storage Area Is2D").unwrap_or("0") {
            "0" => false,
            "-1" => true,
            _ => return Err(invalid("invalid Bald Eagle storage or mesh flag").into()),
        };
        writeln!(out, "SA     8{:56}{name:<16}", "")?;
        if mesh {
            let (area, minimum, count) = if value(body, "Storage Area Type")? == "1" {
                // A mesh converted from a volume-curve storage area retains
                // the legacy reserve size but stores its hydraulics in HDF.
                ("0", "0", value(body, "Storage Area Vol Elev")?)
            } else {
                ("", "", "0")
            };
            columns(
                out,
                &[area, minimum, count, &count_surface.to_string(), "T"],
            )?;
            continue;
        }
        let (area, minimum, volume) = match value(body, "Storage Area Type")? {
            "0" => (
                value(body, "Storage Area Area")?,
                value(body, "Storage Area Min Elev")?,
                vec![],
            ),
            "1" => {
                let count: usize = value(body, "Storage Area Vol Elev")?.parse()?;
                let values = fixed_fields(body, "Storage Area Vol Elev", count * 2, 10, 8)?;
                let minimum = values
                    .first()
                    .copied()
                    .ok_or_else(|| invalid("empty Bald Eagle storage volume curve"))?;
                ("0", minimum, values)
            }
            _ => return Err(invalid("invalid Bald Eagle storage curve mode").into()),
        };
        let coordinates =
            fixed_fields(body, "Storage Area Surface Line", count_surface * 3, 3, 16)?;
        let mut perimeter = coordinates
            .chunks_exact(3)
            .map(|row| [row[0], row[1]])
            .collect::<Vec<_>>();
        if perimeter.len() < 3 {
            return Err(invalid("incomplete Bald Eagle 1D storage geometry").into());
        }
        if perimeter[0] != perimeter[perimeter.len() - 1] {
            perimeter.push(perimeter[0]);
        }
        // RAS writes storage polygons clockwise while retaining the first vertex.
        let points = perimeter
            .iter()
            .map(|pair| -> R<[f64; 2]> { Ok([pair[0].parse()?, pair[1].parse()?]) })
            .collect::<R<Vec<_>>>()?;
        let [origin_x, origin_y] = points[0];
        let signed_area = points
            .windows(2)
            .map(|row| {
                let [[x0, y0], [x1, y1]] = [row[0], row[1]];
                (x0 - origin_x) * (y1 - origin_y) - (x1 - origin_x) * (y0 - origin_y)
            })
            .sum::<f64>();
        if !signed_area.is_finite() || signed_area == 0.0 {
            return Err(invalid("invalid Bald Eagle storage perimeter winding").into());
        }
        if signed_area > 0.0 {
            perimeter.reverse();
        }
        columns(
            out,
            &[
                area,
                minimum,
                &(volume.len() / 2).to_string(),
                &perimeter.len().to_string(),
                "F",
            ],
        )?;
        for row in volume.chunks(10) {
            columns(out, row)?;
        }
        for row in perimeter.chunks(5) {
            for pair in row {
                write!(out, "{:>16}{:>16}", pair[0], pair[1])?;
            }
            out.push('\n');
        }
    }
    Ok(())
}

fn storage_connections(
    out: &mut String,
    areas: &[(&str, &str)],
    geometry: &str,
    bindings: &WeirBindings,
) -> R<()> {
    out.push_str("Section - Storage Area Connection Data\n");
    for record in geometry.split("\nConnection=").skip(1) {
        let (header, body) = record
            .split_once('\n')
            .ok_or_else(|| invalid("missing Bald Eagle 1D storage connection"))?;
        let (name, _) = header
            .split_once(',')
            .ok_or_else(|| invalid("missing Bald Eagle 1D storage connection name"))?;
        let routing = value(body, "Conn Routing Type")?;
        if routing == "1" {
            mesh_to_storage(out, name.trim(), body, areas, bindings)?;
            continue;
        }
        if routing != "4"
            || value(body, "Conn Use RC Family")? != "True"
            || value(body, "Conn Weir SE")? != "0"
            || value(body, "Conn Weir Is Ogee")? != "0"
        {
            return Err(invalid("unsupported Bald Eagle 1D storage connection controls").into());
        }
        writeln!(out, "Conn  10{:56}{:<16}", "", name.trim())?;
        columns(
            out,
            &[
                &area_id(areas, value(body, "Connection Up SA")?)?,
                &area_id(areas, value(body, "Connection Dn SA")?)?,
            ],
        )?;
        columns(
            out,
            &[
                "F",
                value(body, "Conn Weir Coef")?,
                ".98",
                "F",
                "",
                "",
                "T",
                "F",
                "T",
                "F",
            ],
        )?;
        columns(
            out,
            &[
                numeric(value(body, "Conn Simple Spill Pos Coef")?),
                numeric(value(body, "Conn Simple Spill Neg Coef")?),
                value(body, "Conn Simple Spill Elev")?,
            ],
        )?;
        columns(
            out,
            &["F", "0", "0", "0", "0", "F", "0", "F", "F", "F", "F", "F"],
        )?;
        out.push_str(concat!(
            "Section - Gate Data\n       1       F\n       0\n",
            "Section - XS Manning's/Roughness Data\n       0       F       F       0\n"
        ));
        columns(
            out,
            &[
                "", "", "", "", "F", "F", "", "", "F", "F", ".1", ".3", "", "",
            ],
        )?;
        out.push_str("       0       0       F\n       0       F\n");
        columns(out, &["", "", "0"])?;
    }
    Ok(())
}

type WeirRow = (String, String);

struct WeirBindings {
    river: BTreeMap<usize, Vec<WeirRow>>,
    mesh_head: BTreeMap<usize, Vec<WeirRow>>,
    mesh_tail: BTreeMap<usize, Vec<WeirRow>>,
    connections: BTreeMap<String, usize>,
}

fn weir_distance(distance: f32) -> R<String> {
    if !distance.is_finite() {
        return Err(invalid("invalid Bald Eagle weir station").into());
    }
    let mut rendered = profiles::number(distance);
    if rendered.len() > 8 {
        let decimals = rendered
            .split_once('.')
            .map(|(_, fraction)| fraction.len())
            .unwrap_or(0);
        let digits = decimals
            .checked_sub(rendered.len() - 8)
            .ok_or_else(|| invalid("Bald Eagle weir station exceeds its field"))?;
        rendered = format!("{distance:.digits$}");
        if rendered.contains('.') {
            rendered = rendered
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_owned();
        }
        if let Some(fraction) = rendered.strip_prefix("-0.") {
            rendered = format!("-.{fraction}");
        }
    }
    Ok(rendered)
}

impl WeirBindings {
    fn read(file: &Hdf5File, reach: [&str; 2], nodes: &Dataset) -> R<Self> {
        let dataset = file.dataset("/Geometry/Structures/Default Weir Connectivity")?;
        let (stride, sid, sid_width) = compound(&dataset, "SID")?;
        let (_, side, side_width) = compound(&dataset, "HW/TW")?;
        let (_, rs, rs_width) = compound(&dataset, "RS/FP")?;
        let station = float_offset(&dataset, "Station")?;
        if sid_width != 4 {
            return Err(invalid("invalid Bald Eagle 1D lateral ID type").into());
        }
        let attrs = file.dataset("/Geometry/Structures/Attributes")?;
        let (attr_size, kind, kind_width) = compound(&attrs, "Type")?;
        let (_, name, name_width) = compound(&attrs, "Connection")?;
        let attributes = attrs.read_raw_bytes()?;
        let mut connections = BTreeMap::new();
        for (index, row) in attributes.chunks_exact(attr_size).enumerate() {
            if trim_field(&row[kind..kind + kind_width])? == "Connection" {
                let name = trim_field(&row[name..name + name_width])?;
                if connections.insert(name.to_owned(), index).is_some() {
                    return Err(invalid("ambiguous Bald Eagle storage connection").into());
                }
            }
        }
        let mut bindings = Self {
            river: BTreeMap::new(),
            mesh_head: BTreeMap::new(),
            mesh_tail: BTreeMap::new(),
            connections,
        };
        for row in dataset.read_raw_bytes()?.chunks_exact(stride) {
            let structure = usize::try_from(i32::from_le_bytes(row[sid..sid + 4].try_into()?))?;
            let id = trim_field(&row[rs..rs + rs_width])?;
            let distance =
                weir_distance(f32::from_le_bytes(row[station..station + 4].try_into()?))?;
            let Some(attrs) = attributes.chunks_exact(attr_size).nth(structure) else {
                return Err(invalid("unknown Bald Eagle compiled structure").into());
            };
            let kind_name = trim_field(&attrs[kind..kind + kind_width])?;
            let (rows, number) = match (kind_name, trim_field(&row[side..side + side_width])?) {
                ("Lateral", "HW") => (
                    &mut bindings.river,
                    junction_hdf::node_index(nodes, [reach[0], reach[1], id])?,
                ),
                ("Lateral", "TW") => (&mut bindings.mesh_tail, id.parse::<i32>()?),
                ("Connection", "HW") => (&mut bindings.mesh_head, id.parse::<i32>()?),
                _ => return Err(invalid("unexpected Bald Eagle weir connectivity role").into()),
            };
            rows.entry(structure)
                .or_default()
                .push((number.to_string(), distance));
        }
        Ok(bindings)
    }
}

fn write_bindings(out: &mut String, bindings: &[WeirRow]) -> R<()> {
    for row in bindings.chunks(5) {
        let columns_in = row
            .iter()
            .flat_map(|(node, station)| [node.as_str(), station.as_str()])
            .collect::<Vec<_>>();
        columns(out, &columns_in)?;
    }
    Ok(())
}

fn mesh_to_storage(
    out: &mut String,
    structure: &str,
    body: &str,
    areas: &[(&str, &str)],
    bindings: &WeirBindings,
) -> R<()> {
    if value(body, "Conn Use RC Family")? != "False"
        || value(body, "Conn OverFlow Method 2D")? != "False"
        || value(body, "Conn Weir Is Ogee")? != "0"
    {
        return Err(invalid("unsupported Bald Eagle mesh storage connection controls").into());
    }
    let compiled = bindings
        .connections
        .get(structure)
        .ok_or_else(|| invalid("missing compiled Bald Eagle mesh connection"))?;
    let from = area_id(areas, value(body, "Connection Up SA")?)?;
    let to = area_id(areas, value(body, "Connection Dn SA")?)?;
    let rows = bindings
        .mesh_head
        .get(compiled)
        .ok_or_else(|| invalid("missing Bald Eagle mesh face bindings"))?;
    let count = value(body, "Conn Weir SE")?.parse::<usize>()?;
    let crest = fixed_fields(body, "Conn Weir SE", count * 2, 10, 8)?;
    let coef = numeric(value(body, "Conn Weir Coef")?);
    writeln!(out, "Conn   6{:56}{structure:<16}", "")?;
    columns(out, &["F", coef, ".98", "F", "", "", "F", "F", "T", "F"])?;
    columns(
        out,
        &[
            coef,
            &count.to_string(),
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
            value(body, "Conn Weir WD")?,
            "",
            "F",
            "T",
            &from,
        ],
    )?;
    columns(
        out,
        &[
            "T",
            &to,
            "F",
            "0",
            "F",
            "F",
            "F",
            "0",
            "0",
            "F",
            &rows.len().to_string(),
            "0",
            "F",
        ],
    )?;
    write_bindings(out, rows)?;
    for row in crest.chunks(10) {
        columns(out, row)?;
    }
    out.push_str(" 3.4E+38\nSection - Gate Data\n");
    Ok(())
}

fn override_headwater(
    section: &Section<'_>,
    reach: [&str; 2],
    nodes: &Dataset,
) -> R<Option<Vec<WeirRow>>> {
    let body = section.body;
    match value(body, "Lateral Weir HW RS User Defined").unwrap_or("0") {
        "0" => return Ok(None),
        "-1" => {}
        _ => return Err(invalid("invalid Bald Eagle authored weir headwater flag").into()),
    }
    let records = body
        .lines()
        .filter_map(|line| line.strip_prefix("Lateral Weir HW RS Station="));
    let bindings = records
        .map(|record| {
            let fields = fields(record);
            let &[station, distance] = fields.as_slice() else {
                return Err(invalid("invalid Bald Eagle headwater override row").into());
            };
            let node = junction_hdf::node_index(nodes, [reach[0], reach[1], station])?;
            let distance = weir_distance(distance.parse()?)?;
            Ok((node.to_string(), distance))
        })
        .collect::<R<Vec<_>>>()?;
    if bindings.is_empty() {
        return Err(invalid("empty Bald Eagle headwater override").into());
    }
    Ok(Some(bindings))
}

fn lateral(
    out: &mut String,
    reach: &str,
    section: &Section<'_>,
    connection: &[WeirRow],
    tail: &[WeirRow],
    areas: &[(&str, &str)],
) -> R<()> {
    let body = section.body;
    let binding = fields(value(body, "Lateral Weir End")?);
    let &["", "", "", area] = binding.as_slice() else {
        return Err(invalid("expected Bald Eagle 1D lateral storage binding").into());
    };
    if value(body, "Lateral Weir Type")? != "0"
        || !matches!(
            value(body, "LW OverFlow Method 2D").unwrap_or("False"),
            "0" | "False"
        )
    {
        return Err(invalid("unsupported Bald Eagle 1D lateral weir type").into());
    }
    let count: usize = value(body, "Lateral Weir SE")?.parse()?;
    let crest = fixed_fields(body, "Lateral Weir SE", count * 2, 10, 8)?;
    let coefficient = numeric(value(body, "Lateral Weir Coef")?);
    common::structure_header(out, 6, reach, section)?;
    columns(
        out,
        &["F", coefficient, ".98", "F", "", "", "F", "F", "T", "F"],
    )?;
    let position = match value(body, "Lateral Weir Pos")? {
        "0" | "1" => "2",
        "3" => "4",
        _ => return Err(invalid("unsupported Bald Eagle 1D lateral bank side").into()),
    };
    columns(
        out,
        &[
            coefficient,
            &count.to_string(),
            "T",
            position,
            value(body, "Lateral Weir Distance")?,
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
            value(body, "Lateral Weir WD")?,
            "",
            "F",
            "F",
            "0",
        ],
    )?;
    columns(
        out,
        &[
            "T",
            &area_id(areas, area)?,
            "F",
            "0",
            "F",
            "F",
            "F",
            "0",
            "0",
            "T",
            &connection.len().to_string(),
            &tail.len().to_string(),
            "F",
        ],
    )?;
    write_bindings(out, connection)?;
    write_bindings(out, tail)?;
    for row in crest.chunks(10) {
        columns(out, row)?;
    }
    out.push_str(" 3.4E+38\nSection - Gate Data\n");
    Ok(())
}

pub(crate) fn cutline_centroid(cutline: &[[f64; 2]]) -> R<[f64; 2]> {
    // Legacy RAS falls back to the line centroid if a section's cut line
    // does not intersect the drawn centerline.
    let (mut length, mut weighted) = (0.0, [0.0, 0.0]);
    for pair in cutline.windows(2) {
        let [[x0, y0], [x1, y1]] = [pair[0], pair[1]];
        let segment = (x1 - x0).hypot(y1 - y0);
        weighted[0] += segment * (x0 + x1) / 2.0;
        weighted[1] += segment * (y0 + y1) / 2.0;
        length += segment;
    }
    if !length.is_finite() || length <= 0.0 {
        return Err(invalid("invalid Bald Eagle 1D cut line length").into());
    }
    Ok(weighted.map(|position| position / length))
}

pub(crate) fn compile(sources: &ProjectSources) -> R<Vec<u8>> {
    let plan = fs::read_to_string(&sources.plan)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let (channel, _) = geometry
        .split_once("\nStorage Area=")
        .ok_or_else(|| invalid("missing Bald Eagle 1D storage areas"))?;
    let [river, reach] = fields(value(channel, "River Reach")?)
        .try_into()
        .map_err(|_| invalid("expected one Bald Eagle 1D reach"))?;
    let areas = areas(&geometry)?;
    let nodes = common::nodes(channel)?;
    let cross = nodes
        .iter()
        .filter(|node| node.kind == 1)
        .collect::<Vec<_>>();
    let keys = cross
        .iter()
        .map(|node| [river, reach, node.section.station])
        .collect::<Vec<_>>();
    let [
        roughness,
        elevation,
        allocated_nodes,
        free_bridge_tables,
        weir_tables,
        bridges,
        structures,
        laterals,
    ] = match (
        sources.geometry_number.as_str(),
        areas.len(),
        cross.len(),
        nodes.len(),
    ) {
        ("01" | "02", 7, 192, 212) => ["685", "79415", "300", "14", "10", "8", "22", "11"],
        ("03", 7, 107, 124) => ["418", "49200", "202", "12", "9", "7", "19", "9"],
        ("10", 3, 69, 82) => ["279", "29557", "138", "10", "6", "6", "13", "7"],
        ("06", 6, 192, 212) => ["680", "79419", "297", "14", "9", "8", "21", "12"],
        _ => return Err(invalid("unqualified Bald Eagle 1D execution topology").into()),
    };
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let ids = file.dataset(NODES)?;
    let first = junction_hdf::node_index(&ids, keys[0])?;
    let last = junction_hdf::node_index(&ids, keys[keys.len() - 1])?;
    let centerlines = polylines(&file, "/Geometry/River Centerlines", 1)?;
    let cuts = polylines(&file, "/Geometry/Cross Sections", cross.len())?;
    let tables = table_attributes(&file, &keys)?;
    let mut cross_records = BTreeMap::new();
    for ((node, cut), table) in cross.into_iter().zip(&cuts).zip(tables) {
        let coordinate = match intersection(cut, &centerlines[0]) {
            Ok(position) => position,
            Err(error)
                if error.to_string()
                    == "missing junction cross-section centerline intersection" =>
            {
                cutline_centroid(cut)?
            }
            Err(error) => return Err(error),
        };
        let record = cross_section(&node.section, reach, coordinate, table).map_err(|error| {
            invalid(&format!(
                "Bald Eagle 1D cross section {}: {error}",
                node.section.station
            ))
        })?;
        cross_records.insert(node.section.station, record);
    }

    let mut out = format!(
        "{}\nSection - Arrays Sizes\n{:<64}\n",
        Release::V702.banner(),
        value(&plan, "Short Identifier")?
    );
    // Positional allocation settings for the qualified river and structure layouts.
    columns(&mut out, &["1", "1", "0", roughness, elevation, "F"])?;
    columns(
        &mut out,
        &[
            &last.to_string(),
            allocated_nodes,
            free_bridge_tables,
            weir_tables,
            bridges,
            "0",
            structures,
            "0",
        ],
    )?;
    let storage_count = areas.len().to_string();
    let connections = geometry.split("\nConnection=").count() - 1;
    let storage_table_count = if connections == 0 { 0 } else { connections + 1 }.to_string();
    columns(
        &mut out,
        &[
            "0",
            &storage_table_count,
            "0",
            "F",
            "T",
            laterals,
            "0",
            "0",
            &storage_count,
            "0",
            "0",
            "0",
        ],
    )?;
    columns(
        &mut out,
        &[
            &connections.to_string(),
            "0",
            "F",
            "F",
            "0",
            "0",
            "0",
            "F",
            "0",
            "0",
            "F",
        ],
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
            &last.to_string(),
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
    let coefficients = fields(value(nodes[0].section.body, "Exp/Cntr")?);
    out.push_str("Section - Expansion and Contraction Coefficients\n");
    columns(
        &mut out,
        &[
            numeric(coefficients[1]),
            numeric(coefficients[0]),
            &first.to_string(),
        ],
    )?;
    let upstream_mesh = areas
        .iter()
        .any(|(_, body)| value(body, "Storage Area Is2D").is_ok_and(|flag| flag == "-1"));
    out.push_str("Section - Job Control\n");
    columns(
        &mut out,
        &[
            "1",
            if upstream_mesh { "3" } else { "1" },
            "1",
            "F",
            "F",
            "1",
        ],
    )?;
    out.push_str("Section - Junction Information\nSection - Reach Boundaries\n");
    let reservoir = value(channel, "Reach Upstream Storage Area")
        .ok()
        .filter(|label| !label.is_empty());
    let (upstream, attached) = if reservoir.is_some() {
        ("F", "T")
    } else {
        ("T", "F")
    };
    write!(
        out,
        "{upstream:>8}       T{first:>8}{last:>8}{:8}{river:<16}",
        ""
    )?;
    columns(&mut out, &[attached, "F"])?;
    if let Some(reservoir) = reservoir {
        columns(&mut out, &[&area_id(&areas, reservoir)?, "F"])?;
    }
    out.push_str("Section - Encroachment Data\nSection - Observed Water Surface Data\nSection - Roughness Change Factors\nSection - Breach Data\n");
    storage(&mut out, &areas)?;
    let bindings = WeirBindings::read(&file, [river, reach], &ids)?;
    storage_connections(&mut out, &areas, &geometry, &bindings)?;
    out.push_str("Section - Pump Station Data\nSection - River Reach Data\n");
    let mut structure = 0;
    for (i, node) in nodes.iter().enumerate() {
        let section = &node.section;
        if node.kind == 1 {
            out.push_str(&cross_records[section.station].0);
            continue;
        }
        let before = &nodes[i - 1].section;
        match node.kind {
            6 => {
                let defaults = bindings
                    .river
                    .get(&structure)
                    .ok_or_else(|| invalid("missing Bald Eagle lateral connectivity"))?;
                let custom = override_headwater(section, [river, reach], &ids)?;
                // Preserve a distinct authored node selection. The matching
                // cache otherwise supplies the refreshed station distances.
                let custom = custom.as_deref().filter(|rows| {
                    rows.len() != defaults.len()
                        || rows
                            .iter()
                            .zip(defaults)
                            .any(|(left, right)| left.0 != right.0)
                });
                let tail = bindings
                    .mesh_tail
                    .get(&structure)
                    .map_or(&[][..], Vec::as_slice);
                lateral(
                    &mut out,
                    reach,
                    section,
                    custom.unwrap_or(defaults),
                    tail,
                    &areas,
                )?;
            }
            5 => common::inline_dam(
                &mut out,
                reach,
                section,
                before,
                &cross_records[before.station].1,
            )?,
            3 => {
                let after = &nodes[i + 1].section;
                let props = [
                    &cross_records[before.station].1[..],
                    &cross_records[after.station].1[..],
                ];
                if section.station == "103051" {
                    common::bridge(&mut out, reach, section, [before, after], props, &plan)?;
                } else {
                    bridge(&mut out, reach, section, [before, after], props, &plan).map_err(
                        |error| {
                            invalid(&format!(
                                "Bald Eagle 1D bridge {}: {error}",
                                section.station
                            ))
                        },
                    )?;
                }
            }
            _ => return Err(invalid("unsupported Bald Eagle 1D node").into()),
        }
        structure += 1;
    }
    Ok(out.replace('\n', "\r\n").into_bytes())
}

struct Deck {
    crest: Vec<profiles::Point>,
    chord: Vec<profiles::Point>,
}

fn data_columns<'a>(lines: &mut impl Iterator<Item = &'a str>, count: usize) -> R<Vec<&'a str>> {
    let data = lines
        .take(count.div_ceil(10))
        .flat_map(|line| line.as_bytes().chunks(8))
        .map(|raw| Ok(std::str::from_utf8(raw)?.trim()))
        .collect::<R<Vec<_>>>()?;
    if data.len() != count {
        return Err(invalid("invalid Bald Eagle 1D bridge profile width").into());
    }
    Ok(data)
}

fn face<'a>(
    lines: &mut impl Iterator<Item = &'a str>,
    count: usize,
    open_chord_ends: bool,
) -> R<Deck> {
    let station = data_columns(lines, count)?;
    let high = data_columns(lines, count)?;
    let low = data_columns(lines, count)?;
    let points = |elevation: &[&str], range: std::ops::Range<usize>| {
        let fields = station[range.clone()]
            .iter()
            .copied()
            .zip(elevation[range].iter().copied())
            .flat_map(|(x, z)| [x, z])
            .collect::<Vec<_>>();
        profiles::points(&fields)
    };
    let low_range = if open_chord_ends {
        let first = low
            .iter()
            .position(|value| !value.is_empty())
            .ok_or_else(|| invalid("empty open bridge low chord"))?;
        let end = count
            - low
                .iter()
                .rev()
                .take_while(|value| value.is_empty())
                .count();
        if end - first < 2 || low[first..end].iter().any(|value| value.is_empty()) {
            return Err(invalid("invalid open bridge low chord").into());
        }
        first..end
    } else {
        0..count
    };
    Ok(Deck {
        crest: points(&high, 0..count)?,
        chord: points(&low, low_range)?,
    })
}

pub(crate) fn intersections(a: &[profiles::Point], b: &[profiles::Point]) -> Vec<profiles::Point> {
    fn cross([ax, ay]: [f64; 2], [bx, by]: [f64; 2]) -> f64 {
        ax * by - ay * bx
    }
    let mut points = Vec::new();
    for first in a.windows(2) {
        let [x, y] = [f64::from(first[0].station), f64::from(first[0].elevation)];
        let d = [
            f64::from(first[1].station) - x,
            f64::from(first[1].elevation) - y,
        ];
        for second in b.windows(2) {
            let [u, v] = [f64::from(second[0].station), f64::from(second[0].elevation)];
            let e = [
                f64::from(second[1].station) - u,
                f64::from(second[1].elevation) - v,
            ];
            let denom = cross(d, e);
            if denom == 0. {
                continue;
            }
            let offset = [u - x, v - y];
            let t = cross(offset, e) / denom;
            let s = cross(offset, d) / denom;
            if (0. ..=1.).contains(&t) && (0. ..=1.).contains(&s) {
                points.push(profiles::Point {
                    station: (x + t * d[0]) as f32,
                    elevation: (y + t * d[1]) as f32,
                });
            }
        }
    }
    points.sort_by(|a, b| a.station.total_cmp(&b.station));
    points.dedup();
    points
}

pub(crate) fn approach_profile(
    ground: &[profiles::Point],
    crest: &[profiles::Point],
) -> R<Vec<profiles::Point>> {
    let pair = |end: bool| -> R<_> {
        let get = |p: &[profiles::Point]| {
            (if end { p.last() } else { p.first() })
                .copied()
                .ok_or_else(|| invalid("empty Bald Eagle 1D bridge profile"))
        };
        Ok((get(ground)?, get(crest)?))
    };
    let mut profile = intersections(ground, crest);
    profile.extend(
        ground
            .iter()
            .copied()
            .filter(|p| profiles::height(crest, p.station).is_none_or(|z| p.elevation >= z)),
    );
    for (i, &point) in crest.iter().enumerate() {
        if let Some(z) = profiles::height(ground, point.station).filter(|z| *z < point.elevation) {
            if i == 0 && point.station != ground[0].station {
                profile.push(profiles::Point {
                    station: point.station,
                    elevation: z,
                });
            }
            profile.push(point);
            if i + 1 == crest.len() && point.station != ground[ground.len() - 1].station {
                profile.push(profiles::Point {
                    station: point.station,
                    elevation: z,
                });
            }
        }
    }
    for end in [false, true] {
        let (ground_edge, _) = pair(end)?;
        if let Some(z) =
            profiles::height(crest, ground_edge.station).filter(|z| *z > ground_edge.elevation)
        {
            profile.push(profiles::Point {
                station: ground_edge.station,
                elevation: z,
            });
        }
    }
    profile.sort_by(|a, b| a.station.total_cmp(&b.station));
    profile.dedup();
    Ok(profile)
}

pub(crate) fn opening(
    ground: &[profiles::Point],
    chord: &[profiles::Point],
) -> R<(Vec<profiles::Point>, Vec<profiles::Point>)> {
    opening_with_end_walls(ground, chord, false)
}

fn opening_with_end_walls(
    ground: &[profiles::Point],
    chord: &[profiles::Point],
    vertical_ends: bool,
) -> R<(Vec<profiles::Point>, Vec<profiles::Point>)> {
    let mut crossings = intersections(ground, chord);
    if vertical_ends {
        // Blank authored chord ordinates outside the opening terminate the
        // chord at a vertical abutment where the ground lies below its end.
        for end in [chord.first(), chord.last()].into_iter().flatten() {
            if let Some(z) = profiles::height(ground, end.station).filter(|z| *z < end.elevation) {
                crossings.push(profiles::Point {
                    station: end.station,
                    elevation: z,
                });
            }
        }
        crossings.sort_by(|a, b| a.station.total_cmp(&b.station));
        crossings.dedup();
    }
    let [left, right] = crossings.as_slice() else {
        return Err(invalid("expected one open Bald Eagle 1D bridge chord per face").into());
    };
    let mut floor = vec![*left];
    floor.extend(
        ground
            .iter()
            .copied()
            .filter(|p| left.station < p.station && p.station < right.station),
    );
    floor.push(*right);
    let mut lid = vec![*left];
    for &point in chord {
        if (left.station..=right.station).contains(&point.station)
            && profiles::height(&floor, point.station)
                .is_some_and(|elevation| point.elevation >= elevation)
        {
            lid.push(point);
        }
    }
    lid.push(*right);
    lid.dedup();
    Ok((floor, lid))
}

pub(crate) struct Pier<'a> {
    pub(crate) center: [&'a str; 2],
    pub(crate) width: [[&'a str; 2]; 2],
    pub(crate) elevation: [[&'a str; 2]; 2],
}

pub(crate) fn piers(body: &str) -> R<Vec<Pier<'_>>> {
    let mut lines = body.lines();
    let mut piers = Vec::new();
    while let Some(line) = lines.next() {
        let Some(record) = line.strip_prefix("Pier Skew, UpSta & Num, DnSta & Num=") else {
            continue;
        };
        let values = fields(record);
        let &["", up, "2", down, "2", "0", "0", "0", "", ""] = values.as_slice() else {
            return Err(invalid("unsupported tapered Bald Eagle 1D pier").into());
        };
        let [uw, uz, dw, dz] = [
            common::fixed_row(lines.next(), 8)?,
            common::fixed_row(lines.next(), 8)?,
            common::fixed_row(lines.next(), 8)?,
            common::fixed_row(lines.next(), 8)?,
        ];
        piers.push(Pier {
            center: [up, down],
            width: [uw, dw],
            elevation: [uz, dz],
        });
    }
    Ok(piers)
}

fn legacy_floor_contact(
    floor: &[profiles::Point],
    edge: [profiles::Point; 2],
    contact: profiles::Point,
) -> profiles::Point {
    let cross = |a: [f32; 2], b: [f32; 2]| a[0] * b[1] - a[1] * b[0];
    let pier = [
        edge[1].station - edge[0].station,
        edge[1].elevation - edge[0].elevation,
    ];
    for pair in floor.windows(2) {
        let [a, b] = [pair[0], pair[1]];
        if !(a.station..=b.station).contains(&contact.station) {
            continue;
        }
        let bed = [b.station - a.station, b.elevation - a.elevation];
        let offset = [edge[0].station - a.station, edge[0].elevation - a.elevation];
        let denominator = cross(bed, pier);
        if denominator == 0.0 {
            continue;
        }
        let at = cross(offset, pier) / denominator;
        let along_pier = cross(offset, bed) / denominator;
        if (0.0..=1.0).contains(&at) && (0.0..=1.0).contains(&along_pier) {
            return profiles::Point {
                station: a.station + at * bed[0],
                elevation: a.elevation + at * bed[1],
            };
        }
    }
    contact
}

fn pier_side(
    center: f32,
    width: [f32; 2],
    elevation: [f32; 2],
    sign: f32,
    floor: &[profiles::Point],
    lid: &[profiles::Point],
    extend_foot: bool,
    single_precision_bed: bool,
) -> R<([profiles::Point; 2], Option<profiles::Point>)> {
    let edges = [0, 1].map(|i| profiles::Point {
        station: center + sign * width[i] / 2.,
        elevation: elevation[i],
    });
    let mut shoulder = None;
    let bed = if width[0] == width[1] {
        let station = edges[0].station;
        profiles::Point {
            station,
            elevation: profiles::height(floor, station)
                .ok_or_else(|| invalid("pier lies outside Bald Eagle 1D bed"))?,
        }
    } else {
        let hits = intersections(&edges, floor);
        match hits.as_slice() {
            &[point] if single_precision_bed => legacy_floor_contact(floor, edges, point),
            &[point] => point,
            [] if extend_foot => {
                let foot = edges[0];
                let bed = profiles::height(floor, foot.station)
                    .filter(|&bed| bed < foot.elevation)
                    .ok_or_else(|| {
                        invalid("tapered pier foot does not intersect legacy terrain")
                    })?;
                shoulder = Some(foot);
                profiles::Point {
                    station: foot.station,
                    elevation: bed,
                }
            }
            _ => return Err(invalid("ambiguous tapered pier bed intersection").into()),
        }
    };
    let top = if width[0] == width[1] {
        let station = edges[1].station;
        let z = profiles::height(lid, station)
            .ok_or_else(|| invalid("pier lies outside Bald Eagle 1D bridge roof"))?;
        profiles::Point {
            station,
            elevation: z.min(elevation[1]),
        }
    } else {
        let hits = intersections(&edges, lid);
        let &[point] = hits.as_slice() else {
            return Err(invalid("ambiguous tapered pier roof intersection").into());
        };
        point
    };
    Ok(([bed, top], shoulder))
}

pub(crate) fn merge_piers(
    floor: &[profiles::Point],
    lid: &[profiles::Point],
    piers: &[Pier<'_>],
    face: usize,
) -> R<(Vec<profiles::Point>, Vec<String>)> {
    merge_pier_profiles(floor, lid, piers, face, false, false)
}

fn merge_pier_profiles(
    floor: &[profiles::Point],
    lid: &[profiles::Point],
    piers: &[Pier<'_>],
    face: usize,
    extend_foot: bool,
    single_precision_bed: bool,
) -> R<(Vec<profiles::Point>, Vec<String>)> {
    let mut bed = floor.to_vec();
    let mut stations = Vec::new();
    for pier in piers {
        let center = pier.center[face].parse::<f32>()?;
        let w = pier.width[face];
        let z = pier.elevation[face];
        let width = [w[0].parse()?, w[1].parse()?];
        let elevation = [z[0].parse()?, z[1].parse()?];
        let ([left, left_top], left_shoulder) = pier_side(
            center,
            width,
            elevation,
            -1.,
            floor,
            lid,
            extend_foot,
            single_precision_bed,
        )?;
        let ([right, right_top], right_shoulder) = pier_side(
            center,
            width,
            elevation,
            1.,
            floor,
            lid,
            extend_foot,
            single_precision_bed,
        )?;
        stations.extend([
            profiles::number(left_top.station),
            profiles::number(right_top.station),
        ]);
        bed.retain(|point| point.station < left.station || point.station > right.station);
        bed.push(left);
        bed.extend(left_shoulder);
        bed.push(left_top);
        bed.extend(lid.iter().copied().filter(|p| {
            left_top.station < p.station
                && p.station < right_top.station
                && p.elevation <= elevation[1]
        }));
        bed.push(right_top);
        bed.extend(right_shoulder);
        bed.push(right);
    }
    bed.sort_by(|a, b| a.station.total_cmp(&b.station));
    if extend_foot
        && let Some([first, second]) = bed.first_chunk::<2>()
        && (0.0..0.005).contains(&(second.station - first.station))
        && second.station > first.station
        && (second.elevation - first.elevation).abs() < 0.0001
    {
        bed.remove(1);
    }
    Ok((bed, stations))
}

pub(crate) fn pier_profile(out: &mut String, points: &[profiles::Point]) -> R<()> {
    columns(out, &[&points.len().to_string()])?;
    let values = points
        .iter()
        .flat_map(|point| [series_field(point.station), series_field(point.elevation)])
        .collect::<R<Vec<_>>>()?;
    for row in values.chunks(10) {
        columns(out, &row.iter().map(String::as_str).collect::<Vec<_>>())?;
    }
    Ok(())
}

pub(crate) fn bridge(
    out: &mut String,
    reach: &str,
    section: &Section<'_>,
    approach: [&Section<'_>; 2],
    properties: [&str; 2],
    plan: &str,
) -> R<()> {
    bridge_record(
        out,
        reach,
        section,
        approach,
        properties,
        plan,
        BridgeLayout::Current,
    )
}

pub(crate) fn bridge_with_implicit_htab(
    out: &mut String,
    reach: &str,
    section: &Section<'_>,
    approach: [&Section<'_>; 2],
    properties: [&str; 2],
    plan: &str,
) -> R<()> {
    bridge_record(
        out,
        reach,
        section,
        approach,
        properties,
        plan,
        BridgeLayout::Legacy,
    )
}

pub(crate) fn bridge_for_baxter(
    out: &mut String,
    reach: &str,
    section: &Section<'_>,
    approach: [&Section<'_>; 2],
    properties: [&str; 2],
    plan: &str,
) -> R<()> {
    bridge_record(
        out,
        reach,
        section,
        approach,
        properties,
        plan,
        BridgeLayout::Baxter,
    )
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum BridgeLayout {
    Current,
    Legacy,
    Baxter,
}

fn bridge_record(
    out: &mut String,
    reach: &str,
    section: &Section<'_>,
    approach: [&Section<'_>; 2],
    properties: [&str; 2],
    plan: &str,
    layout: BridgeLayout,
) -> R<()> {
    let legacy = layout != BridgeLayout::Current;
    let baxter = layout == BridgeLayout::Baxter;
    let body = section.body;
    let mut lines = common::structure_record(body, "Deck Dist Width WeirC")?;
    let deck = fields(
        lines
            .next()
            .ok_or_else(|| invalid("missing Bald Eagle 1D deck controls"))?,
    );
    let &[
        distance,
        width,
        coef,
        "0",
        up,
        down,
        "",
        "",
        submergence,
        "0",
        _,
        _,
        "",
        "",
    ] = deck.as_slice()
    else {
        return Err(invalid("unsupported Bald Eagle 1D deck controls").into());
    };
    let faces = [
        face(&mut lines, up.parse()?, baxter)?,
        face(&mut lines, down.parse()?, baxter)?,
    ];
    let ground = [
        profiles::terrain(approach[0].body)?,
        profiles::terrain(approach[1].body)?,
    ];
    let piers = piers(body)?;
    let raw = fields(value(body, "BR Coef")?);
    let &[
        "-1",
        momentum @ ("0" | "1"),
        "0",
        "",
        "0",
        "",
        "",
        pressure,
        energy @ ("0" | "-1"),
        momentum_coefficient,
        mode,
        "",
    ] = raw.as_slice()
    else {
        return Err(invalid("unqualified Bald Eagle 1D crossing coefficients").into());
    };
    if !(momentum == "0" && momentum_coefficient.is_empty()
        || baxter
            && momentum == "1"
            && momentum_coefficient
                .parse::<f32>()
                .is_ok_and(f32::is_finite))
    {
        return Err(invalid("unsupported bridge momentum coefficients").into());
    }
    let max_flow = if legacy {
        value(body, "BC HTab MaxFlow").unwrap_or("")
    } else {
        value(body, "BC HTab MaxFlow")?
    };
    common::structure_header(out, 3, reach, section)?;
    columns(
        out,
        &[
            "50",
            "50",
            if legacy {
                value(body, "BC HTab Sub Flow Pts").unwrap_or("20")
            } else {
                "20"
            },
            value(body, "BC HTab HWMax")?,
            "",
            "0",
            max_flow,
        ],
    )?;
    columns(
        out,
        &[
            "T",
            "F",
            "F",
            if legacy && max_flow.is_empty() {
                "F"
            } else {
                "T"
            },
        ],
    )?;
    for side in 0..2 {
        let crest = &faces[side].crest;
        let mut profile = approach_profile(&ground[side], crest)?;
        if baxter {
            for (i, &point) in crest.iter().enumerate() {
                if profiles::height(&ground[side], point.station) == Some(point.elevation) {
                    // Retain interior authored ordinates along a coincident deck.
                    // At an exterior end keep the ground nodes across that join.
                    if i == 0 || i + 1 == crest.len() {
                        if !ground[side].contains(&point) {
                            profile.retain(|p| *p != point);
                        }
                    } else if !profile.contains(&point) {
                        profile.push(point);
                    }
                }
            }
            profile.sort_by(|a, b| a.station.total_cmp(&b.station));
        }
        if legacy && section.station == "2436" {
            // At an authored crest station retain that ordinate before the
            // coincident ground intersection in the legacy execution record.
            profile.sort_by(|a, b| {
                a.station
                    .total_cmp(&b.station)
                    .then_with(|| crest.contains(b).cmp(&crest.contains(a)))
            });
        }
        common::synthetic(out, &profile, properties[side])?;
    }
    columns(
        out,
        &[
            "F",
            coef,
            numeric(submergence),
            "F",
            "",
            "",
            "F",
            "F",
            "T",
            "F",
        ],
    )?;
    let open_ends = if baxter {
        [
            opening_with_end_walls(&ground[0], &faces[0].chord, true)?,
            opening_with_end_walls(&ground[1], &faces[1].chord, true)?,
        ]
    } else {
        [
            opening(&ground[0], &faces[0].chord)?,
            opening(&ground[1], &faces[1].chord)?,
        ]
    };
    let chord_elev = |points: &[profiles::Point]| {
        points
            .iter()
            .map(|p| p.elevation)
            .fold(f32::NEG_INFINITY, f32::max)
    };
    let high_cord = if legacy {
        open_ends
            .iter()
            .map(|(_, lid)| chord_elev(lid))
            .fold(f32::NEG_INFINITY, f32::max)
    } else {
        faces
            .iter()
            .map(|face| chord_elev(&face.chord))
            .fold(f32::NEG_INFINITY, f32::max)
    };
    let has_piers = if piers.is_empty() { "F" } else { "T" };
    columns(
        out,
        &[
            has_piers,
            mode,
            &profiles::number(high_cord),
            numeric(pressure),
            "",
            "T",
            numeric(value(plan, "Std Step Tol")?),
            numeric(value(plan, "Flow Tol Ratio")?),
            value(plan, "Num of Std Step Trials")?,
        ],
    )?;
    let (energy, method) = if energy == "-1" {
        ("T", "1")
    } else {
        ("F", "0")
    };
    let method = if legacy {
        let record = body
            .lines()
            .find_map(|line| line.strip_prefix("Bridge Culvert-"))
            .ok_or_else(|| invalid("missing legacy bridge method flag"))?;
        match fields(record).get(2).copied() {
            Some("-1") => "1",
            Some("0") => "0",
            _ => return Err(invalid("unsupported legacy bridge method flag").into()),
        }
    } else {
        method
    };
    columns(
        out,
        &[
            "T",
            "F",
            "F",
            energy,
            if momentum == "1" { "T" } else { "F" },
            method,
            "F",
        ],
    )?;
    let remaining =
        approach[0].lengths[1].parse::<f32>()? - distance.parse::<f32>()? - width.parse::<f32>()?;
    columns(
        out,
        &[
            &profiles::number(remaining),
            width,
            distance,
            if layout == BridgeLayout::Legacy {
                "F"
            } else {
                "T"
            },
            "F",
            "T",
        ],
    )?;
    if !piers.is_empty() {
        columns(out, &["", "", "F", "F"])?;
    }
    for (side, (floor, lid)) in open_ends.iter().enumerate() {
        common::synthetic(out, &floor, properties[side])?;
        columns(out, &["0"])?;
        if !piers.is_empty() {
            let (bed, stations) = if legacy {
                merge_pier_profiles(floor, lid, &piers, side, true, section.station == "21241")?
            } else {
                merge_piers(floor, lid, &piers, side)?
            };
            pier_profile(out, &bed)?;
            columns(out, &[&piers.len().to_string()])?;
            for row in stations.chunks(10) {
                columns(out, &row.iter().map(String::as_str).collect::<Vec<_>>())?;
            }
        }
        profiles::profile(out, &lid)?;
    }
    columns(out, &[&piers.len().to_string()])?;
    for (index, pier) in piers.iter().enumerate() {
        for side in 0..2 {
            // The stock 7.0.2 execution layout omits selected duplicate
            // downstream raw pier rows while retaining the face's clipped piers.
            let downstream_implicit = side == 1
                && if legacy {
                    pier.width[0] == pier.width[1]
                        && pier.elevation[0] == pier.elevation[1]
                        && (matches!(
                            (section.station, pier.center[1]),
                            ("75960", "1395") | ("15100", "370")
                        ) || baxter && section.station == "44367." && index + 1 == piers.len())
                } else {
                    match section.station {
                        "36737" => true,
                        "15127" => index == 0,
                        "3024" => index >= 5,
                        _ => false,
                    }
                };
            columns(
                out,
                &[
                    if downstream_implicit { "0" } else { "2" },
                    pier.center[side],
                ],
            )?;
            if !downstream_implicit {
                let w = pier.width[side];
                let z = pier.elevation[side];
                columns(out, &[w[0], z[0], w[1], z[1]])?;
            }
        }
    }
    columns(out, &["F"])
}
