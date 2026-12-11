//! Legacy geometry records for qualified stock connected gate plans.
use crate::{
    R,
    contexp_plan::fields,
    geometry_source::{compound, trim_field},
    inline_gates_full::{clipped_profile, clipped_profile_with},
    invalid,
    junction_execution::{intersection, polylines, table_attributes},
    source::ProjectSources,
    stock_1d::BANNER,
    stock_1d_execution::{Section, columns, cross_section_with_roughness, node_header, numeric},
    stock_gate_plans::Reach,
    value,
};
use crate::{stock_1d_execution::fixed_fields, three_reaches_x_sections::normalize_manning};
use hdf5_reader::{ByteOrder, Datatype, Hdf5File};
use std::{fmt::Write, fs};

const WEIR_HEADER: &str = "IW Dist,WD,Coef,Skew,MaxSub,Min_El,Is_Ogee,SpillHt,DesHd";
const GATE_HEADER: &str =
    "IW Gate Name Wd,H,Inv,GCoef,Exp_T,Exp_O,Exp_H,Type,WCoef,Is_Ogee,SpillHt,DesHd,#Openings";
const SECTION_PROPERTIES: &str = "Section - XS Manning's/Roughness Data\n";

fn gate_centerline<'a>(lines: impl Iterator<Item = &'a str>, count: usize) -> R<Vec<&'a str>> {
    let entries = lines
        .take(count.div_ceil(10))
        .flat_map(|line| line.as_bytes().chunks(8))
        .map(|field| Ok(std::str::from_utf8(field)?.trim()))
        .collect::<R<Vec<_>>>()?;
    if count == 0 || entries.len() != count || entries.iter().any(|field| field.is_empty()) {
        return Err(invalid("invalid stock gate opening centerlines").into());
    }
    Ok(entries)
}

fn elevation_weir(
    out: &mut String,
    section: &Section<'_>,
    approach: &Section<'_>,
    reach: &str,
    prior_xs: &str,
) -> R<usize> {
    let body = section.body;
    let mut lines = body.lines().skip_while(|line| *line != WEIR_HEADER).skip(1);
    let [
        distance,
        width,
        coeff,
        skew,
        submergence,
        "",
        "-1",
        spillway_height,
        design_head,
        _,
        _,
        "",
    ] = fields(
        lines
            .next()
            .ok_or_else(|| invalid("missing elevation weir parameters"))?,
    )?
    else {
        return Err(invalid("unsupported elevation weir setup").into());
    };
    if !matches!(skew, "" | "0") || spillway_height.is_empty() || lines.next() != Some(GATE_HEADER)
    {
        return Err(invalid("unsupported elevation weir skew or gate layout").into());
    }
    let [
        name,
        gate_width,
        height,
        invert,
        discharge,
        trunnion,
        opening_exp,
        head_exp,
        "1",
        weir,
        "-1",
        gate_spillway_height,
        gate_design_head,
        nopen,
        opening_height,
        orifice,
    ] = fields(
        lines
            .next()
            .ok_or_else(|| invalid("missing elevation gate parameters"))?,
    )?
    else {
        return Err(invalid("unsupported ogee gate construction").into());
    };
    if name.is_empty() || !name.is_ascii() || name.len() > 16 {
        return Err(invalid("invalid elevation gate name").into());
    }
    let centerline = gate_centerline(lines, nopen.parse()?)?;
    let remaining =
        approach.lengths[1].parse::<f64>()? - distance.parse::<f64>()? - width.parse::<f64>()?;
    node_header(out, 5, reach, section, None)?;
    columns(
        out,
        &[
            "T",
            numeric(coeff),
            numeric(submergence),
            "F",
            "",
            numeric(design_head),
            "F",
            "F",
            "F",
            "F",
        ],
    )?;
    columns(
        out,
        &[
            "T",
            "1",
            numeric(distance),
            numeric(width),
            numeric(&remaining.to_string()),
            "F",
            value(body, "IW Pilot Flow")?,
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
            numeric(height),
            numeric(gate_width),
            numeric(invert),
            numeric(orifice),
            "F",
            nopen,
            "F",
            "F",
        ],
    )?;
    out.push_str("Section - Hydraulic Gate Computation Data\n");
    columns(
        out,
        &[
            numeric(opening_height),
            numeric(discharge),
            numeric(trunnion),
            numeric(opening_exp),
            numeric(head_exp),
            numeric(weir),
            numeric(gate_design_head),
            "T",
            "F",
            "F",
        ],
    )?;
    columns(out, &["F", "F", "F", "1", numeric(gate_spillway_height)])?;
    out.push_str("Section - Gate Opening Data\n");
    columns(out, &[nopen])?;
    out.push_str("Section - Gate Centerline Data\n");
    columns(out, &[nopen])?;
    for row in centerline.chunks(10) {
        columns(out, row)?;
    }
    let profile = clipped_profile(approach.body, body)?;
    out.push_str("       1       F\n");
    columns(out, &[&(profile.len() / 2).to_string()])?;
    for row in profile.chunks(10) {
        columns(out, &row.iter().map(String::as_str).collect::<Vec<_>>())?;
    }
    let tail = prior_xs
        .find(SECTION_PROPERTIES)
        .ok_or_else(|| invalid("missing elevation weir approach properties"))?;
    out.push_str(&prior_xs[tail..]);
    Ok(value(approach.body, "#Sta/Elev")?.parse::<usize>()?
        + value(body, "#Inline Weir SE")?.parse::<usize>()?)
}

