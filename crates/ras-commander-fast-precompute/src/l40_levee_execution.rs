//! Legacy execution records for the stock L40 levee plan.

use crate::{
    R, invalid,
    junction_execution::{intersection, polylines, table_attributes},
    l40_levee_plan::fields,
    source::ProjectSources,
    stock_1d::BANNER,
    stock_1d_execution::{Section, columns, cross_section, fixed_fields, node_header, numeric},
    three_reaches_execution::{headwater_bindings, legacy_number},
    three_reaches_x_sections::normalize_manning,
    value,
};
use hdf5_reader::Hdf5File;
use std::{fmt::Write, fs};

fn area_index(areas: &[(&str, &str)], name: &str) -> R<String> {
    areas
        .iter()
        .position(|(area, _)| *area == name)
        .map(|i| (i + 1).to_string())
        .ok_or_else(|| invalid("unknown L40 lateral or connection endpoint").into())
}

fn storage(out: &mut String, name: &str, body: &str) -> R<()> {
    if value(body, "Storage Area Type")? != "1" || value(body, "Storage Area Is2D")? != "0" {
        return Err(invalid("expected an L40 storage volume-elevation curve").into());
    }
    let nvol: usize = value(body, "Storage Area Vol Elev")?.parse()?;
    let npts: usize = value(body, "Storage Area Surface Line")?.parse()?;
    let volumes = fixed_fields(body, "Storage Area Vol Elev", nvol * 2, 10, 8)?;
    let vertices = fixed_fields(body, "Storage Area Surface Line", npts * 3, 3, 16)?;
    if nvol < 2 || npts < 4 || vertices[..2] != vertices[(npts - 1) * 3..(npts - 1) * 3 + 2] {
        return Err(invalid("invalid L40 storage geometry").into());
    }
    let points = vertices.chunks_exact(3).collect::<Vec<_>>();
    let coords = points
        .iter()
        .map(|p| Ok((p[0].parse::<f64>()?, p[1].parse::<f64>()?)))
        .collect::<R<Vec<_>>>()?;
    let area: f64 = coords
        .windows(2)
        .map(|pair| pair[0].0 * pair[1].1 - pair[1].0 * pair[0].1)
        .sum();
    if !area.is_finite() || area >= 0.0 {
        return Err(invalid("expected a clockwise L40 storage ring").into());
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

fn connection(out: &mut String, record: &str, areas: &[(&str, &str)]) -> R<()> {
    let (header, body) = record
        .split_once('\n')
        .ok_or_else(|| invalid("missing L40 connection body"))?;
    let (name, _) = header
        .split_once(',')
        .ok_or_else(|| invalid("invalid L40 connection name"))?;
    if value(body, "Conn Routing Type")? != "1"
        || value(body, "Conn Use RC Family")? != "False"
        || value(body, "Conn Weir Is Ogee")? != "0"
        || value(body, "Connection Culv").is_ok()
    {
        return Err(invalid("unsupported L40 storage connection").into());
    }
    let upstream = area_index(areas, value(body, "Connection Up SA")?)?;
    let downstream = area_index(areas, value(body, "Connection Dn SA")?)?;
    writeln!(
        out,
        "Section - Storage Area Connection Data\nConn  10{:56}{:<16}",
        "",
        name.trim()
    )?;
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
            "F",
            "F",
            "F",
            "F",
            "F",
        ],
    )?;
    let count: usize = value(body, "Conn Weir SE")?.parse()?;
    if count != 2 {
        return Err(invalid("unexpected L40 connection crest count").into());
    }
    out.push_str("Section - Gate Data\n       1       F\n");
    columns(out, &[&count.to_string()])?;
    columns(out, &fixed_fields(body, "Conn Weir SE", count * 2, 10, 8)?)?;
    out.push_str(concat!(
        "Section - XS Manning's/Roughness Data\n       0       F       F       0\n",
        "                                       F       F                       F       F      .1      .3                \n",
        "       0       0       F\n       0       F\n                       0\n",
    ));
    Ok(())
}

fn lateral(
    out: &mut String,
    file: &Hdf5File,
    river: &str,
    reach: &str,
    section: &Section<'_>,
    areas: &[(&str, &str)],
    structure: usize,
    expected_bindings: usize,
) -> R<()> {
    let body = section.body;
    let ["", "", "", name] = fields(value(body, "Lateral Weir End")?)? else {
        return Err(invalid("expected an L40 storage-connected lateral weir").into());
    };
    if value(body, "Lateral Weir Flap Gates")? != "0"
        || value(body, "Lateral Weir Type")? != "0"
        || value(body, "Lateral Weir TW Multiple XS")? != "0"
        || value(body, "LW Culv").is_ok()
    {
        return Err(invalid("unexpected L40 lateral weir settings").into());
    }
    let area = area_index(areas, name)?;
    let count: usize = value(body, "Lateral Weir SE")?.parse()?;
    let profile = fixed_fields(body, "Lateral Weir SE", count * 2, 10, 8)?;
    let bindings = headwater_bindings(
        file,
        structure,
        [river, reach, section.station],
        expected_bindings,
    )?;
    let coefficient = value(body, "Lateral Weir Coef")?;
    node_header(out, 6, reach, section, None)?;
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
            "4",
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
    for row in profile.chunks(10) {
        columns(out, row)?;
    }
    out.push_str(" 3.4E+38\nSection - Gate Data\n");
    Ok(())
}

