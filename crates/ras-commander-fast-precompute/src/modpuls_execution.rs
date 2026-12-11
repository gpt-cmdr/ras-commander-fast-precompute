//! Execution sidecar for the qualified single-reach ModPuls plan.

use crate::{
    R, invalid,
    junction_execution::{intersection, polylines, table_attributes},
    source::ProjectSources,
    stock_1d::BANNER,
    stock_1d_execution::{Section, columns, cross_section, numeric},
    value,
};
use hdf5_reader::Hdf5File;
use std::{fmt::Write, fs};

struct Routing<'a> {
    first_node: usize,
    last_node: usize,
    curves: Vec<Vec<&'a str>>,
}

impl<'a> Routing<'a> {
    fn read(
        geometry: &'a str,
        river: &str,
        reach: &str,
        sections: &[Section<'_>],
    ) -> R<Option<Self>> {
        match value(geometry, "Use Modified Puls Routing") {
            Err(_) | Ok("0") => return Ok(None),
            Ok("-1") => {}
            Ok(_) => return Err(invalid("invalid Modified Puls routing flag").into()),
        }
        let region: Vec<_> = value(geometry, "Modified Puls Routing Region")?
            .split(',')
            .map(str::trim)
            .collect();
        let &[region_river, region_reach, first, last] = region.as_slice() else {
            return Err(invalid("invalid Modified Puls routing region").into());
        };
        if region_river != river || region_reach != reach {
            return Err(invalid("Modified Puls region must belong to the compiled reach").into());
        }
        let find = |station| {
            sections
                .iter()
                .position(|section| section.station == station)
                .ok_or_else(|| invalid("Modified Puls region station is missing from the reach"))
        };
        let first_index = find(first)?;
        let last_index = find(last)?;
        let covered = sections
            .get(first_index..=last_index)
            .ok_or_else(|| invalid("Modified Puls region must run in downstream section order"))?;
        let mut authored = geometry.split("\nModified Puls Routing RC=").skip(1);
        let curves = covered
            .iter()
            .map(|section| {
                let (header, rows) = authored
                    .next()
                    .and_then(|curve| curve.split_once('\n'))
                    .ok_or_else(|| invalid("missing Modified Puls routing curve"))?;
                let (count, station) = header
                    .split_once(',')
                    .ok_or_else(|| invalid("invalid Modified Puls routing curve header"))?;
                if station.trim() != section.station {
                    return Err(invalid("Modified Puls curve is out of reach order").into());
                }
                let count: usize = count.trim().parse()?;
                let fields = rows
                    .lines()
                    .take(count.div_ceil(5))
                    .flat_map(|row| row.trim_end_matches('\r').as_bytes().chunks(8))
                    .map(|token| Ok(std::str::from_utf8(token)?.trim()))
                    .collect::<R<Vec<_>>>()?;
                if count < 2 || fields.len() != count.saturating_mul(2) {
                    return Err(invalid("invalid Modified Puls routing curve size").into());
                }
                let mut previous = None;
                for pair in fields.chunks_exact(2) {
                    let flow: f64 = pair[0].parse()?;
                    let elevation: f64 = pair[1].parse()?;
                    if !flow.is_finite()
                        || !elevation.is_finite()
                        || previous.is_some_and(|(q, z)| flow <= q || elevation < z)
                    {
                        return Err(invalid("invalid Modified Puls routing curve ordinate").into());
                    }
                    previous = Some((flow, elevation));
                }
                Ok(fields)
            })
            .collect::<R<Vec<_>>>()?;
        if authored.next().is_some() {
            return Err(
                invalid("unexpected Modified Puls curve outside the routing region").into(),
            );
        }
        Ok(Some(Self {
            first_node: first_index + 1,
            last_node: last_index + 1,
            curves,
        }))
    }

    fn write(&self, out: &mut String) -> R<()> {
        let count = self.curves.len().to_string();
        out.push_str("Section - Modified Puls Routing\n");
        columns(out, &["1", &count, "F"])?;
        columns(
            out,
            &[
                &self.first_node.to_string(),
                &self.last_node.to_string(),
                &count,
            ],
        )?;
        for curve in &self.curves {
            columns(out, &[&(curve.len() / 2).to_string()])?;
            for row in curve.chunks(10) {
                columns(out, row)?;
            }
        }
        Ok(())
    }
}

pub(crate) fn compile(sources: &ProjectSources) -> R<Vec<u8>> {
    let plan = fs::read_to_string(&sources.plan)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let [river, reach] = value(&geometry, "River Reach")?
        .split(',')
        .map(str::trim)
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| invalid("expected a single ModPuls river and reach"))?;

