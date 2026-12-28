//! HEC-RAS plan and event assembly for the standalone 1D flow-split fixture.

use crate::{
    CONDITIONS, Encoder, R, dataset, event_date,
    geometry_source::{compound, trim_field},
    group, invalid, parse_dates, read_series, series_rows,
    source::ProjectSources,
    value,
};
use chrono::NaiveDateTime;
use hdf5_reader::{Dataset, Hdf5File};
use serde_json::Value;
use std::{fs, path::Path};

const NODE_ATTRIBUTES: &str = "/Geometry/GeomPreprocess/Node Info/Node Attributes";

fn filename(path: &Path) -> R<&str> {
    path.file_name()
        .and_then(|item| item.to_str())
        .ok_or_else(|| invalid("invalid HEC-RAS filename").into())
}

pub(crate) fn plan_parameters(enc: &mut Encoder<'_>, plan: &str) -> R<Vec<Value>> {
    let mut attrs = Vec::new();
    for (name, setting) in [
        ("1D Maximum Iterations", "UNET MxIter"),
        ("1D-2D Maximum Number of Time Slices", "UNET MaxCRTS"),
        ("1D-2D Number of Warmup Steps", "UNET MaxInSteps"),
    ] {
        attrs.push(enc.i32s(name, &[value(plan, setting)?.parse()?], false)?);
    }
    for (name, setting) in [
        (
            "1D Maximum Water Surface Error To Abort",
            "UNET DZMax Abort",
        ),
        ("1D Storage Area Elevation Tolerance", "UNET ZSATol"),
        ("1D Theta", "UNET Theta"),
        ("1D Theta Warmup", "UNET Theta Warmup"),
        ("1D Water Surface Elevation Tolerance", "UNET ZTol"),
        ("1D-2D IS Stablity Factor", "UNET SFStab"),
        ("1D-2D LS Stablity Factor", "UNET WFStab"),
        ("1D-2D Minimum Time Step for Slicing(hours)", "UNET DtMin"),
        ("1D-2D Warmup Time Step (hours)", "UNET DtIC"),
        ("1D-2D Gate Flow Submergence Decay Exponent", "UNET SFX"),
        ("1D-2D Weir Flow Submergence Decay Exponent", "UNET WFX"),
    ] {
        attrs.push(enc.f32s(name, &[value(plan, setting)?.parse()?], None)?);
    }
    let flow_tol = value(plan, "UNET QTol")?;
    let flow_tol = if flow_tol.is_empty() {
        // The native 7.0.1 automatic flow tolerance is a negative quiet NaN.
        f32::from_bits(0xffc00000)
    } else {
        flow_tol.parse()?
    };
    attrs.push(enc.f32s("1D Flow Tolerance", &[flow_tol], None)?);
    for (name, number) in [
        ("1D Cores", 8),
        ("1D Maximum Iterations Without Improvement", 0),
        ("HDF Compression", 1),
        ("HDF Fixed Rows", 1),
        ("HDF Spatial Parts", 1),
        ("HDF Use Max Rows", 0),
        ("Reproducibility Mode", 0),
    ] {
        attrs.push(enc.i32s(name, &[number], false)?);
    }
    attrs.push(enc.f32s("Gravity", &[32.17405], None)?);
    attrs.push(enc.f32s("HDF Chunk Size", &[1.0], None)?);
    for (name, text) in [
        ("1D Methodology", "Finite Difference"),
        ("2D Coriolis", "False"),
        ("2D Only", "False"),
        ("Friction Slope Average Method (BR)", "Average Conveyance"),
        (
            "Friction Slope Average Method (XS)",
            "Average Friction Slope",
        ),
        ("HDF Flush Buffer", "False"),
        ("HDF Write Time Slices", "False"),
        ("HDF Write Warmup", "False"),
        ("Pardiso Solver", "False"),
    ] {
        attrs.push(enc.string(name, &[text], false)?);
    }
    Ok(attrs)
}

