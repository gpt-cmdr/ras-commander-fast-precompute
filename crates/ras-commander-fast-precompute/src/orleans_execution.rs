//! HEC-RAS 7.0.2 closed-conduit cross-section execution records for Orleans p02.

#[path = "orleans_network.rs"]
mod network;

use crate::{
    R,
    bald_eagle_1d::boundary::node_records,
    invalid, orleans_lateral,
    pumps_plan::{Location, Nodes, fields, records},
    source::ProjectSources,
    stock_1d_execution::{self as common, Section, columns, fixed_fields},
    value,
};
use hdf5_reader::Hdf5File;
use std::{fmt::Write, fs};

fn profile(out: &mut String, values: &[&str]) -> R<()> {
    columns(out, &[&(values.len() / 2).to_string()])?;
    for row in values.chunks(10) {
        columns(out, row)?;
    }
    Ok(())
}

fn roughness(out: &mut String, section: &Section<'_>) -> R<()> {
    let field = fields(value(section.body, "#Mann")?);
    let &[count, "0", "0"] = field.as_slice() else {
        return Err(invalid("unqualified Orleans cross-section roughness").into());
    };
    let values = fixed_fields(section.body, "#Mann", count.parse::<usize>()? * 3, 9, 8)?;
    let mut pairs: Vec<[&str; 2]> = Vec::new();
    for &[station, coefficient, _] in values.as_chunks::<3>().0 {
        if coefficient.is_empty() {
            continue;
        }
        if let Some(pair) = pairs.last_mut().filter(|pair| pair[0] == station) {
            pair[1] = coefficient;
        } else {
            pairs.push([station, coefficient]);
        }
    }
    if pairs.is_empty() {
        return Err(invalid("missing Orleans cross-section roughness").into());
    }
    out.push_str("Section - XS Manning's/Roughness Data\n");
    columns(out, &[&pairs.len().to_string(), "F", "F", "0"])?;
    let flat = pairs.into_iter().flatten().collect::<Vec<_>>();
    for row in flat.chunks(10) {
        columns(out, row)?;
    }
    Ok(())
}

pub(crate) fn write_cross_section(
    out: &mut String,
    reach: &str,
    section: &Section<'_>,
    coordinate: [f64; 2],
) -> R<()> {
    let tab = fields(value(section.body, "XS HTab Starting El and Incr")?);
    let &[start, increment, count] = tab.as_slice() else {
        return Err(invalid("invalid Orleans hydraulic table controls").into());
    };
    let table = (start.parse()?, increment.parse()?, count.parse()?);
    let count: usize = value(section.body, "#Sta/Elev")?.parse()?;
    let mut ground = fixed_fields(section.body, "#Sta/Elev", count * 2, 10, 8)?;
    common::node_header(out, 1, reach, section, Some(coordinate))?;
    if let Ok(lid) = value(section.body, "#XS Lid") {
        let n = lid.parse::<usize>()?;
        let roof = fixed_fields(section.body, "#XS Lid", n * 3, 9, 8)?;
        let [left, right] = [roof[0], roof[roof.len() - 3]];
        if (ground[0], ground[ground.len() - 2]) != (left, right)
            || !section
                .body
                .lines()
                .any(|line| line == "XS Deck Add Preissmann Slot")
        {
            return Err(invalid("unsupported Orleans closed-conduit bed or lid").into());
        }
        let lower_deck = roof
            .chunks_exact(3)
            .flat_map(|r| [r[0], r[2]])
            .collect::<Vec<_>>();
        let upper_deck = roof
            .chunks_exact(3)
            .flat_map(|r| [r[0], r[1]])
            .collect::<Vec<_>>();
        ground[1] = lower_deck[1];
        *ground
            .last_mut()
            .ok_or_else(|| invalid("missing Orleans cross-section end"))? =
            lower_deck[lower_deck.len() - 1];
        columns(out, &["3", "T"])?;
        profile(out, &ground)?;
        profile(out, &lower_deck)?;
        profile(out, &upper_deck)?;
    } else {
        columns(out, &["1", "F"])?;
        profile(out, &ground)?;
    }
    roughness(out, section)?;
    let mut common_record = String::new();
    let (roughness_count, _) =
        common::cross_section(&mut common_record, reach, section, coordinate, table)?;
    let mut rows = common_record
        .lines()
        .skip_while(|line| !line.starts_with("Section - XS Manning's"));
    rows.nth(1 + roughness_count.div_ceil(5))
        .ok_or_else(|| invalid("missing Orleans cross-section properties"))?;
    let properties = rows
        .next()
        .ok_or_else(|| invalid("missing Orleans cross-section bank record"))?;
    if let Ok(unsteady) = value(section.body, "Exp/Cntr(USF)") {
        let values = fields(unsteady);
        let &[expansion, contraction] = values.as_slice() else {
            return Err(invalid("invalid Orleans unsteady section coefficients").into());
        };
        let prefix = properties
            .get(..96)
            .ok_or_else(|| invalid("short Orleans cross-section bank record"))?;
        out.push_str(prefix);
        columns(
            out,
            &[common::numeric(contraction), common::numeric(expansion)],
        )?;
    } else {
        out.push_str(properties);
        out.push('\n');
    }
    for row in rows {
        out.push_str(row);
        out.push('\n');
    }
    Ok(())
}

