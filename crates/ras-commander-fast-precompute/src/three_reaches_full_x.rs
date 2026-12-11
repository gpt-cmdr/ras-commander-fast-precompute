//! Assemble legacy execution sidecars for qualified 1D confluence plans.

use crate::{
    R,
    beaver_crossings_execution::{groundwater_lateral, storage_outline},
    invalid,
    source::ProjectSources,
    stock_1d_execution::{columns, numeric},
    three_reaches_execution, three_reaches_x_sections, value,
};
use hdf5_reader::Hdf5File;
use std::{collections::HashMap, fmt::Write, fs, ops::Range};

type ReachId<'a> = [&'a str; 2];

struct Reach<'a> {
    id: ReachId<'a>,
    nodes: Range<usize>,
}

struct Node<'a> {
    kind: &'a str,
    station: &'a str,
    body: &'a str,
}

struct Network<'a> {
    reaches: Vec<Reach<'a>>,
    nodes: Vec<Node<'a>>,
    upstream: [usize; 2],
    downstream: usize,
    lengths: [&'a str; 2],
    junction_angle: &'a str,
    storage: Vec<(&'a str, &'a str)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Layout {
    CrossSections,
    Crossings,
    Groundwater,
    Structures,
}

fn fields<const N: usize>(text: &str) -> R<[&str; N]> {
    text.split(',')
        .map(str::trim)
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| invalid("invalid 3Reach execution record").into())
}

fn records<'a>(text: &'a str, prefix: &'a str) -> impl Iterator<Item = &'a str> {
    text.lines()
        .filter_map(move |line| line.strip_prefix(prefix))
}

fn network(geometry: &str, layout: Layout) -> R<Network<'_>> {
    let mut reaches = Vec::new();
    let mut nodes = Vec::new();
    let mut areas = geometry.split("\nStorage Area=");
    let channel = areas
        .next()
        .ok_or_else(|| invalid("missing 3Reach channel geometry"))?;
    let storage = areas
        .map(|area| {
            let (header, body) = area
                .split_once('\n')
                .ok_or_else(|| invalid("missing 3Reach storage-area body"))?;
            let (name, _) = header
                .split_once(',')
                .ok_or_else(|| invalid("invalid 3Reach storage-area name"))?;
            Ok((name.trim(), body))
        })
        .collect::<R<Vec<_>>>()?;
    for block in channel.split("\nRiver Reach=").skip(1) {
        let id = fields(block.lines().next().unwrap_or_default())?;
        let start = nodes.len();
        for section in block.split("\nType RM Length L Ch R =").skip(1) {
            let (header, body) = section
                .split_once('\n')
                .ok_or_else(|| invalid("missing 3Reach node parameters"))?;
            let [kind @ ("1" | "2" | "3" | "6"), station, left, middle, right] = fields(header)?
            else {
                return Err(invalid("unsupported 3Reach node type").into());
            };
            if layout == Layout::CrossSections && kind != "1" {
                return Err(invalid("expected cross sections in the confluence plan").into());
            }
            if layout == Layout::Groundwater
                && !matches!(
                    [kind, left, middle, right],
                    ["1", _, _, _] | ["6", "", "", ""]
                )
            {
                return Err(invalid("unsupported GroundwaterInterac section type").into());
            }
            if station.is_empty() || nodes.iter().any(|node: &Node<'_>| node.station == station) {
                return Err(invalid("empty or ambiguous 3Reach node station").into());
            }
            nodes.push(Node {
                kind,
                station,
                body,
            });
        }
        if nodes.len() == start || reaches.iter().any(|reach: &Reach<'_>| reach.id == id) {
            return Err(invalid("empty or duplicate 3Reach reach").into());
        }
        reaches.push(Reach {
            id,
            nodes: start..nodes.len(),
        });
    }
    let expected_nodes = match layout {
        Layout::CrossSections => 20,
        Layout::Crossings => 23,
        Layout::Groundwater => 22,
        Layout::Structures => 24,
    };
    if reaches.len() != 3
        || nodes.len() != expected_nodes
        || storage.len() != if layout == Layout::Groundwater { 2 } else { 0 }
        || (layout == Layout::Groundwater
            && nodes.iter().filter(|node| node.kind == "6").count() != 2)
        || records(geometry, "Junct Name=").count() != 1
    {
        return Err(invalid("unsupported 3Reach network size").into());
    }
    let find_reach = |record: &str| -> R<usize> {
        let id = fields(record)?;
        reaches
            .iter()
            .position(|reach| reach.id == id)
            .ok_or_else(|| invalid("unresolved 3Reach junction reach").into())
    };
    let incoming = records(geometry, "Up River,Reach=")
        .map(find_reach)
        .collect::<R<Vec<_>>>()?;
    let outgoing = records(geometry, "Dn River,Reach=")
        .map(find_reach)
        .collect::<R<Vec<_>>>()?;
    let (&[a, b], &[downstream]) = (incoming.as_slice(), outgoing.as_slice()) else {
        return Err(invalid("expected a confluence in the 3Reach network").into());
    };
    if a == b || a == downstream || b == downstream {
        return Err(invalid("repeated 3Reach junction reach").into());
    }
    let lengths = records(geometry, "Junc L&A=")
        .map(|record| {
            let [length, angle] = fields(record)?;
            if angle != "0"
                && !(matches!(layout, Layout::Crossings | Layout::Groundwater) && angle.is_empty())
            {
                return Err(invalid("unsupported 3Reach junction angle").into());
            }
            Ok((numeric(length), angle))
        })
        .collect::<R<Vec<_>>>()?;
    let &[(a_length, first_angle), (b_length, second_angle)] = lengths.as_slice() else {
        return Err(invalid("expected two 3Reach junction lengths").into());
    };
    if first_angle != second_angle {
        return Err(invalid("inconsistent 3Reach junction angle settings").into());
    }
    Ok(Network {
        reaches,
        nodes,
        upstream: [a, b],
        downstream,
        lengths: [a_length, b_length],
        junction_angle: first_angle,
        storage,
    })
}

