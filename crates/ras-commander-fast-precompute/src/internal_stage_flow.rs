//! Compile the legacy internal observed stage/flow section in IBStageFlowTest p01.

use crate::{
    R,
    geometry_source::{compound, trim_field},
    invalid, parse_dates,
    source::{ProjectSources, read_ras_text},
    stage_publication, value,
};
use hdf5_reader::Hdf5File;
use serde_json::json;
use std::{fmt::Write, fs, path::Path};

const HEADER: &str = "Internal Observed Stage/Flow Boundaries";
const STAGE_FLOW: &str = "Observed Stage and Flow Hydrograph=";
const NODE_ATTRIBUTES: &str = "/Geometry/GeomPreprocess/Node Info/Node Attributes";

struct ObservedBoundary<'a> {
    location: [&'a str; 3],
    ordinates: Vec<[Option<f32>; 2]>,
}

fn parse_boundary(flow: &str) -> R<ObservedBoundary<'_>> {
    let mut blocks = flow
        .split("\nBoundary Location=")
        .skip(1)
        .filter(|block| block.lines().any(|line| line.starts_with(STAGE_FLOW)));
    let block = blocks
        .next()
        .ok_or_else(|| invalid("missing internal observed stage/flow boundary"))?;
    let (location, settings) = block
        .split_once('\n')
        .ok_or_else(|| invalid("missing internal observed stage/flow settings"))?;
    if blocks.next().is_some()
        || value(settings, "Interval")? != "1HOUR"
        || value(settings, "Use DSS")? != "False"
        || value(settings, "Use Fixed Start Time")? != "False"
        || value(settings, "Is Critical Boundary")? != "False"
    {
        return Err(invalid("unsupported internal observed stage/flow settings").into());
    }
    let fields: Vec<_> = location.trim_end().split(',').map(str::trim).collect();
    let [river, reach, station, "", "", "", ""] = fields.as_slice() else {
        return Err(invalid("expected an internal 1D cross-section location").into());
    };
    let mut series = settings
        .lines()
        .skip_while(|line| !line.starts_with(STAGE_FLOW));
    let count: usize = series
        .next()
        .and_then(|line| line.strip_prefix(STAGE_FLOW))
        .ok_or_else(|| invalid("missing observed ordinates"))?
        .trim()
        .parse()?;
    let parse_field = |field: &[u8]| -> R<Option<f32>> {
        let field = std::str::from_utf8(field)?.trim();
        if field.is_empty() {
            return Ok(None);
        }
        let number: f32 = field.parse()?;
        if !number.is_finite() {
            return Err(invalid("nonfinite observed stage or flow value").into());
        }
        Ok(Some(number))
    };
    let mut ordinates = Vec::new();
    for line in series.take_while(|line| !line.contains('=')) {
        let (rows, rest) = line.as_bytes().as_chunks::<16>();
        if !rest.is_empty() {
            return Err(invalid("incomplete internal stage/flow ordinate pair").into());
        }
        for pair in rows {
            ordinates.push([parse_field(&pair[..8])?, parse_field(&pair[8..])?]);
        }
    }
    if count != ordinates.len() || ordinates.iter().any(|row| row[1].is_none()) {
        return Err(invalid("invalid internal stage/flow ordinate count or missing flow").into());
    }
    Ok(ObservedBoundary {
        location: [river, reach, station],
        ordinates,
    })
}

fn solver_node(file: &Hdf5File, location: [&str; 3]) -> R<usize> {
    let nodes = file.dataset(NODE_ATTRIBUTES)?;
    let size = nodes.raw_element_size()?;
    let fields = ["River", "Reach", "Station", "Type"]
        .into_iter()
        .map(|name| {
            let (_, start, length) = compound(&nodes, name)?;
            Ok(start..start + length)
        })
        .collect::<R<Vec<_>>>()?;
    let raw = nodes.read_raw_bytes()?;
    if size == 0 || !raw.len().is_multiple_of(size) {
        return Err(invalid("truncated internal stage/flow solver node table").into());
    }
    let mut matched = None;
    let [river, reach, station] = location;
    let expected = [river, reach, station, "Cross Section"];
    for (index, row) in raw.chunks_exact(size).enumerate() {
        let mut same = true;
        for (range, label) in fields.iter().zip(expected) {
            same &= trim_field(&row[range.clone()])? == label;
        }
        if same && matched.replace(index + 1).is_some() {
            return Err(invalid("ambiguous internal stage/flow solver node").into());
        }
    }
    matched.ok_or_else(|| invalid("missing internal stage/flow solver node").into())
}

