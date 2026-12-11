//! Authored reach and junction topology used by the Orleans p02 execution writer.

use crate::{
    R, invalid,
    pumps_plan::{fields, records},
    stock_1d::BANNER,
    stock_1d_execution::{Section, columns, fixed_fields, numeric},
    value,
};
use std::fmt::Write;

type Key<'a> = [&'a str; 2];

pub(super) struct Reach<'a> {
    pub(super) key: Key<'a>,
    pub(super) sections: Vec<(u8, Section<'a>)>,
    pub(super) coordinates: Vec<[f64; 2]>,
    upstream: Option<(usize, f64)>,
    downstream: Option<(usize, f64)>,
    first: i32,
    last: i32,
}

fn key(record: &str) -> R<Key<'_>> {
    let values = fields(record);
    let &[river, reach] = values.as_slice() else {
        return Err(invalid("invalid Orleans reach name").into());
    };
    Ok([river, reach])
}

fn interpolate(reach: &Reach<'_>, start: f64, stop: f64) -> R<Vec<[f64; 2]>> {
    let points = &reach.coordinates;
    let mut axis = vec![0.0];
    for edge in points.windows(2) {
        let [a, b] = edge else { unreachable!() };
        axis.push(axis[axis.len() - 1] + (a[0] - b[0]).hypot(a[1] - b[1]));
    }
    let mut channel = Vec::new();
    let mut distance: f64 = 0.0;
    for (_, section) in reach.sections.iter().filter(|(kind, _)| *kind == 1) {
        channel.push(distance);
        if !section.lengths[1].is_empty() {
            distance += section.lengths[1].parse::<f64>()?;
        }
    }
    let channel_length = channel.last().copied().unwrap_or_default() + start + stop;
    if points.len() < 2 || channel_length <= 0.0 || axis[axis.len() - 1] <= 0.0 {
        return Err(invalid("invalid Orleans schematic or channel distance").into());
    }
    let mut result = Vec::new();
    for distance in channel {
        let target = axis[axis.len() - 1] * (distance + start) / channel_length;
        let idx = axis
            .partition_point(|&value| value <= target)
            .clamp(1, axis.len() - 1);
        let fraction = (target - axis[idx - 1]) / (axis[idx] - axis[idx - 1]);
        let a = points[idx - 1];
        let b = points[idx];
        result.push([
            a[0] + (b[0] - a[0]) * fraction,
            a[1] + (b[1] - a[1]) * fraction,
        ]);
    }
    Ok(result)
}

struct Junction<'a> {
    upstream: Vec<usize>,
    downstream: Vec<usize>,
    lengths: Vec<(&'a str, f64)>,
}

