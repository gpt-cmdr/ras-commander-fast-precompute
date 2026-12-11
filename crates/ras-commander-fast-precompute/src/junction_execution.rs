//! Execution records for the pinned JunctionHydraulics split-flow profiles.
//!
//! The caller qualifies the source revision. This writer uses the authored
//! geometry and its stock cache, including the default cross-section cutlines
//! and hydraulic table settings that the legacy geometry text omits.

use crate::{
    R,
    geometry_source::{compound, trim_field},
    invalid,
    source::ProjectSources,
    value,
};
use hdf5_reader::{ByteOrder, Dataset, Datatype, Hdf5File};
use std::{fmt::Write, fs, ops::Range};

const XS: &str = "/Geometry/Cross Sections";
const CENTERLINES: &str = "/Geometry/River Centerlines";
const REACH_RECORD: &str = "\nRiver Reach=";
const NODE_RECORD: &str = "\nType RM Length L Ch R =";

type ReachId<'a> = [&'a str; 2];

struct CrossSection<'a> {
    station: &'a str,
    lengths: [&'a str; 3],
    body: &'a str,
}

struct Reach<'a> {
    id: ReachId<'a>,
    nodes: Range<usize>,
}

struct Junction<'a> {
    upstream: Vec<usize>,
    downstream: Vec<usize>,
    lengths: Vec<&'a str>,
    unsteady_energy: &'static str,
}

fn fields<const N: usize>(record: &str) -> R<[&str; N]> {
    record
        .split(',')
        .map(str::trim)
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| invalid(&format!("unexpected junction execution record: {record}")).into())
}

fn numeric(text: &str) -> &str {
    if text.starts_with("0.") {
        &text[1..]
    } else {
        text
    }
}

fn decimal(number: f64, places: usize) -> String {
    let text = format!("{number:.places$}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn columns(out: &mut String, fields: &[&str]) -> R<()> {
    for field in fields {
        if field.len() > 8 || !field.is_ascii() {
            return Err(invalid("invalid junction execution field width").into());
        }
        write!(out, "{field:>8}")?;
    }
    out.push('\n');
    Ok(())
}

fn reach_nodes(geometry: &str) -> R<(Vec<Reach<'_>>, Vec<CrossSection<'_>>)> {
    let mut reaches = Vec::new();
    let mut nodes = Vec::new();
    for block in geometry.split(REACH_RECORD).skip(1) {
        let id = fields(block.lines().next().unwrap_or_default())?;
        let start = nodes.len();
        for block in block.split(NODE_RECORD).skip(1) {
            let (header, body) = block
                .split_once('\n')
                .ok_or_else(|| invalid("missing junction cross-section body"))?;
            let ["1", station, left, channel, right] = fields(header)? else {
                return Err(invalid("expected a Type 1 junction cross section").into());
            };
            if station.is_empty() || station.len() > 8 {
                return Err(invalid("invalid junction cross-section river station").into());
            }
            nodes.push(CrossSection {
                station,
                lengths: [left, channel, right],
                body,
            });
        }
        if nodes.len() == start || reaches.iter().any(|reach: &Reach<'_>| reach.id == id) {
            return Err(invalid("empty or duplicate junction reach").into());
        }
        reaches.push(Reach {
            id,
            nodes: start..nodes.len(),
        });
    }
    Ok((reaches, nodes))
}

fn junction<'a>(geometry: &'a str, reaches: &[Reach<'_>]) -> R<Junction<'a>> {
    let names = geometry
        .lines()
        .filter(|line| line.starts_with("Junct Name="));
    if names.count() != 1 {
        return Err(invalid("expected one junction").into());
    }
    let [_, "0", "0", "-1", energy] = fields(value(geometry, "Junct Desc")?)? else {
        return Err(invalid("unsupported junction description and flags").into());
    };
    let unsteady_energy = match energy {
        "-1" => "T",
        "0" => "F",
        _ => return Err(invalid("invalid junction unsteady energy flag").into()),
    };
    let connected = |prefix| -> R<Vec<_>> {
        geometry
            .lines()
            .filter_map(|line| line.strip_prefix(prefix))
            .map(|record| {
                let id = fields(record)?;
                reaches
                    .iter()
                    .position(|reach| reach.id == id)
                    .ok_or_else(|| invalid("junction reach reference did not resolve").into())
            })
            .collect()
    };
    let upstream = connected("Up River,Reach=")?;
    let downstream = connected("Dn River,Reach=")?;
    let lengths = geometry
        .lines()
        .filter_map(|line| line.strip_prefix("Junc L&A="))
        .map(|record| {
            let [length, ""] = fields(record)? else {
                return Err(invalid("unsupported junction length and angle record").into());
            };
            Ok(length)
        })
        .collect::<R<Vec<_>>>()?;
    if upstream.len() != 1
        || downstream.len() < 2
        || lengths.len() != downstream.len()
        || reaches.iter().enumerate().any(|(index, reach)| {
            reach
                .id
                .iter()
                .any(|field| field.is_empty() || field.len() > 16)
                || upstream
                    .iter()
                    .chain(&downstream)
                    .filter(|&&id| id == index)
                    .count()
                    != 1
        })
    {
        return Err(invalid("unsupported junction split topology").into());
    }
    Ok(Junction {
        upstream,
        downstream,
        lengths,
        unsteady_energy,
    })
}

fn counted_fields<'a>(body: &'a str, label: &str, count: usize, per_row: usize) -> R<Vec<&'a str>> {
    let mut lines = body.lines();
    if !lines.any(|line| line.starts_with(label)) {
        return Err(invalid(&format!("missing junction cross-section record {label}")).into());
    }
    let mut parsed = Vec::with_capacity(count);
    for (row, line) in lines.take(count.div_ceil(per_row)).enumerate() {
        let columns = (count - row * per_row).min(per_row);
        if !line.is_ascii() || line.len() != columns * 8 {
            return Err(invalid(&format!("invalid fixed-width record {label}")).into());
        }
        parsed.extend((0..columns).map(|column| line[column * 8..(column + 1) * 8].trim()));
    }
    if parsed.len() != count {
        return Err(invalid(&format!("incomplete junction cross-section record {label}")).into());
    }
    Ok(parsed)
}

