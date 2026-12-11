//! Execution records for the stock Baxter unsteady plan.

use crate::{
    R,
    bald_eagle_1d_execution::{bridge_for_baxter, cross_section_for_baxter},
    diamond_execution::{fields, lateral, named_record, network, reach, storage},
    invalid,
    junction_execution::{intersection, polylines, table_attributes},
    source::ProjectSources,
    stock_1d::BANNER,
    stock_1d_execution::{Section, columns, numeric},
    value,
};
use hdf5_reader::Hdf5File;
use std::{fmt::Write, fs};

fn section_body(body: &str) -> R<String> {
    let mut normalized = String::new();
    for line in body.lines() {
        if let Some(roughness) = line.strip_prefix("#Mann=") {
            let [count, "-1", "0"] = fields(roughness)? else {
                return Err(invalid("unsupported Baxter Manning settings").into());
            };
            writeln!(normalized, "#Mann={count},0,0")?;
        } else if let Some(levee) = line.strip_prefix("Levee=") {
            let [left, x, z, right, station, crest, "", "380"] = fields(levee)? else {
                return Err(invalid("unsupported Baxter levee auxiliary controls").into());
            };
            writeln!(
                normalized,
                "Levee={left},{x},{z},{right},{station},{crest},,"
            )?;
        } else {
            writeln!(normalized, "{line}")?;
        }
    }
    Ok(normalized)
}