impl<'a> Junction<'a> {
    fn read(block: &'a str, reaches: &[Reach<'_>]) -> R<Self> {
        let ids = |record| -> R<usize> {
            let reach = key(record)?;
            reaches
                .iter()
                .position(|item| item.key == reach)
                .ok_or_else(|| invalid("unknown Orleans junction reach").into())
        };
        let upstream = records(block, "Up River,Reach")
            .map(ids)
            .collect::<R<Vec<_>>>()?;
        let downstream = records(block, "Dn River,Reach")
            .map(ids)
            .collect::<R<Vec<_>>>()?;
        let lengths = records(block, "Junc L&A")
            .map(|record| {
                let values = fields(record);
                let &[length, ""] = values.as_slice() else {
                    return Err(invalid("unsupported Orleans junction angle").into());
                };
                Ok((length, length.parse()?))
            })
            .collect::<R<Vec<_>>>()?;
        if upstream.is_empty()
            || downstream.is_empty()
            || upstream.len() * downstream.len() != lengths.len()
            || (upstream.len() > 1 && downstream.len() > 1)
        {
            return Err(invalid("unsupported Orleans junction connectivity").into());
        }
        Ok(Self {
            upstream,
            downstream,
            lengths,
        })
    }

    fn set_reaches(&self, id: usize, reaches: &mut [Reach<'_>]) {
        // Split the shortest connection at its midpoint. Each other
        // connected branch retains the remaining part of its own length.
        let shared = self
            .lengths
            .iter()
            .map(|(_, length)| *length)
            .fold(f64::INFINITY, f64::min)
            * 0.5;
        if let &[control] = self.upstream.as_slice() {
            reaches[control].downstream = Some((id, shared));
            for (&branch, &(_, length)) in self.downstream.iter().zip(&self.lengths) {
                reaches[branch].upstream = Some((id, length - shared));
            }
        } else {
            reaches[self.downstream[0]].upstream = Some((id, shared));
            for (&branch, &(_, length)) in self.upstream.iter().zip(&self.lengths) {
                reaches[branch].downstream = Some((id, length - shared));
            }
        }
    }

    fn write(&self, out: &mut String, plan: &str) -> R<()> {
        columns(
            out,
            &[
                "F",
                &self.upstream.len().to_string(),
                &self.downstream.len().to_string(),
                "F",
                numeric(value(plan, "Split Flow Tol")?),
                "F",
            ],
        )?;
        let upstream = self
            .upstream
            .iter()
            .flat_map(|&index| [(index + 1).to_string(), String::from("0")])
            .collect::<Vec<_>>();
        let downstream = self
            .downstream
            .iter()
            .flat_map(|&index| [(index + 1).to_string(), String::new()])
            .collect::<Vec<_>>();
        columns(
            out,
            &upstream.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
        columns(
            out,
            &downstream.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
        let lengths = self
            .lengths
            .iter()
            .flat_map(|(length, _)| [*length; 3])
            .collect::<Vec<_>>();
        columns(out, &lengths)
    }
}

fn reach_nodes<'a>(geometry: &'a str, nodes: &[[&str; 5]]) -> R<Vec<Reach<'a>>> {
    geometry
        .split("\nRiver Reach=")
        .skip(1)
        .map(|reach| {
            let (header, body) = reach
                .split_once('\n')
                .ok_or_else(|| invalid("missing Orleans reach body"))?;
            let identity = key(header)?;
            let count: usize = value(body, "Reach XY")?.parse()?;
            let coordinates = fixed_fields(body, "Reach XY", count * 2, 4, 16)?
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&[x, y]| Ok([x.parse()?, y.parse()?]))
                .collect::<R<Vec<_>>>()?;
            let mut sections = Vec::new();
            for node in body.split("\nType RM Length L Ch R =").skip(1) {
                let (header, body) = node
                    .split_once('\n')
                    .ok_or_else(|| invalid("missing Orleans reach section body"))?;
                let values = fields(header);
                let &[kind, station, l, c, r] = values.as_slice() else {
                    return Err(invalid("invalid Orleans reach section header").into());
                };
                sections.push((
                    kind.parse()?,
                    Section {
                        station,
                        lengths: [l, c, r],
                        body,
                    },
                ));
            }
            let (first, last) =
                nodes
                    .iter()
                    .enumerate()
                    .fold((None, None), |(first, last), (index, row)| {
                        if row[..2] == identity && row[3] == "Cross Section" {
                            (first.or(Some(index + 1)), Some(index + 1))
                        } else {
                            (first, last)
                        }
                    });
            let (Some(first), Some(last)) = (first, last) else {
                return Err(invalid("missing Orleans reach endpoint node").into());
            };
            Ok(Reach {
                key: identity,
                sections,
                coordinates,
                upstream: None,
                downstream: None,
                first: i32::try_from(first)?,
                last: i32::try_from(last)?,
            })
        })
        .collect()
}