fn stage_ordinates<'a>(body: &'a str, key: &str, count: usize) -> R<Vec<&'a str>> {
    fixed_fields(body, key, count * 2, 10, 8)
}

fn positional_rows(out: &mut String, fields: &[&str]) -> R<()> {
    for row in fields.chunks(10) {
        columns(out, row)?;
    }
    Ok(())
}

fn legacy_intersection(_station: f64, elevation: f64, land: &[[f64; 2]]) -> String {
    let [x0, z0] = land[0].map(|value| value as f32);
    let [x1, z1] = land[1].map(|value| value as f32);
    let station = f64::from(x0 + (elevation as f32 - z0) * (x1 - x0) / (z1 - z0));
    let digits =
        usize::try_from((6 - station.abs().log10().floor() as i32).clamp(0, 7)).unwrap_or(0);
    let text = format!("{station:.digits$}");
    if digits == 0 {
        text
    } else {
        numeric(text.trim_end_matches('0').trim_end_matches('.')).to_owned()
    }
}

fn culvert_groups(out: &mut String, body: &str, key: &str, inline: bool) -> R<usize> {
    let key_prefix = format!("\n{key}=");
    let sections = body.split(&key_prefix).skip(1).collect::<Vec<_>>();
    if sections.is_empty() {
        return Err(invalid("missing stock gate culvert groups").into());
    }
    let flap = if inline {
        match value(body, "Inline Weir Flap Gates")? {
            "1" => "T",
            "0" => "F",
            _ => return Err(invalid("unsupported inline culvert flap setting").into()),
        }
    } else {
        if value(body, "Lateral Weir Flap Gates")? != "0" {
            return Err(invalid("unsupported lateral culvert flap setting").into());
        }
        "F"
    };
    columns(out, &[&sections.len().to_string(), "F", flap])?;
    let bottom_n_key = format!("{key} Bottom n");
    for (index, section) in sections.iter().enumerate() {
        let (input, spec) = section
            .split_once('\n')
            .ok_or_else(|| invalid("missing stock gate culvert placement"))?;
        let [
            shape @ ("1" | "2"),
            rise,
            span,
            length,
            n,
            entrance,
            exit,
            chart,
            scale,
            us,
            ds,
            count,
            name,
            "0",
            offset,
        ] = fields(input)?
        else {
            return Err(invalid("unsupported stock gate culvert geometry").into());
        };
        let width = if shape == "1" && span.is_empty() {
            rise
        } else {
            span
        };
        let group = (index + 1).to_string();
        let n = numeric(n);
        writeln!(
            out,
            "{group:>8}{count:>8}{name:<16}       F       0       0       F{n:>8}"
        )?;
        columns(out, &[chart, scale, "20", "0"])?;
        columns(
            out,
            &[
                numeric(value(spec, &bottom_n_key)?),
                numeric(entrance),
                exit,
                rise,
                width,
                length,
                us,
                ds,
                ".01",
                ".001",
                offset,
                "F",
            ],
        )?;
        let expected = count.parse::<usize>()? * 2;
        let parsed = spec
            .lines()
            .take(expected.div_ceil(10))
            .flat_map(|line| line.as_bytes().chunks(8))
            .map(|part| Ok(std::str::from_utf8(part)?.trim()))
            .collect::<R<Vec<_>>>()?;
        if parsed.len() != expected {
            return Err(invalid("invalid stock gate culvert centerlines").into());
        }
        positional_rows(out, &parsed)?;
    }
    Ok(sections.len())
}