    let mut sections = Vec::new();
    for node in geometry.split("\nType RM Length L Ch R =").skip(1) {
        let (header, body) = node
            .split_once('\n')
            .ok_or_else(|| invalid("missing ModPuls cross section"))?;
        let fields: Vec<_> = header.split(',').map(str::trim).collect();
        let &["1", station, left, channel, right] = fields.as_slice() else {
            return Err(invalid("unsupported ModPuls reach node type").into());
        };
        sections.push(Section {
            station,
            lengths: [left, channel, right],
            body,
        });
    }
    let routing = Routing::read(&geometry, river, reach, &sections)?;
    let stations: Vec<_> = sections
        .iter()
        .map(|section| [river, reach, section.station])
        .collect();
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let tables = table_attributes(&file, &stations)?;
    let centerline = polylines(&file, "/Geometry/River Centerlines", 1)?;
    let cutlines = polylines(&file, "/Geometry/Cross Sections", stations.len())?;

    let mut records = String::new();
    let mut coefficients = Vec::new();
    let mut previous = "";
    let mut roughness_count = 0;
    let mut elevation_count = 0;
    for (index, ((section, cutline), table)) in
        sections.iter().zip(&cutlines).zip(tables).enumerate()
    {
        let authored = value(section.body, "Exp/Cntr")?;
        if authored != previous {
            let (expansion, contraction) = authored
                .split_once(',')
                .ok_or_else(|| invalid("invalid ModPuls expansion and contraction coefficients"))?;
            coefficients.push([
                numeric(contraction.trim()).to_owned(),
                numeric(expansion.trim()).to_owned(),
                (index + 1).to_string(),
            ]);
            previous = authored;
        }
        let (roughness, elevations) = cross_section(
            &mut records,
            reach,
            section,
            intersection(cutline, &centerline[0])?,
            table,
        )?;
        roughness_count += roughness;
        elevation_count += elevations;
    }

    let mut out = String::new();
    let short = value(&plan, "Short Identifier")?;
    writeln!(out, "{BANNER}\nSection - Arrays Sizes\n{short:<64}")?;
    let changes = coefficients.len().to_string();
    let last = sections.len().to_string();
    columns(
        &mut out,
        &[
            "1",
            &changes,
            "0",
            &roughness_count.to_string(),
            &elevation_count.to_string(),
            "F",
        ],
    )?;
    columns(&mut out, &[&last, &last, "0", "0", "0", "0", "0", "0"])?;
    // The qualified execution layout has no structures, storage, or junctions.
    columns(
        &mut out,
        &["0", "0", "0", "F", "T", "0", "0", "0", "0", "0", "0", "0"],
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
            &last,
            value(&plan, "Split Flow NTrial")?,
            "F",
            "F",
            if routing.is_some() { "T" } else { "F" },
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
    for coefficients in coefficients {
        columns(&mut out, &coefficients.each_ref().map(String::as_str))?;
    }
    if let Some(routing) = routing {
        routing.write(&mut out)?;
    }
    out.push_str(concat!(
        "Section - Job Control\n       1       1       1       F       F       1\n",
        "Section - Junction Information\nSection - Reach Boundaries\n",
    ));
    writeln!(
        out,
        "       T       T       1{last:>8}{:8}{river:<16}       F       F",
        ""
    )?;
    out.push_str(concat!(
        "Section - Encroachment Data\nSection - Observed Water Surface Data\n",
        "Section - Roughness Change Factors\nSection - Breach Data\n",
        "Section - Storage Area Data\nSection - Storage Area Connection Data\n",
        "Section - Pump Station Data\nSection - River Reach Data\n",
    ));
    out.push_str(&records);
    Ok(out.replace('\n', "\r\n").into_bytes())
}
