//! Legacy execution records for the qualified Beaver storage-area connection.
use crate::{
    R, invalid,
    junction_execution::{intersection, polylines, table_attributes},
    source::ProjectSources,
    stock_1d::BANNER,
    value,
};
use hdf5_reader::Hdf5File;
use std::{fmt::Write, fs};

fn fields(text: &str) -> Vec<&str> {
    text.split(',').map(str::trim).collect()
}

pub(crate) fn numeric(text: &str) -> &str {
    text.strip_prefix('0')
        .filter(|text| text.starts_with('.'))
        .unwrap_or(text)
}

pub(crate) fn series_field(value: f32) -> R<String> {
    if !value.is_finite() || !(0.0..10_000_000.0).contains(&value) {
        return Err(invalid("lateral ordinate outside the supported positive field range").into());
    }
    let value = f64::from(value);
    let text = if value == 0.0 {
        String::from("0")
    } else if value < 0.1 {
        let scientific = format!("{value:.2E}");
        let (mantissa, exponent) = scientific
            .split_once('E')
            .ok_or_else(|| invalid("invalid exponent in lateral ordinate"))?;
        format!("{mantissa}E{:+03}", exponent.parse::<i8>()?)
    } else {
        let digits = if value < 1.0 {
            0
        } else {
            (value as u32).ilog10() + 1
        };
        let decimals = 7 - digits;
        let factor = 10_u64.pow(decimals);
        // Cast f32 before scaling. Its binary mantissa fits exactly enough to
        // detect the decimal halfway values in the native 8-character field.
        let fixed = (value * factor as f64).round() as u64;
        let whole = fixed / factor;
        let remainder = fixed % factor;
        if remainder == 0 {
            whole.to_string()
        } else {
            let integral = if whole == 0 {
                String::new()
            } else {
                whole.to_string()
            };
            let fractional = format!("{remainder:0width$}", width = decimals as usize);
            format!("{integral}.{}", fractional.trim_end_matches('0'))
        }
    };
    if text.len() > 8 {
        return Err(invalid("lateral ordinate exceeds eight characters").into());
    }
    Ok(format!("{text:>8}"))
}

fn decimal(value: f64, digits: usize) -> String {
    let value = format!("{value:.digits$}");
    value
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_string()
}

pub(crate) fn columns(out: &mut String, items: &[&str]) -> R<()> {
    for item in items {
        if item.len() > 8 || !item.is_ascii() {
            return Err(
                invalid("invalid positional field width in Beaver execution record").into(),
            );
        }
        write!(out, "{item:>8}")?;
    }
    writeln!(out)?;
    Ok(())
}

pub(crate) fn fixed_fields<'a>(
    body: &'a str,
    key: &str,
    count: usize,
    per_row: usize,
    width: usize,
) -> R<Vec<&'a str>> {
    let mut lines = body.lines();
    lines
        .find(|line| {
            line.split_once('=')
                .is_some_and(|(name, _)| name.trim() == key)
        })
        .ok_or_else(|| invalid(key))?;
    let fields = lines
        .take(count.div_ceil(per_row))
        .flat_map(|line| line.as_bytes().chunks(width))
        .map(|bytes| Ok(std::str::from_utf8(bytes)?.trim()))
        .collect::<R<Vec<_>>>()?;
    if fields.len() != count {
        return Err(invalid("incorrect Beaver field count").into());
    }
    Ok(fields)
}

pub(crate) struct Section<'a> {
    pub(crate) station: &'a str,
    pub(crate) lengths: [&'a str; 3],
    pub(crate) body: &'a str,
}

pub(crate) fn node_header(
    out: &mut String,
    kind: u8,
    reach: &str,
    section: &Section<'_>,
    xy: Option<[f64; 2]>,
) -> R<()> {
    let station = section.station;
    let [left, channel, right] = section.lengths;
    write!(
        out,
        "NODE   {kind}{reach:<16}{station:<8}{left:>8}{channel:>8}{right:>8}       0{:16}",
        ""
    )?;
    if let Some([x, y]) = xy {
        let coordinate = |number| {
            let text = decimal(number, 3);
            if text.contains('.') {
                text
            } else {
                format!("{text}.")
            }
        };
        write!(out, "{:>16}{:>16}", coordinate(x), coordinate(y))?;
    }
    writeln!(out)?;
    Ok(())
}

pub(crate) fn cross_section(
    out: &mut String,
    reach: &str,
    section: &Section<'_>,
    xy: [f64; 2],
    table: (f32, f32, i32),
) -> R<(usize, usize)> {
    cross_section_with_roughness(out, reach, section, xy, table, false)
}