fn append_approach(
    out: &mut String,
    approach: &Section<'_>,
    structure: &Section<'_>,
    prior_xs: &str,
) -> R<usize> {
    let profile = clipped_profile_with(approach.body, structure.body, legacy_intersection)?;
    out.push_str("       1       F\n");
    columns(out, &[&(profile.len() / 2).to_string()])?;
    positional_rows(out, &profile.iter().map(String::as_str).collect::<Vec<_>>())?;
    let tail = prior_xs
        .find(SECTION_PROPERTIES)
        .ok_or_else(|| invalid("missing advanced inline approach properties"))?;
    out.push_str(&prior_xs[tail..]);
    Ok(value(approach.body, "#Sta/Elev")?.parse::<usize>()?
        + value(structure.body, "#Inline Weir SE")?.parse::<usize>()?)
}

fn advanced_weir(
    out: &mut String,
    structure: &Section<'_>,
    approach: &Section<'_>,
    reach: &str,
    prior_xs: &str,
) -> R<(usize, usize)> {
    let body = structure.body;
    let mut lines = body.lines().skip_while(|line| *line != WEIR_HEADER).skip(1);
    let [
        distance,
        width,
        coefficient,
        "0",
        submergence,
        "",
        "-1",
        _,
        design_head,
        _,
        _,
        "",
    ] = fields(
        lines
            .next()
            .ok_or_else(|| invalid("missing advanced inline weir parameters"))?,
    )?
    else {
        return Err(invalid("unsupported advanced inline weir geometry").into());
    };
    if lines.next() != Some(GATE_HEADER) {
        return Err(invalid("missing advanced inline gate definition").into());
    }
    let [
        name,
        span,
        height,
        invert,
        discharge,
        trunnion,
        opening_exp,
        head_exp,
        "0",
        weir,
        "0",
        "",
        "",
        openings,
        "0",
        orifice,
        "0",
        _,
        "",
        "0",
        "0",
        "0",
        "0",
    ] = fields(
        lines
            .next()
            .ok_or_else(|| invalid("missing advanced inline gate properties"))?,
    )?
    else {
        return Err(invalid("unsupported advanced inline sluice gate").into());
    };
    let centerlines = gate_centerline(lines, openings.parse()?)?;
    let [curve_count, rising_stage_only] = fields(value(body, "IW Outlet Rating Curve")?)?;
    if rising_stage_only != "False" {
        return Err(invalid("unsupported advanced inline outlet rating setting").into());
    }
    let remaining =
        approach.lengths[1].parse::<f64>()? - distance.parse::<f64>()? - width.parse::<f64>()?;
    let remaining_text = format!("{remaining:.2}");
    let remaining_text = remaining_text.trim_end_matches('0').trim_end_matches('.');
    node_header(out, 5, reach, structure, None)?;
    columns(
        out,
        &[
            "T",
            numeric(coefficient),
            numeric(submergence),
            "F",
            "",
            design_head,
            "F",
            "F",
            "F",
            "F",
        ],
    )?;
    columns(
        out,
        &[
            "T",
            "1",
            distance,
            width,
            remaining_text,
            "F",
            value(body, "IW Pilot Flow")?,
            "F",
            "F",
            "T",
            "T",
            "T",
        ],
    )?;
    out.push_str("Section - Gate Data\n");
    write!(out, "{name:<16}")?;
    columns(
        out,
        &[
            height,
            span,
            invert,
            numeric(orifice),
            "F",
            openings,
            "F",
            "F",
        ],
    )?;
    out.push_str("Section - Hydraulic Gate Computation Data\n");
    columns(
        out,
        &[
            "0",
            numeric(discharge),
            trunnion,
            opening_exp,
            numeric(head_exp),
            weir,
            "",
            "F",
            "F",
            "F",
        ],
    )?;
    columns(out, &["F", "F", "F", "1", ""])?;
    out.push_str("Section - Gate Opening Data\n");
    columns(out, &[openings, height])?;
    out.push_str("Section - Gate Centerline Data\n");
    columns(out, &[openings])?;
    positional_rows(out, &centerlines)?;
    out.push_str("Inline Structure Culverts\n");
    let culverts = culvert_groups(out, body, "IW Culv", true)?;
    out.push_str("Inline Structure Outlet Rating Curve\n");
    columns(out, &[curve_count, "F"])?;
    let curve = stage_ordinates(body, "IW Outlet Rating Curve", curve_count.parse()?)?;
    positional_rows(out, &curve)?;
    Ok((
        append_approach(out, approach, structure, prior_xs)?,
        culverts,
    ))
}