fn ordinate(value: Option<f32>) -> R<String> {
    let field = value.map_or_else(|| "3.1E+38".to_owned(), |number| number.to_string());
    let field = match field.strip_prefix("0.") {
        Some(digits) => format!(".{digits}"),
        None => match field.strip_prefix("-0.") {
            Some(digits) => format!("-.{digits}"),
            None => field,
        },
    };
    if field.len() > 8 {
        return Err(invalid("internal stage/flow ordinate exceeds legacy field width").into());
    }
    Ok(field)
}

fn render(node: usize, rows: &[[Option<f32>; 2]]) -> R<String> {
    let last = rows
        .len()
        .checked_sub(1)
        .ok_or_else(|| invalid("empty internal stage/flow window"))?;
    let mut output = format!(
        "{HEADER}\r\n{:>8}\r\n{node:>8}       T       F       F\r\n{:>8}{last:>8}       0\r\n",
        1,
        rows.len()
    );
    for (offset, [stage, flow]) in rows.iter().copied().enumerate() {
        write!(
            output,
            "{offset:>8}{:>8}{:>8}",
            ordinate(stage)?,
            ordinate(flow)?
        )?;
        if (offset + 1).is_multiple_of(3) || offset == last {
            output.push_str("\r\n");
        }
    }
    Ok(output)
}

pub(crate) fn compile(sources: &ProjectSources) -> R<String> {
    if sources.project.file_name().and_then(|name| name.to_str()) != Some("IBStageFlowTest.prj")
        || sources.plan_number != "01"
        || sources.geometry_number != "01"
        || sources
            .unsteady
            .extension()
            .and_then(|extension| extension.to_str())
            != Some("u01")
        || sources.sediment_active
        || !sources.english
    {
        return Err(invalid("unsupported IBStageFlowTest p01 internal stage/flow profile").into());
    }
    let plan = read_ras_text(&sources.plan)?;
    let flow = read_ras_text(&sources.unsteady)?;
    if value(&flow, "Use Restart")? != "0" {
        return Err(invalid("unsupported IBStageFlowTest restart").into());
    }
    let boundary = parse_boundary(&flow)?;
    let (start, end) = parse_dates(&plan)?;
    let duration = (end - start).num_seconds();
    if duration <= 0 || duration % 3600 != 0 {
        return Err(
            invalid("expected a positive hourly aligned internal stage/flow window").into(),
        );
    }
    let count = usize::try_from(duration / 3600 + 1)?;
    let rows = boundary
        .ordinates
        .get(..count)
        .ok_or_else(|| invalid("insufficient observations for the plan window"))?;
    let geometry = Hdf5File::open(&sources.geometry_hdf)?;
    render(solver_node(&geometry, boundary.location)?, rows)
}

pub(crate) fn build(sources: &ProjectSources, destination: &Path) -> R<()> {
    let source_manifest = sources.manifest()?;
    let section = compile(sources)?;
    let (_lock, stage) = stage_publication(destination)?;
    let bundle = stage.path().join("bundle");
    fs::create_dir(&bundle)?;
    fs::write(bundle.join("internal-observed-stage-flow.txt"), section)?;
    if source_manifest != sources.manifest()? {
        return Err(invalid("IBStageFlowTest sources changed during compilation").into());
    }
    fs::write(
        bundle.join("source.json"),
        serde_json::to_vec_pretty(&json!({
            "profile": "ib-stage-flow-test-p01-internal-observed-stage-flow",
            "input_manifest": source_manifest,
        }))?,
    )?;
    fs::rename(bundle, destination)?;
    Ok(())
}
