//! Execution records for the stock Diamond unsteady plan.

use crate::{
    R,
    bald_eagle_p15::execution::structure_header,
    beaver_crossings_execution::storage_outline,
    invalid,
    junction_execution::{intersection, polylines, table_attributes},
    source::ProjectSources,
    stock_1d::BANNER,
    stock_1d_execution::{Section, columns, cross_section, culvert, fixed_fields, numeric},
    three_reaches_execution::{crossing_for, headwater_bindings, legacy_number},
    three_reaches_x_sections::normalize_manning,
    value,
};
use hdf5_reader::Hdf5File;
use std::{collections::HashMap, fmt::Write, fs};

const ROUGHNESS: &str = "Section - XS Manning's/Roughness Data\n";

pub(crate) struct Reach<'a> {
    pub(crate) river: &'a str,
    pub(crate) name: &'a str,
    downstream_storage: Option<&'a str>,
    pub(crate) nodes: Vec<(&'a str, Section<'a>)>,
}

pub(crate) fn fields<const N: usize>(text: &str) -> R<[&str; N]> {
    text.split(',')
        .map(str::trim)
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| invalid("invalid Diamond geometry field count").into())
}

pub(crate) fn reach(record: &str) -> R<Reach<'_>> {
    let mut blocks = record.split("\nType RM Length L Ch R =");
    let (name, header) = blocks
        .next()
        .and_then(|block| block.split_once('\n'))
        .ok_or_else(|| invalid("missing Diamond reach header"))?;
    let [river, name] = fields(name)?;
    let nodes = blocks
        .map(|node| {
            let (header, body) = node
                .split_once('\n')
                .ok_or_else(|| invalid("missing Diamond node body"))?;
            let [
                kind @ ("1" | "2" | "3" | "6"),
                station,
                left,
                channel,
                right,
            ] = fields(header)?
            else {
                return Err(invalid("unsupported Diamond node type").into());
            };
            Ok((
                kind,
                Section {
                    station,
                    lengths: [left, channel, right],
                    body,
                },
            ))
        })
        .collect::<R<Vec<_>>>()?;
    Ok(Reach {
        river,
        name,
        downstream_storage: value(header, "Reach Downstream Storage Area").ok(),
        nodes,
    })
}

fn index(names: impl IntoIterator<Item = impl AsRef<str>>, key: &str) -> R<usize> {
    names
        .into_iter()
        .position(|name| name.as_ref() == key)
        .map(|i| i + 1)
        .ok_or_else(|| invalid("unknown Diamond reach or storage endpoint").into())
}

fn area_id(areas: &[(&str, &str)], name: &str) -> R<String> {
    Ok(index(areas.iter().map(|(key, _)| *key), name)?.to_string())
}

fn flag(value: bool) -> &'static str {
    if value { "T" } else { "F" }
}

