//! Legacy execution records for the three stock Hager lateral-weir crests.

use crate::{
    R,
    geometry_source::{compound, trim_field},
    invalid,
    junction_execution::{float_offset, intersection, polylines, table_attributes},
    source::ProjectSources,
    stock_1d::BANNER,
    stock_1d_execution::{
        Section, columns, cross_section_with_roughness, fixed_fields, node_header, numeric,
    },
    value,
};
use hdf5_reader::Hdf5File;
use std::{fmt::Write, fs};

fn headwater(file: &Hdf5File, nodes: &[(&str, Section<'_>)]) -> R<Vec<String>> {
    let dataset = file.dataset("/Geometry/Structures/Default Weir Connectivity")?;
    let size = dataset.raw_element_size()?;
    let (_, side, side_width) = compound(&dataset, "HW/TW")?;
    let (_, station, station_width) = compound(&dataset, "RS/FP")?;
    let distance = float_offset(&dataset, "Station")?;
    let raw = dataset.read_raw_bytes()?;
    if size == 0 || raw.is_empty() || !raw.len().is_multiple_of(size) {
        return Err(invalid("invalid Hager headwater connectivity").into());
    }
    let mut fields = Vec::new();
    for row in raw.chunks_exact(size) {
        if trim_field(&row[side..side + side_width])? != "HW" {
            return Err(invalid("Hager layout requires headwater bindings only").into());
        }
        let station = trim_field(&row[station..station + station_width])?;
        let node = nodes
            .iter()
            .position(|(kind, section)| *kind == "1" && section.station == station)
            .ok_or_else(|| invalid("missing Hager headwater cross section"))?;
        let distance = f32::from_le_bytes(row[distance..distance + 4].try_into()?);
        if !distance.is_finite() || distance < 0.0 {
            return Err(invalid("invalid Hager headwater distance").into());
        }
        fields.extend([(node + 1).to_string(), distance.to_string()]);
    }
    Ok(fields)
}

fn lateral_weir(
    out: &mut String,
    file: &Hdf5File,
    nodes: &[(&str, Section<'_>)],
    reach: &str,
    section: &Section<'_>,
) -> R<()> {
    let body = section.body;
    let hager: Vec<_> = value(body, "Lateral Weir Hagers EQN")?
        .split(',')
        .map(str::trim)
        .collect();
    let &["1", coef, height, slope, "", ref radius @ ..] = hager.as_slice() else {
        return Err(invalid("unsupported Hager equation fields").into());
    };
    let radius = match radius {
        [] | [""] => "10",
        [radius] => *radius,
        _ => return Err(invalid("unexpected Hager equation field count").into()),
    };
    let ogee = value(body, "Lateral Weir Is Ogee").ok() == Some("-1");
    let sharp = value(body, "Lateral Weir Is Sharp").ok() == Some("-1");
    let flag = |enabled| if enabled { "T" } else { "F" };
    let design_head = if ogee {
        value(body, "Lateral Weir Design EG")?
    } else {
        ""
    };
    let attrs = file.dataset("/Geometry/Structures/Attributes")?;
    let size = attrs.raw_element_size()?;
    let max_submergence = float_offset(&attrs, "Weir Max Submergence")?;
    let raw = attrs.read_raw_bytes()?;
    if raw.len() != size {
        return Err(invalid("unexpected Hager structure table").into());
    }
    let max_submergence = format!(
        "{:.2}",
        f32::from_le_bytes(raw[max_submergence..max_submergence + 4].try_into()?)
    );
    let binding = headwater(file, nodes)?;
    let crest_count: usize = value(body, "Lateral Weir SE")?.parse()?;
    let crest = fixed_fields(body, "Lateral Weir SE", crest_count * 2, 10, 8)?;
    node_header(out, 6, reach, section, None)?;
    columns(
        out,
        &[
            flag(ogee),
            value(body, "Lateral Weir Coef")?,
            numeric(&max_submergence),
            "F",
            "",
            design_head,
            "F",
            flag(sharp),
            flag(!sharp && !ogee),
            "F",
        ],
    )?;
    let ws_criteria = flag(value(body, "Lateral Weir WSCriteria")? == "-1");
    // The 7.0.2 free-outflow record uses no tailwater node, gate, or culvert.
    columns(
        out,
        &[
            coef,
            value(body, "Lateral Weir Pos")?,
            "T",
            "3",
            "0",
            "F",
            "0",
            ws_criteria,
            ".02",
            "F",
            "T",
            "T",
            "F",
            height,
            numeric(slope),
            radius,
            "",
            "F",
            "F",
            "0",
        ],
    )?;
    columns(
        out,
        &[
            "F",
            "0",
            "F",
            "0",
            "F",
            "F",
            "F",
            "0",
            "0",
            "T",
            &(binding.len() / 2).to_string(),
            "0",
            "F",
        ],
    )?;
    columns(out, &[value(body, "Lateral Weir Distance")?])?;
    columns(out, &binding.iter().map(String::as_str).collect::<Vec<_>>())?;
    for row in crest.chunks(10) {
        columns(out, row)?;
    }
    out.push_str(" 3.4E+38\nSection - Gate Data\n");
    Ok(())
}

pub(crate) fn compile(sources: &ProjectSources) -> R<Vec<u8>> {
    let plan = fs::read_to_string(&sources.plan)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let (river, reach) = value(&geometry, "River Reach")?
        .split_once(',')
        .map(|(river, reach)| (river.trim(), reach.trim()))
        .ok_or_else(|| invalid("missing Hager river reach"))?;
    let nodes = geometry
        .split("\nType RM Length L Ch R =")
        .skip(1)
        .map(|node| {
            let (header, body) = node
                .split_once('\n')
                .ok_or_else(|| invalid("missing Hager node"))?;
            let fields: Vec<_> = header.split(',').map(str::trim).collect();
            let &[kind @ ("1" | "6"), station, left, channel, right] = fields.as_slice() else {
                return Err(invalid("unsupported Hager node type").into());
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
    let stations: Vec<_> = nodes
        .iter()
        .filter(|(kind, _)| *kind == "1")
        .map(|(_, section)| [river, reach, section.station])
        .collect();
    if nodes.len() != stations.len() + 1 || stations.is_empty() {
        return Err(invalid("expected a cross-section reach with one Hager lateral weir").into());
    }
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let tables = table_attributes(&file, &stations)?;
    let centerline = polylines(&file, "/Geometry/River Centerlines", 1)?;
    let cutlines = polylines(&file, "/Geometry/Cross Sections", stations.len())?;
    let mut records = String::new();
    let mut xs_index = 0;
    let mut roughness_count = 0;
    let mut elevation_count = 0;
    let coefficients = value(nodes[0].1.body, "Exp/Cntr")?;
    for (kind, section) in &nodes {
        if *kind == "6" {
            lateral_weir(&mut records, &file, &nodes, reach, section)?;
            continue;
        }
        if value(section.body, "Exp/Cntr")? != coefficients {
            return Err(invalid("multiple Hager expansion and contraction coefficients").into());
        }
        let (roughness, elevations) = cross_section_with_roughness(
            &mut records,
            reach,
            section,
            intersection(&cutlines[xs_index], &centerline[0])?,
            tables[xs_index],
            true,
        )?;
        xs_index += 1;
        roughness_count += roughness;
        elevation_count += elevations;
    }
    let mut out = String::new();
    writeln!(
        out,
        "{BANNER}\nSection - Arrays Sizes\n{:<64}",
        value(&plan, "Short Identifier")?
    )?;
    columns(
        &mut out,
        &[
            "1",
            "1",
            "0",
            &roughness_count.to_string(),
            &elevation_count.to_string(),
            "F",
        ],
    )?;
    let last = nodes.len().to_string();
    let hydraulic_count = (nodes.len() + 1).to_string();
    columns(
        &mut out,
        &[&last, &hydraulic_count, "0", "0", "0", "0", "1", "0"],
    )?;
    columns(
        &mut out,
        &["0", "0", "0", "F", "T", "1", "0", "0", "0", "0", "0", "0"],
    )?;
    columns(
        &mut out,
        &["0", "0", "F", "F", "0", "0", "0", "F", "0", "0", "F"],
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
            &last,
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
    out.push_str("Section - Expansion and Contraction Coefficients\n");
    let (expansion, contraction) = coefficients
        .split_once(',')
        .ok_or_else(|| invalid("invalid Hager expansion and contraction coefficients"))?;
    columns(
        &mut out,
        &[numeric(contraction.trim()), numeric(expansion.trim()), "1"],
    )?;
    out.push_str(concat!(
        "Section - Job Control\n       1       1       1       F       F       1\n",
        "Section - Junction Information\nSection - Reach Boundaries\n",
    ));
    writeln!(
        out,
        "       T       T       1{last:>8}{:8}{river:<16}       F       F",
        ""
    )?;
    out.push_str(concat!(
        "Section - Encroachment Data\nSection - Observed Water Surface Data\n",
        "Section - Roughness Change Factors\nSection - Breach Data\n",
        "Section - Storage Area Data\nSection - Storage Area Connection Data\n",
        "Section - Pump Station Data\nSection - River Reach Data\n",
    ));
    out.push_str(&records);
    Ok(out.replace('\n', "\r\n").into_bytes())
}