fn levee_crest(station: &str, elevations: &[&str]) -> R<String> {
    let station: f32 = station.parse()?;
    let mut previous = None;
    for pair in elevations.chunks_exact(2) {
        let x: f32 = pair[0].parse()?;
        let z: f32 = pair[1].parse()?;
        if station == x {
            return Ok(pair[1].to_owned());
        }
        if let Some((left, left_z)) = previous
            && left < station
            && station < x
        {
            let fraction = (station - left) / (x - left);
            return Ok(decimal(f64::from(left_z + (z - left_z) * fraction), 2));
        }
        previous = Some((x, z));
    }
    Err(invalid("levee station lies outside the cross-section profile").into())
}

pub(crate) fn cross_section_with_roughness(
    out: &mut String,
    reach: &str,
    section: &Section<'_>,
    xy: [f64; 2],
    (start, increment, table_count): (f32, f32, i32),
    omit_identical_entries: bool,
) -> R<(usize, usize)> {
    node_header(out, 1, reach, section, Some(xy))?;
    let body = section.body;
    let count: usize = value(body, "#Sta/Elev")?.parse()?;
    out.push_str("       1       F\n");
    columns(out, &[&count.to_string()])?;
    let elevations = fixed_fields(body, "#Sta/Elev", count * 2, 10, 8)?;
    for row in elevations.chunks(10) {
        columns(out, row)?;
    }
    let manning = fields(value(body, "#Mann")?);
    let roughness_count: usize = manning
        .first()
        .ok_or_else(|| invalid("missing Manning count"))?
        .parse()?;
    let roughness_fields = fixed_fields(body, "#Mann", roughness_count * 3, 9, 8)?;
    // The execution record omits roughness breakpoints beyond the cut section.
    let final_station = elevations[elevations.len() - 2].parse::<f64>()?;
    let mut roughness = Vec::new();
    for entry in roughness_fields.chunks_exact(3) {
        if entry[0].parse::<f64>()? <= final_station
            && !(omit_identical_entries && roughness.ends_with(&entry[..2]))
        {
            roughness.extend([entry[0], entry[1]]);
        }
    }
    let active_roughness_count = roughness.len() / 2;
    out.push_str("Section - XS Manning's/Roughness Data\n");
    columns(out, &[&active_roughness_count.to_string(), "F", "F", "0"])?;
    for row in roughness.chunks(10) {
        columns(out, row)?;
    }

    let banks = fields(value(body, "Bank Sta")?);
    let &[left, right] = banks.as_slice() else {
        return Err(invalid("invalid cross-section banks").into());
    };
    let coefficients = fields(value(body, "Exp/Cntr")?);
    let &[expansion, contraction] = coefficients.as_slice() else {
        return Err(invalid("invalid cross-section coefficients").into());
    };
    let mut levees = ["", "", "", "", "F", "F"];
    let left_crest;
    let right_crest;
    if let Ok(authored) = value(body, "Levee") {
        let levee = fields(authored);
        let &[
            left_flag,
            left_sta,
            left_z,
            right_flag,
            right_sta,
            right_z,
            "0" | "",
            "0" | "",
        ] = levee.as_slice()
        else {
            return Err(invalid("invalid Beaver levee section").into());
        };
        left_crest = (left_flag == "-1" && left_z.is_empty())
            .then(|| levee_crest(left_sta, &elevations))
            .transpose()?;
        right_crest = (right_flag == "-1" && right_z.is_empty())
            .then(|| levee_crest(right_sta, &elevations))
            .transpose()?;
        levees = [
            left_sta,
            left_crest.as_deref().unwrap_or(left_z),
            right_sta,
            right_crest.as_deref().unwrap_or(right_z),
            if left_flag == "-1" { "T" } else { "F" },
            if right_flag == "-1" { "T" } else { "F" },
        ];
    }
    columns(
        out,
        &[
            &levees[..],
            &[
                left,
                right,
                "F",
                "F",
                numeric(contraction),
                numeric(expansion),
                "",
                "",
            ],
        ]
        .concat(),
    )?;
    out.push_str("       0       0       F\n");
    let ineffective = value(body, "#XS Ineff").ok().map(fields);
    if let Some(["1", "-1"]) = ineffective.as_deref() {
        let source = fixed_fields(body, "#XS Ineff", 3, 3, 8)?;
        let permanent = fixed_fields(body, "Permanent Ineff", 1, 1, 8)?;
        if source
            .iter()
            .any(|field| !field.parse::<f32>().is_ok_and(f32::is_finite))
            || permanent.as_slice() != ["T"]
        {
            return Err(invalid("invalid single permanent ineffective-flow interval").into());
        }
        columns(out, &["1", "F"])?;
        columns(out, &[source[0], source[1], source[2], permanent[0]])?;
    } else if let Some(["2", mode @ ("0" | "-1")]) = ineffective.as_deref() {
        let source = fixed_fields(body, "#XS Ineff", 6, 6, 8)?;
        let permanent = if value(body, "Permanent Ineff").is_ok() {
            fixed_fields(body, "Permanent Ineff", 2, 2, 8)?
        } else {
            vec!["F", "F"]
        };
        let (left, right) = if *mode == "-1" {
            (source[0], source[4])
        } else {
            (elevations[0], elevations[elevations.len() - 2])
        };
        let enabled: Vec<_> = [
            [left, source[1], source[2], permanent[0]],
            [source[3], right, source[5], permanent[1]],
        ]
        .into_iter()
        .filter(|row| row[..3].iter().all(|field| !field.is_empty()))
        .collect();
        columns(out, &[&enabled.len().to_string(), "F"])?;
        for row in enabled {
            columns(out, &row)?;
        }
    } else if ineffective.is_some() {
        return Err(invalid("unsupported cross-section ineffective-flow layout").into());
    } else {
        out.push_str("       0       F\n");
    }
    columns(
        out,
        &[
            numeric(&decimal(f64::from(start), 2)),
            numeric(&decimal(f64::from(increment), 2)),
            &table_count.to_string(),
        ],
    )?;
    Ok((roughness_count, count))
}