pub(crate) fn float_offset(dataset: &Dataset, name: &str) -> R<usize> {
    let Datatype::Compound { fields, .. } = dataset.dtype() else {
        return Err(invalid("invalid cross-section attribute type").into());
    };
    let field = fields
        .iter()
        .find(|field| field.name == name)
        .ok_or_else(|| invalid("missing cross-section hydraulic table attribute"))?;
    let offset = field.byte_offset as usize;
    let size = dataset.raw_element_size()?;
    if !matches!(
        field.datatype,
        Datatype::FloatingPoint {
            size: 4,
            byte_order: ByteOrder::LittleEndian
        }
    ) || offset.checked_add(4).is_none_or(|end| end > size)
    {
        return Err(invalid("invalid cross-section hydraulic table attribute").into());
    }
    Ok(offset)
}

pub(crate) fn table_attributes(file: &Hdf5File, keys: &[[&str; 3]]) -> R<Vec<(f32, f32, i32)>> {
    let dataset = file.dataset(&format!("{XS}/Attributes"))?;
    let (size, river, river_width) = compound(&dataset, "River")?;
    let (_, reach, reach_width) = compound(&dataset, "Reach")?;
    let (_, station, station_width) = compound(&dataset, "RS")?;
    let (_, count, count_width) = compound(&dataset, "HP Count")?;
    let start = float_offset(&dataset, "HP Start Elev")?;
    let increment = float_offset(&dataset, "HP Vert Incr")?;
    let raw = dataset.read_raw_bytes()?;
    if count_width != 4 || dataset.shape() != [keys.len() as u64] || raw.len() != size * keys.len()
    {
        return Err(invalid("invalid junction cross-section attribute layout").into());
    }
    raw.chunks_exact(size)
        .zip(keys)
        .map(|(row, &key)| {
            if [
                trim_field(&row[river..river + river_width])?,
                trim_field(&row[reach..reach + reach_width])?,
                trim_field(&row[station..station + station_width])?,
            ] != key
            {
                return Err(
                    invalid("stock cache cross section differs from authored order").into(),
                );
            }
            let start = f32::from_le_bytes(row[start..start + 4].try_into()?);
            let increment = f32::from_le_bytes(row[increment..increment + 4].try_into()?);
            let count = i32::from_le_bytes(row[count..count + 4].try_into()?);
            if !start.is_finite() || !increment.is_finite() || increment <= 0.0 || count <= 0 {
                return Err(invalid("invalid junction hydraulic table settings").into());
            }
            Ok((start, increment, count))
        })
        .collect()
}

