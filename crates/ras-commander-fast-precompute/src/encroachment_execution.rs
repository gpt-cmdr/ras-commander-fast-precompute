//! Positional encroachment records for the stock UnsteadyEncroachment p03 handoff.

use crate::{
    R, beaver_crossings_execution, invalid,
    source::ProjectSources,
    stock_1d_execution::{Section, columns, numeric},
    value,
};

pub(crate) struct EncroachmentRecord<'a> {
    pub(crate) station: &'a str,
    pub(crate) left: &'a str,
    pub(crate) right: &'a str,
    pub(crate) method: &'a str,
}

pub(crate) fn records(plan: &str) -> R<Vec<EncroachmentRecord<'_>>> {
    plan.lines()
        .filter_map(|line| line.strip_prefix("Unsteady Encroach RS="))
        .map(|card| {
            let fields = card.split(',').map(str::trim).collect::<Vec<_>>();
            let &[station, left, right, method, ref tail @ ..] = fields.as_slice() else {
                return Err(invalid("incomplete stock encroachment cross-section card").into());
            };
            let [low, high] = [left.parse::<f32>()?, right.parse::<f32>()?];
            if station.is_empty()
                || !low.is_finite()
                || !high.is_finite()
                || low >= high
                || method != "1"
                || tail.iter().any(|field| !field.is_empty())
            {
                return Err(invalid("unsupported stock encroachment limits or method").into());
            }
            Ok(EncroachmentRecord {
                station,
                left,
                right,
                method,
            })
        })
        .collect()
}

pub(crate) fn section_records(
    plan: &str,
    river: &str,
    reach: &str,
    nodes: &[(&str, Section<'_>)],
) -> R<(usize, String)> {
    if value(plan, "Unsteady Encroach River")? != river
        || value(plan, "Unsteady Encroach Reach")? != reach
    {
        return Err(invalid("encroachment records do not bind to the stock reach").into());
    }
    let control = value(plan, "Encroach Param")?
        .split(',')
        .map(str::trim)
        .collect::<Vec<_>>();
    let &["-1", left_offset, right_offset, "2"] = control.as_slice() else {
        return Err(invalid("unsupported stock encroachment control").into());
    };
    let records = records(plan)?;
    if records.len() != nodes.len() {
        return Err(invalid("encroachment cards do not cover every stock geometry node").into());
    }
    let mut data = String::new();
    let mut count = 0;
    for (index, (record, (kind, section))) in records.iter().zip(nodes).enumerate() {
        if record.station != section.station {
            return Err(invalid("encroachment card and geometry station order disagree").into());
        }
        // The bridge and its immediate downstream approach share the upstream
        // approach limits. Native uses two fewer records than the authored list.
        if *kind == "3" || (index > 0 && nodes[index - 1].0 == "3") {
            continue;
        }
        columns(
            &mut data,
            &[&(index + 1).to_string(), "T", left_offset, right_offset],
        )?;
        columns(
            &mut data,
            &[record.method, numeric(record.left), numeric(record.right)],
        )?;
        count += 1;
    }
    Ok((count, data))
}

pub(crate) fn compile(sources: &ProjectSources) -> R<Vec<u8>> {
    beaver_crossings_execution::compile_encroachment(sources)
}