pub(crate) fn culvert(
    out: &mut String,
    body: &str,
    label: &str,
    bottom_n: &str,
    group: &str,
    inline: bool,
) -> R<()> {
    culvert_with_flap(out, body, label, bottom_n, group, inline, false)
}

pub(crate) fn flap_culvert(out: &mut String, body: &str) -> R<()> {
    if value(body, "Lateral Weir Flap Gates")? != "2" {
        return Err(invalid("expected the qualified lateral culvert flap setting").into());
    }
    culvert_with_flap(out, body, "LW Culv", "LW Culv Bottom n", "1", false, true)
}

fn culvert_with_flap(
    out: &mut String,
    body: &str,
    label: &str,
    bottom_n: &str,
    group: &str,
    inline: bool,
    flap: bool,
) -> R<()> {
    let authored = fields(value(body, label)?);
    let &[
        shape,
        rise,
        span,
        length,
        top_n,
        entrance,
        exit,
        chart,
        scale,
        us_inv,
        ds_inv,
        count,
        name,
        "0",
        offset,
    ] = authored.as_slice()
    else {
        return Err(invalid("invalid Beaver culvert inputs").into());
    };
    let barrel_count: usize = count.parse()?;
    let positions = fixed_fields(body, label, barrel_count * 2, 10, 8)?;
    let name = name.trim();
    if inline {
        out.push_str("Inline Structure Culverts\n");
    }
    columns(out, &["1", if flap { "T" } else { "F" }, "F"])?;
    writeln!(
        out,
        "{group:>8}{count:>8}{name:<16}       F       0       0       F{:>8}",
        numeric(top_n),
    )?;
    columns(out, &[chart, scale, "20", "0"])?;
    columns(
        out,
        &[
            numeric(value(body, bottom_n)?),
            numeric(entrance),
            exit,
            rise,
            if span.is_empty() { rise } else { span },
            length,
            us_inv,
            ds_inv,
            ".01",
            ".001",
            offset,
            "F",
        ],
    )?;
    for row in positions.chunks(10) {
        columns(out, row)?;
    }
    if (inline && shape != "2") || (!inline && shape != "1") {
        return Err(invalid("invalid Beaver culvert shape").into());
    }
    Ok(())
}