pub(crate) fn node_index(nodes: &Dataset, location: [&str; 3]) -> R<i32> {
    let fields = ["River", "Reach", "Station", "Type"]
        .map(|name| compound(nodes, name))
        .into_iter()
        .collect::<R<Vec<_>>>()?;
    let size = nodes.raw_element_size()?;
    let raw = nodes.read_raw_bytes()?;
    let expected = [location[0], location[1], location[2], "Cross Section"];
    if size == 0 || !raw.len().is_multiple_of(size) {
        return Err(invalid("invalid 1D node record width").into());
    }
    let mut found = None;
    for (index, row) in raw.chunks_exact(size).enumerate() {
        let parts = fields
            .iter()
            .map(|&(_, offset, width)| trim_field(&row[offset..offset + width]))
            .collect::<R<Vec<_>>>()?;
        if parts == expected && found.replace(i32::try_from(index + 1)?).is_some() {
            return Err(invalid("1D boundary matches multiple cross sections").into());
        }
    }
    found.ok_or_else(|| invalid("1D boundary cross section was not found").into())
}

fn append_boundaries(
    enc: &mut Encoder<'_>,
    schema: &mut Value,
    nodes: &Dataset,
    flow: &str,
    start: NaiveDateTime,
    end: NaiveDateTime,
) -> R<()> {
    append_boundaries_with_counts(enc, schema, nodes, flow, start, end, (1, 2))
}

pub(crate) fn append_boundaries_with_counts(
    enc: &mut Encoder<'_>,
    schema: &mut Value,
    nodes: &Dataset,
    flow: &str,
    start: NaiveDateTime,
    end: NaiveDateTime,
    expected_counts: (usize, usize),
) -> R<()> {
    if value(flow, "Use Restart")? != "0" {
        return Err(
            invalid("the standalone 1D profile requires computed initial conditions").into(),
        );
    }
    let mut boundaries = Vec::new();
    let mut counts = (0, 0);
    for block in flow.split("\nBoundary Location=").skip(1) {
        let (location, settings) = block
            .split_once('\n')
            .ok_or_else(|| invalid("1D boundary has no settings"))?;
        let fields: Vec<_> = location
            .split(',')
            .map(|field| field.trim_matches([' ', '\r', '\0']))
            .collect();
        let [river, reach, station, tail @ ..] = fields.as_slice() else {
            return Err(invalid("incomplete 1D boundary location").into());
        };
        if [river, reach, station].iter().any(|value| value.is_empty())
            || tail.iter().any(|value| !value.is_empty())
        {
            return Err(invalid("expected a river, reach and cross-section boundary").into());
        }
        let mut attrs = vec![
            enc.string("River", &[*river], false)?,
            enc.string("Reach", &[*reach], false)?,
            enc.string("RS", &[*station], false)?,
            enc.i32s(
                "Node Index",
                &[node_index(nodes, [river, reach, station])?],
                false,
            )?,
        ];
        let (group, values, shape) = if settings
            .lines()
            .any(|line| line.starts_with("Flow Hydrograph="))
        {
            if value(settings, "Use DSS")? != "False"
                || value(settings, "Use Fixed Start Time")? != "False"
                || value(settings, "Is Critical Boundary")? != "False"
                || value(settings, "Interval")? != "1HOUR"
            {
                return Err(invalid("expected an inline hourly 1D flow hydrograph").into());
            }
            let input = read_series(settings, "Flow Hydrograph")?;
            let rows = series_rows(&input, 60, (end - start).num_seconds())?;
            if rows.len() != 2 * input.len() || input.iter().any(|flow| !flow.is_finite()) {
                return Err(invalid("1D flow ordinates must cover the full event").into());
            }
            for (key, text) in [
                ("Data Type", "INST-VAL"),
                ("Interval", "Days"),
                ("Start Date", &event_date(start)),
                ("End Date", &event_date(end)),
            ] {
                attrs.push(enc.string(key, &[text], false)?);
            }
            counts.0 += 1;
            ("Flow Hydrographs", rows, vec![input.len(), 2])
        } else {
            let slope: f32 = value(settings, "Friction Slope")?.parse()?;
            if !slope.is_finite() || slope <= 0.0 {
                return Err(invalid("invalid 1D normal-depth friction slope").into());
            }
            counts.1 += 1;
            ("Normal Depths", vec![slope], vec![1])
        };
        let path = format!("{CONDITIONS}/{group}/River: {river}  Reach: {reach}  RS: {station}");
        boundaries.push(dataset(enc.f32s(&path, &values, Some(shape))?, attrs));
    }
    if counts != expected_counts {
        return Err(invalid("unexpected number of 1D inflows or normal-depth outlets").into());
    }
    schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing geometry datasets"))?
        .extend(boundaries);
    Ok(())
}

