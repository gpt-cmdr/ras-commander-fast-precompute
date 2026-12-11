//! Authored execution records for the coupled Bald Eagle g08 solver network.

use super::{AREA, NODES, parts, records};
use crate::{
    R,
    bald_eagle_g01::Release,
    geometry_source::{self, compound, trim_field},
    invalid,
    junction_execution::{float_offset, intersection, polylines, table_attributes},
    junction_hdf,
    source::ProjectSources,
    stock_1d_execution::{Section, columns, cross_section, fixed_fields, numeric},
    value,
};
use hdf5_reader::Hdf5File;
use std::{collections::BTreeMap, fmt::Write, fs};

#[path = "bald_eagle_p15_profiles.rs"]
pub(crate) mod profiles;
use profiles::Point;

const ROUGHNESS: &str = "Section - XS Manning's/Roughness Data\n";

pub(crate) fn fixed_row<const N: usize>(row: Option<&str>, width: usize) -> R<[&str; N]> {
    let row = row.ok_or_else(|| invalid("missing p15 positional record"))?;
    if !row.is_ascii() || row.len() != width * N {
        return Err(invalid("incorrect p15 positional record width").into());
    }
    Ok(std::array::from_fn(|i| {
        row[i * width..(i + 1) * width].trim()
    }))
}

pub(crate) struct Node<'a> {
    pub(crate) kind: u8,
    pub(crate) section: Section<'a>,
}

pub(crate) fn nodes(channel: &str) -> R<Vec<Node<'_>>> {
    channel
        .split("\nType RM Length L Ch R =")
        .skip(1)
        .map(|block| {
            let (header, body) = block
                .split_once('\n')
                .ok_or_else(|| invalid("missing p15 river node record"))?;
            let row = parts(header);
            let &[
                kind @ ("1" | "3" | "5" | "6"),
                station,
                left,
                channel,
                right,
            ] = row.as_slice()
            else {
                return Err(invalid("unqualified p15 river node type").into());
            };
            Ok(Node {
                kind: kind.parse()?,
                section: Section {
                    station,
                    lengths: [left, channel, right],
                    body,
                },
            })
        })
        .collect()
}

fn properties(section: &Section<'_>, generated: &str) -> R<String> {
    let tail = generated
        .split_once(ROUGHNESS)
        .ok_or_else(|| invalid("missing p15 section roughness"))?
        .1;
    let mut tail = format!("{ROUGHNESS}{tail}");
    let start = tail[..tail.len() - 1]
        .rfind('\n')
        .ok_or_else(|| invalid("missing p15 HTab row"))?
        + 1;
    tail.truncate(start);
    if let Some(mode) = records(section.body, "#XS Ineff").next() {
        if parts(mode) != ["1", "-1"] || !tail.ends_with("       0       F\n") {
            return Err(invalid("unsupported p15 ineffective area").into());
        }
        tail.truncate(tail.len() - "       0       F\n".len());
        let ordinates = fixed_fields(section.body, "#XS Ineff", 3, 3, 8)?;
        let permanent = fixed_fields(section.body, "Permanent Ineff", 1, 1, 8)?;
        columns(&mut tail, &["1", "F"])?;
        columns(
            &mut tail,
            &[ordinates[0], ordinates[1], ordinates[2], permanent[0]],
        )?;
    }
    let table = parts(value(section.body, "XS HTab Starting El and Incr")?);
    columns(&mut tail, &table)?;
    Ok(tail)
}

fn coalesce_roughness(body: &str) -> R<(String, usize)> {
    let roughness = value(body, "#Mann")?;
    let settings = parts(roughness);
    let &[count, "0", "0"] = settings.as_slice() else {
        return Err(invalid("unsupported p15 Manning settings").into());
    };
    let count: usize = count.parse()?;
    let raw = fixed_fields(body, "#Mann", count * 3, 9, 8)?;
    let mut active: Vec<&[&str]> = Vec::new();
    for row in raw.chunks_exact(3) {
        if active.last().is_some_and(|item| item[0] == row[0]) {
            active.pop();
        }
        active.push(row);
    }
    let (prefix, records) = body
        .split_once("\n#Mann=")
        .ok_or_else(|| invalid("missing p15 roughness record"))?;
    let mut normalized = format!("{prefix}\n#Mann={},0,0\n", active.len());
    for row in active.chunks(3) {
        columns(&mut normalized, &row.concat())?;
    }
    for record in records.lines().skip(1 + count.div_ceil(3)) {
        writeln!(normalized, "{record}")?;
    }
    Ok((normalized, count))
}

