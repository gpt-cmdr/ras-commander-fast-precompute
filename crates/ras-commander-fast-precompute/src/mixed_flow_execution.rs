//! Authored 7.0.2 execution records for guarded single reaches with explicit hydraulic tables.
use crate::{
    R, invalid,
    junction_execution::{intersection, polylines, table_attributes},
    source::ProjectSources,
    stock_1d::BANNER,
    stock_1d_execution::{Section, columns, cross_section, fixed_fields, numeric},
    value,
};
use hdf5_reader::Hdf5File;
use std::{fmt::Write, fs};

pub(crate) struct Reach<'a> {
    pub(crate) river: &'a str,
    pub(crate) name: &'a str,
    pub(crate) sections: Vec<Section<'a>>,
}

impl<'a> Reach<'a> {
    pub(crate) fn read(geometry: &'a str) -> R<Self> {
        let (river, name) = value(geometry, "River Reach")?
            .split_once(',')
            .ok_or_else(|| invalid("missing MixedFlow reach"))?;
        let mut sections = Vec::new();
        for record in geometry.split("\nType RM Length L Ch R =").skip(1) {
            let (header, body) = record
                .split_once('\n')
                .ok_or_else(|| invalid("missing MixedFlow cross-section body"))?;
            let header = header.split(',').map(str::trim).collect::<Vec<_>>();
            let &["1", station, left, channel, right] = header.as_slice() else {
                return Err(invalid("unsupported MixedFlow node header").into());
            };
            sections.push(Section {
                station,
                lengths: [left, channel, right],
                body,
            });
        }
        if sections.is_empty() {
            return Err(invalid("missing MixedFlow cross sections").into());
        }
        Ok(Self {
            river: river.trim(),
            name: name.trim(),
            sections,
        })
    }

    pub(crate) fn label(&self, index: usize) -> String {
        format!(
            "River: {}  Reach: {}  RS: {}",
            self.river,
            self.name,
            self.sections[index - 1].station
        )
    }

    pub(crate) fn node(&self, location: &str) -> R<usize> {
        let fields = location.split(',').map(str::trim).collect::<Vec<_>>();
        let &[river, name, station, ref extra @ ..] = fields.as_slice() else {
            return Err(invalid("invalid MixedFlow location").into());
        };
        if river != self.river || name != self.name || extra.iter().any(|item| !item.is_empty()) {
            return Err(invalid("unknown MixedFlow reach").into());
        }
        // This older plan marks some non-interpolated geometry locations
        // with a trailing star in its hydrograph output requests.
        let coordinate = station.trim_end_matches('*').parse::<f64>()?;
        let mut indices = self.sections.iter().enumerate().filter(|(_, section)| {
            section.station.trim_end_matches('*').parse::<f64>() == Ok(coordinate)
        });
        let (index, _) = indices
            .next()
            .ok_or_else(|| invalid("missing MixedFlow station"))?;
        if indices.next().is_some() {
            return Err(invalid("ambiguous MixedFlow station").into());
        }
        Ok(index + 1)
    }
}

pub(crate) fn normalize_manning(body: &str) -> R<(String, usize)> {
    let header = value(body, "#Mann")?
        .split(',')
        .map(str::trim)
        .collect::<Vec<_>>();
    let count = match *header.as_slice() {
        [count, "0", "0"] => count,
        // Horizontally varied (-1) and per-segment (1) roughness rows are
        // already station-ordered breakpoints; the shared writer emits them.
        [count, "-1" | "1", "0"] => return Ok((body.to_owned(), count.parse()?)),
        _ => return Err(invalid("unsupported MixedFlow Manning header").into()),
    };
    let count: usize = count.parse()?;
    let fields = fixed_fields(body, "#Mann", count * 3, 9, 8)?;
    let mut active: Vec<(f64, &[&str])> = Vec::new();
    for row in fields.chunks_exact(3) {
        if row[1].is_empty() || row[1].parse::<f64>()? == 0.0 {
            continue;
        }
        let station: f64 = row[0].parse()?;
        if !station.is_finite() {
            return Err(invalid("nonfinite MixedFlow Manning station").into());
        }
        // Retain the last authored nonzero value at repeated offsets.
        if let Some((_, previous)) = active.iter_mut().find(|(x, _)| *x == station) {
            *previous = row;
        } else {
            active.push((station, row));
        }
    }
    if active.is_empty() {
        return Err(invalid("missing active MixedFlow roughness").into());
    }
    active.sort_by(|left, right| left.0.total_cmp(&right.0));
    let (prefix, original) = body
        .split_once("\n#Mann=")
        .ok_or_else(|| invalid("missing MixedFlow roughness record"))?;
    let mut normalized = format!("{prefix}\n#Mann= {} , 0 , 0\n", active.len());
    for row in active.chunks(3) {
        let fields = row
            .iter()
            .flat_map(|(_, fields)| fields.iter().copied())
            .collect::<Vec<_>>();
        columns(&mut normalized, &fields)?;
    }
    for line in original.split_inclusive('\n').skip(1 + count.div_ceil(3)) {
        normalized.push_str(line);
    }
    Ok((normalized, count))
}