pub(crate) fn polylines(file: &Hdf5File, group: &str, count: usize) -> R<Vec<Vec<[f64; 2]>>> {
    let info = file
        .dataset(&format!("{group}/Polyline Info"))?
        .read_array::<i32>()?;
    let points = file
        .dataset(&format!("{group}/Polyline Points"))?
        .read_array::<f64>()?;
    if info.shape() != [count, 4] || !matches!(points.shape(), [_, 2]) {
        return Err(invalid("invalid junction polyline layout").into());
    }
    (0..count)
        .map(|row| {
            let start = usize::try_from(info[[row, 0]])?;
            let length = usize::try_from(info[[row, 1]])?;
            let end = start
                .checked_add(length)
                .filter(|&end| end <= points.shape()[0])
                .ok_or_else(|| invalid("invalid junction polyline extent"))?;
            if info[[row, 3]] != 1 || length < 2 {
                return Err(invalid("expected a single junction polyline part").into());
            }
            Ok((start..end)
                .map(|i| [points[[i, 0]], points[[i, 1]]])
                .collect())
        })
        .collect()
}

fn verify_centerline_order(file: &Hdf5File, reaches: &[Reach<'_>]) -> R<()> {
    let dataset = file.dataset(&format!("{CENTERLINES}/Attributes"))?;
    let (size, river, river_width) = compound(&dataset, "River Name")?;
    let (_, reach, reach_width) = compound(&dataset, "Reach Name")?;
    let raw = dataset.read_raw_bytes()?;
    if dataset.shape() != [reaches.len() as u64] || raw.len() != size * reaches.len() {
        return Err(invalid("invalid junction centerline attribute layout").into());
    }
    for (row, expected) in raw.chunks_exact(size).zip(reaches) {
        if [
            trim_field(&row[river..river + river_width])?,
            trim_field(&row[reach..reach + reach_width])?,
        ] != expected.id
        {
            return Err(invalid("stock cache centerline differs from authored reach order").into());
        }
    }
    Ok(())
}

pub(crate) fn intersection(cutline: &[[f64; 2]], centerline: &[[f64; 2]]) -> R<[f64; 2]> {
    let subtract = |[a, b]: [f64; 2], [c, d]: [f64; 2]| [a - c, b - d];
    let cross = |[a, b]: [f64; 2], [c, d]: [f64; 2]| a * d - b * c;
    // A shared vertex can occur on several pairs of adjacent segments.
    let epsilon = 1e-9;
    let inside = -epsilon..=1.0 + epsilon;
    let mut point: Option<[f64; 2]> = None;
    for cut in cutline.windows(2) {
        let direction = subtract(cut[1], cut[0]);
        for river in centerline.windows(2) {
            let track = subtract(river[1], river[0]);
            let divisor = cross(direction, track);
            if divisor == 0.0 {
                continue;
            }
            let offset = subtract(river[0], cut[0]);
            let s = cross(offset, track) / divisor;
            let t = cross(offset, direction) / divisor;
            if inside.contains(&s) && inside.contains(&t) {
                let candidate = [cut[0][0] + s * direction[0], cut[0][1] + s * direction[1]];
                if point.is_some_and(|existing| {
                    subtract(existing, candidate)
                        .iter()
                        .any(|delta| delta.abs() > epsilon)
                }) {
                    return Err(invalid(
                        "ambiguous junction cross-section centerline intersection",
                    )
                    .into());
                }
                point = Some(candidate);
            }
        }
    }
    point.ok_or_else(|| invalid("missing junction cross-section centerline intersection").into())
}

fn write_cross_section(
    out: &mut String,
    reach: &str,
    node: &CrossSection<'_>,
    [x, y]: [f64; 2],
    (start, increment, table_count): (f32, f32, i32),
) -> R<(usize, usize)> {
    let station = node.station;
    let [left, channel, right] = node.lengths;
    let coordinate = |number| {
        let mut text = decimal(number, 3);
        if !text.contains('.') {
            text.push('.');
        }
        text
    };
    let x = coordinate(x);
    let y = coordinate(y);
    writeln!(
        out,
        "NODE   1{reach:<16}{station:<8}{left:>8}{channel:>8}{right:>8}       0{:16}{x:>16}{y:>16}",
        ""
    )?;
    out.push_str("       1       F\n");
    let body = node.body;
    let count: usize = value(body, "#Sta/Elev")?.parse()?;
    columns(out, &[&count.to_string()])?;
    let elevations = counted_fields(body, "#Sta/Elev=", count * 2, 10)?;
    for row in elevations.chunks(10) {
        columns(out, row)?;
    }

    let [roughness_count, "-1", "0"] = fields(value(body, "#Mann")?)? else {
        return Err(invalid("expected horizontal junction Manning roughness").into());
    };
    let roughness_count: usize = roughness_count.parse()?;
    let authored = counted_fields(body, "#Mann=", roughness_count * 3, 9)?;
    let roughness: Vec<_> = authored
        .as_chunks::<3>()
        .0
        .iter()
        .flat_map(|entry| [numeric(entry[0]), numeric(entry[1])])
        .collect();
    out.push_str("Section - XS Manning's/Roughness Data\n");
    columns(out, &[&roughness_count.to_string(), "F", "F", "0"])?;
    for row in roughness.chunks(10) {
        columns(out, row)?;
    }
    let [left, right] = fields(value(body, "Bank Sta")?)?;
    let [expansion, contraction] = fields(value(body, "Exp/Cntr")?)?;
    columns(
        out,
        &[
            "",
            "",
            "",
            "",
            "F",
            "F",
            numeric(left),
            numeric(right),
            "F",
            "F",
            numeric(contraction),
            numeric(expansion),
            "",
            "",
        ],
    )?;
    out.push_str("       0       0       F\n       0       F\n");
    columns(
        out,
        &[
            numeric(&decimal(f64::from(start), 2)),
            numeric(&decimal(f64::from(increment), 2)),
            &table_count.to_string(),
        ],
    )?;
    Ok((roughness_count, count))
}

fn write_header(
    out: &mut String,
    project: &str,
    plan: &str,
    geometry: &str,
    reaches: &[Reach<'_>],
    node_count: usize,
    (manning_count, elevation_count): (usize, usize),
) -> R<()> {
    let short = value(plan, "Short Identifier")?;
    if short.len() > 64 || !short.is_ascii() {
        return Err(invalid("invalid junction plan short identifier").into());
    }
    let reach_count = reaches.len().to_string();
    let river_count = reaches
        .iter()
        .map(|reach| reach.id[0])
        .collect::<std::collections::BTreeSet<_>>()
        .len()
        .to_string();
    let junction_count = "1"; // This geometry parser requires a single split junction.
    let node_count = node_count.to_string();
    let first_xs = reaches[0].nodes.start + 1;
    writeln!(out, "Section - Arrays Sizes\n{short:<64}")?;
    columns(
        out,
        &[
            &reach_count,
            &river_count,
            junction_count,
            &manning_count.to_string(),
            &elevation_count.to_string(),
            "F",
        ],
    )?;
    columns(
        out,
        &[&node_count, &node_count, "0", "0", "0", "0", "0", "0"],
    )?;
    // Fixed 7.0.1 fields for the qualified 1D profile, with optional
    // structures, storage, and loss-coefficient records absent.
    columns(
        out,
        &["0", "0", "0", "F", "T", "0", "0", "0", "0", "0", "0", "0"],
    )?;
    columns(
        out,
        &["0", "0", "F", "F", "0", "0", "0", "F", "0", "0", "F"],
    )?;
    columns(out, &["0"])?;
    columns(
        out,
        &[
            &reach_count,
            &river_count,
            junction_count,
            "F",
            "T",
            "F",
            "0",
            &node_count,
            value(plan, "Split Flow NTrial")?,
            "F",
            "F",
            "F",
            "0",
        ],
    )?;
    // The seventh field is .01 in this 7.0.1 layout even though the
    // authored unsteady water-surface tolerance is .02.
    columns(
        out,
        &[
            value(plan, "K Sum by GR")?,
            numeric(value(plan, "Std Step Tol")?),
            "F",
            numeric(value(plan, "Critical Tol")?),
            value(plan, "Num of Std Step Trials")?,
            numeric(value(plan, "Max Error Tol")?),
            ".01",
            "T",
            value(geometry, "Composite Channel Slope")?,
            "T",
            "F",
        ],
    )?;
    out.push_str("Section - Expansion and Contraction Coefficients\n");
    let [expansion, contraction] = fields(value(project, "Default Exp/Contr")?)?;
    columns(
        out,
        &[
            numeric(contraction),
            numeric(expansion),
            &first_xs.to_string(),
        ],
    )?;
    out.push_str("Section - Job Control\n");
    columns(out, &["1", "1", "1", "F", "F", "1"])?;
    Ok(())
}

fn write_network(
    out: &mut String,
    plan: &str,
    junction: &Junction<'_>,
    reaches: &[Reach<'_>],
) -> R<()> {
    out.push_str("Section - Junction Information\n");
    columns(
        out,
        &[
            "F",
            &junction.upstream.len().to_string(),
            &junction.downstream.len().to_string(),
            "F",
            numeric(value(plan, "Split Flow Tol")?),
            junction.unsteady_energy,
        ],
    )?;
    columns(out, &[&(junction.upstream[0] + 1).to_string(), "0"])?;
    let downstream_ids: Vec<_> = junction
        .downstream
        .iter()
        .map(|i| (i + 1).to_string())
        .collect();
    let downstream_fields: Vec<_> = downstream_ids
        .iter()
        .flat_map(|id| [id.as_str(), ""])
        .collect();
    columns(out, &downstream_fields)?;
    let lengths: Vec<_> = junction
        .lengths
        .iter()
        .flat_map(|&length| [numeric(length); 3])
        .collect();
    columns(out, &lengths)?;
    out.push_str("Section - Reach Boundaries\n");
    for (index, reach) in reaches.iter().enumerate() {
        let us = if junction.downstream.contains(&index) {
            "F"
        } else {
            "T"
        };
        let ds = if junction.upstream.contains(&index) {
            "F"
        } else {
            "T"
        };
        let river = reach.id[0];
        let first = reach.nodes.start + 1;
        let last = reach.nodes.end;
        writeln!(
            out,
            "{us:>8}{ds:>8}{first:>8}{last:>8}{:8}{river:<16}       F       F",
            ""
        )?;
        columns(out, &["1"])?; // The sole connection on each reach is junction 1.
    }
    out.push_str(concat!(
        "Section - Encroachment Data\n",
        "Section - Observed Water Surface Data\n",
        "Section - Roughness Change Factors\n",
        "Section - Breach Data\n",
        "Section - Storage Area Data\n",
        "Section - Storage Area Connection Data\n",
        "Section - Pump Station Data\n",
        "Section - River Reach Data\n",
    ));
    Ok(())
}

pub(crate) fn compile(sources: &ProjectSources, banner: &str) -> R<Vec<u8>> {
    let project = fs::read_to_string(&sources.project)?;
    let plan = fs::read_to_string(&sources.plan)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let (reaches, nodes) = reach_nodes(&geometry)?;
    let junction = junction(&geometry, &reaches)?;
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    verify_centerline_order(&file, &reaches)?;
    let centerlines = polylines(&file, CENTERLINES, reaches.len())?;
    let cutlines = polylines(&file, XS, nodes.len())?;
    let keys: Vec<_> = reaches
        .iter()
        .flat_map(|reach| {
            let [river, name] = reach.id;
            nodes[reach.nodes.clone()]
                .iter()
                .map(move |node| [river, name, node.station])
        })
        .collect();
    let tables = table_attributes(&file, &keys)?;
    let mut cross_sections = String::new();
    let mut manning_count = 0;
    let mut elevation_count = 0;
    for (reach, centerline) in reaches.iter().zip(&centerlines) {
        for index in reach.nodes.clone() {
            let (manning, elevations) = write_cross_section(
                &mut cross_sections,
                reach.id[1],
                &nodes[index],
                intersection(&cutlines[index], centerline)?,
                tables[index],
            )?;
            manning_count += manning;
            elevation_count += elevations;
        }
    }
    let mut out = String::new();
    writeln!(out, "{banner}")?;
    write_header(
        &mut out,
        &project,
        &plan,
        &geometry,
        &reaches,
        nodes.len(),
        (manning_count, elevation_count),
    )?;
    write_network(&mut out, &plan, &junction, &reaches)?;
    out.push_str(&cross_sections);
    Ok(out.replace('\n', "\r\n").into_bytes())
}