pub(crate) fn network(
    out: &mut String,
    definitions: &str,
    reaches: &[Reach<'_>],
    areas: &[(&str, &str)],
    tolerance: &str,
    mut first: usize,
    expected_connections: [usize; 2],
) -> R<()> {
    let mut from = vec![None; reaches.len()];
    let mut to = vec![None; reaches.len()];
    let reach_id = |record| {
        let [river, name] = fields(record)?;
        reaches
            .iter()
            .position(|reach| reach.river == river && reach.name == name)
            .map(|i| i + 1)
            .ok_or_else(|| invalid("unknown execution junction reach").into())
    };
    out.push_str("Section - Junction Information\n");
    for (j, junction) in definitions.split("\nJunct Name=").skip(1).enumerate() {
        if fields(value(junction, "Junct Desc")?)? != ["", "0", "0", "-1", "0"] {
            return Err(invalid("unsupported Diamond junction hydraulics").into());
        }
        let links = |key: &str| {
            junction
                .lines()
                .filter_map(|line| line.strip_prefix(key))
                .map(reach_id)
                .collect::<R<Vec<_>>>()
        };
        let upstream = links("Up River,Reach=")?;
        let downstream = links("Dn River,Reach=")?;
        let settings = junction
            .lines()
            .filter_map(|line| line.strip_prefix("Junc L&A="))
            .map(fields::<2>)
            .collect::<R<Vec<_>>>()?;
        if upstream.is_empty()
            || downstream.is_empty()
            || settings.len() != upstream.len() * downstream.len()
        {
            return Err(invalid("invalid Diamond junction links").into());
        }
        columns(
            out,
            &[
                "F",
                &upstream.len().to_string(),
                &downstream.len().to_string(),
                "F",
                tolerance,
                "F",
            ],
        )?;
        for (links, endpoints, upstream_side) in
            [(&upstream, &mut to, true), (&downstream, &mut from, false)]
        {
            let mut row = Vec::new();
            for (i, &id) in links.iter().enumerate() {
                if endpoints[id - 1].replace(j + 1).is_some() {
                    return Err(invalid("duplicate Diamond junction attachment").into());
                }
                row.extend([
                    id.to_string(),
                    if upstream_side { "0" } else { settings[i][1] }.to_owned(),
                ]);
            }
            columns(out, &row.iter().map(String::as_str).collect::<Vec<_>>())?;
        }
        let lengths = settings
            .iter()
            .flat_map(|[length, _]| [*length; 3])
            .collect::<Vec<_>>();
        columns(out, &lengths)?;
    }
    if [from.iter().flatten().count(), to.iter().flatten().count()] != expected_connections {
        return Err(invalid("unexpected Diamond junction topology").into());
    }
    out.push_str("Section - Reach Boundaries\n");
    for (i, reach) in reaches.iter().enumerate() {
        let last = first + reach.nodes.len() - 1;
        let outside_up = flag(from[i].is_none());
        let outside_down = flag(to[i].is_none() && reach.downstream_storage.is_none());
        let has_storage = flag(reach.downstream_storage.is_some());
        writeln!(
            out,
            "{outside_up:>8}{outside_down:>8}{first:>8}{last:>8}{:8}{:<16}{:>8}{has_storage:>8}",
            "", reach.river, "F"
        )?;
        for endpoint in [from[i], to[i]].into_iter().flatten() {
            columns(out, &[&endpoint.to_string()])?;
        }
        if let Some(name) = reach.downstream_storage {
            columns(out, &[&area_id(areas, name)?, "F"])?;
        }
        first = last + 1;
    }
    Ok(())
}

pub(crate) fn storage(out: &mut String, name: &str, body: &str) -> R<()> {
    match value(body, "Storage Area Type")? {
        "0" => storage_outline(out, name, body),
        "1" => {
            let nvol: usize = value(body, "Storage Area Vol Elev")?.parse()?;
            let npts: usize = value(body, "Storage Area Surface Line")?.parse()?;
            let volumes = fixed_fields(body, "Storage Area Vol Elev", nvol * 2, 10, 8)?;
            let vertices = fixed_fields(body, "Storage Area Surface Line", npts * 3, 3, 16)?;
            if nvol < 2 || npts < 4 || vertices[..2] != vertices[(npts - 1) * 3..(npts - 1) * 3 + 2]
            {
                return Err(invalid("invalid Diamond storage geometry").into());
            }
            let mut points = vertices.chunks_exact(3).collect::<Vec<_>>();
            let coordinates = points
                .iter()
                .map(|p| Ok((p[0].parse::<f64>()?, p[1].parse::<f64>()?)))
                .collect::<R<Vec<_>>>()?;
            let area: f64 = coordinates
                .windows(2)
                .map(|pair| pair[0].0 * pair[1].1 - pair[1].0 * pair[0].1)
                .sum();
            if !area.is_finite() || area == 0.0 {
                return Err(invalid("invalid execution storage ring").into());
            }
            if area > 0.0 {
                points.reverse();
            }
            writeln!(out, "SA     8{:56}{name:<16}", "")?;
            columns(
                out,
                &["0", volumes[0], &nvol.to_string(), &npts.to_string(), "F"],
            )?;
            for row in volumes.chunks(10) {
                columns(out, row)?;
            }
            for row in points.chunks(5) {
                for point in row {
                    write!(out, "{:>16}{:>16}", point[0], point[1])?;
                }
                writeln!(out)?;
            }
            Ok(())
        }
        _ => Err(invalid("invalid Diamond storage curve type").into()),
    }
}

pub(crate) fn named_record(record: &str) -> R<(&str, &str)> {
    let (header, body) = record
        .split_once('\n')
        .ok_or_else(|| invalid("missing Diamond area or connection body"))?;
    let (name, _) = header
        .split_once(',')
        .ok_or_else(|| invalid("missing Diamond area or connection name"))?;
    Ok((name.trim(), body))
}

fn connection(out: &mut String, record: &str, areas: &[(&str, &str)]) -> R<()> {
    let (name, body) = named_record(record)?;
    if value(body, "Conn Routing Type")? != "3"
        || value(body, "Conn Use RC Family")? != "False"
        || value(body, "Conn Weir Is Ogee")? != "0"
    {
        return Err(invalid("unsupported Diamond storage connection").into());
    }
    let upstream = area_id(areas, value(body, "Connection Up SA")?)?;
    let downstream = area_id(areas, value(body, "Connection Dn SA")?)?;
    writeln!(out, "Conn  10{:56}{name:<16}", "")?;
    columns(out, &[&upstream, &downstream])?;
    columns(
        out,
        &[
            "F",
            value(body, "Conn Weir Coef")?,
            ".98",
            "F",
            "",
            "",
            "F",
            "F",
            "T",
            "F",
        ],
    )?;
    columns(
        out,
        &[
            "F",
            "0",
            "0",
            value(body, "Conn Weir WD")?,
            "0",
            "F",
            "0",
            "T",
            "F",
            "T",
            "F",
            "F",
        ],
    )?;
    out.push_str("Section - Gate Data\nInline Structure Culverts\n");
    culvert(
        out,
        body,
        "Connection Culv",
        "Conn Culv Bottom n",
        "1",
        false,
    )?;
    let count: usize = value(body, "Conn Weir SE")?.parse()?;
    out.push_str("       1       F\n");
    columns(out, &[&count.to_string()])?;
    for row in fixed_fields(body, "Conn Weir SE", count * 2, 10, 8)?.chunks(10) {
        columns(out, row)?;
    }
    out.push_str(concat!(
        "Section - XS Manning's/Roughness Data\n       0       F       F       0\n",
        "                                       F       F                       F       F      .1      .3                \n",
        "       0       0       F\n       0       F\n                       0\n",
    ));
    columns(
        out,
        &[
            "50",
            "50",
            "20",
            value(body, "Conn HTab HWMax")?,
            value(body, "Conn HTab TWMax")?,
            "0",
            "",
        ],
    )?;
    columns(out, &["T", "T", "F", "F"])?;
    columns(out, &["F"])
}

pub(crate) fn lateral(
    out: &mut String,
    file: &Hdf5File,
    location: [&str; 3],
    section: &Section<'_>,
    areas: &[(&str, &str)],
    structure: usize,
    expected_bindings: usize,
) -> R<()> {
    let body = section.body;
    let ["", "", "", destination] = fields(value(body, "Lateral Weir End")?)? else {
        return Err(invalid("expected a Diamond storage-connected lateral weir").into());
    };
    if value(body, "Lateral Weir Flap Gates")? != "0"
        || value(body, "Lateral Weir Type")? != "0"
        || value(body, "Lateral Weir TW Multiple XS")? != "0"
    {
        return Err(invalid("unsupported Diamond lateral settings").into());
    }
    let area = area_id(areas, destination)?;
    let count: usize = value(body, "Lateral Weir SE")?.parse()?;
    let bindings = headwater_bindings(file, structure, location, expected_bindings)?;
    let coefficient = value(body, "Lateral Weir Coef")?;
    let has_culvert = value(body, "LW Culv").is_ok();
    let bank = match value(body, "Lateral Weir Pos")? {
        "0" => "2",
        "3" => "4",
        _ => return Err(invalid("unsupported storage-connected lateral bank position").into()),
    };
    structure_header(out, 6, location[1], section)?;
    columns(
        out,
        &["F", coefficient, ".98", "F", "", "", "F", "F", "T", "F"],
    )?;
    columns(
        out,
        &[
            coefficient,
            &count.to_string(),
            "T",
            bank,
            value(body, "Lateral Weir Distance")?,
            "F",
            "0",
            "F",
            ".02",
            flag(has_culvert),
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
            &area,
            "F",
            "0",
            "F",
            "F",
            "F",
            "0",
            "0",
            "T",
            &bindings.len().to_string(),
            "0",
            "F",
        ],
    )?;
    let positions: Vec<_> = bindings
        .into_iter()
        .flat_map(|(node, distance)| [node.to_string(), legacy_number(distance)])
        .collect();
    for row in positions.chunks(10) {
        columns(out, &row.iter().map(String::as_str).collect::<Vec<_>>())?;
    }
    for row in fixed_fields(body, "Lateral Weir SE", count * 2, 10, 8)?.chunks(10) {
        columns(out, row)?;
    }
    out.push_str(" 3.4E+38\nSection - Gate Data\n");
    if has_culvert {
        culvert(out, body, "LW Culv", "LW Culv Bottom n", "1", false)?;
    }
    Ok(())
}

pub(crate) fn compile(sources: &ProjectSources) -> R<Vec<u8>> {
    let plan = fs::read_to_string(&sources.plan)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let first_connection = geometry
        .find("\nConnection=")
        .ok_or_else(|| invalid("missing Diamond storage connections"))?;
    let (network_geometry, connection_geometry) = geometry.split_at(first_connection);
    let mut area_records = network_geometry.split("\nStorage Area=");
    let channel = area_records
        .next()
        .ok_or_else(|| invalid("missing Diamond network"))?;
    let areas = area_records.map(named_record).collect::<R<Vec<_>>>()?;
    let connections = connection_geometry
        .split("\nConnection=")
        .skip(1)
        .collect::<Vec<_>>();
    let mut river_records = channel.split("\nRiver Reach=");
    let junctions = river_records
        .next()
        .ok_or_else(|| invalid("missing Diamond junctions"))?;
    let reaches = river_records.map(reach).collect::<R<Vec<_>>>()?;
    if reaches.len() != 8
        || areas.len() != 4
        || connections.len() != 2
        || reaches.iter().map(|r| r.nodes.len()).sum::<usize>() != 81
        || junctions.matches("\nJunct Name=").count() != 4
        || reaches.iter().any(|reach| reach.river != "Diamond")
    {
        return Err(invalid("unexpected Diamond execution topology").into());
    }
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let locations: Vec<_> = reaches
        .iter()
        .flat_map(|reach| {
            reach.nodes.iter().filter_map(|(kind, section)| {
                (*kind == "1").then_some(["Diamond", reach.name, section.station])
            })
        })
        .collect();
    if locations.len() != 77 {
        return Err(invalid("unexpected Diamond cross-section count").into());
    }
    let tables = table_attributes(&file, &locations)?;
    let centerlines = polylines(&file, "/Geometry/River Centerlines", reaches.len())?;
    let cutlines = polylines(&file, "/Geometry/Cross Sections", locations.len())?;
    let first = areas.len() + connections.len() + 1;
    let (mut xs, mut node, mut structure) = (0, first, 0);
    let (mut roughness, mut elevations) = (0, 0);
    let mut previous = None;
    let mut coefficients = Vec::new();
    let mut sections = HashMap::new();
    for (reach, centerline) in reaches.iter().zip(&centerlines) {
        for (kind, section) in &reach.nodes {
            if *kind == "1" {
                let raw = value(section.body, "Exp/Cntr")?;
                if previous != Some(raw) {
                    let [expansion, contraction] = fields(raw)?;
                    coefficients.extend([
                        numeric(contraction).to_owned(),
                        numeric(expansion).to_owned(),
                        node.to_string(),
                    ]);
                    previous = Some(raw);
                }
                let normalized = normalize_manning(section.body)?;
                let encoded = Section {
                    body: &normalized,
                    ..*section
                };
                let mut record = String::new();
                let (_, z) = cross_section(
                    &mut record,
                    reach.name,
                    &encoded,
                    intersection(&cutlines[xs], centerline)?,
                    tables[xs],
                )?;
                let table_offset = record
                    .trim_end_matches('\n')
                    .rfind('\n')
                    .ok_or_else(|| invalid("missing Diamond cross-section rating settings"))?
                    + 1;
                if let Some(fraction) = record[table_offset..table_offset + 8]
                    .trim_start()
                    .strip_prefix("-0.")
                {
                    // The native HTab field omits the leading zero of a negative fraction.
                    let mantissa = format!("-.{fraction}");
                    let number = format!("{mantissa:>8}");
                    record.replace_range(table_offset..table_offset + 8, &number);
                }
                let [authored, _, _] = fields(value(section.body, "#Mann")?)?;
                roughness += authored.parse::<usize>()?;
                elevations += z;
                sections
                    .entry(reach.name)
                    .or_insert_with(HashMap::new)
                    .insert(section.station, record);
                xs += 1;
            }
            node += 1;
        }
    }
    let last = node - 1;
    let mut out = String::new();
    writeln!(
        out,
        "{BANNER}\nSection - Arrays Sizes\n{:<64}",
        value(&plan, "Short Identifier")?
    )?;
    // HEC-RAS allocates bridge, culvert and storage-connection working space in
    // addition to the authored one-dimensional cross-section points.
    columns(
        &mut out,
        &[
            "8",
            "1",
            "4",
            &(roughness + 34).to_string(),
            &(elevations + 168).to_string(),
            "F",
        ],
    )?;
    columns(
        &mut out,
        &[&last.to_string(), "111", "2", "4", "1", "4", "6", "0"],
    )?;
    columns(
        &mut out,
        &["0", "2", "0", "F", "T", "2", "0", "0", "4", "0", "0", "0"],
    )?;
    columns(
        &mut out,
        &["2", "0", "F", "F", "0", "0", "0", "F", "0", "0", "F"],
    )?;
    columns(&mut out, &[&(coefficients.len() / 3 - 1).to_string()])?;
    columns(
        &mut out,
        &[
            "8",
            "1",
            "4",
            "F",
            "T",
            "F",
            "0",
            &last.to_string(),
            "30",
            "F",
            "F",
            "F",
            "0",
        ],
    )?;
    columns(
        &mut out,
        &[
            "0",
            numeric(value(&plan, "Std Step Tol")?),
            "F",
            numeric(value(&plan, "Critical Tol")?),
            value(&plan, "Num of Std Step Trials")?,
            numeric(value(&plan, "Max Error Tol")?),
            ".01",
            "T",
            "5",
            "T",
            "F",
        ],
    )?;
    out.push_str("Section - Expansion and Contraction Coefficients\n");
    for row in coefficients.chunks_exact(3) {
        columns(
            &mut out,
            &row.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    out.push_str("Section - Job Control\n");
    columns(
        &mut out,
        &[
            value(&plan, "Run HTab")?,
            value(&plan, "Run UNet")?,
            value(&plan, "Run PostProcess")?,
            "F",
            "F",
            "1",
        ],
    )?;
    network(
        &mut out,
        junctions,
        &reaches,
        &areas,
        numeric(value(&plan, "Split Flow Tol")?),
        first,
        [7, 5],
    )?;
    out.push_str(concat!(
        "Section - Encroachment Data\nSection - Observed Water Surface Data\n",
        "Section - Roughness Change Factors\nSection - Breach Data\nSection - Storage Area Data\n",
    ));
    for &(name, body) in &areas {
        storage(&mut out, name, body)?;
    }
    out.push_str("Section - Storage Area Connection Data\n");
    for connection_record in connections {
        connection(&mut out, connection_record, &areas)?;
    }
    out.push_str("Section - Pump Station Data\nSection - River Reach Data\n");
    let find_record = |[_, reach, station]: [&str; 3]| {
        sections
            .get(reach)
            .and_then(|records| records.get(station))
            .ok_or_else(|| invalid("missing Diamond cross-section record"))
    };
    for reach in &reaches {
        for (kind, section) in &reach.nodes {
            let location = ["Diamond", reach.name, section.station];
            match *kind {
                "1" => out.push_str(find_record(location)?),
                "2" | "3" => {
                    out.push_str(&crossing_for(channel, &plan, location, |key| {
                        let tail = find_record(key)?
                            .split_once(ROUGHNESS)
                            .ok_or_else(|| invalid("missing Diamond cross-section roughness"))?
                            .1;
                        Ok(format!("{ROUGHNESS}{tail}").into_bytes())
                    })?);
                    structure += 1;
                }
                "6" => {
                    lateral(&mut out, &file, location, section, &areas, structure, 2)?;
                    structure += 1;
                }
                _ => return Err(invalid("unsupported Diamond execution node").into()),
            }
        }
    }
    Ok(out.replace('\n', "\r\n").into_bytes())
}