fn write_table_options(
    output: &mut String,
    section: &Section<'_>,
    table: (f32, f32, i32),
) -> R<()> {
    let authored = value(section.body, "XS HTab Starting El and Incr")?;
    let fields = authored.split(',').map(str::trim).collect::<Vec<_>>();
    let &[start, increment, count] = fields.as_slice() else {
        return Err(invalid("invalid MixedFlow hydraulic table settings").into());
    };
    if (start.parse()?, increment.parse()?, count.parse()?) != table {
        return Err(
            invalid("MixedFlow hydraulic table settings differ from the geometry cache").into(),
        );
    }
    // The shared XS writer rounds its final HTab line to two decimal places.
    // MixedFlow requires the additional precision in its authored settings.
    let offset = output
        .strip_suffix('\n')
        .and_then(|record| record.rfind('\n'))
        .ok_or_else(|| invalid("missing MixedFlow hydraulic table record"))?;
    output.truncate(offset + 1);
    columns(output, &[numeric(start), numeric(increment), count])
}

pub(crate) use compile_straight_reach as compile;

pub(crate) fn compile_straight_reach(sources: &ProjectSources) -> R<Vec<u8>> {
    let plan = fs::read_to_string(&sources.plan)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let reach = Reach::read(&geometry)?;
    let locations = reach
        .sections
        .iter()
        .map(|section| [reach.river, reach.name, section.station])
        .collect::<Vec<_>>();
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let tables = table_attributes(&file, &locations)?;
    let centerlines = polylines(&file, "/Geometry/River Centerlines", 1)?;
    let cutlines = polylines(&file, "/Geometry/Cross Sections", reach.sections.len())?;

    let mut nodes = String::new();
    let mut coefficients = Vec::new();
    let mut previous = None;
    let (mut roughness_total, mut elevation_total) = (0, 0);
    for (index, ((section, table), cutline)) in
        reach.sections.iter().zip(tables).zip(cutlines).enumerate()
    {
        let (body, authored_roughness) = normalize_manning(section.body)?;
        let normalized = Section {
            body: &body,
            ..*section
        };
        // The legacy schematic coordinate fields round scaled float32 midpoints
        // away from zero before rendering the three decimal columns.
        let xy = intersection(&cutline, &centerlines[0])?
            .map(|coordinate| f64::from((coordinate as f32 * 1_000.0).round()) / 1_000.0);
        let (_, elevation_count) = cross_section(&mut nodes, reach.name, &normalized, xy, table)?;
        write_table_options(&mut nodes, &normalized, table)?;
        roughness_total += authored_roughness;
        elevation_total += elevation_count;

        let coefs = value(section.body, "Exp/Cntr")?;
        if previous != Some(coefs) {
            let fields = coefs.split(',').map(str::trim).collect::<Vec<_>>();
            let &[expansion, contraction] = fields.as_slice() else {
                return Err(invalid("invalid MixedFlow expansion/contraction coefficients").into());
            };
            coefficients.extend([
                numeric(contraction).to_owned(),
                numeric(expansion).to_owned(),
                (index + 1).to_string(),
            ]);
            previous = Some(coefs);
        }
    }

    let mut out = format!(
        "{BANNER}\nSection - Arrays Sizes\n{:<64}\n",
        value(&plan, "Short Identifier")?,
    );
    let count = reach.sections.len().to_string();
    columns(
        &mut out,
        &[
            "1",
            "1",
            "0",
            &roughness_total.to_string(),
            &elevation_total.to_string(),
            "F",
        ],
    )?;
    columns(&mut out, &[&count, &count, "0", "0", "0", "0", "0", "0"])?;
    // Positional solver control flags for the guarded single reach.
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
            "1",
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
        "       T       T       1{count:>8}{:8}{:<16}       F       F",
        "", reach.river
    )?;
    out.push_str(concat!(
        "Section - Encroachment Data\nSection - Observed Water Surface Data\n",
        "Section - Roughness Change Factors\nSection - Breach Data\n",
        "Section - Storage Area Data\nSection - Storage Area Connection Data\n",
        "Section - Pump Station Data\nSection - River Reach Data\n",
    ));
    out.push_str(&nodes);
    Ok(out.replace('\n', "\r\n").into_bytes())
}