fn lateral_structure(
    out: &mut String,
    reach: &str,
    section: &Section<'_>,
    areas: &[(&str, &str)],
    right_length: &str,
    last_xs: usize,
) -> R<()> {
    let body = section.body;
    let tail = fields(value(body, "Lateral Weir End")?);
    let &["", "", "", area] = tail.as_slice() else {
        return Err(invalid("unsupported Beaver lateral structure outlet").into());
    };
    let target = areas
        .iter()
        .position(|(name, _)| *name == area)
        .ok_or_else(|| invalid("missing Beaver lateral outlet storage area"))?
        + 1;
    let weir_count: usize = value(body, "Lateral Weir SE")?.parse()?;
    let width = value(body, "Lateral Weir WD")?;
    let coef = value(body, "Lateral Weir Coef")?;
    node_header(out, 6, reach, section, None)?;
    columns(out, &["F", coef, ".98", "F", "", "", "F", "F", "T", "F"])?;
    columns(
        out,
        &[
            "2", "2", "T", "4", "0", "F", "0", "F", ".02", "T", "F", "F", "F", "", "", width, "",
            "F", "F", "0",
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
            &weir_count.to_string(),
            "0",
            "F",
        ],
    )?;
    columns(
        out,
        &[
            &last_xs.to_string(),
            value(body, "Lateral Weir Distance")?,
            width,
            right_length,
        ],
    )?;
    for row in fixed_fields(body, "Lateral Weir SE", weir_count * 2, 10, 8)?.chunks(10) {
        columns(out, row)?;
    }
    out.push_str(" 3.4E+38\nSection - Gate Data\n");
    culvert(out, body, "LW Culv", "LW Culv Bottom n", "1", false)
}

pub(crate) fn storage_areas(out: &mut String, areas: &[(&str, &str)]) -> R<()> {
    out.push_str("Section - Storage Area Data\n");
    for (name, body) in areas {
        let point_count: usize = value(body, "Storage Area Surface Line")?.parse()?;
        let points = fixed_fields(body, "Storage Area Surface Line", point_count * 3, 3, 16)?;
        writeln!(out, "SA     8{:56}{name:<16}", "")?;
        columns(
            out,
            &[
                value(body, "Storage Area Area")?,
                value(body, "Storage Area Min Elev")?,
                "0",
                &point_count.to_string(),
                "F",
            ],
        )?;
        let points: Vec<_> = points.chunks_exact(3).rev().collect();
        for row in points.chunks(5) {
            for p in row {
                write!(out, "{:>16}{:>16}", p[0], p[1])?;
            }
            writeln!(out)?;
        }
    }
    Ok(())
}

fn storage_connection(out: &mut String, connection: &str, areas: &[(&str, &str)]) -> R<()> {
    let (header, body) = connection
        .split_once('\n')
        .ok_or_else(|| invalid("missing Beaver storage area connection data"))?;
    let (name, _) = header
        .split_once(',')
        .ok_or_else(|| invalid("invalid Beaver connection name"))?;
    let area_id = |field| -> R<String> {
        let name = value(body, field)?;
        let index = areas
            .iter()
            .position(|(key, _)| *key == name)
            .ok_or_else(|| invalid("missing Beaver storage-connection endpoint"))?;
        Ok((index + 1).to_string())
    };
    let up = area_id("Connection Up SA")?;
    let down = area_id("Connection Dn SA")?;
    writeln!(
        out,
        "Section - Storage Area Connection Data\nConn  10{:56}{name:<16}",
        ""
    )?;
    columns(out, &[&up, &down])?;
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
    out.push_str("Section - Gate Data\n");
    culvert(
        out,
        body,
        "Connection Culv",
        "Conn Culv Bottom n",
        "2",
        true,
    )?;
    out.push_str("       1       F\n");
    let count: usize = value(body, "Conn Weir SE")?.parse()?;
    columns(out, &[&count.to_string()])?;
    for row in fixed_fields(body, "Conn Weir SE", count * 2, 10, 8)?.chunks(10) {
        columns(out, row)?;
    }
    out.push_str(concat!(
        "Section - XS Manning's/Roughness Data\n",
        "       0       F       F       0\n",
        "                                       F       F                       F       F      .1      .3                \n",
        "       0       0       F\n       0       F\n",
        "                       0\n",
    ));
    let culvert_positions = fixed_fields(body, "Connection Culv", 2, 10, 8)?;
    columns(
        out,
        &[
            culvert_positions[0],
            culvert_positions[1],
            "20",
            value(body, "Conn HTab HWMax")?,
            value(body, "Conn HTab TWMax")?,
            "0",
            "",
        ],
    )?;
    out.push_str("       T       T       F       F\n       F\n");
    Ok(())
}

