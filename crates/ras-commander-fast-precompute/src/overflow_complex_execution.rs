//! Fixed-width hydraulic execution records for stock Overflow p05.
use crate::{
    R,
    geometry_source::{compound, trim_field},
    invalid,
    junction_execution::{intersection, polylines, table_attributes},
    overflow_complex_plan::{Network, fields},
    source::ProjectSources,
    stock_1d::BANNER,
    stock_1d_execution::{
        Section, columns, cross_section, fixed_fields, node_header, numeric, storage_areas,
    },
    value,
};
use hdf5_reader::{ByteOrder, Datatype, Hdf5File};
use std::{fmt::Write, fs};

const INLINE_WEIR: &str = "IW Dist,WD,Coef,Skew,MaxSub,Min_El,Is_Ogee,SpillHt,DesHd";
const GATE_COLUMNS: &str =
    "Gate Name Wd,H,Inv,GCoef,Exp_T,Exp_O,Exp_H,Type,WCoef,Is_Ogee,SpillHt,DesHd,#Openings";
const SECTION_PROPERTIES: &str = "Section - XS Manning's/Roughness Data\n";

fn flag(text: &str) -> R<&'static str> {
    match text {
        "0" => Ok("F"),
        "-1" => Ok("T"),
        _ => Err(invalid("unsupported Overflow gate coefficient flag").into()),
    }
}

struct Gate<'a> {
    name: &'a str,
    width: &'a str,
    height: &'a str,
    invert: &'a str,
    sluice: &'a str,
    weir: &'a str,
    design_height: &'a str,
    tolerance: &'a str,
    open_air: bool,
    rehbock: &'a str,
    kindsvater: &'a str,
    kc_method: u32,
    centerlines: Vec<&'a str>,
}

fn gates<'a>(body: &'a str, prefix: &str) -> R<Vec<Gate<'a>>> {
    let header = format!("{prefix} {GATE_COLUMNS}");
    let mut records = Vec::new();
    for block in body.split(&header).skip(1) {
        let mut lines = block.lines().skip(1);
        let [
            name,
            width,
            height,
            invert,
            sluice,
            "0",
            "1",
            "0.5",
            method,
            weir,
            "0",
            design_height,
            "",
            count,
            "0",
            tolerance,
            "0",
            _,
            "",
            _,
            rehbock,
            kindsvater,
            kc_method,
        ] = fields(
            lines
                .next()
                .ok_or_else(|| invalid("missing Overflow gate definition"))?,
        )?
        else {
            return Err(invalid("unsupported Overflow gate definition").into());
        };
        let open_air = match method {
            "2" if !sluice.is_empty() => false,
            "3" if sluice.is_empty() => true,
            _ => return Err(invalid("unsupported Overflow gate computation method").into()),
        };
        let count: usize = count.parse()?;
        let station_line = lines
            .next()
            .filter(|line| line.is_ascii() && line.len() == count * 8)
            .ok_or_else(|| invalid("invalid Overflow gate opening centerlines"))?;
        let centerlines = station_line
            .as_bytes()
            .chunks_exact(8)
            .map(|part| Ok(std::str::from_utf8(part)?.trim()))
            .collect::<R<Vec<_>>>()?;
        if count == 0 || name.is_empty() || !name.is_ascii() || name.len() > 16 {
            return Err(invalid("invalid Overflow gate name or opening count").into());
        }
        records.push(Gate {
            name,
            width,
            height,
            invert,
            sluice,
            weir,
            design_height,
            tolerance,
            open_air,
            rehbock,
            kindsvater,
            kc_method: kc_method.parse()?,
            centerlines,
        });
    }
    if records.is_empty() {
        return Err(invalid("no Overflow gate definitions").into());
    }
    Ok(records)
}

