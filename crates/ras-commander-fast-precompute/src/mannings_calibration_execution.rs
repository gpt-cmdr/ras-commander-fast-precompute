//! Source geometry records for the stock Manning's n calibration network.

use crate::{
    R,
    bald_eagle_p15::execution::profiles,
    geometry_source, invalid,
    junction_execution::{intersection, polylines, table_attributes},
    pumps_plan::{Nodes, fields, records},
    source::{ProjectSources, read_ras_text},
    stock_1d_execution::{Section, columns, cross_section, fixed_fields, numeric},
    three_reaches_x_sections::normalize_manning,
    value,
};
use hdf5_reader::Hdf5File;

pub(super) const ROUGHNESS: &str = "Section - XS Manning's/Roughness Data\n";

pub(super) struct Node<'a> {
    pub(super) kind: &'a str,
    pub(super) section: Section<'a>,
}

pub(super) struct Reach<'a> {
    pub(super) key: [&'a str; 2],
    pub(super) nodes: Vec<Node<'a>>,
}

pub(super) fn network(geometry: &str) -> R<Vec<Reach<'_>>> {
    let (channel, _) = geometry
        .split_once("\nStorage Area=")
        .ok_or_else(|| invalid("missing Manning calibration storage network"))?;
    channel
        .split("\nRiver Reach=")
        .skip(1)
        .map(|block| {
            let (header, body) = block
                .split_once('\n')
                .ok_or_else(|| invalid("missing Manning calibration reach data"))?;
            let fields_for_reach = fields(header);
            let [river, reach] = fields_for_reach.as_slice() else {
                return Err(invalid("invalid Manning calibration reach identity").into());
            };
            let nodes = body
                .split("\nType RM Length L Ch R =")
                .skip(1)
                .map(|block| {
                    let (header, body) = block
                        .split_once('\n')
                        .ok_or_else(|| invalid("missing Manning calibration section record"))?;
                    let row = fields(header);
                    let [kind @ ("1" | "5" | "6"), station, left, channel, right] = row.as_slice()
                    else {
                        return Err(invalid("unsupported Manning calibration section type").into());
                    };
                    Ok(Node {
                        kind,
                        section: Section {
                            station,
                            lengths: [left, channel, right],
                            body,
                        },
                    })
                })
                .collect::<R<Vec<_>>>()?;
            Ok(Reach {
                key: [river, reach],
                nodes,
            })
        })
        .collect()
}