#[derive(Clone, Copy)]
pub(crate) enum JunctionRelease {
    V701,
    V702,
    V702P03,
}

impl JunctionRelease {
    pub(crate) fn profile(self) -> &'static str {
        match self {
            Self::V701 => "junction-hydraulics-7.0.1-1d",
            Self::V702 => "junction-hydraulics-7.0.2-1d",
            Self::V702P03 => "junction-hydraulics-7.0.2-1d-p03",
        }
    }

    pub(crate) fn banner(self) -> &'static str {
        match self {
            Self::V701 => "HEC-RAS 7.0.1 June 2026",
            Self::V702 | Self::V702P03 => "HEC-RAS 7.0.2 October 2026",
        }
    }
}

pub(crate) fn require_geometry(
    schema: &Value,
    directory: &Path,
    sources: &ProjectSources,
) -> R<JunctionRelease> {
    let digest = crate::geometry_source::schema_fingerprint(schema, directory)?;
    match (sources.plan_number.as_str(), digest.as_str()) {
        // The first conversion and the subsequent 7.0.1 refresh differ in the Cell Info tail.
        (
            "04",
            "48b64898ed531ef40e9cc11e78cc7b8deaf37da304680a509a018d87cf857302"
            | "bfacdfcd8e25007c16b4b007629f637399af72de4437b7d975d46b37fe862e6e",
        ) => Ok(JunctionRelease::V701),
        ("04", "f30172325bbcf1326f5951fbdfdfd3d7c7e398e2aa0c84d6003d88cd861b5a36") => {
            Ok(JunctionRelease::V702)
        }
        ("03", "ad3afd89e769d0fd362121605c1d0dfa8644067623212a5a1217c388162d6b05") => {
            Ok(JunctionRelease::V702P03)
        }
        _ => Err(invalid(&format!(
            "JunctionHydraulics p{} requires a qualified refreshed g{}.hdf geometry payload",
            sources.plan_number, sources.geometry_number,
        ))
        .into()),
    }
}

pub(crate) fn append_plan(
    enc: &mut Encoder<'_>,
    schema: &mut Value,
    sources: &ProjectSources,
) -> R<()> {
    append_plan_with_output_interval(enc, schema, sources, "Output Interval")
}

pub(crate) fn append_plan_with_output_interval(
    enc: &mut Encoder<'_>,
    schema: &mut Value,
    sources: &ProjectSources,
    output_interval: &str,
) -> R<()> {
    let project = fs::read_to_string(&sources.project)?;
    append_plan_text(enc, schema, sources, output_interval, &project)
}