fn write_gates(out: &mut String, gates: &[Gate<'_>], use_full_opening: bool) -> R<()> {
    out.push_str("Section - Gate Data\n");
    for gate in gates {
        let count = gate.centerlines.len().to_string();
        let open_air = if gate.open_air { "T" } else { "F" };
        write!(out, "{:<16}", gate.name)?;
        columns(
            out,
            &[
                numeric(gate.height),
                numeric(gate.width),
                numeric(gate.invert),
                numeric(gate.tolerance),
                "F",
                &count,
                "F",
                "F",
            ],
        )?;
        out.push_str("Section - Hydraulic Gate Computation Data\n");
        columns(
            out,
            &[
                "0",
                numeric(gate.sluice),
                "0",
                "0",
                "0",
                numeric(gate.weir),
                "",
                "F",
                "T",
                open_air,
            ],
        )?;
        columns(
            out,
            &[
                open_air,
                flag(gate.kindsvater)?,
                flag(gate.rehbock)?,
                &(gate.kc_method + 1).to_string(),
                numeric(gate.design_height),
            ],
        )?;
        out.push_str("Section - Gate Opening Data\n");
        if use_full_opening {
            columns(out, &[&count, numeric(gate.height)])?;
        } else {
            columns(out, &[&count])?;
        }
        out.push_str("Section - Gate Centerline Data\n");
        columns(out, &[&count])?;
        for row in gate.centerlines.chunks(10) {
            columns(out, row)?;
        }
    }
    Ok(())
}

fn weir_header(out: &mut String, coefficient: &str, max_submergence: &str) -> R<()> {
    columns(
        out,
        &[
            "F",
            numeric(coefficient),
            numeric(max_submergence),
            "F",
            "",
            "",
            "F",
            "F",
            "T",
            "F",
        ],
    )
}

fn profile<'a>(body: &'a str, key: &str) -> R<Vec<&'a str>> {
    let count: usize = value(body, key)?.parse()?;
    fixed_fields(body, key, count * 2, 10, 8)
}

fn write_profile(out: &mut String, ordinates: &[&str]) -> R<()> {
    out.push_str("       1       F\n");
    columns(out, &[&(ordinates.len() / 2).to_string()])?;
    for row in ordinates.chunks(10) {
        columns(out, row)?;
    }
    Ok(())
}

fn crest_intersection(outer: [&str; 2], inner: [&str; 2], crest: [&str; 2]) -> R<String> {
    let [outer_s, outer_z] = [outer[0].parse::<f32>()?, outer[1].parse::<f32>()?];
    let [inner_s, inner_z] = [inner[0].parse::<f32>()?, inner[1].parse::<f32>()?];
    let [crest_s, crest_z] = [crest[0].parse::<f32>()?, crest[1].parse::<f32>()?];
    if crest_s != outer_s || !(inner_z < crest_z && crest_z < outer_z) {
        return Err(invalid("unsupported Overflow inline crest intersection").into());
    }
    let station = (crest_z - outer_z) * (inner_s - outer_s) / (inner_z - outer_z) + outer_s;
    let rounded = format!("{station:.6}").parse::<f32>()?;
    Ok(rounded.to_string())
}

fn inline(
    out: &mut String,
    reach: &str,
    section: &Section<'_>,
    upstream: &Section<'_>,
    properties: &str,
) -> R<(usize, usize)> {
    let body = section.body;
    let record = body
        .lines()
        .skip_while(|line| *line != INLINE_WEIR)
        .nth(1)
        .ok_or_else(|| invalid("missing Overflow inline weir settings"))?;
    let [
        distance,
        width,
        coefficient,
        "0",
        max_submergence,
        "",
        "0",
        "",
        "",
        "0",
        "0",
        "",
    ] = fields(record)?
    else {
        return Err(invalid("unsupported Overflow inline weir settings").into());
    };
    if value(body, "IW Pilot Flow")? != "0" || value(body, "Inline Weir Flap Gates")? != "0" {
        return Err(invalid("unsupported Overflow inline weir pilot flow or flap gates").into());
    }
    let gates = gates(body, "IW")?;
    let remaining =
        upstream.lengths[1].parse::<f32>()? - distance.parse::<f32>()? - width.parse::<f32>()?;
    node_header(out, 5, reach, section, None)?;
    weir_header(out, coefficient, max_submergence)?;
    columns(
        out,
        &[
            "T",
            &gates.len().to_string(),
            numeric(distance),
            numeric(width),
            numeric(&remaining.to_string()),
            "F",
            "0",
            "F",
            "F",
            "F",
            "F",
            "F",
        ],
    )?;
    write_gates(out, &gates, true)?;

    let crest = profile(body, "#Inline Weir SE")?;
    let &[left_s, left_z, right_s, right_z] = crest.as_slice() else {
        return Err(invalid("expected two Overflow inline crest endpoints").into());
    };
    let ground = profile(upstream.body, "#Sta/Elev")?;
    let &[
        first_s,
        first_z,
        second_s,
        second_z,
        ..,
        penultimate_s,
        penultimate_z,
        last_s,
        last_z,
    ] = ground.as_slice()
    else {
        return Err(invalid("expected Overflow approach section outer segments").into());
    };
    let left = crest_intersection([first_s, first_z], [second_s, second_z], [left_s, left_z])?;
    let right = crest_intersection(
        [last_s, last_z],
        [penultimate_s, penultimate_z],
        [right_s, right_z],
    )?;
    write_profile(
        out,
        &[
            first_s, first_z, &left, left_z, &right, right_z, last_s, last_z,
        ],
    )?;
    out.push_str(properties);
    Ok((gates.len(), (ground.len() + crest.len()) / 2))
}