fn headwater_rows(cache: &Hdf5File, reach: &Reach<'_>) -> R<Vec<String>> {
    let data = cache.dataset("/Geometry/Structures/Default Weir Connectivity")?;
    let (width, id, id_len) = compound(&data, "SID")?;
    let (_, location, location_len) = compound(&data, "HW/TW")?;
    let (_, station, station_len) = compound(&data, "RS/FP")?;
    let Datatype::Compound { fields, .. } = data.dtype() else {
        return Err(invalid("invalid stock lateral connectivity datatype").into());
    };
    let offset = fields
        .iter()
        .find_map(|field| {
            (field.name == "Station"
                && matches!(
                    field.datatype,
                    Datatype::FloatingPoint {
                        size: 4,
                        byte_order: ByteOrder::LittleEndian
                    }
                ))
            .then_some(field.byte_offset as usize)
        })
        .ok_or_else(|| invalid("missing stock lateral headwater distances"))?;
    let raw = data.read_raw_bytes()?;
    if width == 0 || id_len != 4 || offset + 4 > width || !raw.len().is_multiple_of(width) {
        return Err(invalid("invalid stock lateral connectivity fields").into());
    }
    let mut rows = Vec::new();
    for row in raw.chunks_exact(width) {
        if row[id..id + id_len] != [0; 4]
            || trim_field(&row[location..location + location_len])? != "HW"
        {
            return Err(invalid("unsupported stock lateral headwater source").into());
        }
        let name = trim_field(&row[station..station + station_len])?;
        let section = reach
            .sections
            .iter()
            .position(|(kind, section)| *kind == 1 && section.station == name)
            .ok_or_else(|| invalid("unknown stock lateral headwater section"))?;
        let distance = f32::from_le_bytes(row[offset..offset + 4].try_into()?);
        if !distance.is_finite() {
            return Err(invalid("invalid stock lateral headwater distance").into());
        }
        rows.extend([
            reach.solver_node(section + 1).to_string(),
            distance.to_string(),
        ]);
    }
    Ok(rows)
}