fn prefix(
    plan: &str,
    geometry: &str,
    network: &Network<'_>,
    layout: Layout,
    legacy_composite_slope: Option<&str>,
) -> R<String> {
    let mut out = String::new();
    let short_id = value(plan, "Short Identifier")?;
    if !short_id.is_ascii() || short_id.len() > 64 {
        return Err(invalid("invalid 3Reach plan identifier").into());
    }
    writeln!(
        out,
        "HEC-RAS 7.0.2 October 2026\nSection - Arrays Sizes\n{short_id:<64}"
    )?;
    let reaches = network.reaches.len().to_string();
    let node_count = network.nodes.len() + network.storage.len();
    let nodes = node_count.to_string();
    let mut changes = Vec::new();
    let mut previous = None;
    for (offset, node) in network
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.kind == "1")
    {
        let [expansion, contraction] = fields(value(node.body, "Exp/Cntr")?)?;
        if previous != Some((expansion, contraction)) {
            changes.extend([
                numeric(contraction).to_owned(),
                numeric(expansion).to_owned(),
                (network.storage.len() + offset + 1).to_string(),
            ]);
            previous = Some((expansion, contraction));
        }
    }
    let change_count = (changes.len() / 3).to_string();
    let lateral_count = match layout {
        Layout::CrossSections | Layout::Groundwater => {
            let (roughness, elevations) = network
                .nodes
                .iter()
                .filter(|node| node.kind == "1")
                .try_fold(
                    (0_usize, 0_usize),
                    |(roughness, elevations), node| -> R<_> {
                        let [count, _, _] = fields(value(node.body, "#Mann")?)?;
                        Ok((
                            roughness + count.parse::<usize>()?,
                            elevations + value(node.body, "#Sta/Elev")?.parse::<usize>()?,
                        ))
                    },
                )?;
            columns(
                &mut out,
                &[
                    &reaches,
                    &change_count,
                    "1",
                    &roughness.to_string(),
                    &elevations.to_string(),
                    "F",
                ],
            )?;
            if layout == Layout::Groundwater {
                let laterals = network.nodes.iter().filter(|node| node.kind == "6").count();
                columns(
                    &mut out,
                    &[
                        &nodes,
                        &(node_count + laterals).to_string(),
                        "0",
                        "0",
                        "0",
                        "0",
                        &laterals.to_string(),
                        "0",
                    ],
                )?;
                "2"
            } else {
                columns(&mut out, &[&nodes, &nodes, "0", "0", "0", "0", "0", "0"])?;
                "0"
            }
        }
        Layout::Crossings | Layout::Structures => {
            // The pinned bridge, culvert and lateral layout allocates internal
            // sections beyond the authored nodes.
            columns(&mut out, &[&reaches, &change_count, "1", "109", "388", "F"])?;
            let (internal_nodes, structure_count, lateral_count) = if layout == Layout::Structures {
                ("47", "4", "1")
            } else {
                ("45", "3", "0")
            };
            columns(
                &mut out,
                &[
                    &nodes,
                    internal_nodes,
                    "4",
                    "3",
                    "2",
                    "2",
                    structure_count,
                    "0",
                ],
            )?;
            lateral_count
        }
    };
    let composite_slope = value(geometry, "Composite Channel Slope")
        .or_else(|error| legacy_composite_slope.ok_or(error))?;
    columns(
        &mut out,
        &[
            "0",
            "0",
            "0",
            "F",
            "T",
            lateral_count,
            "0",
            "0",
            if layout == Layout::Groundwater {
                lateral_count
            } else {
                "0"
            },
            "0",
            "0",
            "0",
        ],
    )?;
    columns(
        &mut out,
        &["0", "0", "F", "F", "0", "0", "0", "F", "0", "0", "F"],
    )?;
    columns(&mut out, &["0"])?;
    columns(
        &mut out,
        &[
            &reaches,
            &change_count,
            "1",
            "F",
            "T",
            "F",
            "0",
            &nodes,
            value(plan, "Split Flow NTrial")?,
            "F",
            "F",
            "F",
            "0",
        ],
    )?;
    columns(
        &mut out,
        &[
            value(plan, "K Sum by GR")?,
            numeric(value(plan, "Std Step Tol")?),
            "F",
            numeric(value(plan, "Critical Tol")?),
            value(plan, "Num of Std Step Trials")?,
            numeric(value(plan, "Max Error Tol")?),
            ".01",
            "T",
            composite_slope,
            "T",
            "F",
        ],
    )?;
    out.push_str("Section - Expansion and Contraction Coefficients\n");
    let change_fields = changes.iter().map(String::as_str).collect::<Vec<_>>();
    for row in change_fields.chunks(9) {
        columns(&mut out, row)?;
    }
    out.push_str("Section - Job Control\n");
    columns(&mut out, &["1", "1", "1", "F", "F", "1"])?;
    out.push_str("Section - Junction Information\n");
    let hydraulics = if layout == Layout::Crossings {
        match value(geometry, "Junct Desc")?
            .rsplit(',')
            .next()
            .map(str::trim)
        {
            Some("0") => "F",
            Some("-1") => "T",
            _ => return Err(invalid("unsupported 3Reach junction hydraulics setting").into()),
        }
    } else {
        "F"
    };
    columns(
        &mut out,
        &[
            "F",
            "2",
            "1",
            "F",
            numeric(value(plan, "Split Flow Tol")?),
            hydraulics,
        ],
    )?;
    let [a, b] = network.upstream.map(|reach| (reach + 1).to_string());
    columns(&mut out, &[&a, "0", &b, "0"])?;
    columns(
        &mut out,
        &[
            &(network.downstream + 1).to_string(),
            network.junction_angle,
        ],
    )?;
    let [a, b] = network.lengths;
    columns(&mut out, &[a, a, a, b, b, b])?;
    out.push_str("Section - Reach Boundaries\n");
    for (offset, reach) in network.reaches.iter().enumerate() {
        let [river, _] = reach.id;
        let start = network.storage.len() + reach.nodes.start + 1;
        let end = network.storage.len() + reach.nodes.end;
        let (upstream, downstream) = if offset == network.downstream {
            ("F", "T")
        } else {
            ("T", "F")
        };
        writeln!(
            out,
            "{upstream:>8}{downstream:>8}{start:>8}{end:>8}{:8}{river:<16}       F       F",
            ""
        )?;
        columns(&mut out, &["1"])?;
    }
    out.push_str(concat!(
        "Section - Encroachment Data\n",
        "Section - Observed Water Surface Data\n",
        "Section - Roughness Change Factors\n",
        "Section - Breach Data\n",
        "Section - Storage Area Data\n",
    ));
    for &(name, body) in &network.storage {
        storage_outline(&mut out, name, body)?;
    }
    out.push_str(concat!(
        "Section - Storage Area Connection Data\n",
        "Section - Pump Station Data\n",
        "Section - River Reach Data\n",
    ));
    Ok(out)
}