pub(crate) fn compile(sources: &ProjectSources) -> R<Vec<u8>> {
    let plan = fs::read_to_string(&sources.plan)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let (reach_body, storage_body) = geometry
        .split_once("\nStorage Area=")
        .ok_or_else(|| invalid("missing Beaver storage areas"))?;
    let (storage_body, connection) = storage_body
        .split_once("\nConnection=")
        .ok_or_else(|| invalid("missing Beaver storage-area connection"))?;
    let mut areas = Vec::new();
    for area in storage_body.split("\nStorage Area=") {
        let (header, body) = area
            .split_once('\n')
            .ok_or_else(|| invalid("invalid Beaver storage area"))?;
        let (name, _) = header
            .split_once(',')
            .ok_or_else(|| invalid("invalid Beaver storage area name"))?;
        areas.push((name.trim(), body));
    }
    let reach = fields(value(reach_body, "River Reach")?);
    let &[river, reach] = reach.as_slice() else {
        return Err(invalid("expected one Beaver reach").into());
    };

    let mut sections = Vec::new();
    let mut stations = Vec::new();
    for node in reach_body.split("\nType RM Length L Ch R =").skip(1) {
        let (header, body) = node
            .split_once('\n')
            .ok_or_else(|| invalid("missing Beaver cross section"))?;
        let info = fields(header);
        let &[kind @ ("1" | "6"), station, left, channel, right] = info.as_slice() else {
            return Err(invalid("unsupported Beaver reach node type").into());
        };
        if kind == "1" {
            stations.push([river, reach, station]);
        }
        sections.push((
            kind,
            Section {
                station,
                lengths: [left, channel, right],
                body,
            },
        ));
    }

    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let tables = table_attributes(&file, &stations)?;
    let centerline = polylines(&file, "/Geometry/River Centerlines", 1)?;
    let cutlines = polylines(&file, "/Geometry/Cross Sections", stations.len())?;
    let first_node = areas.len() + 2;
    let last_node = first_node + sections.len() - 1;
    let mut xs_records = String::new();
    let mut coefficients = Vec::new();
    let mut roughness_total = 0;
    let mut elevation_total = 0;
    let mut previous_coefs = "";
    let mut previous_right = "";
    let mut xs_index = 0;
    for (index, (kind, section)) in sections.iter().enumerate() {
        let node = first_node + index;
        if *kind == "6" {
            lateral_structure(
                &mut xs_records,
                reach,
                section,
                &areas,
                previous_right,
                node - 1,
            )?;
            continue;
        }
        let coefficients_here = value(section.body, "Exp/Cntr")?;
        if coefficients_here != previous_coefs {
            let parts = fields(coefficients_here);
            let &[expansion, contraction] = parts.as_slice() else {
                return Err(invalid("invalid Beaver expansion/contraction coefficients").into());
            };
            coefficients.extend([
                numeric(contraction).to_owned(),
                numeric(expansion).to_owned(),
                node.to_string(),
            ]);
            previous_coefs = coefficients_here;
        }
        let (roughness, elevations) = cross_section(
            &mut xs_records,
            reach,
            section,
            intersection(&cutlines[xs_index], &centerline[0])?,
            tables[xs_index],
        )?;
        xs_index += 1;
        roughness_total += roughness;
        elevation_total += elevations;
        previous_right = section.lengths[2];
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
            &first_node.saturating_sub(1).to_string(),
            "0",
            &(roughness_total + 5).to_string(),
            &(elevation_total + 4).to_string(),
            "F",
        ],
    )?;
    // The preallocation fields below describe the qualified 7.0.2 structure layout.
    let last = last_node.to_string();
    columns(
        &mut out,
        &[
            &last,
            "25",
            "0",
            "1",
            "0",
            &areas.len().to_string(),
            "2",
            "0",
        ],
    )?;
    columns(
        &mut out,
        &["0", "1", "0", "F", "T", "1", "0", "0", "2", "0", "0", "0"],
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
            &first_node.saturating_sub(1).to_string(),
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
            value(&geometry, "Composite Channel Slope")?,
            "T",
            "F",
        ],
    )?;
    out.push_str("Section - Expansion and Contraction Coefficients\n");
    columns(
        &mut out,
        &coefficients.iter().map(String::as_str).collect::<Vec<_>>(),
    )?;
    out.push_str(concat!(
        "Section - Job Control\n       1       1       1       F       F       1\n",
        "Section - Junction Information\nSection - Reach Boundaries\n",
    ));
    writeln!(
        out,
        "       T       T{first_node:>8}{last_node:>8}{:8}{river:<16}       F       F",
        ""
    )?;
    out.push_str(concat!(
        "Section - Encroachment Data\nSection - Observed Water Surface Data\n",
        "Section - Roughness Change Factors\nSection - Breach Data\n",
    ));
    storage_areas(&mut out, &areas)?;
    storage_connection(&mut out, connection, &areas)?;
    out.push_str("Section - Pump Station Data\nSection - River Reach Data\n");
    out.push_str(&xs_records);
    Ok(out.replace('\n', "\r\n").into_bytes())
}