fn lateral(
    out: &mut String,
    structure: &Section<'_>,
    reach: &Reach<'_>,
    cache: &Hdf5File,
) -> R<usize> {
    let body = structure.body;
    let ["", "", "", storage] = fields(value(body, "Lateral Weir End")?)? else {
        return Err(invalid("expected lateral weir storage-area outlet").into());
    };
    if reach.storage.map(|(area, _)| area) != Some(storage)
        || value(body, "Lateral Weir Pos")? != "3"
        || value(body, "Lateral Weir Type")? != "0"
        || value(body, "Lateral Weir WSCriteria")? != "-1"
        || fields(value(body, "Lateral Weir Connection Pos and Dist")?)? != ["1", ""]
    {
        return Err(invalid("unsupported stock lateral weir controls").into());
    }
    let count = value(body, "Lateral Weir SE")?;
    let compatibility = headwater_rows(cache, reach)?;
    if compatibility.is_empty() {
        return Err(invalid("missing stock lateral headwater connections").into());
    }
    node_header(out, 6, reach.name, structure, None)?;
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
            count,
            "T",
            "4",
            value(body, "Lateral Weir Distance")?,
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
            "1",
            "F",
            "0",
            "F",
            "F",
            "F",
            "0",
            "0",
            "T",
            &(compatibility.len() / 2).to_string(),
            "0",
            "F",
        ],
    )?;
    positional_rows(
        out,
        &compatibility.iter().map(String::as_str).collect::<Vec<_>>(),
    )?;
    positional_rows(
        out,
        &stage_ordinates(body, "Lateral Weir SE", count.parse()?)?,
    )?;
    out.push_str(" 3.4E+38\nSection - Gate Data\n");
    culvert_groups(out, body, "LW Culv", false)
}

fn cross_section(
    out: &mut String,
    section: &Section<'_>,
    reach: &str,
    xy: [f64; 2],
    table: (f32, f32, i32),
) -> R<(usize, usize)> {
    let body = section.body;
    if !value(body, "#XS Ineff")
        .ok()
        .is_some_and(|header| fields::<2>(header).ok() == Some(["3", "-1"]))
    {
        return cross_section_with_roughness(out, reach, section, xy, table, true);
    }
    // Reuse the common XS writer, expanding this profile's three authored
    // blocked ineffective zones in the usual solver tail position.
    let blocked = fixed_fields(body, "#XS Ineff", 9, 9, 8)?;
    let permanent = fixed_fields(body, "Permanent Ineff", 3, 3, 8)?;
    let filtered = body
        .lines()
        .scan(0, |skip, line| {
            let keep = if *skip > 0 {
                *skip -= 1;
                false
            } else if line.starts_with("#XS Ineff=") || line.starts_with("Permanent Ineff=") {
                *skip = 1;
                false
            } else {
                true
            };
            Some(keep.then_some(line))
        })
        .flatten()
        .collect::<Vec<_>>()
        .join("\n");
    let normalized = Section {
        body: &filtered,
        ..*section
    };
    let counts = cross_section_with_roughness(out, reach, &normalized, xy, table, true)?;
    let (_, end) = out
        .rsplit_once("       0       F\n")
        .ok_or_else(|| invalid("missing stock cross-section ineffective-flow tail"))?;
    let start = out.len() - end.len() - "       0       F\n".len();
    let mut zones = String::new();
    columns(&mut zones, &["3", "F"])?;
    for (row, flag) in blocked.chunks_exact(3).zip(permanent) {
        columns(&mut zones, &[row[0], row[1], row[2], flag])?;
    }
    out.replace_range(start..start + "       0       F\n".len(), &zones);
    Ok(counts)
}

