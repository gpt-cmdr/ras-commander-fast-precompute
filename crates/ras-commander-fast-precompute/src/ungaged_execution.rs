//! Single-reach execution and inserted unsteady gage nodes for stock Ungaged_area.
use crate::{R, mixed_flow_execution::compile_straight_reach, source::ProjectSources};

#[cfg(feature = "dss")]
pub(crate) use gaged::{ControlNode, Layout};

#[cfg(feature = "dss")]
mod gaged {
    use crate::{
        R,
        geometry_source::{compound, trim_field},
        invalid,
        mixed_flow_execution::Reach,
        source::ProjectSources,
        stock_1d_execution::{Section, columns, node_header},
        value,
    };
    use hdf5_reader::Hdf5File;
    use std::{fmt::Write, fs};

    pub(crate) struct ControlNode {
        pub(crate) authored: usize,
        pub(crate) observation: usize,
        pub(crate) boundary: usize,
        station: String,
        clone_station: String,
    }

    pub(crate) struct Layout {
        pub(crate) controls: Vec<ControlNode>,
        mapped: Vec<usize>,
        node_count: usize,
    }

    impl Layout {
        pub(crate) fn read(sources: &ProjectSources, reach: &Reach<'_>) -> R<Self> {
            let cache = Hdf5File::open(&sources.geometry_hdf)?;
            let nodes = cache.dataset("/Geometry/GeomPreprocess/Node Info/Node Attributes")?;
            let (size, river, river_len) = compound(&nodes, "River")?;
            let (_, name, name_len) = compound(&nodes, "Reach")?;
            let (_, station, station_len) = compound(&nodes, "Station")?;
            let (_, kind, kind_len) = compound(&nodes, "Type")?;
            let raw = nodes.read_raw_bytes()?;
            if size == 0 || !raw.len().is_multiple_of(size) {
                return Err(invalid("invalid Ungaged_area solver node layout").into());
            }
            let rows = raw
                .chunks_exact(size)
                .map(|row| {
                    if trim_field(&row[river..river + river_len])? != reach.river
                        || trim_field(&row[name..name + name_len])? != reach.name
                    {
                        return Err(invalid("unexpected Ungaged_area cached reach").into());
                    }
                    Ok((
                        trim_field(&row[station..station + station_len])?,
                        trim_field(&row[kind..kind + kind_len])?,
                    ))
                })
                .collect::<R<Vec<_>>>()?;
            let mut cursor = 0;
            let mut mapped = Vec::new();
            let mut controls = Vec::new();
            for (index, section) in reach.sections.iter().enumerate() {
                if rows.get(cursor) != Some(&(section.station, "Cross Section")) {
                    return Err(
                        invalid("Ungaged_area cache changes authored cross-section order").into(),
                    );
                }
                mapped.push(cursor + 1);
                cursor += 1;
                if let Some(&(station, "Z Q Bound")) = rows.get(cursor) {
                    let Some(&(clone, "Cross Section")) = rows.get(cursor + 1) else {
                        return Err(invalid(
                            "Ungaged_area Z-Q boundary has no downstream cross section",
                        )
                        .into());
                    };
                    controls.push(ControlNode {
                        authored: index + 1,
                        observation: cursor,
                        boundary: cursor + 1,
                        station: station.to_owned(),
                        clone_station: clone.to_owned(),
                    });
                    cursor += 2;
                }
            }
            if cursor != rows.len() || controls.len() != 2 {
                return Err(invalid("unexpected Ungaged_area cached Z-Q geometry").into());
            }
            Ok(Self {
                controls,
                mapped,
                node_count: rows.len(),
            })
        }

        pub(crate) fn solver_node(&self, index: usize) -> R<usize> {
            self.mapped
                .get(index.wrapping_sub(1))
                .copied()
                .ok_or_else(|| invalid("unknown Ungaged_area authored solver node").into())
        }
    }

