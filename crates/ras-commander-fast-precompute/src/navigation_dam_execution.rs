//! Native-compatible execution geometry for the stock navigation dam plans.

use crate::{
    R,
    bald_eagle_p15::execution::profiles::{self, Point},
    invalid,
    junction_execution::{intersection, polylines, table_attributes},
    pumps_plan::{fields, records},
    source::{ProjectSources, read_ras_text},
    stock_1d::BANNER,
    stock_1d_execution::{Section, columns, cross_section, fixed_fields, node_header, numeric},
    three_reaches_x_sections::normalize_manning,
    value,
};
use hdf5_reader::Hdf5File;
use std::fmt::Write;

const ROUGHNESS: &str = "Section - XS Manning's/Roughness Data\n";

fn ground_and_crest(ground: &[Point], crest: &[Point]) -> R<Vec<Point>> {
    let mut profile = profiles::through_crest(ground, crest)?;
    for line in [ground, crest] {
        for pair in line.windows(2) {
            let x = pair[0].station;
            if pair[1].station != x {
                continue;
            }
            let side = |line: &[Point], before: bool| {
                let exact = line.iter().filter(|point| point.station == x);
                let limit = if before {
                    exact.clone().next()
                } else {
                    exact.last()
                };
                limit
                    .map(|p| p.elevation)
                    .or_else(|| profiles::height(line, x))
            };
            let a = side(ground, true)
                .into_iter()
                .chain(side(crest, true))
                .max_by(f32::total_cmp);
            let b = side(ground, false)
                .into_iter()
                .chain(side(crest, false))
                .max_by(f32::total_cmp);
            if let (Some(a), Some(b)) = (a, b) {
                profile.retain(|point| point.station != x);
                profile.push(Point {
                    station: x,
                    elevation: a,
                });
                profile.push(Point {
                    station: x,
                    elevation: b,
                });
            }
        }
    }
    profile.sort_by(|a, b| a.station.total_cmp(&b.station));
    profile.dedup();
    Ok(profile)
}

fn gate(out: &mut String, terms: &[&str], centers: &[&str]) -> R<()> {
    let [
        name,
        width,
        height,
        invert,
        coefficient,
        "0",
        "1",
        "0.5",
        "0" | "1",
        weir,
        "0",
        "",
        "",
        count,
        "0",
        discharge,
        "0",
        _,
        "",
        "0",
        "0",
        "0",
        "0",
    ] = terms
    else {
        return Err(invalid("unsupported stock navigation gate layout").into());
    };
    if name.is_empty() || name.len() > 12 {
        return Err(invalid("invalid stock navigation gate name").into());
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
            count,
            "F",
            "F",
        ],
    )?;
    out.push_str("Section - Hydraulic Gate Computation Data\n");
    columns(
        out,
        &[
            "0",
            numeric(coefficient),
            "0",
            "1",
            ".5",
            numeric(weir),
            "",
            "F",
            "F",
            "F",
        ],
    )?;
    columns(out, &["F", "F", "F", "1", ""])?;
    out.push_str("Section - Gate Opening Data\n");
    columns(out, &[count, numeric(height)])?;
    out.push_str("Section - Gate Centerline Data\n");
    columns(out, &[count])?;
    for row in centers.chunks(10) {
        columns(out, row)?;
    }
    Ok(())
}

