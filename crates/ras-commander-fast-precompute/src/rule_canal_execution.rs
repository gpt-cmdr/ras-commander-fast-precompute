//! Source-derived 7.0.2 finite-difference execution records for the stock Canal.

use crate::{
    R,
    bald_eagle_p15::execution::profiles::{self, Point},
    geometry_source, invalid,
    junction_execution::{intersection, polylines, table_attributes},
    pumps_plan::{fields, records},
    source::ProjectSources,
    stock_1d::BANNER,
    stock_1d_execution::{Section, columns, cross_section, fixed_fields, node_header, numeric},
    three_reaches_x_sections::normalize_manning,
    value,
};
use hdf5_reader::Hdf5File;
use std::fmt::Write;

const ROUGHNESS: &str = "Section - XS Manning's/Roughness Data\n";

struct Node<'a> {
    kind: &'a str,
    section: Section<'a>,
}

struct Reach<'a> {
    key: [&'a str; 2],
    nodes: Vec<Node<'a>>,
}

fn network(geometry: &str) -> R<Vec<Reach<'_>>> {
    geometry
        .split("\nRiver Reach=")
        .skip(1)
        .map(|block| {
            let (record, body) = block
                .split_once('\n')
                .ok_or_else(|| invalid("missing stock Canal reach data"))?;
            let ids = fields(record);
            let [river, reach] = ids.as_slice() else {
                return Err(invalid("invalid stock Canal reach identifier").into());
            };
            let nodes = body
                .split("\nType RM Length L Ch R =")
                .skip(1)
                .map(|block| {
                    let (record, body) = block
                        .split_once('\n')
                        .ok_or_else(|| invalid("missing stock Canal cross section or structure"))?;
                    let values = fields(record);
                    let [kind @ ("1" | "3" | "5"), station, left, channel, right] =
                        values.as_slice()
                    else {
                        return Err(invalid("unsupported stock Canal section type").into());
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

fn reach_order(file: &Hdf5File, authored: &[Reach<'_>]) -> R<Vec<usize>> {
    let dataset = file.dataset("/Geometry/River Centerlines/Attributes")?;
    let columns =
        ["River Name", "Reach Name"].map(|name| geometry_source::compound(&dataset, name));
    let [river, reach] = columns;
    let (_, river_offset, river_width) = river?;
    let (_, reach_offset, reach_width) = reach?;
    let size = dataset.raw_element_size()?;
    let bytes = dataset.read_raw_bytes()?;
    if size == 0 || bytes.len() != authored.len() * size {
        return Err(invalid("invalid stock Canal centerline index").into());
    }
    let mut order = Vec::new();
    for row in bytes.chunks_exact(size) {
        let river = geometry_source::trim_field(&row[river_offset..river_offset + river_width])?;
        let reach = geometry_source::trim_field(&row[reach_offset..reach_offset + reach_width])?;
        let index = authored
            .iter()
            .position(|r| r.key == [river, reach])
            .filter(|index| !order.contains(index))
            .ok_or_else(|| invalid("missing or duplicate stock Canal reach"))?;
        order.push(index);
    }
    Ok(order)
}

fn roughness(body: &str) -> R<usize> {
    Ok(fields(value(body, "#Mann")?)[0].parse()?)
}

fn field(value: f32) -> String {
    let magnitude = f64::from(value).abs();
    if magnitude == 0.0 {
        return "0".to_owned();
    }
    let text = profiles::number(value);
    let mut text = if let Some(fraction) = text.strip_prefix("-0.") {
        format!("-.{fraction}")
    } else {
        text
    };
    if magnitude < 0.1 && text.len() > 8 {
        // Legacy exponential fields truncate the mantissa to the eight-column
        // record width, including the sign of a negative ordinate.
        let exponent = magnitude.log10().floor() as i32;
        let decimals = if value < 0.0 { 1 } else { 2 };
        let scale = 10.0_f64.powi(decimals as i32);
        let significand = (f64::from(value) * 10.0_f64.powi(-exponent) * scale).trunc() / scale;
        return format!("{significand:.decimals$}E{exponent:+03}");
    }
    text.truncate(8);
    text
}

fn table_and_pilot(out: &mut String, section: &Section<'_>, table: (f32, f32, i32)) -> R<()> {
    let (start, increment, count) = table;
    let last = out
        .trim_end_matches('\n')
        .rfind('\n')
        .ok_or_else(|| invalid("missing stock Canal hydraulic table row"))?;
    out.truncate(last + 1);
    if let Some(pilot) = records(section.body, "Pilot Channel").next() {
        let row = fields(pilot);
        let [invert, width, roughness] = row.as_slice() else {
            return Err(invalid("invalid stock Canal pilot channel").into());
        };
        let before = out
            .trim_end_matches('\n')
            .rfind('\n')
            .ok_or_else(|| invalid("missing stock Canal pilot channel flag"))?;
        out.truncate(before + 1);
        columns(out, &["0", "T"])?;
        columns(
            out,
            &[
                &field(invert.parse()?),
                &field(width.parse()?),
                numeric(roughness),
            ],
        )?;
    }
    columns(out, &[&field(start), &field(increment), &count.to_string()])
}

struct NetworkRecords {
    body: String,
    expansions: Vec<String>,
    roughness: usize,
    elevations: usize,
    reach_bounds: Vec<(usize, usize)>,
    bridge_count: usize,
    inline_count: usize,
}

fn render_network(
    file: &Hdf5File,
    reaches: &[Reach<'_>],
    ordered: &[usize],
    plan: &str,
) -> R<NetworkRecords> {
    let keys = ordered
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
    let centers = polylines(file, "/Geometry/River Centerlines", ordered.len())?;
    let mut body = String::new();
    let mut expansion = None;
    let mut expansions = Vec::new();
    let mut roughness_count = 0;
    let mut elevations = 0;
    let mut xs = 0;
    let mut solver_node = 1;
    let mut reach_bounds = Vec::new();
    let mut bridge_count = 0;
    let mut inline_count = 0;
    for (center, &index) in centers.iter().zip(ordered) {
        let reach = &reaches[index];
        let first = solver_node;
        let mut sections = Vec::new();
        for node in &reach.nodes {
            if node.kind != "1" {
                sections.push(None);
                solver_node += 1;
                continue;
            }
            let section = &node.section;
            let coefficients = fields(value(section.body, "Exp/Cntr")?);
            let [exp, cntr] = coefficients.as_slice() else {
                return Err(invalid("invalid stock Canal expansion parameters").into());
            };
            if expansion != Some([*exp, *cntr]) {
                expansions.extend([
                    numeric(cntr).to_owned(),
                    numeric(exp).to_owned(),
                    solver_node.to_string(),
                ]);
                expansion = Some([*exp, *cntr]);
            }
            let xy = intersection(&cutlines[xs], center).map_err(|error| {
                invalid(&format!("Canal cross section {}: {error}", section.station))
            })?;
            let text = normalize_manning(section.body)?;
            let mut x = String::new();
            let (_, n) = cross_section(
                &mut x,
                reach.key[1],
                &Section {
                    body: &text,
                    ..*section
                },
                xy,
                tables[xs],
            )?;
            table_and_pilot(&mut x, section, tables[xs])?;
            roughness_count += roughness(section.body)?;
            elevations += n;
            sections.push(Some(x));
            xs += 1;
            solver_node += 1;
        }
        for (i, node) in reach.nodes.iter().enumerate() {
            if let Some(section) = &sections[i] {
                body.push_str(section);
                continue;
            }
            let first = i
                .checked_sub(1)
                .ok_or_else(|| invalid("Canal upstream structure endpoint"))?;
            let up = &reach.nodes[first].section;
            let up_text = sections[first]
                .as_deref()
                .and_then(|text| text.find(ROUGHNESS).map(|index| &text[index..]))
                .ok_or_else(|| invalid("missing stock Canal upstream approach"))?;
            if node.kind == "5" {
                elevations += inline(&mut body, reach.key[1], &node.section, up, up_text)?;
                roughness_count += roughness(up.body)?;
                inline_count += 1;
            } else {
                let down = &reach
                    .nodes
                    .get(i + 1)
                    .ok_or_else(|| invalid("Canal downstream structure endpoint"))?
                    .section;
                let down_text = sections[i + 1]
                    .as_deref()
                    .and_then(|text| text.find(ROUGHNESS).map(|index| &text[index..]))
                    .ok_or_else(|| invalid("missing stock Canal downstream approach"))?;
                elevations += bridge(
                    &mut body,
                    reach.key[1],
                    &node.section,
                    [up, down],
                    [up_text, down_text],
                    plan,
                )?;
                roughness_count += 2 * (roughness(up.body)? + roughness(down.body)?);
                bridge_count += 1;
            }
        }
        reach_bounds.push((first, solver_node - 1));
    }
    Ok(NetworkRecords {
        body,
        expansions,
        roughness: roughness_count,
        elevations,
        reach_bounds,
        bridge_count,
        inline_count,
    })
}

fn inline(
    out: &mut String,
    reach: &str,
    section: &Section<'_>,
    upstream: &Section<'_>,
    properties: &str,
) -> R<usize> {
    let mut rows = section.body.lines();
    if !rows.any(|row| row.starts_with("IW Dist,WD,Coef,Skew,"))
        || value(section.body, "IW Pilot Flow")? != "0"
    {
        return Err(invalid("missing stock Canal inline structure settings").into());
    }
    let weir = fields(rows.next().unwrap_or_default());
    let [
        distance,
        width,
        coefficient,
        "0",
        submergence,
        "",
        "0",
        "",
        "",
        "0",
        "0",
        "",
    ] = weir.as_slice()
    else {
        return Err(invalid("unsupported stock Canal inline weir settings").into());
    };
    let gates = rows
        .filter(|row| !row.trim().is_empty())
        .collect::<Vec<_>>();
    if gates.len() < 3 || !gates.len().is_multiple_of(3) {
        return Err(invalid("invalid stock Canal gate records").into());
    }
    node_header(out, 5, reach, section, None)?;
    columns(
        out,
        &[
            "F",
            numeric(coefficient),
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
    let remainder =
        upstream.lengths[1].parse::<f32>()? - distance.parse::<f32>()? - width.parse::<f32>()?;
    columns(
        out,
        &[
            "T",
            &(gates.len() / 3).to_string(),
            numeric(distance),
            numeric(width),
            &profiles::number(remainder),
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
    for gate in gates.chunks_exact(3) {
        if !gate[0].starts_with("IW Gate Name Wd,") {
            return Err(invalid("unrecognized stock Canal gate group").into());
        }
        let data = fields(gate[1]);
        let [
            name,
            width,
            height,
            invert,
            sluice,
            trunnion,
            exponent,
            energy,
            method,
            weir,
            ogee,
            crest,
            design,
            openings,
            initial,
            discharge,
            "0",
            _,
            "",
            ref_method,
            "0",
            "0",
            "0",
        ] = data.as_slice()
        else {
            return Err(invalid("unsupported stock Canal gate group").into());
        };
        let openings_count = openings.parse::<usize>()?;
        if openings_count * 8 != gate[2].len() || name.is_empty() || name.len() > 12 {
            return Err(invalid("invalid stock Canal gate centers").into());
        }
        write!(out, "{name:<16}")?;
        columns(
            out,
            &[
                numeric(height),
                numeric(width),
                numeric(invert),
                numeric(discharge),
                "F",
                openings,
                "F",
                "F",
            ],
        )?;
        let (exponent, energy, is_ogee, typical, flow_control) = match (*method, *ogee, *ref_method)
        {
            ("2", "0", "-1") => ("0", "0", "F", "T", "T"),
            ("0" | "1", "-1", "0") => (numeric(exponent), numeric(energy), "T", "F", "F"),
            _ => return Err(invalid("unsupported stock Canal gate hydraulics").into()),
        };
        out.push_str("Section - Hydraulic Gate Computation Data\n");
        columns(
            out,
            &[
                numeric(initial),
                numeric(sluice),
                numeric(trunnion),
                exponent,
                energy,
                numeric(weir),
                numeric(design),
                is_ogee,
                typical,
                "F",
            ],
        )?;
        columns(out, &[flow_control, "F", "F", "1", numeric(crest)])?;
        out.push_str("Section - Gate Opening Data\n");
        columns(out, &[openings, numeric(height)])?;
        out.push_str("Section - Gate Centerline Data\n");
        columns(out, &[openings])?;
        let centers = gate[2]
            .as_bytes()
            .chunks_exact(8)
            .map(|field| std::str::from_utf8(field).map(str::trim))
            .collect::<Result<Vec<_>, _>>()?;
        for row in centers.chunks(10) {
            columns(out, row)?;
        }
    }
    let crest_count = value(section.body, "#Inline Weir SE")?.parse::<usize>()?;
    let crest = profiles::points(&fixed_fields(
        section.body,
        "#Inline Weir SE",
        crest_count * 2,
        8,
        8,
    )?)?;
    let terrain = profiles::terrain(upstream.body)?;
    synthetic(out, &upper_profile(&terrain, &crest)?, properties)?;
    Ok(terrain.len() + crest_count)
}

fn upper_profile(terrain: &[Point], crest: &[Point]) -> R<Vec<Point>> {
    let mut result = profiles::through_crest(terrain, crest)?;
    result.dedup();
    Ok(result)
}

fn profile(out: &mut String, points: &[Point]) -> R<()> {
    columns(out, &[&points.len().to_string()])?;
    let packed = points
        .iter()
        .flat_map(|point| [field(point.station), field(point.elevation)])
        .collect::<Vec<_>>();
    for row in packed.chunks(10) {
        columns(out, &row.iter().map(String::as_str).collect::<Vec<_>>())?;
    }
    Ok(())
}

fn synthetic(out: &mut String, points: &[Point], properties: &str) -> R<()> {
    out.push_str("       1       F\n");
    profile(out, points)?;
    out.push_str(properties);
    Ok(())
}

struct PierFace<'a> {
    station: &'a str,
    widths: [&'a str; 4],
    elevation: [&'a str; 4],
}

fn pier_faces<'a>(body: &'a str) -> R<Vec<[PierFace<'a>; 2]>> {
    let mut lines = body.lines();
    let mut piers = Vec::new();
    while let Some(line) = lines.next() {
        let Some(record) = line.strip_prefix("Pier Skew, UpSta & Num, DnSta & Num=") else {
            continue;
        };
        let fields = fields(record);
        let &["", up, "4", down, "4", "3", "3", "0", "", ""] = fields.as_slice() else {
            return Err(invalid("unsupported stock Canal stepped pier layout").into());
        };
        let mut face = |station: &'a str| -> R<PierFace<'a>> {
            let widths = crate::bald_eagle_p15::execution::fixed_row(lines.next(), 8)?;
            let elevation = crate::bald_eagle_p15::execution::fixed_row(lines.next(), 8)?;
            if widths[0] != widths[1] || widths[2] != widths[3] || elevation[2] != elevation[3] {
                return Err(invalid("unqualified stock Canal stepped pier shape").into());
            }
            Ok(PierFace {
                station,
                widths,
                elevation,
            })
        };
        piers.push([face(up)?, face(down)?]);
    }
    Ok(piers)
}

fn deck_opening(ground: &[Point], roof: &[Point; 2]) -> R<Vec<Point>> {
    let [left, right] = *roof;
    if left.elevation != right.elevation || left.station >= right.station {
        return Err(invalid("unsupported stock Canal bridge low chord").into());
    }
    let mut opening = ground
        .iter()
        .copied()
        .filter(|p| {
            p.station >= left.station && p.station <= right.station && p.elevation <= left.elevation
        })
        .collect::<Vec<_>>();
    for window in ground.windows(2) {
        if let Some(point) = profiles::crossing(left, right, window[0], window[1], false) {
            opening.push(point);
        }
    }
    for point in roof {
        if let Some(z) = profiles::height(ground, point.station).filter(|z| *z < point.elevation) {
            opening.push(Point {
                station: point.station,
                elevation: z,
            });
        }
    }
    opening.sort_by(|a, b| a.station.total_cmp(&b.station));
    opening.dedup();
    // The bridge opening starts and ends at the edge of the submerged
    // channel, even when the adjacent embankment touches the low chord.
    let first = opening
        .windows(2)
        .take_while(|w| w[0].elevation == left.elevation && w[1].elevation == left.elevation)
        .count();
    let last = opening
        .windows(2)
        .rev()
        .take_while(|w| w[0].elevation == left.elevation && w[1].elevation == left.elevation)
        .count();
    let end = opening.len() - last;
    if first >= end {
        return Err(invalid("stock Canal has no submerged bridge opening").into());
    }
    let opening = opening[first..end].to_vec();
    if opening.len() < 2 {
        return Err(invalid("empty stock Canal bridge opening").into());
    }
    Ok(opening)
}

fn face_profiles(
    out: &mut String,
    opening: &[Point],
    roof: f32,
    piers: &[&PierFace<'_>],
    properties: &str,
) -> R<()> {
    synthetic(out, opening, properties)?;
    columns(out, &["0"])?;
    let mut with_piers = opening.to_vec();
    let mut lid = vec![opening[0]];
    let mut bounds = Vec::new();
    for pier in piers {
        let center = pier.station.parse::<f32>()?;
        let width = pier.widths[0].parse::<f32>()? / 2.;
        let width_at_roof = pier.widths[2].parse::<f32>()? / 2.;
        let top = pier.elevation[1].parse::<f32>()?;
        if pier.elevation[2].parse::<f32>()? != roof {
            return Err(invalid("stock Canal pier does not terminate at the bridge roof").into());
        }
        let [left, right] = [center - width, center + width];
        let left_bed = profiles::height(opening, left)
            .ok_or_else(|| invalid("stock Canal pier beyond opening"))?;
        let right_bed = profiles::height(opening, right)
            .ok_or_else(|| invalid("stock Canal pier beyond opening"))?;
        bounds.extend([profiles::number(left), profiles::number(right)]);
        with_piers.retain(|p| !(left..=right).contains(&p.station));
        with_piers.extend([
            Point {
                station: left,
                elevation: left_bed,
            },
            Point {
                station: left,
                elevation: top,
            },
            Point {
                station: right,
                elevation: top,
            },
            Point {
                station: right,
                elevation: right_bed,
            },
        ]);
        lid.extend([
            Point {
                station: center - width_at_roof,
                elevation: roof,
            },
            Point {
                station: left,
                elevation: top,
            },
            Point {
                station: right,
                elevation: top,
            },
            Point {
                station: center + width_at_roof,
                elevation: roof,
            },
        ]);
    }
    with_piers.sort_by(|a, b| a.station.total_cmp(&b.station));
    profile(out, &with_piers)?;
    columns(out, &[&piers.len().to_string()])?;
    for row in bounds.chunks(10) {
        columns(out, &row.iter().map(String::as_str).collect::<Vec<_>>())?;
    }
    let last = *opening
        .last()
        .ok_or_else(|| invalid("empty stock Canal roof"))?;
    profile(out, &[opening[0], last])?;
    lid.push(last);
    profile(out, &lid)
}

fn bridge(
    out: &mut String,
    reach: &str,
    section: &Section<'_>,
    adjacent: [&Section<'_>; 2],
    properties: [&str; 2],
    plan: &str,
) -> R<usize> {
    let body = section.body;
    let mut rows = body.lines();
    if !rows.any(|row| row.starts_with("Deck Dist Width WeirC")) {
        return Err(invalid("missing stock Canal bridge deck data").into());
    }
    let settings = fields(rows.next().unwrap_or_default());
    let [
        distance,
        width,
        coef,
        "0",
        "2",
        "2",
        "",
        "",
        submergence,
        "0",
        "0",
        "0",
        "",
        "",
    ] = settings.as_slice()
    else {
        return Err(invalid("unsupported stock Canal bridge deck geometry").into());
    };
    let mut read_face = || -> R<([Point; 2], [Point; 2])> {
        use crate::bald_eagle_p15::execution::fixed_row;
        let station: [&str; 2] = fixed_row(rows.next(), 8)?;
        let high: [&str; 2] = fixed_row(rows.next(), 8)?;
        let low: [&str; 2] = fixed_row(rows.next(), 8)?;
        let points = |z: [&str; 2]| -> R<[Point; 2]> {
            let data = profiles::points(&[station[0], z[0], station[1], z[1]])?;
            Ok([data[0], data[1]])
        };
        Ok((points(high)?, points(low)?))
    };
    let faces = [read_face()?, read_face()?];
    let land = [
        profiles::terrain(adjacent[0].body)?,
        profiles::terrain(adjacent[1].body)?,
    ];
    let controls = fields(value(body, "BR Coef")?);
    let [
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
        return Err(invalid("unsupported stock Canal bridge coefficients").into());
    };
    if value(body, "BC Use User HTab Curves")? != "0"
        || value(body, "BC User HTab FreeFlow(D)")? != "0"
    {
        return Err(invalid("stock Canal requires automatic bridge curves").into());
    }
    node_header(out, 3, reach, section, None)?;
    columns(
        out,
        &["50", "50", "20", value(body, "BC HTab HWMax")?, "", "0", ""],
    )?;
    columns(out, &["T", "F", "F", "F"])?;
    for side in 0..2 {
        synthetic(
            out,
            &upper_profile(&land[side], &faces[side].0)?,
            properties[side],
        )?;
    }
    columns(
        out,
        &[
            "F",
            numeric(coef),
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
    let roof = faces
        .iter()
        .flat_map(|(_, points)| points)
        .map(|point| point.elevation)
        .fold(f32::NEG_INFINITY, f32::max);
    columns(
        out,
        &[
            "T",
            method,
            &profiles::number(roof),
            numeric(pressure),
            "",
            "T",
            numeric(value(plan, "Std Step Tol")?),
            numeric(value(plan, "Flow Tol Ratio")?),
            value(plan, "Num of Std Step Trials")?,
        ],
    )?;
    columns(out, &["T", "F", "F", "T", "F", "1", "F"])?;
    let down =
        adjacent[0].lengths[1].parse::<f32>()? - distance.parse::<f32>()? - width.parse::<f32>()?;
    columns(
        out,
        &[
            &profiles::number(down),
            numeric(width),
            numeric(distance),
            "T",
            "F",
            "T",
        ],
    )?;
    columns(out, &["", "", "T", "T"])?;
    let piers = pier_faces(body)?;
    let opening = [
        deck_opening(&land[0], &faces[0].1)?,
        deck_opening(&land[1], &faces[1].1)?,
    ];
    let active = piers
        .iter()
        .filter(|pier| {
            pier.iter().zip(&opening).all(|(face, profile)| {
                face.station.parse::<f32>().is_ok_and(|station| {
                    station > profile[0].station && station < profile[profile.len() - 1].station
                })
            })
        })
        .collect::<Vec<_>>();
    for side in 0..2 {
        face_profiles(
            out,
            &opening[side],
            faces[side].1[0].elevation,
            &active.iter().map(|pier| &pier[side]).collect::<Vec<_>>(),
            properties[side],
        )?;
    }
    columns(out, &[&active.len().to_string()])?;
    for pier in active {
        for face in pier {
            columns(out, &["4", face.station])?;
            columns(
                out,
                &face
                    .widths
                    .into_iter()
                    .zip(face.elevation)
                    .flat_map(|(width, height)| [numeric(width), numeric(height)])
                    .collect::<Vec<_>>(),
            )?;
        }
    }
    columns(out, &["F"])?;
    // The engine reserves its three approach/deck profiles and all authored
    // stepped pier vertices, including piers later clipped from the openings.
    Ok(3 * (land[0].len() + land[1].len() + 4) + 16 * piers.len())
}

pub(super) fn compile(sources: &ProjectSources, geometry: &str, plan: &str) -> R<Vec<u8>> {
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let authored = network(geometry)?;
    let ordered = reach_order(&file, &authored)?;
    let data = render_network(&file, &authored, &ordered, plan)?;
    let reach_count = ordered.len().to_string();
    let total = data
        .reach_bounds
        .last()
        .ok_or_else(|| invalid("empty stock Canal network"))?
        .1;
    let count = total.to_string();
    let expansion_count = (data.expansions.len() / 3).to_string();
    let bridge_count = data.bridge_count.to_string();
    let inline_count = data.inline_count.to_string();
    let structure_count = (data.bridge_count + data.inline_count).to_string();
    let mut out = format!(
        "{BANNER}\nSection - Arrays Sizes\n{:<64}\n",
        value(plan, "Short Identifier")?
    );
    columns(
        &mut out,
        &[
            &reach_count,
            &expansion_count,
            "1",
            &data.roughness.to_string(),
            &data.elevations.to_string(),
            "F",
        ],
    )?;
    columns(
        &mut out,
        &[
            &count,
            &(total + 8 * data.bridge_count + 2 * data.inline_count).to_string(),
            &(2 * data.bridge_count).to_string(),
            &bridge_count,
            &bridge_count,
            "0",
            &structure_count,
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
            "0",
            "0",
            "0",
            "0",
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
            &reach_count,
            &expansion_count,
            "1",
            "F",
            "T",
            "F",
            "0",
            &count,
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
            value(geometry, "Composite Channel Slope").unwrap_or("5"),
            "T",
            "F",
        ],
    )?;
    out.push_str("Section - Expansion and Contraction Coefficients\n");
    for row in data.expansions.chunks(9) {
        columns(
            &mut out,
            &row.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    out.push_str("Section - Job Control\n       1       1       1       F       F       1\nSection - Junction Information\n");
    let index = |key: &str| -> R<usize> {
        let key = fields(key);
        ordered
            .iter()
            .position(|&i| authored[i].key.as_slice() == key.as_slice())
            .ok_or_else(|| invalid("unknown stock Canal junction reach").into())
    };
    let upstream = records(geometry, "Up River,Reach")
        .map(index)
        .collect::<R<Vec<_>>>()?;
    let downstream = records(geometry, "Dn River,Reach")
        .map(index)
        .collect::<R<Vec<_>>>()?;
    let lengths = records(geometry, "Junc L&A")
        .map(fields)
        .collect::<Vec<_>>();
    let ([up], [a, b], [first, second]) = (
        upstream.as_slice(),
        downstream.as_slice(),
        lengths.as_slice(),
    ) else {
        return Err(invalid("stock Canal requires a one-to-two split junction").into());
    };
    if fields(value(geometry, "Junct Desc")?).as_slice() != ["", "0", "0", "-1", "0"] {
        return Err(invalid("unexpected stock Canal junction parameters").into());
    }
    columns(
        &mut out,
        &["F", "1", "2", "F", numeric(value(plan, "UNET ZTol")?), "F"],
    )?;
    columns(&mut out, &[&(up + 1).to_string(), "0"])?;
    columns(
        &mut out,
        &[&(a + 1).to_string(), "", &(b + 1).to_string(), ""],
    )?;
    columns(
        &mut out,
        &[
            first[0], first[0], first[0], second[0], second[0], second[0],
        ],
    )?;
    out.push_str("Section - Reach Boundaries\n");
    for (i, (&reach, &(first, last))) in ordered.iter().zip(&data.reach_bounds).enumerate() {
        let flags = if i == *up { ["T", "F"] } else { ["F", "T"] };
        let river = authored[reach].key[0];
        writeln!(
            out,
            "{:>8}{:>8}{first:>8}{last:>8}{:8}{river:<16}       F       F",
            flags[0], flags[1], ""
        )?;
        columns(&mut out, &["1"])?;
    }
    out.push_str(concat!(
        "Section - Encroachment Data\nSection - Observed Water Surface Data\nSection - Roughness Change Factors\nSection - Breach Data\n",
        "Section - Storage Area Data\nSection - Storage Area Connection Data\nSection - Pump Station Data\nSection - River Reach Data\n",
    ));
    out.push_str(&data.body);
    Ok(out.replace('\n', "\r\n").into_bytes())
}
