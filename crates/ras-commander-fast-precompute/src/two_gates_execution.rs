//! Fixed-width execution records for the qualified TwoGateGrps lateral structure.

use crate::{
    R,
    geometry_source::{compound, trim_field},
    invalid,
    junction_execution::{intersection, polylines, table_attributes},
    source::ProjectSources,
    stock_1d::BANNER,
    stock_1d_execution::{
        Section, columns, cross_section, fixed_fields, node_header, numeric, storage_areas,
    },
    value,
};
use hdf5_reader::{ByteOrder, Datatype, Hdf5File};
use std::{borrow::Cow, fmt::Write, fs};

const GATE_HEADER: &str =
    "LW Gate Name Wd,H,Inv,GCoef,Exp_T,Exp_O,Exp_H,Type,WCoef,Is_Ogee,SpillHt,DesHd,#Openings";

fn fields(line: &str) -> Vec<&str> {
    line.split(',').map(str::trim).collect()
}

fn normalize_manning(body: &str) -> R<Cow<'_, str>> {
    let header = fields(value(body, "#Mann")?);
    let &[count, mode, region] = header.as_slice() else {
        return Err(invalid("invalid cross-section Manning header").into());
    };
    let count: usize = count.parse()?;
    let items = fixed_fields(body, "#Mann", count * 3, 9, 8)?;
    let mut entries: Vec<&[&str]> = Vec::with_capacity(count);
    for row in items.chunks_exact(3) {
        // An interpolated cross section can have two breakpoints at one
        // station. The solver keeps the last roughness at that station.
        if let Some(last) = entries.last_mut()
            && last[0] == row[0]
        {
            *last = row;
        } else {
            entries.push(row);
        }
    }
    if entries.len() == count {
        return Ok(Cow::Borrowed(body));
    }
    let (prefix, original) = body
        .split_once("\n#Mann=")
        .ok_or_else(|| invalid("missing Manning source record"))?;
    let mut normalized = format!("{prefix}\n#Mann= {} , {mode} , {region}\n", entries.len());
    for row in entries.chunks(3) {
        let row: Vec<_> = row
            .iter()
            .flat_map(|record| record.iter().copied())
            .collect();
        columns(&mut normalized, &row)?;
    }
    for line in original.split_inclusive('\n').skip(1 + count.div_ceil(3)) {
        normalized.push_str(line);
    }
    Ok(Cow::Owned(normalized))
}

pub(crate) fn gate_records(out: &mut String, body: &str) -> R<usize> {
    let mut groups = 0;
    out.push_str("Section - Gate Data\n");
    for group in body.split(GATE_HEADER).skip(1) {
        let mut lines = group.lines().skip(1);
        let entries = fields(
            lines
                .next()
                .ok_or_else(|| invalid("missing lateral gate definition"))?,
        );
        let &[
            name,
            width,
            height,
            invert,
            coefficient,
            trunnion,
            opening,
            head,
            "0",
            weir,
            "0",
            "",
            "",
            opening_count,
            "0",
            tolerance,
            "0",
            _,
            _,
            _,
            _,
            _,
            "0",
        ] = entries.as_slice()
        else {
            return Err(invalid("unsupported lateral sluice gate definition").into());
        };
        if !name.is_ascii() || name.len() > 16 {
            return Err(invalid("invalid lateral gate name width").into());
        }
        let count: usize = opening_count.parse()?;
        let line = lines
            .next()
            .ok_or_else(|| invalid("missing lateral gate centerline record"))?;
        if !line.is_ascii() || line.len() != 8 * count {
            return Err(invalid("invalid lateral gate centerline record width").into());
        }
        let centerlines = line
            .as_bytes()
            .chunks_exact(8)
            .map(|field| Ok(std::str::from_utf8(field)?.trim()))
            .collect::<R<Vec<_>>>()?;
        write!(out, "{name:<16}")?;
        columns(
            out,
            &[
                height,
                width,
                invert,
                numeric(tolerance),
                "F",
                opening_count,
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
                trunnion,
                opening,
                numeric(head),
                weir,
                "",
                "F",
                "F",
                "F",
            ],
        )?;
        columns(out, &["F", "F", "F", "1", ""])?;
        out.push_str("Section - Gate Opening Data\n");
        columns(out, &[opening_count, height])?;
        out.push_str("Section - Gate Centerline Data\n");
        columns(out, &[opening_count])?;
        for row in centerlines.chunks(10) {
            columns(out, row)?;
        }
        groups += 1;
    }
    Ok(groups)
}