fn headwater(file: &Hdf5File, network: &Network<'_>) -> R<Vec<String>> {
    let data = file.dataset("/Geometry/Structures/Default Weir Connectivity")?;
    let (width, id, id_width) = compound(&data, "SID")?;
    let (_, side, side_width) = compound(&data, "HW/TW")?;
    let (_, rs, rs_width) = compound(&data, "RS/FP")?;
    let Datatype::Compound { fields, .. } = data.dtype() else {
        return Err(invalid("invalid Overflow weir connectivity datatype").into());
    };
    let station = fields
        .iter()
        .find(|field| field.name == "Station")
        .ok_or_else(|| invalid("missing Overflow weir connectivity distance"))?;
    let offset = station.byte_offset as usize;
    let bytes = data.read_raw_bytes()?;
    if id_width != 4
        || offset + 4 > width
        || width == 0
        || !bytes.len().is_multiple_of(width)
        || !matches!(
            station.datatype,
            Datatype::FloatingPoint {
                size: 4,
                byte_order: ByteOrder::LittleEndian
            }
        )
    {
        return Err(invalid("invalid Overflow weir connectivity layout").into());
    }
    let mut output = Vec::new();
    for row in bytes.chunks_exact(width) {
        if row[id..id + id_width] != [0; 4] || trim_field(&row[side..side + side_width])? != "HW" {
            return Err(invalid("expected Overflow headwater-only weir connectivity").into());
        }
        let name = trim_field(&row[rs..rs + rs_width])?;
        let index = network
            .nodes
            .iter()
            .position(|(kind, section)| *kind == 1 && section.station == name)
            .ok_or_else(|| invalid("missing Overflow lateral headwater node"))?;
        let distance = f32::from_le_bytes(row[offset..offset + 4].try_into()?);
        if !distance.is_finite() {
            return Err(invalid("invalid Overflow lateral headwater distance").into());
        }
        output.extend([network.solver_node(index).to_string(), distance.to_string()]);
    }
    if output.is_empty() {
        return Err(invalid("empty Overflow lateral headwater connectivity").into());
    }
    Ok(output)
}