pub(super) fn controls<'a>(
    out: &mut String,
    geometry: &'a str,
    plan: &str,
    nodes: &[[&str; 5]],
) -> R<Vec<Reach<'a>>> {
    let mut reaches = reach_nodes(geometry, nodes)?;
    let (head, _) = geometry
        .split_once("\nRiver Reach=")
        .ok_or_else(|| invalid("missing Orleans reach data"))?;
    let junctions = head
        .split("\nJunct Name=")
        .skip(1)
        .map(|block| Junction::read(block, &reaches))
        .collect::<R<Vec<_>>>()?;
    if reaches.len() != 11 || junctions.len() != 5 {
        return Err(invalid("unqualified Orleans solver layout").into());
    }
    for (index, junction) in junctions.iter().enumerate() {
        junction.set_reaches(index + 1, &mut reaches);
    }
    let last = reaches
        .last()
        .ok_or_else(|| invalid("empty Orleans reach network"))?
        .last
        .to_string();
    let first = reaches
        .first()
        .ok_or_else(|| invalid("empty Orleans reach network"))?
        .first
        .to_string();
    writeln!(
        out,
        "{BANNER}\nSection - Arrays Sizes\n{:<64}",
        value(plan, "Short Identifier")?
    )?;
    // Reserved dimensions and switches come from the qualified stock network layout.
    columns(out, &["11", "1", "5", "1063", "5090", "F"])?;
    columns(out, &[&last, "436", "0", "11", "0", "13", "27", "0"])?;
    columns(
        out,
        &["0", "12", "0", "F", "T", "15", "0", "0", "8", "0", "1", "1"],
    )?;
    columns(
        out,
        &["11", "0", "F", "F", "0", "1", "0", "F", "0", "0", "F"],
    )?;
    columns(out, &["0"])?;
    columns(
        out,
        &[
            "11",
            "1",
            "5",
            "F",
            "T",
            "F",
            "0",
            &last,
            value(plan, "Split Flow NTrial")?,
            "T",
            "T",
            "F",
            "0",
        ],
    )?;
    columns(
        out,
        &[
            value(plan, "K Sum by GR")?,
            numeric(value(plan, "Std Step Tol")?),
            "F",
            numeric(value(plan, "Critical Tol")?),
            value(plan, "Num of Std Step Trials")?,
            numeric(value(plan, "Max Error Tol")?),
            ".01",
            "T",
            "5",
            "T",
            "F",
        ],
    )?;
    out.push_str("Section - Expansion and Contraction Coefficients\n");
    let sections = reaches
        .iter()
        .flat_map(|reach| &reach.sections)
        .filter(|(kind, _)| *kind == 1)
        .map(|(_, section)| section)
        .collect::<Vec<_>>();
    let seed = sections
        .first()
        .ok_or_else(|| invalid("missing Orleans cross sections"))?;
    let seed = fields(value(seed.body, "Exp/Cntr")?);
    let &[expansion, contraction] = seed.as_slice() else {
        return Err(invalid("invalid Orleans expansion and contraction controls").into());
    };
    columns(out, &[numeric(contraction), numeric(expansion), &first])?;
    out.push_str("Section - Expansion and Contraction Coefficients (Unsteady)\n");
    columns(out, &[&sections.len().to_string()])?;
    let mut values = Vec::new();
    for section in &sections {
        let parts = fields(value(section.body, "Exp/Cntr(USF)").unwrap_or(","));
        let &[expansion, contraction] = parts.as_slice() else {
            return Err(invalid("invalid Orleans unsteady coefficients").into());
        };
        values.extend([numeric(contraction), numeric(expansion)]);
    }
    for row in values.chunks(10) {
        columns(out, row)?;
    }
    out.push_str("Section - Minor Loss Coefficients (Geometry)\n");
    columns(out, &[&sections.len().to_string()])?;
    for row in sections.chunks(10) {
        let losses = row
            .iter()
            .map(|section| {
                numeric(value(section.body, "Minor Loss Coefficient").unwrap_or_default())
            })
            .collect::<Vec<_>>();
        columns(out, &losses)?;
    }
    out.push_str("Section - Job Control\n       1       3       3       F       F       1\nSection - Junction Information\n");
    for junction in &junctions {
        junction.write(out, plan)?;
    }
    out.push_str("Section - Reach Boundaries\n");
    for reach in &mut reaches {
        let [river, _] = reach.key;
        let (up, down) = (reach.upstream, reach.downstream);
        writeln!(
            out,
            "{:>8}{:>8}{:>8}{:>8}{:8}{river:<16}       F       F",
            if up.is_none() { "T" } else { "F" },
            if down.is_none() { "T" } else { "F" },
            reach.first,
            reach.last,
            ""
        )?;
        for (junction, _) in [up, down].into_iter().flatten() {
            columns(out, &[&junction.to_string()])?;
        }
        reach.coordinates = interpolate(
            reach,
            up.map_or(0.0, |(_, length)| length),
            down.map_or(0.0, |(_, length)| length),
        )?;
    }
    out.push_str("Section - Encroachment Data\nSection - Observed Water Surface Data\nSection - Roughness Change Factors\nSection - Breach Data\n");
    Ok(reaches)
}