pub(super) fn reach_order(file: &Hdf5File, reaches: &[Reach<'_>]) -> R<Vec<usize>> {
    let dataset = file.dataset("/Geometry/River Centerlines/Attributes")?;
    let size = dataset.raw_element_size()?;
    let bytes = dataset.read_raw_bytes()?;
    let (_, ri, rn) = geometry_source::compound(&dataset, "River Name")?;
    let (_, ei, en) = geometry_source::compound(&dataset, "Reach Name")?;
    if size == 0 || bytes.len() != reaches.len() * size {
        return Err(invalid("invalid Manning calibration reach index").into());
    }
    let mut order = Vec::new();
    for row in bytes.chunks_exact(size) {
        let river = geometry_source::trim_field(&row[ri..ri + rn])?;
        let reach = geometry_source::trim_field(&row[ei..ei + en])?;
        let index = reaches
            .iter()
            .position(|record| record.key == [river, reach])
            .filter(|index| !order.contains(index))
            .ok_or_else(|| invalid("missing or duplicate Manning calibration reach"))?;
        order.push(index);
    }
    Ok(order)
}

fn normalize_section(body: &str) -> R<(String, Vec<([&str; 3], &str)>)> {
    let normalized = normalize_manning(body)?;
    let Some(header) = records(body, "#XS Ineff").next() else {
        return Ok((normalized.into_owned(), Vec::new()));
    };
    let fields_for_ineffective = fields(header);
    let [count @ ("1" | "2"), "-1"] = fields_for_ineffective.as_slice() else {
        return Ok((normalized.into_owned(), Vec::new()));
    };
    let count = count.parse::<usize>()?;
    let intervals = fixed_fields(body, "#XS Ineff", count * 3, 6, 8)?;
    let flags = fixed_fields(body, "Permanent Ineff", count, 2, 8)?;
    let mut ranked = Vec::new();
    for (values, flag) in intervals.chunks_exact(3).zip(flags) {
        if !matches!(flag, "F" | "T") {
            return Err(invalid("invalid Manning calibration ineffective-flow flag").into());
        }
        ranked.push((
            values[0].parse::<f32>()?,
            ([values[0], values[1], values[2]], flag),
        ));
    }
    ranked.sort_by(|left, right| left.0.total_cmp(&right.0));
    let mut lines = normalized.lines();
    let mut replacement = String::new();
    while let Some(row) = lines.next() {
        if row.starts_with("#XS Ineff=") || row.starts_with("Permanent Ineff=") {
            lines
                .next()
                .ok_or_else(|| invalid("short Manning calibration ineffective-flow record"))?;
        } else {
            replacement.push_str(row);
            replacement.push('\n');
        }
    }
    Ok((
        replacement,
        ranked.into_iter().map(|(_, entry)| entry).collect(),
    ))
}

fn rewrite_features(
    out: &mut String,
    section: &Section<'_>,
    ineffective: Vec<([&str; 3], &str)>,
) -> R<()> {
    if let Some(name) = records(section.body, "Node Name").next() {
        if name.len() > 16 || !name.is_ascii() {
            return Err(invalid("invalid Manning calibration cross-section name").into());
        }
        out.replace_range(64..80, &format!("{name:<16}"));
    }
    let mut obstruct = String::new();
    if let Some(header) = records(section.body, "#Block Obstruct").next() {
        let parts = fields(header);
        let [count @ ("1" | "2"), "-1"] = parts.as_slice() else {
            return Err(invalid("unsupported Manning calibration obstruction layout").into());
        };
        columns(&mut obstruct, &[count, "0", "F"])?;
        let rows = fixed_fields(
            section.body,
            "#Block Obstruct",
            count.parse::<usize>()? * 3,
            6,
            8,
        )?;
        columns(&mut obstruct, &rows)?;
    }
    const KEY: &str = "       0       0       F\n";
    let start = out
        .find(KEY)
        .ok_or_else(|| invalid("missing Manning calibration obstruction flag"))?;
    let end = start + KEY.len();
    if !ineffective.is_empty() {
        let mut row = String::new();
        columns(&mut row, &[&ineffective.len().to_string(), "F"])?;
        for (values, flag) in ineffective {
            columns(
                &mut row,
                &[
                    numeric(values[0]),
                    numeric(values[1]),
                    numeric(values[2]),
                    flag,
                ],
            )?;
        }
        const EMPTY: &str = "       0       F\n";
        if !out[end..].starts_with(EMPTY) {
            return Err(invalid("unexpected Manning calibration ineffective-flow template").into());
        }
        out.replace_range(end..end + EMPTY.len(), &row);
    }
    if !obstruct.is_empty() {
        out.replace_range(start..end, &obstruct);
    }
    Ok(())
}

pub(super) fn cross_records(
    file: &Hdf5File,
    reaches: &[Reach<'_>],
    order: &[usize],
) -> R<Vec<(usize, Vec<Option<String>>)>> {
    let keys = order
        .iter()
        .flat_map(|&index| {
            let reach = &reaches[index];
            reach
                .nodes
                .iter()
                .filter(|node| node.kind == "1")
                .map(|node| [reach.key[0], reach.key[1], node.section.station])
        })
        .collect::<Vec<_>>();
    let tables = table_attributes(file, &keys)?;
    let cutlines = polylines(file, "/Geometry/Cross Sections", keys.len())?;
    let centers = polylines(file, "/Geometry/River Centerlines", reaches.len())?;
    let mut position = 0;
    let mut output = Vec::new();
    for (&index, center) in order.iter().zip(&centers) {
        let reach = &reaches[index];
        let mut current = Vec::new();
        for node in &reach.nodes {
            if node.kind != "1" {
                current.push(None);
                continue;
            }
            let section = &node.section;
            let line = &cutlines[position];
            let xy = match intersection(line, center) {
                Ok(point) => point,
                Err(error) if error.to_string().starts_with("missing") => {
                    let [left, .., right] = line.as_slice() else {
                        return Err(
                            invalid("missing Manning calibration cross-section endpoints").into(),
                        );
                    };
                    [(left[0] + right[0]) / 2.0, (left[1] + right[1]) / 2.0]
                }
                Err(error) => {
                    return Err(invalid(&format!(
                        "Manning calibration station {}: {error}",
                        section.station
                    ))
                    .into());
                }
            };
            let (normalized, ineffective) = normalize_section(section.body)?;
            let mut record = String::new();
            cross_section(
                &mut record,
                reach.key[1],
                &Section {
                    body: &normalized,
                    ..*section
                },
                xy,
                tables[position],
            )
            .map_err(|error| {
                invalid(&format!(
                    "Manning calibration station {}: {error}",
                    section.station
                ))
            })?;
            let start_of_table = record.trim_end_matches('\n').rfind('\n').ok_or_else(|| {
                invalid("missing Manning calibration hydraulic table control row")
            })? + 1;
            record.truncate(start_of_table);
            let (start, increment, count) = tables[position];
            columns(
                &mut record,
                &[
                    &profiles::number(start),
                    &profiles::number(increment),
                    &count.to_string(),
                ],
            )?;
            rewrite_features(&mut record, section, ineffective)?;
            current.push(Some(record));
            position += 1;
        }
        output.push((index, current));
    }
    Ok(output)
}

struct SplitNode {
    parent: [String; 3],
    boundary_station: String,
    duplicate_station: String,
}

fn split_nodes(file: &Hdf5File) -> R<Vec<SplitNode>> {
    let table = file.dataset("/Geometry/GeomPreprocess/Node Info/Node Attributes")?;
    let mut columns = Vec::new();
    for key in ["River", "Reach", "Station", "Type"] {
        columns.push(geometry_source::compound(&table, key)?);
    }
    let bytes = table.read_raw_bytes()?;
    let size = table.raw_element_size()?;
    if size == 0 {
        return Err(invalid("invalid Manning calibration split-node layout").into());
    }
    let rows = bytes
        .chunks_exact(size)
        .map(|row| {
            let values = columns
                .iter()
                .map(|(_, offset, width)| {
                    geometry_source::trim_field(&row[*offset..*offset + *width])
                })
                .collect::<R<Vec<_>>>()?;
            let [river, reach, station, kind] = values.try_into().expect("four split-node columns");
            Ok(([river, reach, station], kind))
        })
        .collect::<R<Vec<_>>>()?;
    let mut split = Vec::new();
    for row in rows.windows(3).filter(|row| row[1].1 == "Z Q Bound") {
        let [
            (parent, "Cross Section"),
            (boundary, "Z Q Bound"),
            (duplicate, "Cross Section"),
        ] = row
        else {
            return Err(invalid("Manning calibration split must link two cross sections").into());
        };
        if parent[..2] != boundary[..2]
            || parent[..2] != duplicate[..2]
            || boundary[2].len() > 8
            || duplicate[2].len() > 8
        {
            return Err(invalid("invalid Manning calibration split-node names").into());
        }
        split.push(SplitNode {
            parent: parent.map(str::to_owned),
            boundary_station: boundary[2].to_owned(),
            duplicate_station: duplicate[2].to_owned(),
        });
    }
    Ok(split)
}

fn write_split(
    out: &mut String,
    record: &str,
    section: &Section<'_>,
    reach: &str,
    split: &SplitNode,
) -> R<()> {
    use crate::stock_1d_execution::node_header;
    use std::fmt::Write;
    let (header, body) = record
        .split_once('\n')
        .ok_or_else(|| invalid("empty Manning calibration split section"))?;
    if header.len() != 112 || !header.is_ascii() {
        return Err(invalid("unexpected Manning calibration split section width").into());
    }
    writeln!(
        out,
        "{}       1       1       1{}",
        &header[..32],
        &header[56..]
    )?;
    out.push_str(body);
    node_header(
        out,
        7,
        reach,
        &Section {
            station: &split.boundary_station,
            lengths: ["", "", ""],
            body: "",
        },
        None,
    )?;
    let lengths = section.lengths.map(|length| length.parse::<f32>());
    let [left, channel, right] = lengths;
    let [left, channel, right] =
        [left?, channel?, right?].map(|value| profiles::number(value - 1.0));
    writeln!(
        out,
        "{}{:<8}{left:>8}{channel:>8}{right:>8}{}{:32}",
        &header[..24],
        split.duplicate_station,
        &header[56..80],
        ""
    )?;
    out.push_str(body);
    Ok(())
}

pub(crate) fn compile(sources: &ProjectSources) -> R<Vec<u8>> {
    use super::{mannings_calibration_storage, mannings_calibration_structures};
    use crate::{pumps_plan::Location, stock_1d::BANNER};
    use std::fmt::Write;

    let geometry = read_ras_text(&sources.geometry)?;
    let plan = read_ras_text(&sources.plan)?;
    let flow = read_ras_text(&sources.unsteady)?;
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let nodes = Nodes::read(&file)?;
    let reaches = network(&geometry)?;
    let order = reach_order(&file, &reaches)?;
    let splits = split_nodes(&file)?;
    let records_for_reach = cross_records(&file, &reaches, &order)?;
    let mut storage = String::new();
    let stores =
        mannings_calibration_storage::records_for_network(&mut storage, &geometry, &nodes)?;
    if reaches.len() != 3 || stores.areas != 27 || stores.connections != 20 {
        return Err(invalid("unsupported Manning calibration network topology").into());
    }
    let mut body = String::new();
    let mut reach_bounds = Vec::new();
    let mut previous_loss = None;
    let mut loss_changes = Vec::new();
    let mut number = stores.areas + stores.connections;
    let mut roughness = 0;
    let mut elevations = 3 * stores.volume_points + stores.crest_points;
    let mut inline = 0;
    let mut lateral = 0;
    let mut navigations = Vec::new();
    for block in flow.split("\nBoundary Location=").skip(1) {
        let (record, body) = block
            .split_once('\n')
            .ok_or_else(|| invalid("missing Manning calibration flow boundary"))?;
        if records(body, "Navigation Dam").next().is_some() {
            navigations.push(Location::parse(record)?);
        }
    }
    for (index, rendered) in &records_for_reach {
        let reach = &reaches[*index];
        let first = number + 1;
        let mut previous_node = None;
        for (position, (node, record)) in reach.nodes.iter().zip(rendered).enumerate() {
            number += 1;
            let section = &node.section;
            let location = Location {
                river: reach.key[0],
                reach: reach.key[1],
                station: section.station,
            };
            let node_id = nodes.lookup(
                location,
                match node.kind {
                    "1" => "Cross Section",
                    "5" => "Inline Weir",
                    "6" => "Lateral Struct",
                    _ => unreachable!("validated node type"),
                },
            )?;
            if node_id != number {
                return Err(invalid(
                    "Manning calibration network order differs from compiled geometry",
                )
                .into());
            }
            match node.kind {
                "1" => {
                    let row = fields(value(section.body, "Exp/Cntr")?);
                    let [expansion, contraction] = row.as_slice() else {
                        return Err(invalid(
                            "invalid Manning calibration expansion and contraction",
                        )
                        .into());
                    };
                    if previous_loss != Some([*expansion, *contraction]) {
                        loss_changes.extend([
                            numeric(contraction).to_owned(),
                            numeric(expansion).to_owned(),
                            number.to_string(),
                        ]);
                        previous_loss = Some([*expansion, *contraction]);
                    }
                    let record = record
                        .as_deref()
                        .ok_or_else(|| invalid("missing Manning calibration cross-section text"))?;
                    let n = fields(value(section.body, "#Mann")?)[0].parse::<usize>()?;
                    let z = value(section.body, "#Sta/Elev")?.parse::<usize>()?;
                    let split = splits.iter().find(|point| {
                        let [river, reach, station] = point.parent.each_ref().map(String::as_str);
                        (river, reach, station)
                            == (location.river, location.reach, location.station)
                    });
                    roughness += n;
                    elevations += z;
                    if let Some(split) = split {
                        write_split(&mut body, record, section, reach.key[1], split)?;
                        number += 2;
                        roughness += n;
                        elevations += z;
                    } else {
                        body.push_str(record);
                    }
                    previous_node = Some(position);
                }
                "5" => {
                    let approach = previous_node
                        .ok_or_else(|| invalid("missing Manning calibration inline approach"))?;
                    let ground = &reach.nodes[approach].section;
                    let tail = rendered[approach]
                        .as_deref()
                        .and_then(|text| text.split_once(ROUGHNESS))
                        .ok_or_else(|| {
                            invalid("missing Manning calibration approach properties")
                        })?;
                    let properties = format!("{ROUGHNESS}{}", tail.1);
                    let full_opening = navigations.iter().any(|place| {
                        (place.river, place.reach, place.station)
                            == (location.river, location.reach, location.station)
                    });
                    mannings_calibration_structures::inline(
                        &mut body,
                        reach,
                        section,
                        ground,
                        &properties,
                        full_opening,
                    )?;
                    roughness += fields(value(ground.body, "#Mann")?)[0].parse::<usize>()?;
                    // Reserve the complete approach/crest envelope and its endpoint.
                    elevations += value(ground.body, "#Sta/Elev")?.parse::<usize>()?
                        + value(section.body, "#Inline Weir SE")?.parse::<usize>()?
                        + 1;
                    inline += 1;
                }
                "6" => {
                    mannings_calibration_structures::lateral(&mut body, reach, section, &nodes)?;
                    elevations += value(section.body, "Lateral Weir SE")?.parse::<usize>()?;
                    lateral += 1;
                }
                _ => unreachable!("validated node type"),
            }
        }
        reach_bounds.push((first, number));
    }
    let structures = inline + lateral + stores.connections;
    roughness += 2 * structures;
    let reach_count = reaches.len().to_string();
    let losses = (loss_changes.len() / 3).to_string();
    let node_count = number.to_string();
    let connections = stores.connections.to_string();
    let short_id = value(&plan, "Short Identifier")?;
    if short_id.len() > 64 || !short_id.is_ascii() {
        return Err(invalid("invalid Manning calibration short identifier").into());
    }
    let active_calibration = records(&plan, "Calibration Mann")
        .filter(|row| fields(row).get(4) == Some(&"-1"))
        .count();
    let mut out = format!("{BANNER}\nSection - Arrays Sizes\n{short_id:<64}\n");
    columns(
        &mut out,
        &[
            &reach_count,
            &losses,
            "1",
            &roughness.to_string(),
            &elevations.to_string(),
            "F",
        ],
    )?;
    columns(
        &mut out,
        &[
            &node_count,
            &(number + 2 * (inline + stores.connections) + lateral - splits.len()).to_string(),
            "0",
            &(stores.connections + splits.len()).to_string(),
            "0",
            "0",
            &structures.to_string(),
            "0",
        ],
    )?;
    columns(
        &mut out,
        &[
            "0",
            &(inline + stores.connections).to_string(),
            "0",
            "F",
            "T",
            &lateral.to_string(),
            "0",
            "0",
            &stores.areas.to_string(),
            "0",
            "0",
            "0",
        ],
    )?;
    columns(
        &mut out,
        &[
            &connections,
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
            &reach_count,
            &losses,
            "1",
            "F",
            "T",
            "F",
            "0",
            &node_count,
            value(&plan, "Split Flow NTrial")?,
            "F",
            "F",
            "F",
            &active_calibration.to_string(),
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
    for row in loss_changes.chunks(9) {
        columns(
            &mut out,
            &row.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    out.push_str("Section - Job Control\n       1       1       1       F       F       1\nSection - Junction Information\n");
    let find_reach = |row: &str| -> R<usize> {
        let fields = fields(row);
        order
            .iter()
            .position(|&i| reaches[i].key.as_slice() == fields.as_slice())
            .ok_or_else(|| invalid("unknown Manning calibration junction reach").into())
    };
    let incoming = records(&geometry, "Up River,Reach")
        .map(find_reach)
        .collect::<R<Vec<_>>>()?;
    let outgoing = records(&geometry, "Dn River,Reach")
        .map(find_reach)
        .collect::<R<Vec<_>>>()?;
    let lengths = records(&geometry, "Junc L&A")
        .map(fields)
        .collect::<Vec<_>>();
    let ([a, b], [c], [first, second]) =
        (incoming.as_slice(), outgoing.as_slice(), lengths.as_slice())
    else {
        return Err(invalid("expected one Manning calibration confluence").into());
    };
    if fields(value(&geometry, "Junct Desc")?).as_slice() != ["", "0", "0", "-1", "0"] {
        return Err(invalid("unsupported Manning calibration junction method").into());
    }
    columns(
        &mut out,
        &["F", "2", "1", "F", numeric(value(&plan, "UNET ZTol")?), "F"],
    )?;
    columns(
        &mut out,
        &[&(a + 1).to_string(), "0", &(b + 1).to_string(), "0"],
    )?;
    columns(&mut out, &[&(c + 1).to_string(), ""])?;
    columns(
        &mut out,
        &[
            first[0], first[0], first[0], second[0], second[0], second[0],
        ],
    )?;
    out.push_str("Section - Reach Boundaries\n");
    for (i, (&index, &(first, last))) in order.iter().zip(&reach_bounds).enumerate() {
        let flags = if incoming.contains(&i) {
            ["T", "F"]
        } else {
            ["F", "T"]
        };
        let river = reaches[index].key[0];
        writeln!(
            out,
            "{:>8}{:>8}{first:>8}{last:>8}{:8}{river:<16}       F       F",
            flags[0], flags[1], ""
        )?;
        columns(&mut out, &["1"])?;
    }
    out.push_str(concat!(
        "Section - Encroachment Data\nSection - Observed Water Surface Data\n",
        "Section - Roughness Change Factors\nSection - Breach Data\n",
    ));
    out.push_str(&storage);
    out.push_str("Section - Pump Station Data\nSection - River Reach Data\n");
    out.push_str(&body);
    Ok(out.replace('\n', "\r\n").into_bytes())
}
