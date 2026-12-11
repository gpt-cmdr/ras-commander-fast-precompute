//! Regular cross-section records and crossing tails for 3Reach_with_Lat p01.

use crate::{
    R, invalid,
    junction_execution::{intersection, polylines, table_attributes},
    source::ProjectSources,
    stock_1d_execution::{Section, columns, cross_section, fixed_fields},
    value,
};
use hdf5_reader::Hdf5File;
use std::{borrow::Cow, fs};

const XS_TAIL: &str = "Section - XS Manning's/Roughness Data\r\n";

fn fields(text: &str) -> Vec<&str> {
    text.split(',').map(str::trim).collect()
}

pub(crate) fn normalize_manning(body: &str) -> R<Cow<'_, str>> {
    let header = fields(value(body, "#Mann")?);
    let &[count, mode @ ("-1" | "0" | "1"), "0"] = header.as_slice() else {
        return Err(invalid("unsupported 3Reach cross-section roughness header").into());
    };
    let original_count: usize = count.parse()?;
    let source = fixed_fields(body, "#Mann", original_count * 3, 9, 8)?;
    let mut entries: Vec<(f64, &[&str])> = Vec::with_capacity(original_count);
    for row in source.chunks_exact(3) {
        // The old interpolation records can contain zero-value placeholders
        // and repeated points. Retain the last authored nonzero value.
        if row[1].parse::<f64>()? == 0.0 {
            continue;
        }
        let station: f64 = row[0].parse()?;
        if !station.is_finite() {
            return Err(invalid("nonfinite Manning station").into());
        }
        if let Some((_, existing)) = entries.iter_mut().find(|(x, _)| *x == station) {
            *existing = row;
        } else {
            entries.push((station, row));
        }
    }
    if entries.len() == original_count {
        return Ok(Cow::Borrowed(body));
    }
    if entries.is_empty() {
        return Err(invalid("missing active cross-section roughness").into());
    }
    entries.sort_by(|left, right| left.0.total_cmp(&right.0));
    let (prefix, old) = body
        .split_once("\n#Mann=")
        .ok_or_else(|| invalid("missing cross-section roughness header"))?;
    let mut normalized = format!("{prefix}\n#Mann= {} ,{mode} , 0\n", entries.len());
    for row in entries.chunks(3) {
        let row: Vec<_> = row
            .iter()
            .flat_map(|(_, item)| item.iter().copied())
            .collect();
        columns(&mut normalized, &row)?;
    }
    for line in old
        .split_inclusive('\n')
        .skip(1 + original_count.div_ceil(3))
    {
        normalized.push_str(line);
    }
    Ok(Cow::Owned(normalized))
}

struct CrossSectionRecord {
    location: [String; 3],
    bytes: Vec<u8>,
}

fn compile(sources: &ProjectSources) -> R<Vec<CrossSectionRecord>> {
    let geometry = fs::read_to_string(&sources.geometry)?;
    let mut locations = Vec::new();
    let mut sections = Vec::new();
    let mut reach_index = 0;
    for block in geometry.split("\nRiver Reach=").skip(1) {
        let (header, body) = block
            .split_once('\n')
            .ok_or_else(|| invalid("missing 3Reach reach body"))?;
        let reach_id = fields(header);
        let &[river, reach] = reach_id.as_slice() else {
            return Err(invalid("invalid 3Reach river/reach identifier").into());
        };
        for node in body.split("\nType RM Length L Ch R =").skip(1) {
            let (header, body) = node
                .split_once('\n')
                .ok_or_else(|| invalid("missing 3Reach cross-section body"))?;
            let header = fields(header);
            let &[kind, station, left, channel, right] = header.as_slice() else {
                return Err(invalid("invalid 3Reach node header").into());
            };
            if kind == "1" {
                locations.push([river, reach, station]);
                sections.push((
                    reach_index,
                    Section {
                        station,
                        lengths: [left, channel, right],
                        body,
                    },
                ));
            }
        }
        reach_index += 1;
    }
    if reach_index != 3 || locations.len() != 20 {
        return Err(invalid("unexpected 3Reach cross-section layout").into());
    }

    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let tables = table_attributes(&file, &locations)?;
    let centerlines = polylines(&file, "/Geometry/River Centerlines", reach_index)?;
    let cutlines = polylines(&file, "/Geometry/Cross Sections", sections.len())?;
    sections
        .into_iter()
        .zip(locations)
        .zip(tables)
        .zip(cutlines)
        .map(|((((reach_index, section), location), table), cutline)| {
            let text = normalize_manning(section.body)?;
            let section = Section {
                body: &text,
                ..section
            };
            let coordinate = intersection(&cutline, &centerlines[reach_index])?;
            let mut out = String::new();
            cross_section(&mut out, location[1], &section, coordinate, table)?;
            Ok(CrossSectionRecord {
                location: location.map(str::to_owned),
                bytes: out.replace('\n', "\r\n").into_bytes(),
            })
        })
        .collect()
}

pub(crate) fn cross_sections(sources: &ProjectSources) -> R<Vec<(String, Vec<u8>)>> {
    Ok(compile(sources)?
        .into_iter()
        .map(|record| {
            let [_, _, station] = record.location;
            (station, record.bytes)
        })
        .collect())
}

pub(crate) fn section_tail(sources: &ProjectSources, location: [&str; 3]) -> R<Vec<u8>> {
    let section = compile(sources)?
        .into_iter()
        .find(|section| section.location.each_ref().map(String::as_str) == location)
        .ok_or_else(|| invalid("missing 3Reach crossing approach section"))?;
    let offset = section
        .bytes
        .windows(XS_TAIL.len())
        .position(|window| window == XS_TAIL.as_bytes())
        .ok_or_else(|| invalid("missing 3Reach cross-section roughness tail"))?;
    Ok(section.bytes[offset..].to_vec())
}
