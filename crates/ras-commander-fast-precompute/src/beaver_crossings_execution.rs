//! Execution sidecars for the stock Beaver Creek bridge, culvert and flap gate.

use crate::{
    R, invalid,
    junction_execution::{intersection, polylines, table_attributes},
    source::ProjectSources,
    stock_1d::BANNER,
    stock_1d_execution::{
        Section, columns, cross_section, culvert, fixed_fields, flap_culvert, node_header, numeric,
    },
    three_reaches_execution::{headwater_bindings, single_crossing},
    three_reaches_x_sections::normalize_manning,
    two_gates_execution::gate_records,
    value,
};
use hdf5_reader::Hdf5File;
use std::{collections::HashMap, fmt::Write, fs};

const ROUGHNESS: &str = "Section - XS Manning's/Roughness Data\n";

#[derive(Clone, Copy, Eq, PartialEq)]
enum Profile {
    SingleCrossing,
    Encroachment,
    Levee,
    GroundwaterLeak,
}

pub(crate) fn storage_outline(out: &mut String, name: &str, body: &str) -> R<()> {
    let count: usize = value(body, "Storage Area Surface Line")?.parse()?;
    if count < 3 {
        return Err(invalid("invalid stock lateral storage outline").into());
    }
    let fields = fixed_fields(body, "Storage Area Surface Line", count * 3, 3, 16)?;
    let mut points: Vec<_> = fields.chunks_exact(3).collect();
    let coordinates = points
        .iter()
        .map(|p| Ok((p[0].parse::<f64>()?, p[1].parse::<f64>()?)))
        .collect::<R<Vec<_>>>()?;
    let twice_area: f64 = coordinates
        .iter()
        .zip(coordinates.iter().cycle().skip(1))
        .map(|(&(x, y), &(next_x, next_y))| x * next_y - next_x * y)
        .sum();
    if !twice_area.is_finite() || twice_area == 0.0 {
        return Err(invalid("invalid stock lateral storage polygon").into());
    }
    let first = points[0];
    let close = points[0][..2] != points[count - 1][..2];
    // The execution record has clockwise winding and keeps the authored first vertex.
    if twice_area > 0.0 {
        points.reverse();
        if close {
            points.insert(0, first);
        }
    } else if close {
        points.push(first);
    }
    writeln!(out, "SA     8{:56}{name:<16}", "")?;
    columns(
        out,
        &[
            value(body, "Storage Area Area")?,
            value(body, "Storage Area Min Elev")?,
            "0",
            &points.len().to_string(),
            "F",
        ],
    )?;
    for row in points.chunks(5) {
        for point in row {
            write!(out, "{:>16}{:>16}", point[0], point[1])?;
        }
        writeln!(out)?;
    }
    Ok(())
}