pub(crate) fn compile(sources: &ProjectSources) -> R<Vec<u8>> {
    let plan = fs::read_to_string(&sources.plan)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let mut area_records = geometry.split("\nStorage Area=");
    let channel = area_records
        .next()
        .ok_or_else(|| invalid("missing Baxter channel network"))?;
    let areas = area_records.map(named_record).collect::<R<Vec<_>>>()?;
    let mut river_records = channel.split("\nRiver Reach=");
    let junctions = river_records
        .next()
        .ok_or_else(|| invalid("missing Baxter junction"))?;
    let reaches = river_records.map(reach).collect::<R<Vec<_>>>()?;
    let sections = reaches.iter().map(|r| r.nodes.len()).sum::<usize>();
    if reaches
        .iter()
        .map(|r| (r.river, r.name))
        .collect::<Vec<_>>()
        != [
            ("Baxter River", "Upper Reach"),
            ("Tule Creek", "Tributary"),
            ("Baxter River", "Lower Reach"),
        ]
        || areas.len() != 2
        || sections != 180
        || geometry.contains("\nConnection=")
        || junctions.matches("\nJunct Name=").count() != 1
    {
        return Err(invalid("unexpected Baxter execution topology").into());
    }
    let locations: Vec<_> = reaches
        .iter()
        .flat_map(|reach| {
            reach.nodes.iter().filter_map(|(kind, section)| {
                (*kind == "1").then_some([reach.river, reach.name, section.station])
            })
        })
        .collect();
    if locations.len() != 173 {
        return Err(invalid("unexpected Baxter cross-section count").into());
    }
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let tables = table_attributes(&file, &locations)?;
    let centerlines = polylines(&file, "/Geometry/River Centerlines", reaches.len())?;
    let cutlines = polylines(&file, "/Geometry/Cross Sections", locations.len())?;
    let first = areas.len() + 1;
    let last = first + sections - 1;
    let (mut xs, mut node, mut structure) = (0, first, 0);
    let (mut roughness, mut elevations) = (0, 0);
    let mut coefficients = Vec::new();
    let mut previous = None;
    let mut records = String::new();
    for (reach, centerline) in reaches.iter().zip(&centerlines) {
        let mut rendered = Vec::with_capacity(reach.nodes.len());
        for (kind, section) in &reach.nodes {
            let encoded = if *kind == "1" {
                let settings = value(section.body, "Exp/Cntr")?;
                if previous != Some(settings) {
                    let [expansion, contraction] = fields(settings)?;
                    coefficients.extend([
                        numeric(contraction).to_owned(),
                        numeric(expansion).to_owned(),
                        node.to_string(),
                    ]);
                    previous = Some(settings);
                }
                let [manning, _, _] = fields(value(section.body, "#Mann")?)?;
                roughness += manning.parse::<usize>()?;
                elevations += value(section.body, "#Sta/Elev")?.parse::<usize>()?;
                let render_section = Section {
                    body: &section_body(section.body)?,
                    ..*section
                };
                let encoded = cross_section_for_baxter(
                    &render_section,
                    reach.name,
                    intersection(&cutlines[xs], centerline)?,
                    tables[xs],
                )?;
                xs += 1;
                Some(encoded)
            } else {
                None
            };
            rendered.push(encoded);
            node += 1;
        }
        for (index, (kind, section)) in reach.nodes.iter().enumerate() {
            match *kind {
                "1" => {
                    let (record, _) = rendered[index]
                        .as_ref()
                        .ok_or_else(|| invalid("missing Baxter cross-section record"))?;
                    records.push_str(record);
                }
                "3" => {
                    let before = index
                        .checked_sub(1)
                        .ok_or_else(|| invalid("missing Baxter upstream bridge section"))?;
                    let after = index + 1;
                    let upstream = rendered
                        .get(before)
                        .and_then(Option::as_ref)
                        .ok_or_else(|| invalid("missing Baxter upstream bridge properties"))?;
                    let downstream = rendered
                        .get(after)
                        .and_then(Option::as_ref)
                        .ok_or_else(|| invalid("missing Baxter downstream bridge properties"))?;
                    bridge_for_baxter(
                        &mut records,
                        reach.name,
                        section,
                        [&reach.nodes[before].1, &reach.nodes[after].1],
                        [&upstream.1, &downstream.1],
                        &plan,
                    )
                    .map_err(|error| {
                        invalid(&format!("Baxter bridge {}: {error}", section.station))
                    })?;
                    structure += 1;
                }
                "6" => {
                    lateral(
                        &mut records,
                        &file,
                        [reach.river, reach.name, section.station],
                        section,
                        &areas,
                        structure,
                        9,
                    )?;
                    structure += 1;
                }
                _ => return Err(invalid("unsupported Baxter execution node").into()),
            }
        }
    }
    let mut out = String::new();
    writeln!(
        out,
        "{BANNER}\nSection - Arrays Sizes\n{:<64}",
        value(&plan, "Short Identifier")?
    )?;
    // The five bridge working profiles reserve additional roughness and station-elevation entries.
    columns(
        &mut out,
        &[
            "3",
            "1",
            "1",
            &(roughness + 60).to_string(),
            &(elevations + 7250).to_string(),
            "F",
        ],
    )?;
    columns(
        &mut out,
        &[
            &last.to_string(),
            "218",
            "4",
            "5",
            "5",
            "0",
            &structure.to_string(),
            "0",
        ],
    )?;
    columns(
        &mut out,
        &["0", "0", "0", "F", "T", "2", "0", "0", "2", "0", "0", "0"],
    )?;
    columns(
        &mut out,
        &["0", "0", "F", "F", "0", "0", "0", "F", "0", "0", "F"],
    )?;
    columns(&mut out, &[&(coefficients.len() / 3 - 1).to_string()])?;
    columns(
        &mut out,
        &[
            "3",
            "1",
            "1",
            "F",
            "T",
            "F",
            "0",
            &last.to_string(),
            "30",
            "F",
            "F",
            "F",
            "0",
        ],
    )?;
    columns(
        &mut out,
        &[
            "0",
            numeric(value(&plan, "Std Step Tol")?),
            "F",
            numeric(value(&plan, "Critical Tol")?),
            value(&plan, "Num of Std Step Trials")?,
            numeric(value(&plan, "Max Error Tol")?),
            ".01",
            "T",
            "5",
            "T",
            "F",
        ],
    )?;
    out.push_str("Section - Expansion and Contraction Coefficients\n");
    for row in coefficients.chunks_exact(3) {
        columns(
            &mut out,
            &row.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    out.push_str("Section - Job Control\n");
    columns(
        &mut out,
        &[
            value(&plan, "Run HTab")?,
            value(&plan, "Run UNet")?,
            value(&plan, "Run PostProcess")?,
            "F",
            "F",
            "1",
        ],
    )?;
    network(
        &mut out,
        junctions,
        &reaches,
        &areas,
        numeric(value(&plan, "Split Flow Tol")?),
        first,
        [1, 2],
    )?;
    out.push_str(concat!(
        "Section - Encroachment Data\nSection - Observed Water Surface Data\n",
        "Section - Roughness Change Factors\nSection - Breach Data\nSection - Storage Area Data\n",
    ));
    for &(name, body) in &areas {
        storage(&mut out, name, body)?;
    }
    out.push_str(concat!(
        "Section - Storage Area Connection Data\nSection - Pump Station Data\nSection - River Reach Data\n",
    ));
    out.push_str(&records);
    Ok(out.replace('\n', "\r\n").into_bytes())
}
