//! Execution records for the qualified stock HEC-RAS 7.0.2 pump profiles.

use crate::{
    R, invalid,
    junction_execution::{intersection, polylines, table_attributes},
    overflow_execution::{GateOpening, write_inline},
    pumps_plan::{Location, Nodes, Variant, fields, records, variant},
    source::{ProjectSources, read_ras_text},
    stock_1d::BANNER,
    stock_1d_execution::{
        Section, columns, cross_section, culvert, fixed_fields, node_header, numeric, storage_areas,
    },
    three_reaches_execution::headwater_bindings,
    three_reaches_x_sections::normalize_manning,
    value,
};
use hdf5_reader::Hdf5File;
use std::{borrow::Cow, fmt::Write};

const XS_ROUGHNESS: &str = "Section - XS Manning's/Roughness Data\n";

fn close_storage_outline(body: &str) -> R<Cow<'_, str>> {
    const KEY: &str = "Storage Area Surface Line";
    let point_count: usize = value(body, KEY)?.parse()?;
    if point_count < 3 {
        return Err(invalid("missing pump storage outline").into());
    }
    let points = fixed_fields(body, KEY, point_count * 3, 3, 16)?;
    if points[..2] == points[points.len() - 3..points.len() - 1] {
        return Ok(Cow::Borrowed(body));
    }
    let (prefix, old) = body
        .split_once("Storage Area Surface Line=")
        .ok_or_else(|| invalid("missing pump storage outline header"))?;
    let mut normalized = format!("{prefix}{KEY}= {} \n", point_count + 1);
    let mut lines = old.split_inclusive('\n').skip(1);
    for row in lines.by_ref().take(point_count) {
        normalized.push_str(row);
    }
    writeln!(
        normalized,
        "{:>16}{:>16}{:>16}",
        points[0], points[1], points[2]
    )?;
    for row in lines {
        normalized.push_str(row);
    }
    Ok(Cow::Owned(normalized))
}

fn active_roughness(section: &str) -> R<usize> {
    let (_, values) = section
        .split_once(XS_ROUGHNESS)
        .ok_or_else(|| invalid("missing encoded pump cross-section roughness"))?;
    Ok(values
        .split_whitespace()
        .next()
        .ok_or_else(|| invalid("missing encoded pump roughness count"))?
        .parse()?)
}

fn sections(text: &str) -> R<Vec<(u8, Section<'_>)>> {
    text.split("\nType RM Length L Ch R =")
        .skip(1)
        .map(|block| {
            let (head, body) = block
                .split_once('\n')
                .ok_or_else(|| invalid("missing pump reach node body"))?;
            let parts = fields(head);
            let [kind, station, left, channel, right] = parts.as_slice() else {
                return Err(invalid("invalid pump reach node").into());
            };
            Ok((
                kind.parse()?,
                Section {
                    station,
                    lengths: [left, channel, right],
                    body,
                },
            ))
        })
        .collect()
}

fn station_node(text: &str, nodes: &Nodes) -> R<Option<usize>> {
    let parts = fields(text);
    let [river, reach, station, storage, ..] = parts.as_slice() else {
        return Err(invalid("missing authored pump station node").into());
    };
    if !storage.is_empty() {
        Ok(Some(nodes.named(storage, "Storage Area")?))
    } else if !station.is_empty() {
        Ok(Some(nodes.lookup(
            Location {
                river,
                reach,
                station,
            },
            "Cross Section",
        )?))
    } else {
        Ok(None)
    }
}