fn lateral(
    out: &mut String,
    network: &Network<'_>,
    section: &Section<'_>,
    headwater: &[String],
) -> R<(usize, usize)> {
    let body = section.body;
    let ["", "", "", target] = fields(value(body, "Lateral Weir End")?)? else {
        return Err(invalid("unsupported Overflow lateral structure outlet").into());
    };
    let target = network.area_index(target)?.to_string();
    if value(body, "Lateral Weir Pos")? != "3"
        || fields(value(body, "Lateral Weir Connection Pos and Dist")?)? != ["0", ""]
        || value(body, "Lateral Weir Type")? != "0"
        || value(body, "Lateral Weir WSCriteria")? != "-1"
        || value(body, "Lateral Weir Flap Gates")? != "0"
        || value(body, "Lateral Weir TW Multiple XS")? != "0"
    {
        return Err(invalid("unsupported Overflow lateral weir options").into());
    }
    let gates = gates(body, "LW")?;
    let ordinates = profile(body, "Lateral Weir SE")?;
    node_header(out, 6, network.reach, section, None)?;
    weir_header(out, value(body, "Lateral Weir Coef")?, ".98")?;
    columns(
        out,
        &[
            "2",
            &(ordinates.len() / 2).to_string(),
            "T",
            "4",
            numeric(value(body, "Lateral Weir Distance")?),
            "T",
            &gates.len().to_string(),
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
            &target,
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
    for row in headwater.chunks(10) {
        columns(out, &row.iter().map(String::as_str).collect::<Vec<_>>())?;
    }
    for row in ordinates.chunks(10) {
        columns(out, row)?;
    }
    out.push_str(" 3.4E+38\n");
    write_gates(out, &gates, true)?;
    Ok((gates.len(), ordinates.len() / 2))
}

fn storage_connection(
    out: &mut String,
    network: &Network<'_>,
    [contraction, expansion]: [&str; 2],
) -> R<(usize, usize)> {
    let (name, body) = network.connection;
    let upstream = network
        .area_index(value(body, "Connection Up SA")?)?
        .to_string();
    let downstream = network
        .area_index(value(body, "Connection Dn SA")?)?
        .to_string();
    if value(body, "Conn Routing Type")? != "2"
        || value(body, "Conn Weir Is Ogee")? != "0"
        || value(body, "Conn Use RC Family")? != "True"
    {
        return Err(invalid("unsupported Overflow storage connection options").into());
    }
    let gates = gates(body, "Conn")?;
    let ordinates = profile(body, "Conn Weir SE")?;
    out.push_str("Section - Storage Area Connection Data\n");
    writeln!(out, "Conn  10{:56}{name:<16}", "")?;
    columns(out, &[&upstream, &downstream])?;
    weir_header(out, value(body, "Conn Weir Coef")?, ".98")?;
    let width = numeric(value(body, "Conn Weir WD")?);
    columns(
        out,
        &[
            "T",
            &gates.len().to_string(),
            "0",
            width,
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
    write_gates(out, &gates, false)?;
    write_profile(out, &ordinates)?;
    out.push_str(SECTION_PROPERTIES);
    columns(out, &["0", "F", "F", "0"])?;
    columns(
        out,
        &[
            "",
            "",
            "",
            "",
            "F",
            "F",
            "",
            "",
            "F",
            "F",
            numeric(contraction),
            numeric(expansion),
            "",
            "",
        ],
    )?;
    columns(out, &["0", "0", "F"])?;
    columns(out, &["0", "F"])?;
    columns(out, &["", "", "0"])?;
    Ok((gates.len(), ordinates.len() / 2))
}

pub(crate) fn compile(sources: &ProjectSources) -> R<Vec<u8>> {
    let geometry = fs::read_to_string(&sources.geometry)?;
    let plan = fs::read_to_string(&sources.plan)?;
    let network = Network::read(&geometry)?;
    let keys = network
        .nodes
        .iter()
        .filter(|(kind, _)| *kind == 1)
        .map(|(_, section)| [network.river, network.reach, section.station])
        .collect::<Vec<_>>();
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let table = table_attributes(&file, &keys)?;
    let centerline = polylines(&file, "/Geometry/River Centerlines", 1)?;
    let cutlines = polylines(&file, "/Geometry/Cross Sections", keys.len())?;
    let headwater = headwater(&file, &network)?;
    let mut out_nodes = String::new();
    let mut out_structure = String::new();
    let mut coefficient_rows = Vec::new();
    let mut previous_coefficients = None;
    let mut previous_section = String::new();
    let mut prev_roughness = 0;
    let (mut xs, mut n, mut z, mut inline_count, mut lateral_count) = (0, 0, 0, 0, 0);
    for (index, (kind, section)) in network.nodes.iter().enumerate() {
        match kind {
            1 => {
                let [expansion, contraction] = fields(value(section.body, "Exp/Cntr")?)?;
                let coefficients = [contraction, expansion];
                if previous_coefficients != Some(coefficients) {
                    coefficient_rows.push([
                        numeric(contraction).to_owned(),
                        numeric(expansion).to_owned(),
                        network.solver_node(index).to_string(),
                    ]);
                    previous_coefficients = Some(coefficients);
                }
                previous_section.clear();
                let xy = intersection(&cutlines[xs], &centerline[0])?;
                let (roughness, elevation) =
                    cross_section(&mut previous_section, network.reach, section, xy, table[xs])?;
                prev_roughness = roughness;
                n += roughness;
                z += elevation;
                xs += 1;
                out_nodes.push_str(&previous_section);
            }
            5 => {
                let offset = previous_section
                    .find(SECTION_PROPERTIES)
                    .ok_or_else(|| invalid("missing Overflow inline approach section"))?;
                let (_, elevations) = inline(
                    &mut out_nodes,
                    network.reach,
                    section,
                    &network.nodes[index - 1].1,
                    &previous_section[offset..],
                )?;
                n += prev_roughness;
                z += elevations;
                inline_count += 1;
            }
            6 => {
                let (_, elevations) = lateral(&mut out_nodes, &network, section, &headwater)?;
                z += elevations;
                lateral_count += 1;
            }
            _ => return Err(invalid("unsupported Overflow execution node").into()),
        }
    }
    storage_areas(&mut out_structure, &network.areas)?;
    let coefs =
        previous_coefficients.ok_or_else(|| invalid("missing Overflow section coefficients"))?;
    let (_, elevation) = storage_connection(&mut out_structure, &network, coefs)?;
    z += elevation;
    // Legacy solver preallocates five roughness entries for the storage connection.
    n += 5;

    let short = value(&plan, "Short Identifier")?;
    let first = network.solver_node(0);
    let last = network.solver_node(network.nodes.len() - 1);
    let count = last.to_string();
    let coefficients = coefficient_rows.len().to_string();
    let areas = network.areas.len().to_string();
    let inline_count = (inline_count + 1).to_string();
    let lateral_count = lateral_count.to_string();
    let mut output = format!("{BANNER}\nSection - Arrays Sizes\n{short:<64}\n");
    columns(
        &mut output,
        &["1", &coefficients, "0", &n.to_string(), &z.to_string(), "F"],
    )?;
    columns(
        &mut output,
        &[
            &count,
            &(last + 5).to_string(),
            "0",
            "1",
            "0",
            "0",
            &(network.areas.len() + 1).to_string(),
            "0",
        ],
    )?;
    columns(
        &mut output,
        &[
            "0",
            &inline_count,
            "0",
            "F",
            "T",
            &lateral_count,
            "0",
            "0",
            &areas,
            "0",
            "0",
            "0",
        ],
    )?;
    columns(
        &mut output,
        &["1", "0", "F", "F", "0", "0", "0", "F", "0", "0", "F"],
    )?;
    columns(&mut output, &["0"])?;
    columns(
        &mut output,
        &[
            "1",
            &coefficients,
            "0",
            "F",
            "T",
            "F",
            "0",
            &count,
            value(&plan, "Split Flow NTrial")?,
            "F",
            "F",
            "F",
            "0",
        ],
    )?;
    columns(
        &mut output,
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
    output.push_str("Section - Expansion and Contraction Coefficients\n");
    for row in coefficient_rows.chunks(3) {
        columns(
            &mut output,
            &row.iter().flatten().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    output.push_str(concat!(
        "Section - Job Control\n       1       1       1       F       F       1\n",
        "Section - Junction Information\nSection - Reach Boundaries\n",
    ));
    writeln!(
        output,
        "       T       T{first:>8}{last:>8}{:8}{:<16}       F       F",
        "", network.river
    )?;
    output.push_str(concat!(
        "Section - Encroachment Data\nSection - Observed Water Surface Data\n",
        "Section - Roughness Change Factors\nSection - Breach Data\n",
    ));
    output.push_str(&out_structure);
    output.push_str("Section - Pump Station Data\nSection - River Reach Data\n");
    output.push_str(&out_nodes);
    Ok(output.replace('\n', "\r\n").into_bytes())
}