pub(crate) fn compile(sources: &ProjectSources) -> R<Vec<u8>> {
    let plan = fs::read_to_string(&sources.plan)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let (geometry_body, connection_body) = geometry
        .split_once("\nConnection=")
        .ok_or_else(|| invalid("missing L40 storage connection"))?;
    if connection_body.contains("\nConnection=") {
        return Err(invalid("expected one L40 storage connection").into());
    }
    let mut area_blocks = geometry_body.split("\nStorage Area=");
    let channel = area_blocks
        .next()
        .ok_or_else(|| invalid("missing L40 reach"))?;
    let areas = area_blocks
        .map(|record| {
            let (header, body) = record
                .split_once('\n')
                .ok_or_else(|| invalid("missing L40 storage body"))?;
            let (name, _) = header
                .split_once(',')
                .ok_or_else(|| invalid("invalid L40 storage name"))?;
            Ok((name.trim(), body))
        })
        .collect::<R<Vec<_>>>()?;
    let [river, reach] = fields(value(channel, "River Reach")?)?;
    let mut sections = Vec::new();
    let mut locations = Vec::new();
    for record in channel.split("\nType RM Length L Ch R =").skip(1) {
        let (header, body) = record
            .split_once('\n')
            .ok_or_else(|| invalid("missing L40 node body"))?;
        let [kind @ ("1" | "6"), station, left, middle, right] = fields(header)? else {
            return Err(invalid("unsupported L40 node type").into());
        };
        if kind == "1" {
            locations.push([river, reach, station]);
        }
        sections.push((
            kind,
            Section {
                station,
                lengths: [left, middle, right],
                body,
            },
        ));
    }
    if areas.len() != 2 || locations.len() != 7 || sections.len() != 10 {
        return Err(invalid("unexpected stock L40 execution topology").into());
    }
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let tables = table_attributes(&file, &locations)?;
    let centerline = polylines(&file, "/Geometry/River Centerlines", 1)?;
    let cutlines = polylines(&file, "/Geometry/Cross Sections", locations.len())?;
    let first = areas.len() + 2;
    let last = first + sections.len() - 1;
    let mut previous = None;
    let (mut roughness, mut elevations) = (0, 0);
    let mut coefficients = Vec::new();
    let mut nodes = String::new();
    let mut xs = 0;
    let mut structure = 0;
    for (index, (kind, section)) in sections.iter().enumerate() {
        if *kind == "6" {
            lateral(
                &mut nodes,
                &file,
                river,
                reach,
                section,
                &areas,
                structure,
                [3, 6, 2][structure],
            )?;
            structure += 1;
            continue;
        }
        let raw = value(section.body, "Exp/Cntr")?;
        if previous != Some(raw) {
            let [expansion, contraction] = fields(raw)?;
            coefficients.extend([
                numeric(contraction).to_owned(),
                numeric(expansion).to_owned(),
                (first + index).to_string(),
            ]);
            previous = Some(raw);
        }
        let normalized = normalize_manning(section.body)?;
        let encoded = Section {
            body: &normalized,
            ..*section
        };
        let (n, z) = cross_section(
            &mut nodes,
            reach,
            &encoded,
            intersection(&cutlines[xs], &centerline[0])?,
            tables[xs],
        )?;
        let [authored, _, _] = fields(value(section.body, "#Mann")?)?;
        roughness += authored.parse::<usize>()?;
        elevations += z;
        if n == 0 {
            return Err(invalid("missing L40 execution roughness").into());
        }
        xs += 1;
    }
    let mut out = String::new();
    writeln!(
        out,
        "{BANNER}\nSection - Arrays Sizes\n{:<64}",
        value(&plan, "Short Identifier")?
    )?;
    let changes = (coefficients.len() / 3).to_string();
    // The SA connection uses the same reserve entries as the stock Beaver
    // storage connection. Its crest is included in the synthetic section space.
    columns(
        &mut out,
        &[
            "1",
            &changes,
            "0",
            &(roughness + 5).to_string(),
            &(elevations + 4).to_string(),
            "F",
        ],
    )?;
    let last_text = last.to_string();
    let laterals = structure.to_string();
    columns(
        &mut out,
        &[
            &last_text,
            &(last + structure + 2).to_string(),
            "0",
            "1",
            "0",
            "0",
            &(structure + 1).to_string(),
            "0",
        ],
    )?;
    columns(
        &mut out,
        &[
            "0",
            "1",
            "0",
            "F",
            "T",
            &laterals,
            "0",
            "0",
            &areas.len().to_string(),
            "0",
            "0",
            "0",
        ],
    )?;
    columns(
        &mut out,
        &["1", "0", "F", "F", "0", "0", "0", "F", "0", "0", "F"],
    )?;
    columns(&mut out, &["0"])?;
    columns(
        &mut out,
        &[
            "1",
            &changes,
            "0",
            "F",
            "T",
            "F",
            "0",
            &last_text,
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
            value(&geometry, "Composite Channel Slope")?,
            "T",
            "F",
        ],
    )?;
    out.push_str("Section - Expansion and Contraction Coefficients\n");
    for row in coefficients.chunks(9) {
        columns(
            &mut out,
            &row.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    out.push_str(concat!(
        "Section - Job Control\n       1       1       1       F       F       1\n",
        "Section - Junction Information\nSection - Reach Boundaries\n",
    ));
    writeln!(
        out,
        "       T       T{first:>8}{last:>8}{:8}{river:<16}       F       F",
        ""
    )?;
    out.push_str(concat!(
        "Section - Encroachment Data\nSection - Observed Water Surface Data\n",
        "Section - Roughness Change Factors\nSection - Breach Data\nSection - Storage Area Data\n",
    ));
    for &(name, body) in &areas {
        storage(&mut out, name, body)?;
    }
    connection(&mut out, connection_body, &areas)?;
    out.push_str("Section - Pump Station Data\nSection - River Reach Data\n");
    out.push_str(&nodes);
    Ok(out.replace('\n', "\r\n").into_bytes())
}