fn headwater_rows(file: &Hdf5File, sections: &[(&str, Section<'_>)]) -> R<Vec<String>> {
    let data = file.dataset("/Geometry/Structures/Default Weir Connectivity")?;
    let (width, id, id_width) = compound(&data, "SID")?;
    let (_, side, side_width) = compound(&data, "HW/TW")?;
    let (_, rs, rs_width) = compound(&data, "RS/FP")?;
    let Datatype::Compound { fields, .. } = data.dtype() else {
        return Err(invalid("missing lateral structure connectivity fields").into());
    };
    let station = fields
        .iter()
        .find(|field| field.name == "Station")
        .ok_or_else(|| invalid("missing lateral structure connectivity station"))?;
    let offset = station.byte_offset as usize;
    let raw = data.read_raw_bytes()?;
    if id_width != 4
        || offset + 4 > width
        || !raw.len().is_multiple_of(width)
        || !matches!(
            station.datatype,
            Datatype::FloatingPoint {
                size: 4,
                byte_order: ByteOrder::LittleEndian
            }
        )
    {
        return Err(invalid("invalid lateral structure connectivity layout").into());
    }
    let mut values = Vec::new();
    for row in raw.chunks_exact(width) {
        if row[id..id + id_width] != [0; 4] || trim_field(&row[side..side + side_width])? != "HW" {
            return Err(invalid(
                "expected headwater-only connectivity for the single lateral weir",
            )
            .into());
        }
        let station_name = trim_field(&row[rs..rs + rs_width])?;
        let node = sections
            .iter()
            .position(|(kind, section)| *kind == "1" && section.station == station_name)
            .ok_or_else(|| invalid("missing lateral headwater cross section"))?
            + 2;
        let distance = f32::from_le_bytes(row[offset..offset + 4].try_into()?);
        if !distance.is_finite() {
            return Err(invalid("invalid lateral headwater distance").into());
        }
        values.extend([node.to_string(), distance.to_string()]);
    }
    if values.is_empty() {
        return Err(invalid("missing lateral headwater connectivity").into());
    }
    Ok(values)
}

fn lateral(
    out: &mut String,
    reach: &str,
    section: &Section<'_>,
    storage_area: &str,
    headwater: &[String],
) -> R<usize> {
    let body = section.body;
    if fields(value(body, "Lateral Weir End")?).as_slice() != ["", "", "", storage_area]
        || value(body, "Lateral Weir Pos")? != "3"
        || fields(value(body, "Lateral Weir Connection Pos and Dist")?).as_slice() != ["1", ""]
        || value(body, "Lateral Weir Type")? != "0"
        || value(body, "Lateral Weir WSCriteria")? != "-1"
        || value(body, "Lateral Weir Flap Gates")? != "0"
        || value(body, "Lateral Weir TW Multiple XS")? != "0"
    {
        return Err(invalid("unsupported lateral weir configuration").into());
    }
    let count: usize = value(body, "Lateral Weir SE")?.parse()?;
    let ordinates = fixed_fields(body, "Lateral Weir SE", count * 2, 10, 8)?;
    let groups = body.matches(GATE_HEADER).count();
    node_header(out, 6, reach, section, None)?;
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
            &count.to_string(),
            "T",
            "4",
            "0",
            "T",
            &groups.to_string(),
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
            "1",
            "F",
            value(body, "Lateral Weir Distance")?,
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
    for row in headwater.chunks(10) {
        columns(out, &row.iter().map(String::as_str).collect::<Vec<_>>())?;
    }
    for row in ordinates.chunks(10) {
        columns(out, row)?;
    }
    out.push_str(" 3.4E+38\n");
    if gate_records(out, body)? != groups {
        return Err(invalid("incomplete lateral gate records").into());
    }
    Ok(groups)
}

pub(crate) fn compile(sources: &ProjectSources) -> R<Vec<u8>> {
    let plan = fs::read_to_string(&sources.plan)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let (reach_body, area_body) = geometry
        .split_once("\nStorage Area=")
        .ok_or_else(|| invalid("missing TwoGateGrps storage area"))?;
    let (area_header, area_body) = area_body
        .split_once('\n')
        .ok_or_else(|| invalid("missing storage area settings"))?;
    let &[area, _, _] = fields(area_header).as_slice() else {
        return Err(invalid("invalid storage area reference").into());
    };
    let reach_id = fields(value(reach_body, "River Reach")?);
    let &[river, reach] = reach_id.as_slice() else {
        return Err(invalid("invalid TwoGateGrps reach"))?;
    };
    let mut sections = Vec::new();
    let mut stations = Vec::new();
    for block in reach_body.split("\nType RM Length L Ch R =").skip(1) {
        let (header, body) = block
            .split_once('\n')
            .ok_or_else(|| invalid("missing reach section body"))?;
        let &[kind @ ("1" | "6"), station, left, channel, right] = fields(header).as_slice() else {
            return Err(invalid("unsupported TwoGateGrps reach section").into());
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
    if stations.len() + 1 != sections.len() {
        return Err(invalid("expected one lateral structure in the TwoGateGrps reach").into());
    }

    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let tables = table_attributes(&file, &stations)?;
    let centerline = polylines(&file, "/Geometry/River Centerlines", 1)?;
    let cutlines = polylines(&file, "/Geometry/Cross Sections", stations.len())?;
    let headwater = headwater_rows(&file, &sections)?;
    let mut body = String::new();
    let mut roughness = 0;
    let mut elevations = 0;
    let mut xs = 0;
    let mut previous = "";
    let mut coefficients = Vec::new();
    for (index, (kind, section)) in sections.iter().enumerate() {
        if *kind == "6" {
            // The finite-difference array allocates two roughness entries per gate group.
            roughness += 2 * lateral(&mut body, reach, section, area, &headwater)?;
            continue;
        }
        let current = value(section.body, "Exp/Cntr")?;
        if current != previous {
            let coeff = fields(current);
            let &[expansion, contraction] = coeff.as_slice() else {
                return Err(invalid("invalid cross-section expansion and contraction").into());
            };
            coefficients.extend([
                numeric(contraction).to_owned(),
                numeric(expansion).to_owned(),
                (index + 2).to_string(),
            ]);
            previous = current;
        }
        let normalized = normalize_manning(section.body)?;
        let section = Section {
            station: section.station,
            lengths: section.lengths,
            body: &normalized,
        };
        let (n, z) = cross_section(
            &mut body,
            reach,
            &section,
            intersection(&cutlines[xs], &centerline[0])?,
            tables[xs],
        )?;
        roughness += n;
        elevations += z;
        xs += 1;
    }
    let last = sections.len() + 1;
    let short = value(&plan, "Short Identifier")?;
    let mut out = format!("{BANNER}\nSection - Arrays Sizes\n{short:<64}\n");
    columns(
        &mut out,
        &[
            "1",
            "3",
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
            &(last + 1).to_string(),
            "0",
            "0",
            "0",
            "0",
            "1",
            "0",
        ],
    )?;
    columns(
        &mut out,
        &["0", "0", "0", "F", "T", "1", "0", "0", "1", "0", "0", "0"],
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
            "3",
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
    columns(
        &mut out,
        &coefficients.iter().map(String::as_str).collect::<Vec<_>>(),
    )?;
    out.push_str("Section - Job Control\n       1       1       1       F       F       1\nSection - Junction Information\nSection - Reach Boundaries\n");
    writeln!(
        out,
        "       T       T       2{last:>8}{:8}{river:<16}       F       F",
        ""
    )?;
    out.push_str("Section - Encroachment Data\nSection - Observed Water Surface Data\nSection - Roughness Change Factors\nSection - Breach Data\n");
    storage_areas(&mut out, &[(area, area_body)])?;
    out.push_str("Section - Storage Area Connection Data\nSection - Pump Station Data\nSection - River Reach Data\n");
    out.push_str(&body);
    Ok(out.replace('\n', "\r\n").into_bytes())
}