fn pump_station(out: &mut String, name: &str, station: &str, nodes: &Nodes) -> R<()> {
    let from_record = value(station, "Pump Station From")?;
    let from = station_node(from_record, nodes)?.ok_or_else(|| invalid("missing pump intake"))?;
    let to = station_node(value(station, "Pump Station To")?, nodes)?
        .ok_or_else(|| invalid("missing pump outlet"))?;
    let specified_reference = station_node(value(station, "Pump Station Reference")?, nodes)?;
    let reference = specified_reference.unwrap_or(from);
    let control_at_section = fields(from_record)
        .get(3)
        .is_some_and(|area| area.is_empty());
    let water_level = records(station, "Pump Station TW Min")
        .next()
        .unwrap_or("3.1E+38");
    let group = fields(value(station, "Pump Station Group")?);
    let [group_name, "False", acceleration, deceleration] = group.as_slice() else {
        return Err(invalid("unsupported stock pump group").into());
    };
    let pump_count = records(station, "Pump Station Group Pump").count();
    let curve_count = value(station, "Pump Station Group HQ")?.parse::<usize>()?;
    writeln!(
        out,
        "Section - Pump Station Data\nPump  12{:56}{name:<16}",
        ""
    )?;
    columns(
        out,
        &[
            "1",
            &from.to_string(),
            &to.to_string(),
            &reference.to_string(),
            "",
            if control_at_section { "" } else { "0" },
            "",
            if control_at_section { "T" } else { "F" },
            ".001",
            numeric(water_level),
            "F",
            "-1",
            "-1",
            "-1",
        ],
    )?;
    if specified_reference.is_none() {
        columns(out, &["0"])?;
    }
    out.push_str("Section - Pump Group Data\n");
    write!(out, "{group_name:<16}")?;
    columns(
        out,
        &[
            &pump_count.to_string(),
            &curve_count.to_string(),
            "F",
            "F",
            numeric(acceleration),
            numeric(deceleration),
        ],
    )?;
    let curve = fixed_fields(station, "Pump Station Group HQ", curve_count * 2, 10, 8)?;
    for row in curve.chunks(10) {
        let flow_and_head = row
            .chunks_exact(2)
            .flat_map(|point| [numeric(point[1]), numeric(point[0])])
            .collect::<Vec<_>>();
        columns(out, &flow_and_head)?;
    }
    for pump in records(station, "Pump Station Group Pump") {
        let fields = fields(pump);
        let [label, on, off] = fields.as_slice() else {
            return Err(invalid("invalid stock pump levels").into());
        };
        write!(out, "{label:<16}")?;
        columns(out, &[numeric(on), numeric(off)])?;
    }
    Ok(())
}

fn storage_culvert(
    out: &mut String,
    file: &Hdf5File,
    nodes: &Nodes,
    river: &str,
    reach: &str,
    section: &Section<'_>,
) -> R<usize> {
    let body = section.body;
    let parts = fields(value(body, "Lateral Weir End")?);
    let ["", "", "", storage] = parts.as_slice() else {
        return Err(invalid("pump lateral outlet must bind to storage").into());
    };
    if value(body, "Lateral Weir Pos")? != "3" || value(body, "Lateral Weir Flap Gates")? != "0" {
        return Err(invalid("unsupported pump lateral weir settings").into());
    }
    let count = value(body, "Lateral Weir SE")?.parse::<usize>()?;
    let table = file.dataset("/Geometry/Structures/Default Weir Connectivity")?;
    let binding_count = usize::try_from(
        *table
            .shape()
            .first()
            .ok_or_else(|| invalid("missing pump weir bindings"))?,
    )?;
    let headwater = headwater_bindings(file, 0, [river, reach, section.station], binding_count)?;
    let target = nodes.named(storage, "Storage Area")?;
    node_header(out, 6, reach, section, None)?;
    columns(
        out,
        &[
            "F",
            numeric(value(body, "Lateral Weir Coef")?),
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
            "2",
            &count.to_string(),
            "T",
            "4",
            numeric(value(body, "Lateral Weir Distance")?),
            "F",
            "0",
            "F",
            ".02",
            "T",
            "F",
            "F",
            "F",
            "",
            "",
            numeric(value(body, "Lateral Weir WD")?),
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
            &target.to_string(),
            "F",
            "0",
            "F",
            "F",
            "F",
            "0",
            "0",
            "T",
            &headwater.len().to_string(),
            "0",
            "F",
        ],
    )?;
    let pairs = headwater
        .into_iter()
        .flat_map(|(node, distance)| [node.to_string(), distance.to_string()])
        .collect::<Vec<_>>();
    for row in pairs.chunks(10) {
        columns(out, &row.iter().map(String::as_str).collect::<Vec<_>>())?;
    }
    for row in fixed_fields(body, "Lateral Weir SE", count * 2, 10, 8)?.chunks(10) {
        columns(out, row)?;
    }
    out.push_str(" 3.4E+38\nSection - Gate Data\n");
    culvert(out, body, "LW Culv", "LW Culv Bottom n", "1", false)?;
    Ok(count)
}