    fn section_clone(
        out: &mut String,
        reach: &Reach<'_>,
        section: &Section<'_>,
        control: &ControlNode,
        header: &str,
        body: &str,
    ) -> R<()> {
        let lead = header
            .get(..32)
            .ok_or_else(|| invalid("short Ungaged_area cross-section header"))?;
        let tail = header
            .get(56..)
            .ok_or_else(|| invalid("short Ungaged_area reach lengths"))?;
        writeln!(out, "{lead}{:>8}{:>8}{:>8}{tail}", "1", "1", "1")?;
        out.push_str(body);
        node_header(
            out,
            7,
            reach.name,
            &Section {
                station: &control.station,
                lengths: [""; 3],
                body: "",
            },
            None,
        )?;
        let residual = section
            .lengths
            .map(|length| {
                length
                    .parse::<u32>()?
                    .checked_sub(1)
                    .map(|value| value.to_string())
                    .ok_or_else(|| {
                        invalid("Ungaged_area split section is shorter than one foot").into()
                    })
            })
            .into_iter()
            .collect::<R<Vec<_>>>()?;
        let clone = Section {
            station: &control.clone_station,
            lengths: [
                residual[0].as_str(),
                residual[1].as_str(),
                residual[2].as_str(),
            ],
            body: "",
        };
        node_header(out, 1, reach.name, &clone, None)?;
        // The cloned cross section has no newly authored geographic coordinates.
        out.pop();
        writeln!(out, "{:32}", "")?;
        out.push_str(body);
        Ok(())
    }

    pub(super) fn observed_execution(sources: &ProjectSources, legacy: &[u8]) -> R<Vec<u8>> {
        let geometry = fs::read_to_string(&sources.geometry)?;
        let reach = Reach::read(&geometry)?;
        let layout = Layout::read(sources, &reach)?;
        let rendered = std::str::from_utf8(legacy)?.replace("\r\n", "\n");
        let (header, records) = rendered
            .split_once("Section - River Reach Data\n")
            .ok_or_else(|| invalid("missing Ungaged_area river section block"))?;
        let records = records.split("NODE   1").skip(1).collect::<Vec<_>>();
        if records.len() != reach.sections.len() {
            return Err(invalid("changing Ungaged_area cross-section scaffold").into());
        }
        let mut reserve_n = 0;
        let mut reserve_z = 0;
        let mut body = String::new();
        for (index, (section, record)) in reach.sections.iter().zip(records).enumerate() {
            if let Some(control) = layout
                .controls
                .iter()
                .find(|control| control.authored == index + 1)
            {
                let (lead, rest) = record
                    .split_once('\n')
                    .ok_or_else(|| invalid("missing Ungaged_area execution section body"))?;
                section_clone(
                    &mut body,
                    &reach,
                    section,
                    control,
                    &format!("NODE   1{lead}"),
                    rest,
                )?;
                reserve_n += value(section.body, "#Mann")?
                    .split(',')
                    .next()
                    .unwrap_or_default()
                    .trim()
                    .parse::<usize>()?;
                reserve_z += value(section.body, "#Sta/Elev")?.parse::<usize>()?;
            } else {
                write!(body, "NODE   1{record}")?;
            }
        }
        let lines = header.lines().collect::<Vec<_>>();
        let mut out = String::new();
        for (index, line) in lines.iter().enumerate() {
            let values = line.split_whitespace().collect::<Vec<_>>();
            match index {
                // Positional array reservations for preserved sections, new
                // Z-Q junctions, and section-specific geometry buffers.
                3 if values.len() == 6 => columns(
                    &mut out,
                    &[
                        values[0],
                        values[1],
                        values[2],
                        &(values[3].parse::<usize>()? + reserve_n).to_string(),
                        &(values[4].parse::<usize>()? + reserve_z).to_string(),
                        values[5],
                    ],
                )?,
                4 if values.len() == 8 => columns(
                    &mut out,
                    &[
                        &layout.node_count.to_string(),
                        &(reach.sections.len() + layout.controls.len()).to_string(),
                        values[2],
                        &layout.controls.len().to_string(),
                        values[4],
                        values[5],
                        values[6],
                        values[7],
                    ],
                )?,
                8 if values.len() == 13 => columns(
                    &mut out,
                    &[
                        values[0],
                        values[1],
                        values[2],
                        values[3],
                        values[4],
                        values[5],
                        values[6],
                        &layout.node_count.to_string(),
                        values[8],
                        values[9],
                        values[10],
                        values[11],
                        values[12],
                    ],
                )?,
                _ if index > 0 && lines[index - 1] == "Section - Reach Boundaries" => writeln!(
                    out,
                    "       T       T       1{:>8}{:8}{:<16}       F       F",
                    layout.node_count, "", reach.river
                )?,
                _ => writeln!(out, "{line}")?,
            }
        }
        out.push_str("Section - River Reach Data\n");
        out.push_str(&body);
        Ok(out.replace('\n', "\r\n").into_bytes())
    }
}
pub(crate) fn compile(sources: &ProjectSources) -> R<Vec<u8>> {
    let base = compile_straight_reach(sources)?;
    #[cfg(feature = "dss")]
    if sources.plan_number == "02" {
        return gaged::observed_execution(sources, &base);
    }
    Ok(base)
}