fn named_record(record: &str) -> R<(&str, &str)> {
    let (header, body) = record
        .split_once('\n')
        .ok_or_else(|| invalid("missing Orleans structure body"))?;
    let (name, _) = header
        .split_once(',')
        .ok_or_else(|| invalid("missing Orleans structure name"))?;
    Ok((name.trim(), body))
}

pub(crate) fn write_storage(out: &mut String, geometry: &str) -> R<()> {
    let (_, tail) = geometry
        .split_once("\nStorage Area=")
        .ok_or_else(|| invalid("Orleans storage areas missing"))?;
    let (storage, tail) = tail
        .split_once("\nConnection=")
        .ok_or_else(|| invalid("Orleans storage connections missing"))?;
    let (connection, _) = tail
        .split_once("\nPump Station=")
        .ok_or_else(|| invalid("Orleans pump station missing"))?;
    let storage = storage
        .split("\nStorage Area=")
        .map(named_record)
        .collect::<R<Vec<_>>>()?;
    let area_id = |name: &str| {
        storage
            .iter()
            .position(|(area, _)| *area == name)
            .map(|index| (index + 1).to_string())
            .ok_or_else(|| invalid("unknown Orleans connection endpoint"))
    };
    out.push_str("Section - Storage Area Data\n");
    for (name, body) in &storage {
        if value(body, "Storage Area Type")? != "1" || value(body, "Storage Area Is2D")? != "0" {
            return Err(invalid("unsupported Orleans storage type").into());
        }
        let points: usize = value(body, "Storage Area Surface Line")?.parse()?;
        let curves: usize = value(body, "Storage Area Vol Elev")?.parse()?;
        let polygon = fixed_fields(body, "Storage Area Surface Line", points * 3, 3, 16)?;
        let table = fixed_fields(body, "Storage Area Vol Elev", curves * 2, 10, 8)?;
        let minimum = table
            .first()
            .ok_or_else(|| invalid("empty Orleans elevation-volume curve"))?;
        writeln!(out, "SA     8{:56}{name:<16}", "")?;
        columns(
            out,
            &["0", minimum, &curves.to_string(), &points.to_string(), "F"],
        )?;
        for row in table.chunks(10) {
            columns(out, row)?;
        }
        let mut ring = polygon.chunks_exact(3).collect::<Vec<_>>();
        let mut signed_area = 0.0;
        for edge in ring.windows(2) {
            let [a, b] = edge else { unreachable!() };
            let [x, y, u, v] = [a[0], a[1], b[0], b[1]].map(str::parse::<f64>);
            signed_area += x? * v? - y? * u?;
        }
        if signed_area > 0.0 {
            ring.reverse();
        }
        for line in ring.chunks(5) {
            for point in line {
                write!(out, "{:>16}{:>16}", point[0], point[1])?;
            }
            out.push('\n');
        }
    }
    out.push_str("Section - Storage Area Connection Data\n");
    for record in connection.split("\nConnection=") {
        let (name, body) = named_record(record)?;
        if value(body, "Conn Routing Type")? != "1"
            || value(body, "Conn Use RC Family")? != "False"
            || value(body, "Conn Weir Is Ogee")? != "0"
        {
            return Err(invalid("unsupported Orleans storage connection mode").into());
        }
        writeln!(out, "Conn  10{:56}{name:<16}", "")?;
        columns(
            out,
            &[
                &area_id(value(body, "Connection Up SA")?)?,
                &area_id(value(body, "Connection Dn SA")?)?,
            ],
        )?;
        columns(
            out,
            &[
                "F",
                common::numeric(value(body, "Conn Weir Coef")?),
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
        out.push_str("Section - Gate Data\n       1       F\n");
        let count = value(body, "Conn Weir SE")?.parse::<usize>()?;
        profile(out, &fixed_fields(body, "Conn Weir SE", count * 2, 10, 8)?)?;
        out.push_str("Section - XS Manning's/Roughness Data\n       0       F       F       0\n                                       F       F                       F       F      .1      .3                \n       0       0       F\n       0       F\n                       0\n");
    }
    Ok(())
}

pub(crate) fn write_pump(out: &mut String, geometry: &str, nodes: &Nodes) -> R<()> {
    let (_, pump) = geometry
        .split_once("\nPump Station=")
        .ok_or_else(|| invalid("missing Orleans pump station"))?;
    let (name, body) = named_record(pump)?;
    let from = nodes.lookup(
        Location::parse(value(body, "Pump Station From")?)?,
        "Cross Section",
    )?;
    let to = nodes.lookup(
        Location::parse(value(body, "Pump Station To")?)?,
        "Cross Section",
    )?;
    if fields(value(body, "Pump Station Reference")?)
        .iter()
        .any(|v| !v.is_empty())
    {
        return Err(invalid("unsupported Orleans pump reference station").into());
    }
    let rule = fields(value(body, "Pump Rule")?);
    let &[
        flow,
        "",
        "3",
        "",
        "",
        "",
        "",
        "",
        "",
        "",
        "",
        start_month,
        start_time,
        stop_month,
        stop_time,
        rise,
        fall,
    ] = rule.as_slice()
    else {
        return Err(invalid("unsupported Orleans seasonal pump rule").into());
    };
    let group_settings = fields(value(body, "Pump Station Group")?);
    let &[group, "False", acceleration, deceleration] = group_settings.as_slice() else {
        return Err(invalid("unsupported Orleans pump group").into());
    };
    writeln!(
        out,
        "Section - Pump Station Data\nPump  12{:56}{name:<16}",
        ""
    )?;
    columns(
        out,
        &[
            "1",
            &from.to_string(),
            &to.to_string(),
            &from.to_string(),
            "",
            "",
            "",
            "F",
            ".001",
            "3.1E+38",
            "T",
            "-1",
            "-1",
            "-1",
        ],
    )?;
    out.push_str("Section - Pump Station Rule Data\n       1\n");
    columns(out, &[flow, "", "T", "F", rise, fall])?;
    columns(out, &["F", "0", "", "", "F", "F", "", "", "F", "F", "T"])?;
    writeln!(
        out,
        "{start_month:<12}{start_time:>8}{stop_month:<12}{stop_time:>8}"
    )?;
    out.push_str("Section - Pump Group Data\n");
    let count = value(body, "Pump Station Group HQ")?.parse::<usize>()?;
    let pumps = records(body, "Pump Station Group Pump").collect::<Vec<_>>();
    write!(out, "{group:<16}")?;
    columns(
        out,
        &[
            &pumps.len().to_string(),
            &count.to_string(),
            "F",
            "F",
            acceleration,
            deceleration,
        ],
    )?;
    let table = fixed_fields(body, "Pump Station Group HQ", count * 2, 10, 8)?;
    for row in table.chunks(10) {
        let fields = row
            .chunks_exact(2)
            .flat_map(|p| [p[1], p[0]])
            .collect::<Vec<_>>();
        columns(out, &fields)?;
    }
    for pump in pumps {
        let settings = fields(pump);
        let &[label, on, off] = settings.as_slice() else {
            return Err(invalid("invalid Orleans pump trigger levels").into());
        };
        write!(out, "{label:<16}")?;
        columns(out, &[on, off])?;
    }
    Ok(())
}

pub(crate) fn write_inline(
    out: &mut String,
    reach: &str,
    section: &Section<'_>,
    approach: &Section<'_>,
) -> R<()> {
    let body = section.body;
    let control = |key: &str| -> R<_> {
        let values = body
            .lines()
            .skip_while(|line| !line.starts_with(key))
            .nth(1)
            .ok_or_else(|| invalid("missing Orleans inline-control row"))?;
        Ok(fields(values))
    };
    let weir = control("IW Dist,WD,Coef")?;
    let &[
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
        return Err(invalid("unsupported Orleans inline weir shape").into());
    };
    let gate = control("IW Gate Name Wd,H,Inv")?;
    let &[
        name,
        gate_width,
        height,
        invert,
        sluice,
        trailing,
        orifice_exp,
        head_exp,
        "0",
        weir_coef,
        "0",
        "",
        "",
        "1",
        initial,
        orifice_coef,
        "0",
        _,
        "",
        "0",
        "0",
        "0",
        "0",
    ] = gate.as_slice()
    else {
        return Err(invalid("unsupported Orleans inline gate shape").into());
    };
    if value(body, "Inline Weir Flap Gates")? != "0" {
        return Err(invalid("unsupported Orleans inline flap gates").into());
    }
    common::node_header(out, 5, reach, section, None)?;
    columns(
        out,
        &[
            "F",
            coefficient,
            common::numeric(submergence),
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
            "T",
            "1",
            "20",
            width,
            distance,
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
            gate_width,
            height,
            invert,
            common::numeric(orifice_coef),
            "F",
            "1",
            "F",
            "F",
        ],
    )?;
    out.push_str("Section - Hydraulic Gate Computation Data\n");
    columns(
        out,
        &[
            initial,
            common::numeric(sluice),
            trailing,
            orifice_exp,
            common::numeric(head_exp),
            weir_coef,
            "",
            "F",
            "F",
            "F",
        ],
    )?;
    columns(out, &["F", "F", "F", "1", ""])?;
    out.push_str("Section - Gate Opening Data\n");
    columns(out, &["1", gate_width])?;
    out.push_str("Section - Gate Centerline Data\n");
    columns(out, &["1"])?;
    let center = body
        .lines()
        .skip_while(|line| !line.starts_with("IW Gate Name Wd,H,Inv"))
        .nth(2)
        .ok_or_else(|| invalid("missing Orleans gate centerline"))?
        .trim();
    columns(out, &[center])?;
    columns(out, &["1", "F"])?;
    let count: usize = value(body, "#Inline Weir SE")?.parse()?;
    profile(
        out,
        &fixed_fields(body, "#Inline Weir SE", count * 2, 10, 8)?,
    )?;
    let mut hydraulic = String::new();
    write_cross_section(&mut hydraulic, reach, approach, [0.; 2])?;
    let at = hydraulic
        .find("Section - XS Manning's/Roughness Data")
        .ok_or_else(|| invalid("missing Orleans inline approach properties"))?;
    out.push_str(&hydraulic[at..]);
    Ok(())
}

pub(crate) fn compile(sources: &ProjectSources) -> R<Vec<u8>> {
    let geometry = fs::read_to_string(&sources.geometry)?;
    let plan = fs::read_to_string(&sources.plan)?;
    let cache = Hdf5File::open(&sources.geometry_hdf)?;
    let table = cache.dataset("/Geometry/GeomPreprocess/Node Info/Node Attributes")?;
    let raw = table.read_raw_bytes()?;
    let nodes = node_records(&table, &raw)?;
    let mut out = String::new();
    let reaches = network::controls(&mut out, &geometry, &plan, &nodes)?;
    write_storage(&mut out, &geometry)?;
    write_pump(&mut out, &geometry, &Nodes::read(&cache)?)?;
    out.push_str("Section - River Reach Data\n");
    let areas = geometry
        .split("\nStorage Area=")
        .skip(1)
        .map(named_record)
        .collect::<R<Vec<_>>>()?;
    let mut structure_index = 0;
    for reach in reaches {
        let [river, name] = reach.key;
        let mut coords = reach.coordinates.into_iter();
        let mut upstream = None;
        for (kind, section) in &reach.sections {
            match kind {
                1 => {
                    let position = coords
                        .next()
                        .ok_or_else(|| invalid("missing Orleans schematic site"))?;
                    write_cross_section(&mut out, name, section, position)?;
                    upstream = Some(section);
                }
                5 => {
                    write_inline(
                        &mut out,
                        name,
                        section,
                        upstream.ok_or_else(|| invalid("missing Orleans inline approach"))?,
                    )?;
                    structure_index += 1;
                }
                6 => {
                    let entries = fields(value(section.body, "Lateral Weir End")?);
                    let &["", "", "", name_of_area] = entries.as_slice() else {
                        return Err(invalid("unsupported Orleans lateral receiving area").into());
                    };
                    let storage_index = areas
                        .iter()
                        .position(|(area, _)| *area == name_of_area)
                        .ok_or_else(|| invalid("unknown Orleans lateral receiving area"))?
                        + 1;
                    orleans_lateral::write(
                        &mut out,
                        &cache,
                        river,
                        name,
                        section,
                        structure_index,
                        storage_index,
                    )?;
                    structure_index += 1;
                }
                _ => return Err(invalid("unsupported Orleans execution node type").into()),
            }
        }
    }
    if structure_index != 16 {
        return Err(invalid("unqualified Orleans reach structure count").into());
    }
    Ok(out.replace('\n', "\r\n").into_bytes())
}