pub(crate) fn compile(sources: &ProjectSources) -> R<Vec<u8>> {
    let geometry = read_ras_text(&sources.geometry)?;
    let plan = read_ras_text(&sources.plan)?;
    let flow = read_ras_text(&sources.unsteady)?;
    let inline = variant(&flow) == Variant::InlineRules;
    let (network, pump) = geometry
        .split_once("\nPump Station=")
        .ok_or_else(|| invalid("missing geometry pump station"))?;
    let (pump_header, pump) = pump
        .split_once('\n')
        .ok_or_else(|| invalid("missing pump station body"))?;
    let pump_fields = fields(pump_header);
    let name = pump_fields
        .first()
        .filter(|name| !name.is_empty() && name.len() <= 16)
        .ok_or_else(|| invalid("invalid pump station name"))?;
    let mut storage = network.split("\nStorage Area=");
    let reach_body = storage
        .next()
        .ok_or_else(|| invalid("missing pump reach records"))?;
    let areas = storage
        .map(|area| {
            let (header, body) = area
                .split_once('\n')
                .ok_or_else(|| invalid("missing pump storage area body"))?;
            let (name, _) = header
                .split_once(',')
                .ok_or_else(|| invalid("missing pump storage area name"))?;
            Ok((name.trim(), body))
        })
        .collect::<R<Vec<_>>>()?;
    let reach_id = fields(value(reach_body, "River Reach")?);
    let [river, reach] = reach_id.as_slice() else {
        return Err(invalid("expected one pump reach").into());
    };
    if areas.len() != usize::from(!inline) {
        return Err(invalid("unexpected pump storage count").into());
    }
    let sections = sections(reach_body)?;
    let expected_kind = if inline { 5 } else { 6 };
    if sections
        .iter()
        .filter(|(kind, _)| *kind == expected_kind)
        .count()
        != 1
        || sections
            .iter()
            .any(|(kind, _)| ![1, expected_kind].contains(kind))
        || sections.first().is_none_or(|(kind, _)| *kind != 1)
        || sections.last().is_none_or(|(kind, _)| *kind != 1)
    {
        return Err(invalid("unsupported pump reach topology").into());
    }
    let initial_opening = if inline {
        let gate = fields(value(&flow, "Rule Gate Data")?);
        let [_, _, _, opening, _, _] = gate.as_slice() else {
            return Err(invalid("invalid pump gate opening controls").into());
        };
        Some(*opening)
    } else {
        None
    };
    let keys = sections
        .iter()
        .filter(|(kind, _)| *kind == 1)
        .map(|(_, section)| [*river, *reach, section.station])
        .collect::<Vec<_>>();
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let nodes = Nodes::read(&file)?;
    let tables = table_attributes(&file, &keys)?;
    let centerline = polylines(&file, "/Geometry/River Centerlines", 1)?;
    let cutlines = polylines(&file, "/Geometry/Cross Sections", keys.len())?;
    let first = areas.len() + 2;
    let last = first + sections.len() - 1;
    let mut out_body = String::new();
    let mut previous_xs = String::new();
    let mut previous_roughness = 0;
    let mut coeffs = Vec::new();
    let mut previous_coeff = None;
    let mut roughness = 0;
    let mut terrain = 0;
    let mut xs_index = 0;
    for (position, (kind, section)) in sections.iter().enumerate() {
        if *kind == 6 {
            roughness += storage_culvert(&mut out_body, &file, &nodes, river, reach, section)?;
        } else if *kind == 5 {
            let approach = previous_xs
                .find(XS_ROUGHNESS)
                .ok_or_else(|| invalid("missing upstream pump gate section"))?;
            terrain += write_inline(
                &mut out_body,
                reach,
                section,
                &sections[position - 1].1,
                &previous_xs[approach..],
                GateOpening::RuleInitial(
                    initial_opening.ok_or_else(|| invalid("missing pump gate opening"))?,
                ),
            )?;
            roughness += previous_roughness;
        } else {
            let parts = fields(value(section.body, "Exp/Cntr")?);
            let [expansion, contraction] = parts.as_slice() else {
                return Err(invalid("invalid pump expansion coefficients").into());
            };
            let pair = [*contraction, *expansion];
            if previous_coeff != Some(pair) {
                coeffs.extend([
                    numeric(contraction).to_owned(),
                    numeric(expansion).to_owned(),
                    (first + position).to_string(),
                ]);
                previous_coeff = Some(pair);
            }
            previous_xs.clear();
            let normalized = normalize_manning(section.body)?;
            let authored_xs = Section {
                body: &normalized,
                ..*section
            };
            let (_, z) = cross_section(
                &mut previous_xs,
                reach,
                &authored_xs,
                intersection(&cutlines[xs_index], &centerline[0])?,
                tables[xs_index],
            )?;
            out_body.push_str(&previous_xs);
            previous_roughness = active_roughness(&previous_xs)?;
            roughness += previous_roughness;
            terrain += z;
            xs_index += 1;
        }
    }
    if inline {
        // Legacy capacity reserved by the inline weir and its single gate group.
        roughness += 7;
    }
    let mut out = String::new();
    writeln!(
        out,
        "{BANNER}\nSection - Arrays Sizes\n{:<64}",
        value(&plan, "Short Identifier")?
    )?;
    let storage = areas.len().to_string();
    let inline_count = usize::from(inline).to_string();
    let initial_capacity = (2 * areas.len() + 1).to_string();
    let last_label = last.to_string();
    columns(
        &mut out,
        &[
            "1",
            &initial_capacity,
            "0",
            &roughness.to_string(),
            &terrain.to_string(),
            "F",
        ],
    )?;
    columns(
        &mut out,
        &[
            &last_label,
            &(last + areas.len() + 2).to_string(),
            "0",
            "0",
            "0",
            &storage,
            "1",
            "0",
        ],
    )?;
    columns(
        &mut out,
        &[
            "0",
            &inline_count,
            "0",
            "F",
            "T",
            &storage,
            "0",
            "0",
            &storage,
            "0",
            "0",
            "0",
        ],
    )?;
    columns(
        &mut out,
        &["0", "0", "F", "F", "0", "1", "0", "F", "0", "0", "F"],
    )?;
    columns(&mut out, &["0"])?;
    columns(
        &mut out,
        &[
            "1",
            &initial_capacity,
            "0",
            "F",
            "T",
            "F",
            "0",
            &last_label,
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
            records(&geometry, "Composite Channel Slope")
                .next()
                .unwrap_or("5"),
            "T",
            "F",
        ],
    )?;
    out.push_str("Section - Expansion and Contraction Coefficients\n");
    for row in coeffs.chunks(9) {
        columns(
            &mut out,
            &row.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    out.push_str(concat!(
        "Section - Job Control\n       1       1       1       F       F       1\n",
        "Section - Junction Information\nSection - Reach Boundaries\n"
    ));
    writeln!(
        out,
        "       T       T{first:>8}{last:>8}{:8}{river:<16}       F       F",
        ""
    )?;
    out.push_str(concat!(
        "Section - Encroachment Data\nSection - Observed Water Surface Data\n",
        "Section - Roughness Change Factors\nSection - Breach Data\n"
    ));
    let closed = areas
        .iter()
        .map(|(name, body)| Ok((*name, close_storage_outline(body)?)))
        .collect::<R<Vec<_>>>()?;
    let storage_records = closed
        .iter()
        .map(|(name, body)| (*name, body.as_ref()))
        .collect::<Vec<_>>();
    storage_areas(&mut out, &storage_records)?;
    out.push_str("Section - Storage Area Connection Data\n");
    pump_station(&mut out, name, pump, &nodes)?;
    out.push_str("Section - River Reach Data\n");
    out.push_str(&out_body);
    Ok(out.replace('\n', "\r\n").into_bytes())
}