fn inline(
    out: &mut String,
    reach: &str,
    section: &Section<'_>,
    upstream: &Section<'_>,
    properties: &str,
) -> R<usize> {
    let body = section.body;
    let mut rows = body.lines();
    if value(body, "IW Pilot Flow")? != "0"
        || value(body, "Inline Weir Flap Gates")? != "0"
        || !rows.any(|row| row.starts_with("IW Dist,WD,Coef,Skew,"))
    {
        return Err(invalid("unsupported stock navigation inline parameters").into());
    }
    let terms = fields(rows.next().unwrap_or_default());
    let [
        distance,
        width,
        coefficient,
        "0",
        submerged,
        "",
        ogee @ ("0" | "-1"),
        _,
        design,
        "0",
        "0",
        "",
    ] = terms.as_slice()
    else {
        return Err(invalid("unexpected stock navigation weir settings").into());
    };
    let groups = body
        .lines()
        .filter(|line| line.starts_with("IW Gate Name Wd,"))
        .count();
    if groups == 0 {
        return Err(invalid("missing stock navigation gate groups").into());
    }
    node_header(out, 5, reach, section, None)?;
    let ogee = *ogee == "-1";
    columns(
        out,
        &[
            if ogee { "T" } else { "F" },
            numeric(coefficient),
            numeric(submerged),
            "F",
            "",
            numeric(design),
            "F",
            "F",
            if ogee { "F" } else { "T" },
            "F",
        ],
    )?;
    let tail =
        upstream.lengths[1].parse::<f32>()? - distance.parse::<f32>()? - width.parse::<f32>()?;
    columns(
        out,
        &[
            "T",
            &groups.to_string(),
            numeric(distance),
            numeric(width),
            &profiles::number(tail),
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
    while rows.any(|row| row.starts_with("IW Gate Name Wd,")) {
        let terms = fields(
            rows.next()
                .ok_or_else(|| invalid("missing stock navigation gate controls"))?,
        );
        let count = terms
            .get(13)
            .ok_or_else(|| invalid("missing stock navigation gate center count"))?
            .parse::<usize>()?;
        let centers = rows
            .by_ref()
            .take(count.div_ceil(10))
            .flat_map(|row| row.as_bytes().chunks(8))
            .take(count)
            .map(|field| std::str::from_utf8(field).map(str::trim))
            .collect::<Result<Vec<_>, _>>()?;
        if centers.len() != count {
            return Err(invalid("stock navigation gate center count mismatch").into());
        }
        gate(out, &terms, &centers)?;
    }
    let crest_count = value(body, "#Inline Weir SE")?.parse::<usize>()?;
    let crest = profiles::points(&fixed_fields(
        body,
        "#Inline Weir SE",
        crest_count * 2,
        8,
        8,
    )?)?;
    let ground = profiles::terrain(upstream.body)?;
    let output = ground_and_crest(&ground, &crest)?;
    if output.is_empty() {
        return Err(invalid("empty stock navigation weir profile").into());
    }
    out.push_str("       1       F\n");
    profiles::profile(out, &output)?;
    out.push_str(properties);
    Ok(ground.len() + crest_count)
}

fn sort_roughness(out: &mut String) -> R<()> {
    let header = out
        .find(ROUGHNESS)
        .ok_or_else(|| invalid("missing stock navigation roughness"))?
        + ROUGHNESS.len();
    let (control, _) = out[header..]
        .split_once('\n')
        .ok_or_else(|| invalid("missing stock navigation roughness count"))?;
    let count = control
        .split_whitespace()
        .next()
        .ok_or_else(|| invalid("missing stock navigation roughness count"))?
        .parse::<usize>()?;
    let offset = header + control.len() + 1;
    let mut read = out[offset..].split_inclusive('\n');
    let mut end = offset;
    let mut breakpoints = Vec::new();
    for _ in 0..count.div_ceil(5) {
        let row = read
            .next()
            .ok_or_else(|| invalid("short stock navigation roughness row"))?;
        end += row.len();
        for pair in row.trim_end_matches('\n').as_bytes().chunks_exact(16) {
            let station = std::str::from_utf8(&pair[..8])?.trim();
            let coefficient = std::str::from_utf8(&pair[8..])?.trim();
            breakpoints.push((station.parse::<f64>()?, station, coefficient));
        }
    }
    if breakpoints.len() != count {
        return Err(invalid("stock navigation roughness row width mismatch").into());
    }
    if !breakpoints.is_sorted_by(|a, b| a.0 <= b.0) {
        breakpoints.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut sorted = String::new();
        for row in breakpoints.chunks(5) {
            columns(
                &mut sorted,
                &row.iter()
                    .flat_map(|(_, x, n)| [*x, *n])
                    .collect::<Vec<_>>(),
            )?;
        }
        out.replace_range(offset..end, &sorted);
    }
    Ok(())
}

fn cross_features(out: &mut String, raw: &Section<'_>, write_obstructions: bool) -> R<()> {
    sort_roughness(out)?;
    if let Some(name) = records(raw.body, "Node Name").next() {
        if name.len() > 16 || !name.is_ascii() {
            return Err(invalid("unsupported stock navigation node name").into());
        }
        out.replace_range(64..80, &format!("{name:<16}"));
    }
    if write_obstructions {
        let elevations = value(raw.body, "#Sta/Elev")?.parse::<usize>()?;
        let stations = fixed_fields(raw.body, "#Sta/Elev", elevations * 2, 10, 8)?;
        let first = *stations
            .first()
            .ok_or_else(|| invalid("missing stock navigation cross section start"))?;
        let last = stations[stations.len() - 2];
        let mut rows = Vec::new();
        let controls = records(raw.body, "#Block Obstruct").next();
        let input = match controls {
            Some(settings) if fields(settings).as_slice() == ["2", "0"] => {
                fixed_fields(raw.body, "#Block Obstruct", 6, 6, 8)?
            }
            Some(_) => {
                return Err(invalid("unqualified stock navigation obstruction layout").into());
            }
            None => vec![""; 6],
        };
        if !input[1].is_empty() && !input[2].is_empty() {
            let begin = if matches!(input[0], "" | "0") {
                first
            } else {
                input[0]
            };
            rows.extend([begin, input[1], input[2]]);
        }
        rows.extend([first, last, "0"]);
        if !input[3].is_empty() && !input[5].is_empty() {
            let end = if matches!(input[4], "" | "0") {
                last
            } else {
                input[4]
            };
            rows.extend([input[3], end, input[5]]);
        }
        const PLACEHOLDER: &str = "       0       0       F\n";
        let offset = out
            .find(PLACEHOLDER)
            .ok_or_else(|| invalid("missing stock navigation obstruction flag"))?;
        let mut section = String::new();
        columns(&mut section, &[&(rows.len() / 3).to_string(), "0", "F"])?;
        columns(&mut section, &rows)?;
        out.replace_range(offset..offset + PLACEHOLDER.len(), &section);
    }
    Ok(())
}

pub(crate) fn compile(sources: &ProjectSources) -> R<Vec<u8>> {
    let geometry = read_ras_text(&sources.geometry)?;
    let plan = read_ras_text(&sources.plan)?;
    if records(&geometry, "River Reach").count() != 1 {
        return Err(invalid("stock navigation supports one reach per plan").into());
    }
    let ids = fields(value(&geometry, "River Reach")?);
    let [river, reach] = ids.as_slice() else {
        return Err(invalid("invalid stock navigation reach").into());
    };
    let mut nodes = Vec::new();
    for block in geometry.split("\nType RM Length L Ch R =").skip(1) {
        let (head, body) = block
            .split_once('\n')
            .ok_or_else(|| invalid("missing stock navigation node data"))?;
        let values = fields(head);
        let [kind @ ("1" | "5"), station, left, middle, right] = values.as_slice() else {
            return Err(invalid("unsupported stock navigation node kind").into());
        };
        nodes.push((
            *kind,
            Section {
                station,
                lengths: [left, middle, right],
                body,
            },
        ));
    }
    if nodes.first().is_none_or(|(kind, _)| *kind != "1")
        || nodes.last().is_none_or(|(kind, _)| *kind != "1")
    {
        return Err(invalid("stock navigation requires exterior cross sections").into());
    }
    let keys = nodes
        .iter()
        .filter(|(kind, _)| *kind == "1")
        .map(|(_, section)| [*river, *reach, section.station])
        .collect::<Vec<_>>();
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let tables = table_attributes(&file, &keys)?;
    let center = polylines(&file, "/Geometry/River Centerlines", 1)?;
    let cutlines = polylines(&file, "/Geometry/Cross Sections", keys.len())?;
    let mut expansion = None;
    let mut expansions = Vec::new();
    let mut written = String::new();
    let mut body = String::new();
    let mut rough = 0_usize;
    let mut elevations = 0;
    let mut last_rough = 0;
    let mut index = 0;
    let mut dams = 0_usize;
    let write_obstructions = records(&geometry, "#Block Obstruct").next().is_some();
    for (position, (kind, section)) in nodes.iter().enumerate() {
        if *kind == "5" {
            let offset = written
                .find(ROUGHNESS)
                .ok_or_else(|| invalid("missing stock navigation approach properties"))?;
            elevations += inline(
                &mut body,
                reach,
                section,
                &nodes[position - 1].1,
                &written[offset..],
            )?;
            rough += last_rough;
            dams += 1;
            continue;
        }
        let coefficients = fields(value(section.body, "Exp/Cntr")?);
        let [expand, contract] = coefficients.as_slice() else {
            return Err(invalid("invalid stock navigation loss coefficients").into());
        };
        if expansion != Some((*expand, *contract)) {
            expansions.extend([
                numeric(contract).to_owned(),
                numeric(expand).to_owned(),
                (position + 1).to_string(),
            ]);
            expansion = Some((*expand, *contract));
        }
        let normalized = normalize_manning(section.body)?;
        let xy = match intersection(&cutlines[index], &center[0]) {
            Ok(point) => point,
            Err(error) if error.to_string().starts_with("missing") => {
                // The source has legacy default cut lines whose end-to-end
                // midpoint is used when the reach centerline does not cross.
                let [left, .., right] = cutlines[index].as_slice() else {
                    return Err(invalid("missing stock navigation cut-line endpoints").into());
                };
                [(left[0] + right[0]) / 2.0, (left[1] + right[1]) / 2.0]
            }
            Err(error) => {
                return Err(invalid(&format!(
                    "navigation cross section {}: {error}",
                    section.station
                ))
                .into());
            }
        };
        written.clear();
        let (_, points) = cross_section(
            &mut written,
            reach,
            &Section {
                body: &normalized,
                ..*section
            },
            xy,
            tables[index],
        )?;
        cross_features(&mut written, section, write_obstructions)?;
        body.push_str(&written);
        last_rough = fields(value(section.body, "#Mann")?)[0].parse::<usize>()?;
        rough += last_rough;
        elevations += points;
        index += 1;
    }
    let count = nodes.len();
    let short = value(&plan, "Short Identifier")?;
    if short.len() > 64 || !short.is_ascii() || dams == 0 {
        return Err(invalid("invalid stock navigation plan identifier or controls").into());
    }
    let expansion_count = (expansions.len() / 3).to_string();
    let mut out = format!("{BANNER}\nSection - Arrays Sizes\n{short:<64}\n");
    columns(
        &mut out,
        &[
            "1",
            &expansion_count,
            "0",
            &rough.to_string(),
            &elevations.to_string(),
            "F",
        ],
    )?;
    let dams = dams.to_string();
    let synthetic = 2 * dams.parse::<usize>()?;
    columns(
        &mut out,
        &[
            &count.to_string(),
            &(count + synthetic).to_string(),
            "0",
            "0",
            "0",
            "0",
            &dams,
            "0",
        ],
    )?;
    columns(
        &mut out,
        &["0", &dams, "0", "F", "T", "0", "0", "0", "0", "0", "0", "0"],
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
            &expansion_count,
            "0",
            "F",
            "T",
            "F",
            "0",
            &count.to_string(),
            value(&plan, "Split Flow NTrial")?,
            "F",
            "F",
            "F",
            "0",
        ],
    )?;
    let critical = numeric(value(&plan, "Critical Tol")?);
    columns(
        &mut out,
        &[
            value(&plan, "K Sum by GR")?,
            ".01",
            "F",
            critical,
            value(&plan, "Num of Std Step Trials")?,
            numeric(value(&plan, "Max Error Tol")?),
            critical,
            "T",
            value(&geometry, "Composite Channel Slope").unwrap_or("5"),
            "T",
            "F",
        ],
    )?;
    out.push_str("Section - Expansion and Contraction Coefficients\n");
    for row in expansions.chunks(9) {
        columns(
            &mut out,
            &row.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    out.push_str("Section - Job Control\n       1       1       1       F       F       1\nSection - Junction Information\nSection - Reach Boundaries\n");
    writeln!(
        out,
        "       T       T       1{count:>8}{:8}{river:<16}       F       F",
        ""
    )?;
    out.push_str(concat!(
        "Section - Encroachment Data\nSection - Observed Water Surface Data\nSection - Roughness Change Factors\nSection - Breach Data\n",
        "Section - Storage Area Data\nSection - Storage Area Connection Data\nSection - Pump Station Data\nSection - River Reach Data\n",
    ));
    out.push_str(&body);
    Ok(out.replace('\n', "\r\n").into_bytes())
}