pub(crate) fn cross_record(
    section: &Section<'_>,
    reach: &str,
    xy: [f64; 2],
    table: (f32, f32, i32),
) -> R<(String, String, usize, usize)> {
    let clean;
    let (body, authored_roughness) = coalesce_roughness(section.body)?;
    let render_body = if body.contains("\n#XS Ineff=") {
        clean = body
            .lines()
            .filter(|line| !line.starts_with("#XS Ineff="))
            .collect::<Vec<_>>()
            .join("\n");
        clean.as_str()
    } else {
        body.as_str()
    };
    let renderer = Section {
        body: render_body,
        ..*section
    };
    let mut out = String::new();
    let (_, elevations) = cross_section(&mut out, reach, &renderer, xy, table)?;
    let name = records(section.body, "Node Name")
        .next()
        .unwrap_or("")
        .trim();
    let name_at = 64;
    out.replace_range(name_at..name_at + 16, &format!("{name:<16}"));
    let props = properties(section, &out)?;
    let marker = out
        .find(ROUGHNESS)
        .ok_or_else(|| invalid("missing p15 cross section properties"))?;
    out.truncate(marker);
    out.push_str(&props);
    Ok((out, props, authored_roughness, elevations))
}

pub(crate) fn structure_header(
    out: &mut String,
    kind: u8,
    reach: &str,
    section: &Section<'_>,
) -> R<()> {
    let name = records(section.body, "Node Name")
        .next()
        .unwrap_or("")
        .trim();
    writeln!(
        out,
        "NODE   {kind}{reach:<16}{:<8}{:24}       0{name:<16}",
        section.station, ""
    )?;
    Ok(())
}

pub(crate) fn structure_record<'a>(
    body: &'a str,
    marker: &str,
) -> R<impl Iterator<Item = &'a str>> {
    let mut lines = body.lines();
    lines
        .find(|line| line.starts_with(marker))
        .ok_or_else(|| invalid(marker))?;
    Ok(lines)
}

pub(crate) fn synthetic(out: &mut String, points: &[Point], properties: &str) -> R<()> {
    out.push_str("       1       F\n");
    profiles::profile(out, points)?;
    out.push_str(properties);
    Ok(())
}

pub(crate) fn inline_dam(
    out: &mut String,
    reach: &str,
    section: &Section<'_>,
    upstream: &Section<'_>,
    props: &str,
) -> R<()> {
    let count: usize = value(section.body, "#Inline Weir SE")?.parse()?;
    let crest = profiles::points(&fixed_fields(
        section.body,
        "#Inline Weir SE",
        count * 2,
        10,
        8,
    )?)?;
    let (body, ground) = (section.body, profiles::terrain(upstream.body)?);
    let name_header =
        "IW Gate Name Wd,H,Inv,GCoef,Exp_T,Exp_O,Exp_H,Type,WCoef,Is_Ogee,SpillHt,DesHd,#Openings";
    let mut settings = structure_record(
        body,
        "IW Dist,WD,Coef,Skew,MaxSub,Min_El,Is_Ogee,SpillHt,DesHd",
    )?;
    let weir = parts(
        settings
            .next()
            .ok_or_else(|| invalid("missing p15 ogee dam settings"))?,
    );
    let &[
        distance,
        width,
        coef,
        "0",
        submerged,
        "",
        "-1",
        _,
        head,
        _,
        _,
        "",
    ] = weir.as_slice()
    else {
        return Err(invalid("expected a p15 unskewed ogee dam").into());
    };
    if settings.next() != Some(name_header) || value(body, "IW Pilot Flow")? != "0" {
        return Err(invalid("expected p15 inline gate and no pilot flow").into());
    }
    let gate = parts(
        settings
            .next()
            .ok_or_else(|| invalid("missing p15 gate geometry"))?,
    );
    let &[
        name,
        wide,
        height,
        invert,
        gate_coef,
        trunnion,
        opening_exp,
        head_exp,
        "0",
        weir_coef,
        "0",
        "",
        "",
        "2",
        "0",
        orifice,
        orifice_enabled @ ("0" | "1"),
        _,
        "",
        "0",
        "0",
        "0",
        "0",
    ] = gate.as_slice()
    else {
        return Err(invalid("unqualified p15 gate configuration").into());
    };
    let stations: [&str; 2] = fixed_row(settings.next(), 8)?;
    structure_header(out, 5, reach, section)?;
    columns(
        out,
        &[
            "T",
            coef,
            numeric(submerged),
            "F",
            "",
            head,
            "F",
            "F",
            "F",
            "F",
        ],
    )?;
    let downstream =
        upstream.lengths[1].parse::<f32>()? - distance.parse::<f32>()? - width.parse::<f32>()?;
    columns(
        out,
        &[
            "T",
            "1",
            distance,
            width,
            &profiles::number(downstream),
            "F",
            "0",
            "F",
            "F",
            "F",
            "F",
            "F",
        ],
    )?;
    out.push_str("Section - Gate Data\n");
    write!(out, "{name:<16}")?;
    columns(
        out,
        &[
            height,
            wide,
            invert,
            numeric(orifice),
            if orifice_enabled == "1" { "T" } else { "F" },
            "2",
            "F",
            "F",
        ],
    )?;
    out.push_str("Section - Hydraulic Gate Computation Data\n");
    columns(
        out,
        &[
            "0",
            numeric(gate_coef),
            trunnion,
            opening_exp,
            numeric(head_exp),
            weir_coef,
            "",
            "F",
            "F",
            "F",
        ],
    )?;
    columns(out, &["F", "F", "F", "1", ""])?;
    out.push_str("Section - Gate Opening Data\n");
    columns(out, &["2", height])?;
    out.push_str("Section - Gate Centerline Data\n");
    columns(out, &["2"])?;
    columns(out, &stations)?;
    synthetic(out, &profiles::through_crest(&ground, &crest)?, props)
}