pub(crate) fn append_plan_text(
    enc: &mut Encoder<'_>,
    schema: &mut Value,
    sources: &ProjectSources,
    output_interval: &str,
    project: &str,
) -> R<()> {
    let plan = fs::read_to_string(&sources.plan)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let flow = fs::read_to_string(&sources.unsteady)?;
    let (start, end) = parse_dates(&plan)?;
    let start_label = start.format("%d%b%Y %H:%M:%S").to_string();
    let end_label = end.format("%d%b%Y %H:%M:%S").to_string();
    let window = format!("{start_label} to {end_label}");
    let title = value(&plan, "Plan Title")?;
    let info = [
        ("Project Title", value(project, "Proj Title")?),
        (
            "Project Filename",
            sources
                .project
                .to_str()
                .ok_or_else(|| invalid("invalid project path"))?,
        ),
        ("Plan Filename", filename(&sources.plan)?),
        ("Plan Name", title),
        ("Plan Title", title),
        ("Plan ShortID", value(&plan, "Short Identifier")?),
        ("Geometry Filename", filename(&sources.geometry)?),
        ("Geometry Title", value(&geometry, "Geom Title")?),
        ("Flow Filename", filename(&sources.unsteady)?),
        ("Flow Title", value(&flow, "Flow Title")?),
        (
            "Computation Time Step Base",
            value(&plan, "Computation Interval")?,
        ),
        ("Base Output Interval", value(&plan, output_interval)?),
        ("Simulation Start Time", &start_label),
        ("Simulation End Time", &end_label),
        ("Time Window", &window),
    ]
    .into_iter()
    .map(|(key, text)| enc.string(key, &[text], false))
    .collect::<R<Vec<_>>>()?;
    let event = vec![
        enc.string("Completed Successfully", &["True"], false)?,
        enc.string("Date Processed", &["1/1/2000 12:00:00 AM"], false)?,
    ];
    let startup = enc.string("Startup Mode", &["Computed"], false)?;
    let parameters = plan_parameters(enc, &plan)?;
    schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing geometry groups"))?
        .extend([
            group("/Plan Data", vec![]),
            group("/Plan Data/Plan Information", info),
            group("/Plan Data/Plan Parameters", parameters),
            group("/Event Conditions", event),
            group("/Event Conditions/Unsteady", vec![]),
            group(
                "/Event Conditions/Unsteady/Initial Conditions",
                vec![startup],
            ),
            group(CONDITIONS, vec![]),
        ]);
    Ok(())
}

pub(crate) fn append(enc: &mut Encoder<'_>, schema: &mut Value, sources: &ProjectSources) -> R<()> {
    let plan = fs::read_to_string(&sources.plan)?;
    let flow = fs::read_to_string(&sources.unsteady)?;
    let (start, end) = parse_dates(&plan)?;
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let nodes = file.dataset(NODE_ATTRIBUTES).map_err(|_| {
        invalid("JunctionHydraulics requires refreshed geometry with solver node tables")
    })?;
    append_plan(enc, schema, sources)?;
    schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing geometry groups"))?
        .extend([
            group(&format!("{CONDITIONS}/Flow Hydrographs"), vec![]),
            group(&format!("{CONDITIONS}/Normal Depths"), vec![]),
        ]);
    append_boundaries(enc, schema, &nodes, &flow, start, end)
}

pub(crate) fn require_profile(sources: &ProjectSources, manifest: &Value) -> R<()> {
    let (plan_hash, geometry_hash) = match (
        sources.plan_number.as_str(),
        sources.geometry_number.as_str(),
    ) {
        ("04", "03") => (
            "1a11880b07a7749588e2a769ca173e00d8d1c130d4ef93dbf254d251fe51b468",
            "10083e37415a7509e9c05b427fd32331bf9b7acd2fd648485d3442f700c93345",
        ),
        ("03", "04") => (
            "716c43e1d2d29dd17b2ab5268f9ff1175c92b963a04901617a63e6844ca0c6cc",
            "3c28d332d05bdd74900b67be9a56e383003e7ac4ee1301ffa1d15a5c342c052c",
        ),
        _ => return Err(invalid("unsupported JunctionHydraulics plan and geometry pair").into()),
    };
    if !sources.english
        || sources.sediment_active
        || sources.projection.is_some()
        || sources.gridded_dss.is_some()
        || filename(&sources.project)? != "JunctionHydraulics.prj"
    {
        return Err(invalid("unsupported JunctionHydraulics source settings").into());
    }
    for (role, hash) in [
        (
            "project",
            "d9ffa55b05aa43617b5ab989fa603728c9e55ffcd8ba94cb6c3e728d8a5ddb51",
        ),
        ("plan", plan_hash),
        ("geometry", geometry_hash),
        (
            "unsteady",
            "dea33080116de125275f474555cf0e636f3fc05bcf04616c8a87181de5a7b2ac",
        ),
        (
            "mapper",
            "9b8dcf0ec03b89c00963434edbe7f26e4ac1d21118b013f326caefff66a66a35",
        ),
    ] {
        if manifest["inputs"][role]["sha256"] != hash {
            return Err(invalid(&format!(
                "unqualified JunctionHydraulics p{} {role} revision",
                sources.plan_number,
            ))
            .into());
        }
    }
    Ok(())
}
