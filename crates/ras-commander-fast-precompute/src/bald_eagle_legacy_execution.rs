//! Execution records for the stock standalone Bald Eagle bridge and dam examples.

use crate::{
    R,
    bald_eagle_1d_execution::{bridge_with_implicit_htab, cross_section, cutline_centroid, fields},
    bald_eagle_p15::execution::{nodes, profiles, structure_header, structure_record, synthetic},
    invalid,
    junction_execution::{intersection, polylines, table_attributes},
    junction_hdf,
    source::{ProjectSources, read_ras_text},
    stock_1d::{BANNER, decimal},
    stock_1d_execution::{Section, columns, fixed_fields, numeric},
    value,
};
use hdf5_reader::Hdf5File;
use std::{collections::BTreeMap, fmt::Write};

#[path = "bald_eagle_legacy_bridge.rs"]
mod stepped;

const NODES: &str = "/Geometry/GeomPreprocess/Node Info/Node Attributes";

fn inline_dam(
    out: &mut String,
    reach: &str,
    section: &Section<'_>,
    upstream: &Section<'_>,
    props: &str,
) -> R<()> {
    let body = section.body;
    let mut settings = structure_record(
        body,
        "IW Dist,WD,Coef,Skew,MaxSub,Min_El,Is_Ogee,SpillHt,DesHd",
    )?;
    let weir = fields(
        settings
            .next()
            .ok_or_else(|| invalid("missing legacy Bald Eagle inline crest"))?,
    );
    let &[
        distance,
        width,
        coefficient,
        "0",
        submergence,
        minimum,
        "0",
        _,
        design,
        _,
        _,
        "",
    ] = weir.as_slice()
    else {
        return Err(invalid("unsupported legacy Bald Eagle inline dam settings").into());
    };
    if settings.next()
        != Some(
            "IW Gate Name Wd,H,Inv,GCoef,Exp_T,Exp_O,Exp_H,Type,WCoef,Is_Ogee,SpillHt,DesHd,#Openings",
        )
        || value(body, "IW Pilot Flow")? != "0"
    {
        return Err(invalid("unsupported legacy Bald Eagle inline gate geometry").into());
    }
    let gate = fields(
        settings
            .next()
            .ok_or_else(|| invalid("missing legacy Bald Eagle gate geometry"))?,
    );
    let &[
        name,
        span,
        height,
        invert,
        discharge,
        trunnion,
        openness,
        head,
        "0",
        weir_coef,
        "0",
        "",
        "",
        "2",
        "0",
        orifice,
        "0",
        ref retired @ ..,
    ] = gate.as_slice()
    else {
        return Err(invalid("unsupported legacy Bald Eagle gate operation").into());
    };
    if !matches!(retired, [] | [_, "", "0", "0", "0", "0"]) {
        return Err(invalid("unsupported legacy Bald Eagle gate fields").into());
    }
    let stations = settings
        .next()
        .ok_or_else(|| invalid("missing legacy Bald Eagle gate stations"))?;
    if !stations.is_ascii() || stations.len() != 16 {
        return Err(invalid("invalid legacy Bald Eagle gate station fields").into());
    }
    let n: usize = value(body, "#Inline Weir SE")?.parse()?;
    let crest = profiles::points(&fixed_fields(body, "#Inline Weir SE", n * 2, 10, 8)?)?;
    let terrain = profiles::terrain(upstream.body)?;
    let downstream =
        upstream.lengths[1].parse::<f32>()? - distance.parse::<f32>()? - width.parse::<f32>()?;
    structure_header(out, 5, reach, section)?;
    columns(
        out,
        &[
            "F",
            coefficient,
            numeric(submergence),
            "T",
            minimum,
            design,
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
        &[height, span, invert, numeric(orifice), "F", "2", "F", "F"],
    )?;
    out.push_str("Section - Hydraulic Gate Computation Data\n");
    columns(
        out,
        &[
            "0",
            numeric(discharge),
            trunnion,
            openness,
            numeric(head),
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
    columns(out, &[stations[..8].trim(), stations[8..].trim()])?;
    let mut profile = profiles::through_crest(&terrain, &crest)?;
    profile.dedup();
    synthetic(out, &profile, props)
}

pub(crate) fn compile(sources: &ProjectSources) -> R<Vec<u8>> {
    let plan = read_ras_text(&sources.plan)?;
    let geometry = read_ras_text(&sources.geometry)?;
    let [river, reach] = fields(value(&geometry, "River Reach")?)
        .try_into()
        .map_err(|_| invalid("expected one Bald Eagle legacy reach"))?;
    let nodes = nodes(&geometry)?;
    let sections: Vec<_> = nodes.iter().filter(|node| node.kind == 1).collect();
    if geometry.matches("\nRiver Reach=").count() != 1
        || geometry.contains("\nStorage Area=")
        || sections.len() != 178
        || nodes.len() != 189
        || nodes.iter().filter(|node| node.kind == 3).count() != 10
        || nodes.iter().filter(|node| node.kind == 5).count() != 1
        || nodes.first().is_none_or(|node| node.kind != 1)
        || nodes.last().is_none_or(|node| node.kind != 1)
    {
        return Err(invalid("unexpected legacy Bald Eagle channel topology").into());
    }
    let keys = sections
        .iter()
        .map(|node| [river, reach, node.section.station])
        .collect::<Vec<_>>();
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let ids = file.dataset(NODES)?;
    let first = junction_hdf::node_index(&ids, keys[0])?;
    let last = junction_hdf::node_index(&ids, keys[keys.len() - 1])?;
    let centers = polylines(&file, "/Geometry/River Centerlines", 1)?;
    let cuts = polylines(&file, "/Geometry/Cross Sections", sections.len())?;
    let tables = table_attributes(&file, &keys)?;
    let mut cross_records = BTreeMap::new();
    for ((node, cut), table) in sections.into_iter().zip(&cuts).zip(tables) {
        let point = match intersection(cut, &centers[0]) {
            Ok(point) => point,
            Err(error)
                if error.to_string()
                    == "missing junction cross-section centerline intersection" =>
            {
                cutline_centroid(cut)?
            }
            Err(error) => return Err(error),
        };
        let (mut record, mut properties) = cross_section(&node.section, reach, point, table)
            .map_err(|error| {
                invalid(&format!(
                    "Bald Eagle legacy cross section {}: {error}",
                    node.section.station
                ))
            })?;
        let tail_at = record.len() - properties.len();
        let table_at = properties
            .trim_end_matches('\n')
            .rfind('\n')
            .ok_or_else(|| invalid("missing legacy cross-section HTab record"))?
            + 1;
        properties.truncate(table_at);
        let (start, interval, count) = table;
        columns(
            &mut properties,
            &[&decimal(start), &decimal(interval), &count.to_string()],
        )?;
        record.truncate(tail_at);
        record.push_str(&properties);
        if cross_records
            .insert(node.section.station, (record, properties))
            .is_some()
        {
            return Err(invalid("duplicate legacy Bald Eagle cross section").into());
        }
    }
    let mut coefficients = Vec::new();
    let mut previous = None;
    for (i, node) in nodes.iter().enumerate().filter(|(_, node)| node.kind == 1) {
        let values = fields(value(node.section.body, "Exp/Cntr")?);
        let &[expansion, contraction] = values.as_slice() else {
            return Err(invalid("invalid legacy Bald Eagle loss factors").into());
        };
        if previous != Some((expansion, contraction)) {
            coefficients.extend([
                numeric(contraction).to_owned(),
                numeric(expansion).to_owned(),
                (first + i32::try_from(i)?).to_string(),
            ]);
            previous = Some((expansion, contraction));
        }
    }
    let elevations = match sources.geometry_number.as_str() {
        "01" => "36266",
        "02" => "35567",
        _ => return Err(invalid("unsupported legacy Bald Eagle execution allocation").into()),
    };
    let changes = (coefficients.len() / 3).to_string();
    let mut out = String::new();
    writeln!(
        out,
        "{BANNER}\nSection - Arrays Sizes\n{:<64}",
        value(&plan, "Short Identifier")?
    )?;
    // These allocation fields describe the pinned native execution layouts.
    columns(&mut out, &["1", &changes, "0", "657", elevations, "F"])?;
    columns(
        &mut out,
        &[&last.to_string(), "269", "18", "10", "10", "0", "11", "0"],
    )?;
    columns(
        &mut out,
        &["0", "1", "0", "F", "T", "0", "0", "0", "0", "0", "0", "0"],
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
            &changes,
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
        "Section - Storage Area Connection Data\nSection - Pump Station Data\nSection - River Reach Data\n",
    ));
    for (i, node) in nodes.iter().enumerate() {
        let section = &node.section;
        if node.kind == 1 {
            out.push_str(&cross_records[section.station].0);
            continue;
        }
        let before = &nodes[i - 1];
        let after = &nodes[i + 1];
        if before.kind != 1 || after.kind != 1 {
            return Err(invalid("missing legacy Bald Eagle structure approach").into());
        }
        let upstream = &cross_records[before.section.station].1;
        match node.kind {
            3 => {
                let approach = [&before.section, &after.section];
                let props = stepped::levee_properties(
                    section.body,
                    approach,
                    [upstream, &cross_records[after.section.station].1],
                )?;
                let args = [&*props[0], &*props[1]];
                if section.station == "103245" {
                    stepped::bridge(&mut out, reach, section, approach, args, &plan)
                } else {
                    bridge_with_implicit_htab(&mut out, reach, section, approach, args, &plan)
                }
            }
            5 => inline_dam(&mut out, reach, section, &before.section, upstream),
            _ => return Err(invalid("unsupported legacy Bald Eagle reach structure").into()),
        }
        .map_err(|error| {
            invalid(&format!(
                "legacy Bald Eagle structure {}: {error}",
                section.station
            ))
        })?;
    }
    Ok(out.replace('\n', "\r\n").into_bytes())
}