pub(crate) fn bridge(
    out: &mut String,
    reach: &str,
    section: &Section<'_>,
    approach: [&Section<'_>; 2],
    props: [&str; 2],
    plan: &str,
) -> R<()> {
    let body = section.body;
    let mut lines = structure_record(body, "Deck Dist Width WeirC")?;
    let settings = parts(
        lines
            .next()
            .ok_or_else(|| invalid("missing p15 bridge deck settings"))?,
    );
    let &[
        distance,
        width,
        coef,
        "0",
        "7",
        "7",
        "",
        "",
        submergence,
        "0",
        "2",
        "2",
        "",
        "",
    ] = settings.as_slice()
    else {
        return Err(invalid("unqualified p15 bridge deck settings").into());
    };
    let mut next_face = || -> R<(Vec<Point>, [Point; 2])> {
        let stations: [&str; 7] = fixed_row(lines.next(), 8)?;
        let high: [&str; 7] = fixed_row(lines.next(), 8)?;
        let low: [&str; 7] = fixed_row(lines.next(), 8)?;
        let top = profiles::points(
            &stations
                .into_iter()
                .zip(high)
                .flat_map(|(station, elevation)| [station, elevation])
                .collect::<Vec<_>>(),
        )?;
        let roof = profiles::points(&[stations[3], low[3], stations[4], low[4]])?;
        Ok((top, [roof[0], roof[1]]))
    };
    let faces = [next_face()?, next_face()?];
    let land = [
        profiles::terrain(approach[0].body)?,
        profiles::terrain(approach[1].body)?,
    ];
    let mut banks = [Vec::new(), Vec::new()];
    for (index, line) in body.lines().enumerate() {
        if line.strip_prefix("Abutment Skew #Up #Dn=").is_none() {
            continue;
        }
        let mut following = body.lines().skip(index + 1);
        for side in &mut banks {
            let stations: [&str; 2] = fixed_row(following.next(), 8)?;
            let elevations: [&str; 2] = fixed_row(following.next(), 8)?;
            side.push(profiles::points(&[
                stations[0],
                elevations[0],
                stations[1],
                elevations[1],
            ])?);
        }
    }
    let controls = parts(value(body, "BR Coef")?);
    let &[
        "-1",
        "0",
        "0",
        "",
        "0",
        "",
        "",
        pressure,
        "-1",
        "",
        method,
        "",
    ] = controls.as_slice()
    else {
        return Err(invalid("unsupported p15 bridge coefficients").into());
    };
    let piers = profiles::piers(body)?;
    structure_header(out, 3, reach, section)?;
    columns(
        out,
        &[
            "50",
            "50",
            "20",
            value(body, "BC HTab HWMax")?,
            "",
            "0",
            value(body, "BC HTab MaxFlow")?,
        ],
    )?;
    columns(out, &["T", "F", "F", "T"])?;
    for side in 0..2 {
        synthetic(
            out,
            &profiles::through_crest(&land[side], &faces[side].0)?,
            props[side],
        )?;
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
    let high_cord = faces[0]
        .1
        .iter()
        .chain(&faces[1].1)
        .map(|p| p.elevation)
        .fold(f32::NEG_INFINITY, f32::max);
    columns(
        out,
        &[
            "T",
            method,
            &profiles::number(high_cord),
            numeric(pressure),
            "",
            "T",
            numeric(value(plan, "Std Step Tol")?),
            numeric(value(plan, "Flow Tol Ratio")?),
            value(plan, "Num of Std Step Trials")?,
        ],
    )?;
    columns(out, &["T", "F", "F", "T", "F", "1", "F"])?;
    let downstream =
        approach[0].lengths[1].parse::<f32>()? - distance.parse::<f32>()? - width.parse::<f32>()?;
    columns(
        out,
        &[
            &profiles::number(downstream),
            width,
            distance,
            "T",
            "F",
            "T",
        ],
    )?;
    columns(out, &["", "", "F", "F"])?;
    for i in 0..2 {
        let [left, right] = banks[i].as_slice() else {
            return Err(invalid("expected two p15 bridge abutments per face").into());
        };
        let banks = [left.as_slice(), right.as_slice()];
        let roof = &faces[i].1;
        let opening = profiles::opening(&land[i], banks, roof)?;
        synthetic(out, &opening, props[i])?;
        columns(out, &["0"])?;
        let (opening_with_piers, centers) =
            profiles::opening_with_piers(&opening, roof, &piers, i)?;
        profiles::profile(out, &opening_with_piers)?;
        columns(out, &[&piers.len().to_string()])?;
        for row in centers.chunks(10) {
            columns(out, &row.iter().map(String::as_str).collect::<Vec<_>>())?;
        }
        profiles::profile(
            out,
            &[opening[0], roof[0], roof[1], opening[opening.len() - 1]],
        )?;
    }
    columns(out, &[&piers.len().to_string()])?;
    for pier in piers {
        columns(out, &["4", pier.center[0]])?;
        columns(
            out,
            &pier
                .widths
                .into_iter()
                .zip(pier.heights)
                .flat_map(|(width, height)| [width, height])
                .collect::<Vec<_>>(),
        )?;
        columns(out, &["0", pier.center[1]])?;
    }
    columns(out, &["F"])
}

fn lateral(
    out: &mut String,
    file: &Hdf5File,
    reach: [&str; 2],
    section: &Section<'_>,
    structure_index: usize,
    sa: &str,
) -> R<()> {
    let body = section.body;
    let binding = parts(value(body, "Lateral Weir End")?);
    if binding != ["", "", "", sa]
        || value(body, "Lateral Weir Type")? != "0"
        || value(body, "LW OverFlow Method 2D")? != "False"
    {
        return Err(invalid("unsupported p15 lateral weir destination").into());
    }
    let crest_count: usize = value(body, "Lateral Weir SE")?.parse()?;
    let crest = fixed_fields(body, "Lateral Weir SE", crest_count * 2, 10, 8)?;
    let binding = file.dataset("/Geometry/Structures/Default Weir Connectivity")?;
    let (stride, sid, sid_width) = compound(&binding, "SID")?;
    let (_, side, side_width) = compound(&binding, "HW/TW")?;
    let (_, rs, rs_width) = compound(&binding, "RS/FP")?;
    let station = float_offset(&binding, "Station")?;
    if sid_width != 4 {
        return Err(invalid("unexpected p15 lateral identity width").into());
    }
    let bytes = binding.read_raw_bytes()?;
    let mut headwater = Vec::new();
    let nodes = file.dataset(NODES)?;
    for row in bytes.chunks_exact(stride) {
        let index = i32::from_le_bytes(row[sid..sid + 4].try_into()?);
        if usize::try_from(index)? != structure_index
            || trim_field(&row[side..side + side_width])? != "HW"
        {
            continue;
        }
        let node = junction_hdf::node_index(
            &nodes,
            [reach[0], reach[1], trim_field(&row[rs..rs + rs_width])?],
        )?;
        let distance = f32::from_le_bytes(row[station..station + 4].try_into()?);
        headwater.extend([node.to_string(), profiles::number(distance)]);
    }
    if headwater.len() != 10 {
        return Err(invalid("expected five p15 lateral headwater ordinates").into());
    }
    structure_header(out, 6, reach[1], section)?;
    let coef = value(body, "Lateral Weir Coef")?;
    columns(out, &["F", coef, ".98", "F", "", "", "F", "F", "T", "F"])?;
    let width = value(body, "Lateral Weir WD")?;
    let headwater_pos = (value(body, "Lateral Weir Pos")?.parse::<u8>()? + 1).to_string();
    columns(
        out,
        &[
            "1",
            &crest_count.to_string(),
            "T",
            &headwater_pos,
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
            width,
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
            "1",
            "F",
            "0",
            "F",
            "F",
            "F",
            "0",
            "0",
            "T",
            &(headwater.len() / 2).to_string(),
            "0",
            "F",
        ],
    )?;
    columns(
        out,
        &headwater.iter().map(String::as_str).collect::<Vec<_>>(),
    )?;
    for row in crest.chunks(10) {
        columns(out, row)?;
    }
    out.push_str(" 3.4E+38\nSection - Gate Data\n");
    Ok(())
}

fn storage(out: &mut String, areas: [(&str, &str); 2]) -> R<()> {
    out.push_str("Section - Storage Area Data\n");
    let [(name, body), (area, mesh)] = areas;
    let surface: usize = value(body, "Storage Area Surface Line")?.parse()?;
    let count: usize = value(body, "Storage Area Vol Elev")?.parse()?;
    let volume = fixed_fields(body, "Storage Area Vol Elev", count * 2, 10, 8)?;
    let coords = fixed_fields(body, "Storage Area Surface Line", surface * 3, 3, 16)?;
    writeln!(out, "SA     8{:56}{name:<16}", "")?;
    columns(
        out,
        &[
            "0",
            volume[0],
            &count.to_string(),
            &surface.to_string(),
            "F",
        ],
    )?;
    for row in volume.chunks(10) {
        columns(out, row)?;
    }
    for row in coords.chunks(15) {
        for point in row.chunks_exact(3) {
            write!(out, "{:>16}{:>16}", point[0], point[1])?;
        }
        out.push('\n');
    }
    if value(mesh, "Storage Area Is2D")? != "-1" {
        return Err(invalid("missing p15 mesh flag").into());
    }
    writeln!(out, "SA     8{:56}{area:<16}", "")?;
    columns(
        out,
        &["", "", "0", value(mesh, "Storage Area Surface Line")?, "T"],
    )
}

pub(super) fn compile(sources: &ProjectSources) -> R<Vec<u8>> {
    let plan = fs::read_to_string(&sources.plan)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let (channel, _) = geometry
        .split_once("\nStorage Area=")
        .ok_or_else(|| invalid("missing p15 storage and mesh geometry"))?;
    let [river, reach] = parts(value(channel, "River Reach")?)
        .try_into()
        .map_err(|_| invalid("unsupported p15 river reach"))?;
    let areas = geometry
        .split("\nStorage Area=")
        .skip(1)
        .map(|block| -> R<_> {
            let (header, body) = block
                .split_once('\n')
                .ok_or_else(|| invalid("missing p15 storage area settings"))?;
            Ok((
                header
                    .split_once(',')
                    .ok_or_else(|| invalid("missing p15 storage area name"))?
                    .0
                    .trim(),
                body,
            ))
        })
        .collect::<R<Vec<_>>>()?;
    let areas: [(&str, &str); 2] = areas
        .try_into()
        .map_err(|_| invalid("expected p15 storage area and mesh"))?;
    let nodes = nodes(channel)?;
    let xs = nodes
        .iter()
        .filter(|node| node.kind == 1)
        .map(|node| [river, reach, node.section.station])
        .collect::<Vec<_>>();
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let centerlines = polylines(&file, "/Geometry/River Centerlines", 1)?;
    let cutlines = polylines(&file, "/Geometry/Cross Sections", xs.len())?;
    let tables = table_attributes(&file, &xs)?;
    let downstream = geometry_source::area_node(&file, AREA)?;
    let ids = file.dataset(NODES)?;
    let first = junction_hdf::node_index(&ids, xs[0])?;
    let last =
        junction_hdf::node_index(&ids, *xs.last().ok_or_else(|| invalid("empty p15 reach"))?)?;
    let mut props = BTreeMap::new();
    let mut records = BTreeMap::new();
    let (mut roughness_count, mut elevation_count) = (0, 0);
    for (i, ((key, cutline), table)) in xs.iter().zip(&cutlines).zip(tables).enumerate() {
        let node = nodes
            .iter()
            .find(|node| node.section.station == key[2])
            .ok_or_else(|| invalid("missing p15 cross section"))?;
        let coordinate = if i + 1 == xs.len() {
            // The downstream reach ends at the attached section's schematic point.
            *centerlines[0]
                .last()
                .ok_or_else(|| invalid("empty p15 centerline"))?
        } else {
            intersection(cutline, &centerlines[0])?
        };
        let (record, property, roughness, elevations) =
            cross_record(&node.section, reach, coordinate, table)
                .map_err(|e| invalid(&format!("cross section {}: {e}", node.section.station)))?;
        props.insert(key[2], property);
        records.insert(key[2], record);
        roughness_count += roughness;
        elevation_count += elevations;
    }
    let mut reach_records = String::new();
    let mut structure_index = 0;
    for (i, node) in nodes.iter().enumerate() {
        let section = &node.section;
        if node.kind == 1 {
            reach_records.push_str(&records[section.station]);
            continue;
        }
        let before = &nodes[i - 1].section;
        match node.kind {
            3 => {
                let after = &nodes[i + 1].section;
                bridge(
                    &mut reach_records,
                    reach,
                    section,
                    [before, after],
                    [&props[before.station], &props[after.station]],
                    &plan,
                )?;
                roughness_count += 12;
                let ground_count = value(before.body, "#Sta/Elev")?.parse::<usize>()?
                    + value(after.body, "#Sta/Elev")?.parse::<usize>()?;
                elevation_count += 3 * ground_count + 3 * 14 + 8 * 4;
            }
            5 => {
                inline_dam(
                    &mut reach_records,
                    reach,
                    section,
                    before,
                    &props[before.station],
                )?;
                roughness_count += 3;
                let ground_count: usize = value(before.body, "#Sta/Elev")?.parse()?;
                let crest_count: usize = value(section.body, "#Inline Weir SE")?.parse()?;
                elevation_count += ground_count + 2 * crest_count - 1;
            }
            6 => {
                lateral(
                    &mut reach_records,
                    &file,
                    [river, reach],
                    section,
                    structure_index,
                    areas[0].0,
                )?;
                elevation_count += value(section.body, "Lateral Weir SE")?.parse::<usize>()?;
            }
            _ => return Err(invalid("unqualified p15 structure").into()),
        }
        structure_index += 1;
    }
    let mut out = format!(
        "{}\nSection - Arrays Sizes\n{:<64}\n",
        Release::V702.banner(),
        value(&plan, "Short Identifier")?
    );
    let total = last.to_string();
    // These positional flags describe the pinned g08 topology and solver controls.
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
    columns(
        &mut out,
        &[
            &total,
            &(last + 12).to_string(),
            "2",
            "1",
            "1",
            "0",
            &structure_index.to_string(),
            "0",
        ],
    )?;
    columns(
        &mut out,
        &["0", "1", "0", "F", "T", "2", "0", "0", "2", "0", "0", "0"],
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
            &total,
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
    let coefficients = parts(value(nodes[0].section.body, "Exp/Cntr")?);
    out.push_str("Section - Expansion and Contraction Coefficients\n");
    columns(
        &mut out,
        &[
            numeric(coefficients[1]),
            numeric(coefficients[0]),
            &first.to_string(),
        ],
    )?;
    out.push_str("Section - Job Control\n       1       1       1       F       F       1\nSection - Junction Information\nSection - Reach Boundaries\n");
    write!(
        out,
        "       T       F{first:>8}{last:>8}{:8}{river:<16}",
        ""
    )?;
    columns(&mut out, &["F", "T"])?;
    columns(&mut out, &[&downstream.to_string(), "F"])?;
    out.push_str("Section - Encroachment Data\nSection - Observed Water Surface Data\nSection - Roughness Change Factors\nSection - Breach Data\n");
    storage(&mut out, areas).map_err(|e| invalid(&format!("storage records: {e}")))?;
    out.push_str("Section - Storage Area Connection Data\nSection - Pump Station Data\nSection - River Reach Data\n");
    out.push_str(&reach_records);
    Ok(out.replace('\n', "\r\n").into_bytes())
}