fn write_storage(out: &mut String, storage: Option<(&str, &str)>) -> R<()> {
    out.push_str("Section - Storage Area Data\n");
    let Some((area, body)) = storage else {
        return Ok(());
    };
    let count: usize = value(body, "Storage Area Surface Line")?.parse()?;
    let fields = fixed_fields(body, "Storage Area Surface Line", count * 3, 3, 16)?;
    let first = fields
        .get(..3)
        .ok_or_else(|| invalid("missing stock storage perimeter"))?;
    let mut points = fields.chunks_exact(3).collect::<Vec<_>>();
    if points.last().copied() != Some(first) {
        points.push(first);
    }
    writeln!(out, "SA     8{:56}{area:<16}", "")?;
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

pub(crate) fn compile(sources: &ProjectSources) -> R<Vec<u8>> {
    let plan = fs::read_to_string(&sources.plan)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let reach = Reach::read(&geometry)?;
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let keys = reach
        .sections
        .iter()
        .filter(|(kind, _)| *kind == 1)
        .map(|(_, section)| [reach.river, reach.name, section.station])
        .collect::<Vec<_>>();
    let tables = table_attributes(&file, &keys)?;
    let centerline = polylines(&file, "/Geometry/River Centerlines", 1)?;
    let cutlines = polylines(&file, "/Geometry/Cross Sections", keys.len())?;
    let mut coefficients = Vec::new();
    let mut previous_coefs = None;
    let mut last_xs = String::new();
    let mut nodes = String::new();
    let mut last_n = 0;
    let (mut xs, mut roughness, mut elevations, mut culverts) = (0, 0, 0, 0);
    let advanced = reach.storage.is_some();
    for (index, (kind, section)) in reach.sections.iter().enumerate() {
        match kind {
            6 => {
                culverts += lateral(&mut nodes, section, &reach, &file)?;
                continue;
            }
            5 => {
                let approach = &reach.sections[index - 1].1;
                if advanced {
                    let (z, groups) =
                        advanced_weir(&mut nodes, section, approach, reach.name, &last_xs)?;
                    elevations += z;
                    culverts += groups;
                } else {
                    elevations +=
                        elevation_weir(&mut nodes, section, approach, reach.name, &last_xs)?;
                }
                roughness += last_n;
                continue;
            }
            _ => (),
        }
        let [expansion, contraction] = fields(value(section.body, "Exp/Cntr")?)?;
        if previous_coefs != Some([expansion, contraction]) {
            coefficients.push([
                numeric(contraction).to_owned(),
                numeric(expansion).to_owned(),
                reach.solver_node(index + 1).to_string(),
            ]);
            previous_coefs = Some([expansion, contraction]);
        }
        last_xs.clear();
        let xy = intersection(&cutlines[xs], &centerline[0])?;
        let [authored_count, _, _] = fields(value(section.body, "#Mann")?)?;
        let normalized = if advanced {
            normalize_manning(section.body)?
        } else {
            std::borrow::Cow::Borrowed(section.body)
        };
        let section = Section {
            body: &normalized,
            ..*section
        };
        let (_, z) = cross_section(&mut last_xs, &section, reach.name, xy, tables[xs])?;
        let n = authored_count.parse::<usize>()?;
        nodes.push_str(&last_xs);
        last_n = n;
        roughness += n;
        elevations += z;
        xs += 1;
    }
    let short = value(&plan, "Short Identifier")?;
    let count = reach.solver_node(reach.sections.len());
    let groups = coefficients.len().to_string();
    let mut out = format!("{BANNER}\nSection - Arrays Sizes\n{short:<64}\n");
    columns(
        &mut out,
        &[
            "1",
            &groups,
            "0",
            &roughness.to_string(),
            &elevations.to_string(),
            "F",
        ],
    )?;
    // The active culvert and outlet layout has a larger legacy array reservation.
    let reserved = if advanced { 9 } else { 2 };
    let structures = reach.sections.iter().filter(|(kind, _)| *kind != 1).count();
    let has_lateral = if advanced { "1" } else { "0" };
    columns(
        &mut out,
        &[
            &count.to_string(),
            &(count + reserved).to_string(),
            "0",
            has_lateral,
            "0",
            &culverts.to_string(),
            &structures.to_string(),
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
            has_lateral,
            "0",
            "0",
            has_lateral,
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
            &groups,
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
    for row in coefficients.chunks(3) {
        columns(
            &mut out,
            &row.iter().flatten().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    out.push_str(concat!(
        "Section - Job Control\n       1       1       1       F       F       1\n",
        "Section - Junction Information\nSection - Reach Boundaries\n",
    ));
    writeln!(
        out,
        "       T       T{:>8}{count:>8}{:8}{:<16}       F       F",
        reach.solver_node(1),
        "",
        reach.river
    )?;
    out.push_str(concat!(
        "Section - Encroachment Data\nSection - Observed Water Surface Data\n",
        "Section - Roughness Change Factors\nSection - Breach Data\n",
    ));
    write_storage(&mut out, reach.storage)?;
    out.push_str("Section - Storage Area Connection Data\nSection - Pump Station Data\nSection - River Reach Data\n");
    out.push_str(&nodes);
    Ok(out.replace('\n', "\r\n").into_bytes())
}