fn lateral_structure(
    out: &mut String,
    file: &Hdf5File,
    location: [&str; 3],
    section: &Section<'_>,
    storage: &[(&str, &str)],
    structure: usize,
    profile: Profile,
) -> R<bool> {
    let body = section.body;
    let target: Vec<_> = value(body, "Lateral Weir End")?
        .split(',')
        .map(str::trim)
        .collect();
    let &["", "", "", area] = target.as_slice() else {
        return Err(invalid("unexpected stock lateral receiving area").into());
    };
    let receiver = storage
        .iter()
        .position(|(name, _)| *name == area)
        .ok_or_else(|| invalid("missing stock lateral receiving area"))?
        + 1;
    let flap = value(body, "Lateral Weir Flap Gates")?;
    let includes_culvert = value(body, "LW Culv").is_ok();
    if !matches!((flap, includes_culvert), ("0", _) | ("2", true)) {
        return Err(invalid("unrecognized stock lateral flap-gate layout").into());
    }
    let count: usize = value(body, "Lateral Weir SE")?.parse()?;
    let crest = fixed_fields(body, "Lateral Weir SE", count * 2, 10, 8)?;
    let expected_bindings = match profile {
        Profile::SingleCrossing => 8,
        Profile::Levee => 22,
        Profile::GroundwaterLeak => 2,
        Profile::Encroachment => {
            return Err(invalid("stock encroachment has no lateral structure").into());
        }
    };
    let bindings = headwater_bindings(file, structure, location, expected_bindings)?;
    let points: Vec<_> = bindings
        .iter()
        .flat_map(|(node, distance)| [node.to_string(), distance.to_string()])
        .collect();
    let width = value(body, "Lateral Weir WD")?;
    let nominal_count = if profile == Profile::SingleCrossing {
        width.to_owned()
    } else {
        count.to_string()
    };
    let distance = value(body, "Lateral Weir Distance")?;
    let gate_count = body
        .lines()
        .filter(|line| line.starts_with("LW Gate Name "))
        .count();
    node_header(out, 6, location[1], section, None)?;
    columns(
        out,
        &[
            "F",
            value(body, "Lateral Weir Coef")?,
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
            &nominal_count,
            "T",
            "4",
            distance,
            if gate_count == 0 { "F" } else { "T" },
            &gate_count.to_string(),
            "F",
            ".02",
            if includes_culvert { "T" } else { "F" },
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
            &receiver.to_string(),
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
    for row in points.chunks(10) {
        columns(out, &row.iter().map(String::as_str).collect::<Vec<_>>())?;
    }
    for row in crest.chunks(10) {
        columns(out, row)?;
    }
    out.push_str(" 3.4E+38\n");
    if gate_records(out, body)? != gate_count {
        return Err(invalid("unexpected Beaver lateral gate count").into());
    }
    if flap == "2" {
        flap_culvert(out, body)?;
    } else if includes_culvert {
        culvert(out, body, "LW Culv", "LW Culv Bottom n", "1", false)?;
    }
    Ok(includes_culvert)
}

pub(crate) fn groundwater_lateral(
    file: &Hdf5File,
    location: [&str; 3],
    body: &str,
    storage: &[(&str, &str)],
    structure: usize,
) -> R<Vec<u8>> {
    let section = Section {
        station: location[2],
        lengths: ["", "", ""],
        body,
    };
    let mut out = String::new();
    if lateral_structure(
        &mut out,
        file,
        location,
        &section,
        storage,
        structure,
        Profile::GroundwaterLeak,
    )? {
        return Err(invalid("unexpected GroundwaterInterac lateral culvert").into());
    }
    Ok(out.replace('\n', "\r\n").into_bytes())
}

fn crossing_reserve(approaches: [&str; 2], body: &str) -> R<(usize, usize)> {
    let mut roughness = 0;
    let mut elevations = 0;
    for approach in approaches {
        roughness += authored_roughness_count(approach)? * 2;
        elevations += value(approach, "#Sta/Elev")?.parse::<usize>()? * 3;
    }
    let mut deck = body
        .lines()
        .skip_while(|line| !line.starts_with("Deck Dist Width WeirC"));
    let deck = deck
        .nth(1)
        .ok_or_else(|| invalid("missing Beaver bridge or culvert deck"))?;
    let deck: Vec<_> = deck.split(',').map(str::trim).collect();
    let [_, _, _, _, up, down, ..] = deck.as_slice() else {
        return Err(invalid("invalid upstream and downstream deck count").into());
    };
    elevations += 3 * (up.parse::<usize>()? + down.parse::<usize>()?);
    elevations += 8 * body
        .lines()
        .filter(|line| line.starts_with("Pier Skew, UpSta & Num, DnSta & Num="))
        .count();
    Ok((roughness, elevations))
}

fn authored_roughness_count(body: &str) -> R<usize> {
    Ok(value(body, "#Mann")?
        .split_once(',')
        .ok_or_else(|| invalid("missing Beaver cross-section roughness count"))?
        .0
        .trim()
        .parse()?)
}

pub(crate) fn compile(sources: &ProjectSources) -> R<Vec<u8>> {
    let profile =
        if sources.project.file_name().and_then(|name| name.to_str()) == Some("BeaverSALeak.prj") {
            Profile::GroundwaterLeak
        } else {
            Profile::SingleCrossing
        };
    compile_profile(sources, profile)
}

pub(crate) fn compile_encroachment(sources: &ProjectSources) -> R<Vec<u8>> {
    compile_profile(sources, Profile::Encroachment)
}

pub(crate) fn compile_levee(sources: &ProjectSources) -> R<Vec<u8>> {
    compile_profile(sources, Profile::Levee)
}

fn compile_profile(sources: &ProjectSources, profile: Profile) -> R<Vec<u8>> {
    let plan = fs::read_to_string(&sources.plan)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let mut areas = geometry.split("\nStorage Area=");
    let channel = areas
        .next()
        .ok_or_else(|| invalid("missing stock Beaver reach"))?;
    let storage = areas
        .map(|area| -> R<_> {
            let (header, body) = area
                .split_once('\n')
                .ok_or_else(|| invalid("missing stock flap-gate storage body"))?;
            let (name, _) = header
                .split_once(',')
                .ok_or_else(|| invalid("invalid stock flap-gate storage name"))?;
            Ok((name.trim(), body))
        })
        .collect::<R<Vec<_>>>()?;
    let (river, reach) = value(channel, "River Reach")?
        .split_once(',')
        .map(|(river, reach)| (river.trim(), reach.trim()))
        .ok_or_else(|| invalid("invalid stock Beaver river reach"))?;
    let nodes = channel
        .split("\nType RM Length L Ch R =")
        .skip(1)
        .map(|node| {
            let (header, body) = node
                .split_once('\n')
                .ok_or_else(|| invalid("missing stock Beaver node body"))?;
            let fields: Vec<_> = header.split(',').map(str::trim).collect();
            let &[
                kind @ ("1" | "2" | "3" | "6"),
                station,
                left,
                channel,
                right,
            ] = fields.as_slice()
            else {
                return Err(invalid("unsupported stock Beaver node definition").into());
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
    let xs: Vec<_> = nodes
        .iter()
        .filter(|(kind, _)| *kind == "1")
        .map(|(_, section)| [river, reach, section.station])
        .collect();
    let crossings: Vec<_> = nodes
        .iter()
        .enumerate()
        .filter(|(_, (kind, _))| *kind != "1")
        .collect();
    let kinds: Vec<_> = crossings.iter().map(|(_, (kind, _))| *kind).collect();
    let valid_layout = matches!(
        (profile, kinds.as_slice(), storage.len()),
        (Profile::SingleCrossing, ["2" | "3"], 0)
            | (Profile::Encroachment, ["3"], 0)
            | (Profile::SingleCrossing | Profile::Levee, ["6"], 1)
            | (Profile::GroundwaterLeak, ["6", "2", "6"], 2)
    );
    if !valid_layout
        || crossings
            .iter()
            .any(|(index, _)| *index == 0 || *index + 1 == nodes.len())
    {
        return Err(invalid("invalid stock Beaver crossing placement or storage").into());
    }
    let first = 1 + storage.len();
    let last = first + nodes.len() - 1;

    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let tables = table_attributes(&file, &xs)?;
    let centerline = polylines(&file, "/Geometry/River Centerlines", 1)?;
    let cutlines = polylines(&file, "/Geometry/Cross Sections", xs.len())?;
    let mut sections = HashMap::new();
    let mut coefficients = Vec::new();
    let mut previous = "";
    let mut roughness = 0;
    let mut elevations = 0;
    let mut xs_index = 0;
    for (index, (kind, section)) in nodes.iter().enumerate() {
        if *kind != "1" {
            continue;
        }
        let raw = value(section.body, "Exp/Cntr")?;
        if raw != previous {
            let (expansion, contraction) = raw
                .split_once(',')
                .ok_or_else(|| invalid("invalid Beaver expansion and contraction coefficients"))?;
            coefficients.extend([
                numeric(contraction.trim()).to_owned(),
                numeric(expansion.trim()).to_owned(),
                (first + index).to_string(),
            ]);
            previous = raw;
        }
        // Allocation uses the authored count. The execution record collapses
        // repeated breakpoints to their last active roughness.
        roughness += authored_roughness_count(section.body)?;
        let normalized = normalize_manning(section.body)?;
        let encoded = Section {
            body: &normalized,
            ..*section
        };
        let mut record = String::new();
        let (_, z) = cross_section(
            &mut record,
            reach,
            &encoded,
            intersection(&cutlines[xs_index], &centerline[0])?,
            tables[xs_index],
        )?;
        if sections.insert(section.station, record).is_some() {
            return Err(invalid("duplicate stock Beaver cross-section station").into());
        }
        elevations += z;
        xs_index += 1;
    }

    let (mut internal, mut bridges, mut bridge_faces, mut culverts, mut laterals) = (0, 0, 0, 0, 0);
    let mut encoded_crossings = Vec::with_capacity(crossings.len());
    for (structure, (index, (kind, section))) in crossings.iter().copied().enumerate() {
        let mut record = String::new();
        if *kind == "6" {
            let includes_culvert = lateral_structure(
                &mut record,
                &file,
                [river, reach, section.station],
                section,
                &storage,
                structure,
                profile,
            )?;
            internal += if includes_culvert { 3 } else { 1 };
            culverts += usize::from(includes_culvert);
            laterals += 1;
        } else {
            let (n, z) = crossing_reserve(
                [nodes[index - 1].1.body, nodes[index + 1].1.body],
                section.body,
            )?;
            roughness += n;
            elevations += z;
            record = single_crossing(sources, profile == Profile::GroundwaterLeak, |key| {
                if key[..2] != [river, reach] {
                    return Err(invalid("unexpected stock Beaver crossing reach").into());
                }
                let record = sections
                    .get(key[2])
                    .ok_or_else(|| invalid("missing Beaver approach record"))?;
                let (_, tail) = record
                    .split_once(ROUGHNESS)
                    .ok_or_else(|| invalid("missing Beaver approach roughness tail"))?;
                Ok(format!("{ROUGHNESS}{tail}").into_bytes())
            })?;
            if *kind == "2" {
                internal += 4;
                culverts += 1;
            } else {
                internal += 8;
                bridges += 2;
                bridge_faces += 1;
            }
        }
        encoded_crossings.push(record);
    }

    let (encroachment_count, encroachment_data) = if profile == Profile::Encroachment {
        crate::encroachment_execution::section_records(&plan, river, reach, &nodes)?
    } else {
        (0, String::new())
    };
    let mut out = String::new();
    writeln!(
        out,
        "{BANNER}\nSection - Arrays Sizes\n{:<64}",
        value(&plan, "Short Identifier")?
    )?;
    let change_count = (coefficients.len() / 3).to_string();
    columns(
        &mut out,
        &[
            "1",
            &change_count,
            "0",
            &roughness.to_string(),
            &elevations.to_string(),
            "F",
        ],
    )?;
    columns(
        &mut out,
        &[
            &last.to_string(),
            &(last + internal).to_string(),
            &bridges.to_string(),
            &(crossings.len() - laterals).to_string(),
            &bridge_faces.to_string(),
            &culverts.to_string(),
            &crossings.len().to_string(),
            "0",
        ],
    )?;
    let laterals = laterals.to_string();
    columns(
        &mut out,
        &[
            &encroachment_count.to_string(),
            "0",
            "0",
            "F",
            "T",
            &laterals,
            "0",
            "0",
            &laterals,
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
            "1",
            &change_count,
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
    out.push_str("Section - Expansion and Contraction Coefficients\n");
    for row in coefficients.chunks(9) {
        columns(
            &mut out,
            &row.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    out.push_str("Section - Job Control\n");
    let breach = if profile == Profile::Levee { "3" } else { "1" };
    columns(&mut out, &["1", breach, breach, "F", "F", "1"])?;
    out.push_str("Section - Junction Information\nSection - Reach Boundaries\n");
    writeln!(
        out,
        "       T       T{first:>8}{last:>8}{:8}{river:<16}       F       F",
        ""
    )?;
    out.push_str("Section - Encroachment Data\n");
    out.push_str(&encroachment_data);
    out.push_str(concat!(
        "Section - Observed Water Surface Data\n",
        "Section - Roughness Change Factors\nSection - Breach Data\nSection - Storage Area Data\n",
    ));
    for (name, body) in storage {
        storage_outline(&mut out, name, body)?;
    }
    out.push_str("Section - Storage Area Connection Data\nSection - Pump Station Data\nSection - River Reach Data\n");
    let mut encoded_crossings = encoded_crossings.into_iter();
    for (kind, section) in nodes {
        if kind == "1" {
            out.push_str(
                sections
                    .get(section.station)
                    .ok_or_else(|| invalid("missing stock Beaver section record"))?,
            );
        } else {
            out.push_str(
                &encoded_crossings
                    .next()
                    .ok_or_else(|| invalid("missing stock Beaver crossing record"))?,
            );
        }
    }
    Ok(out.replace('\n', "\r\n").into_bytes())
}