pub(crate) fn compile(sources: &ProjectSources) -> R<Vec<u8>> {
    compile_layout(sources, Layout::Structures, None)
}

pub(crate) fn compile_confluence(sources: &ProjectSources) -> R<Vec<u8>> {
    compile_layout(sources, Layout::CrossSections, None)
}

pub(crate) fn compile_crossings(sources: &ProjectSources) -> R<Vec<u8>> {
    compile_layout(sources, Layout::Crossings, None)
}

pub(crate) fn compile_groundwater(sources: &ProjectSources) -> R<Vec<u8>> {
    compile_layout(sources, Layout::Groundwater, None)
}

pub(crate) fn compile_groundwater_crossings(sources: &ProjectSources) -> R<Vec<u8>> {
    // The qualified legacy geometry predates the stored composite-slope selector.
    compile_layout(sources, Layout::Crossings, Some("5"))
}

fn compile_layout(
    sources: &ProjectSources,
    layout: Layout,
    legacy_composite_slope: Option<&str>,
) -> R<Vec<u8>> {
    let plan = fs::read_to_string(&sources.plan)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let network = network(&geometry, layout)?;
    let mut out = prefix(&plan, &geometry, &network, layout, legacy_composite_slope)?
        .replace('\n', "\r\n")
        .into_bytes();
    let sections = three_reaches_x_sections::cross_sections(sources)?;
    let crossings = if matches!(layout, Layout::CrossSections | Layout::Groundwater) {
        Vec::new()
    } else {
        three_reaches_execution::crossing_nodes(sources, |location| {
            three_reaches_x_sections::section_tail(sources, location)
        })?
    };
    let mut lateral = if layout == Layout::Structures {
        Some(three_reaches_execution::lateral(sources)?)
    } else {
        None
    };
    let mut records = HashMap::new();
    for (station, bytes) in sections.into_iter().chain(crossings) {
        if records.insert(station, bytes).is_some() {
            return Err(invalid("duplicate 3Reach execution node record").into());
        }
    }
    if layout == Layout::Groundwater {
        let file = Hdf5File::open(&sources.geometry_hdf)?;
        let mut structure = 0;
        for reach in &network.reaches {
            for node in network.nodes[reach.nodes.clone()]
                .iter()
                .filter(|node| node.kind == "6")
            {
                let location = [reach.id[0], reach.id[1], node.station];
                let bytes =
                    groundwater_lateral(&file, location, node.body, &network.storage, structure)?;
                if records.insert(node.station.to_owned(), bytes).is_some() {
                    return Err(
                        invalid("duplicate GroundwaterInterac lateral execution node").into(),
                    );
                }
                structure += 1;
            }
        }
    }
    for reach in &network.reaches {
        for node in &network.nodes[reach.nodes.clone()] {
            let bytes = if node.kind == "6" && layout == Layout::Structures {
                lateral.take()
            } else {
                records.remove(node.station)
            }
            .ok_or_else(|| invalid("missing 3Reach execution node record"))?;
            let expected = format!("NODE   {}{:<16}{:<8}", node.kind, reach.id[1], node.station);
            if !bytes.starts_with(expected.as_bytes()) || !bytes.ends_with(b"\r\n") {
                return Err(
                    invalid("3Reach execution node record does not match authored order").into(),
                );
            }
            out.extend(bytes);
        }
    }
    if lateral.is_some() || !records.is_empty() {
        return Err(invalid("unexpected extra 3Reach execution records").into());
    }
    Ok(out)
}
