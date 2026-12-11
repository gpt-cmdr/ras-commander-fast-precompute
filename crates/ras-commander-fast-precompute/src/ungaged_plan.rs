//! HEC-RAS 7.0.2 event and lateral-flow inputs for stock Ungaged_area p03.
use crate::{
    CONDITIONS, Encoder, R, dataset, event_date, geometry_source, group, invalid,
    junction_boundary, junction_hdf,
    mixed_flow_execution::Reach,
    parse_dates, read_series, series_rows,
    source::{ProjectSources, assessment},
    stock_1d::{BANNER, decimal},
    stock_1d_execution::{columns, numeric},
    value,
};
use chrono::NaiveDateTime;
use serde_json::Value;
use std::{
    fmt::Write,
    fs,
    path::{Path, PathBuf},
};

pub(crate) const PROFILE: &str = "ungaged-area-7.0.2-1d";
const AUTOMATIC_WARMUP: &str = "3.402823E+38";

#[cfg(feature = "dss")]
#[path = "ungaged_observed.rs"]
mod observed;

const OBSERVED_DSS_SHA256: &str =
    "8a781edb3ca1a3cf8234aba38627c7c00d7e50c3a9864f4b9f0b4011fc5d318c";

fn dss_source(sources: &ProjectSources) -> R<(PathBuf, Value)> {
    let root = sources
        .project
        .parent()
        .ok_or_else(|| invalid("missing Ungaged_area project directory"))?
        .canonicalize()?;
    let path = sources.project.with_extension("dss").canonicalize()?;
    if !path.starts_with(&root)
        || path.file_name() != Some(std::ffi::OsStr::new("Ungaged_area.dss"))
    {
        return Err(
            invalid("Ungaged_area observed DSS source is outside the project directory").into(),
        );
    }
    let identity = assessment(&path)?;
    if identity["sha256"] != OBSERVED_DSS_SHA256 {
        return Err(invalid("unqualified Ungaged_area p02 observed DSS revision").into());
    }
    Ok((path, identity))
}

pub(crate) fn dss_input(sources: &ProjectSources) -> R<Option<Value>> {
    if sources.plan_number != "02" {
        return Ok(None);
    }
    if !cfg!(feature = "dss") {
        return Err(invalid("Ungaged_area p02 requires the Rust DSS6 feature").into());
    }
    Ok(Some(dss_source(sources)?.1))
}

pub(crate) fn require_profile(sources: &ProjectSources, manifest: &Value) -> R<()> {
    if !sources.english
        || sources.sediment_active
        || sources.projection.is_some()
        || sources.gridded_dss.is_some()
        || sources.geometry_number != "02"
        || sources.project.file_name().and_then(|name| name.to_str()) != Some("Ungaged_area.prj")
    {
        return Err(invalid("unsupported Ungaged_area source settings").into());
    }
    let (plan, flow) = match sources.plan_number.as_str() {
        "02" => (
            "7fb1443b0b4a375b12c5f73930eda0d5c64052b2dec74516790213e5f1546e1c",
            "4d39e621f47b76f0f9b46c1a43146026af9f1c1094f32a58d4dd5bfd1273b129",
        ),
        "03" => (
            "91a7ddbf6bd5b52913b78ec886475131368a5e364f78cc8e5c4bab131a53683f",
            "6c0661981b18d5bd412877ea1b98ff72a09e8cecbd0fc46312fc0c7bfba0af7f",
        ),
        _ => return Err(invalid("unsupported Ungaged_area plan").into()),
    };
    for (role, hash) in [
        (
            "project",
            "ea8294799fb337ead0e0b6bc462e64884b00b9c2cbb2b04c5d6529a81a20d36b",
        ),
        ("plan", plan),
        (
            "geometry",
            "17dde9f29e7e8c45ed2248699508d667968918830839f8ede01fcd835e8e4fd0",
        ),
        ("unsteady", flow),
    ] {
        if !crate::project_revision::role_matches(sources, manifest, role, hash) {
            return Err(invalid(&format!(
                "unqualified Ungaged_area p{} {role} revision",
                sources.plan_number
            ))
            .into());
        }
    }
    if sources.plan_number == "02"
        && manifest["inputs"]["observed_dss"]["sha256"] != OBSERVED_DSS_SHA256
    {
        return Err(invalid("missing qualified Ungaged_area observed DSS provenance").into());
    }
    Ok(())
}

pub(crate) fn require_geometry(
    schema: &Value,
    directory: &Path,
    sources: &ProjectSources,
) -> R<()> {
    let expected = match sources.plan_number.as_str() {
        "02" => "224eff23f0e3f9f5547992cc9b1c263e24296f6a600df2257c4d1ade19a9ad58",
        "03" => "7578a2f13450fce1ccf71f2e337da5cc949f2f8fe46d80db7eb5d10763c61d47",
        _ => return Err(invalid("unsupported Ungaged_area geometry cache profile").into()),
    };
    if geometry_source::schema_fingerprint_with_fill_values(schema, directory)? != expected {
        return Err(
            invalid("Ungaged_area requires its qualified HEC-RAS 7.0.2 geometry cache").into(),
        );
    }
    Ok(())
}

struct Lateral {
    first: usize,
    last: Option<usize>,
    values: Vec<f32>,
}

impl Lateral {
    fn read(location: &str, block: &str, count: usize, reach: &Reach<'_>) -> R<Self> {
        let fields = location.split(',').map(str::trim).collect::<Vec<_>>();
        let &[river, name, first, last, "", ""] = fields.as_slice() else {
            return Err(invalid("invalid Ungaged_area lateral-flow location").into());
        };
        let first = reach.node(&format!("{river},{name},{first}"))?;
        let last = if last.is_empty() {
            None
        } else {
            Some(reach.node(&format!("{river},{name},{last}"))?)
        };
        if first >= reach.sections.len() || last.is_some_and(|last| last <= first) {
            return Err(invalid("invalid Ungaged_area lateral-flow extent").into());
        }
        let kind = if last.is_some() {
            "Uniform Lateral Inflow Hydrograph"
        } else {
            "Lateral Inflow Hydrograph"
        };
        Ok(Self {
            first,
            last,
            values: hourly(block, kind, count)?,
        })
    }

    fn write(&self, out: &mut String, reach: &Reach<'_>) -> R<()> {
        let (last_node, label_end, uniform, kind) = if let Some(last) = self.last {
            (last, last, "T", "Uniform Lateral Inflow Time Series")
        } else {
            (0, self.first + 1, "F", "Lateral Inflow Time Series")
        };
        columns(
            out,
            &[
                &self.first.to_string(),
                &last_node.to_string(),
                uniform,
                "F",
                "",
                "",
                "F",
            ],
        )?;
        writeln!(
            out,
            "{kind} - {} to {}",
            reach.label(self.first),
            reach.sections[label_end - 1].station
        )?;
        write_series(out, &self.values)?;
        out.push_str(" 3.4E+38\n");
        Ok(())
    }
}

struct Event<'a> {
    start: NaiveDateTime,
    end: NaiveDateTime,
    initial_flows: Vec<(usize, &'a str)>,
    inflow: Vec<f32>,
    slope: &'a str,
    laterals: Option<[Lateral; 2]>,
}

fn hourly(block: &str, key: &str, count: usize) -> R<Vec<f32>> {
    for (setting, expected) in [
        ("Interval", "1HOUR"),
        ("Use DSS", "False"),
        ("Use Fixed Start Time", "False"),
        ("Is Critical Boundary", "False"),
    ] {
        if value(block, setting)? != expected {
            return Err(invalid(&format!("unsupported Ungaged_area {setting} setting")).into());
        }
    }
    let mut series = read_series(block, key)?;
    if series.len() < count
        || series
            .iter()
            .any(|value| !value.is_finite() || *value < 0.0)
    {
        return Err(invalid("invalid Ungaged_area hourly ordinates").into());
    }
    series.truncate(count);
    Ok(series)
}

impl<'a> Event<'a> {
    fn read(plan: &str, flow: &'a str, reach: &Reach<'_>) -> R<Self> {
        let (start, end) = parse_dates(plan)?;
        let seconds = (end - start).num_seconds();
        if value(flow, "Use Restart")? != "0" || seconds < 0 || seconds % 3600 != 0 {
            return Err(invalid("expected computed hourly Ungaged_area event").into());
        }
        let count = usize::try_from(seconds / 3600)? + 1;
        let mut initial_flows = Vec::new();
        for line in flow
            .lines()
            .filter_map(|line| line.strip_prefix("Initial Flow Loc="))
        {
            let (location, discharge) = line
                .rsplit_once(',')
                .ok_or_else(|| invalid("missing Ungaged_area initial discharge"))?;
            let discharge = discharge.trim();
            let value: f32 = discharge.parse()?;
            if !value.is_finite() || value < 0.0 {
                return Err(invalid("invalid Ungaged_area initial discharge").into());
            }
            initial_flows.push((reach.node(location)?, discharge));
        }
        let blocks = flow
            .split("\nBoundary Location=")
            .skip(1)
            .map(|block| {
                block
                    .split_once('\n')
                    .ok_or_else(|| invalid("missing Ungaged_area boundary settings"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let &[
            (up, inflow),
            (uniform, uniform_settings),
            (point, point_settings),
            (down, normal),
        ] = blocks.as_slice()
        else {
            return Err(invalid("expected Ungaged_area upstream, two laterals, and outlet").into());
        };
        if reach.node(up)? != 1 || reach.node(down)? != reach.sections.len() {
            return Err(invalid("unexpected Ungaged_area external boundary locations").into());
        }
        let slope = value(normal, "Friction Slope")?;
        let parsed: f32 = slope.parse()?;
        if !parsed.is_finite() || parsed <= 0.0 {
            return Err(invalid("invalid Ungaged_area normal-depth slope").into());
        }
        let gaged = plan
            .lines()
            .any(|line| line.starts_with("Ungaged Area Gage Location="));
        let laterals = if gaged {
            if !cfg!(feature = "dss") || initial_flows.len() != 2 {
                return Err(invalid(
                    "Ungaged-area controls require the qualified Rust DSS6 profile",
                )
                .into());
            }
            None
        } else {
            let uniform = Lateral::read(uniform, uniform_settings, count, reach)?;
            let point = Lateral::read(point, point_settings, count, reach)?;
            if uniform.last.is_none()
                || point.last.is_some()
                || initial_flows
                    .iter()
                    .map(|(node, _)| *node)
                    .ne([1, point.first])
            {
                return Err(
                    invalid("unexpected Ungaged_area lateral or initial flow order").into(),
                );
            }
            Some([uniform, point])
        };
        Ok(Self {
            start,
            end,
            initial_flows,
            inflow: hourly(inflow, "Flow Hydrograph", count)?,
            slope,
            laterals,
        })
    }
}

pub(crate) fn append(enc: &mut Encoder<'_>, schema: &mut Value, sources: &ProjectSources) -> R<()> {
    let plan = fs::read_to_string(&sources.plan)?;
    let flow = fs::read_to_string(&sources.unsteady)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let reach = Reach::read(&geometry)?;
    let event = Event::read(&plan, &flow, &reach)?;
    junction_hdf::append_plan(enc, schema, sources)?;
    let groups = schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing schema groups"))?;
    let mut replacements = vec![(
        "/Plan Data/Plan Information",
        "Base Output Interval",
        enc.string(
            "Base Output Interval",
            &[value(&plan, "Mapping Interval")?],
            false,
        )?,
    )];
    if value(&plan, "UNET DtIC")? == AUTOMATIC_WARMUP {
        replacements.push((
            "/Plan Data/Plan Parameters",
            "1D-2D Warmup Time Step (hours)",
            enc.f32s(
                "1D-2D Warmup Time Step (hours)",
                &[f32::from_bits(0xffc00000)],
                None,
            )?,
        ));
    }
    if sources.plan_number == "02" {
        let group = "/Plan Data/Plan Parameters";
        let iteration_key = "1D Maximum Iterations Without Improvement";
        let iterations = value(&plan, "UNET Max Iter WO Improvement")?.parse()?;
        let coriolis = match value(&plan, "UNET D2 Coriolis")? {
            "-1" => "True",
            "0" => "False",
            _ => return Err(invalid("invalid Ungaged_area Coriolis flag").into()),
        };
        replacements.extend([
            (
                group,
                iteration_key,
                enc.i32s(iteration_key, &[iterations], false)?,
            ),
            (
                group,
                "2D Coriolis",
                enc.string("2D Coriolis", &[coriolis], false)?,
            ),
        ]);
    }
    for (group, attribute, replacement) in replacements {
        let old = groups
            .iter_mut()
            .find(|item| item["name"] == group)
            .and_then(|item| item["attrs"].as_array_mut())
            .and_then(|attrs| attrs.iter_mut().find(|attr| attr["name"] == attribute))
            .ok_or_else(|| invalid("missing Ungaged_area plan attribute"))?;
        *old = replacement;
    }
    for category in ["Flow Hydrographs", "Normal Depths"] {
        groups.push(group(&format!("{CONDITIONS}/{category}"), vec![]));
    }
    let datasets = schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing schema datasets"))?;
    let rows = series_rows(&event.inflow, 60, (event.end - event.start).num_seconds())?;
    for (category, node, values, shape) in [
        ("Flow Hydrographs", 1, rows, vec![event.inflow.len(), 2]),
        (
            "Normal Depths",
            reach.sections.len(),
            vec![event.slope.parse()?],
            vec![1],
        ),
    ] {
        let mut attrs = vec![
            enc.i32s("Node Index", &[i32::try_from(node)?], false)?,
            enc.string("River", &[reach.river], false)?,
            enc.string("Reach", &[reach.name], false)?,
            enc.string("RS", &[reach.sections[node - 1].station], false)?,
        ];
        if node == 1 {
            attrs.extend([
                enc.string("Data Type", &["INST-VAL"], false)?,
                enc.string("Interval", &["Days"], false)?,
                enc.string("Start Date", &[&event_date(event.start)], false)?,
                enc.string("End Date", &[&event_date(event.end)], false)?,
            ]);
        }
        let path = format!("{CONDITIONS}/{category}/{}", reach.label(node));
        datasets.push(dataset(enc.f32s(&path, &values, Some(shape))?, attrs));
    }
    #[cfg(feature = "dss")]
    if event.laterals.is_none() {
        observed::Observed::read(sources, &reach, &plan, &flow, event.start, event.end)?
            .append(enc, schema, &reach)?;
    }
    Ok(())
}

fn write_series(out: &mut String, values: &[f32]) -> R<()> {
    columns(out, &[&values.len().to_string()])?;
    for (row, chunk) in values.chunks(5).enumerate() {
        let fields = chunk
            .iter()
            .enumerate()
            .flat_map(|(index, value)| [(row * 5 + index).to_string(), decimal(*value)])
            .collect::<Vec<_>>();
        columns(out, &fields.iter().map(String::as_str).collect::<Vec<_>>())?;
    }
    Ok(())
}

pub(crate) fn boundary(sources: &ProjectSources) -> R<Vec<u8>> {
    let project = fs::read_to_string(&sources.project)?;
    let plan = fs::read_to_string(&sources.plan)?;
    let flow = fs::read_to_string(&sources.unsteady)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let reach = Reach::read(&geometry)?;
    let event = Event::read(&plan, &flow, &reach)?;
    let short = value(&plan, "Short Identifier")?;
    if !short.is_ascii()
        || short.len() > 64
        || value(&plan, "DSS File")? != "dss"
        || value(&plan, "UNET Froude Reduction")? != "False"
    {
        return Err(invalid("unsupported Ungaged_area p03 job settings").into());
    }
    #[cfg(feature = "dss")]
    let observations = event
        .laterals
        .is_none()
        .then(|| observed::Observed::read(sources, &reach, &plan, &flow, event.start, event.end))
        .transpose()?;
    let solver_node = |index| -> R<usize> {
        #[cfg(feature = "dss")]
        if let Some(observations) = &observations {
            return observations.solver_node(index);
        }
        Ok(index)
    };
    let count = event.initial_flows.len();
    let counts = format!("       1{count:>8}       0       0\n       0       0\n       F\n");
    let mut out = format!(
        "{BANNER}\n{counts}       1\nInitial Conditions Flow Information\n{count:>8}        Initial Profile\n"
    );
    let initial = event
        .initial_flows
        .iter()
        .map(|(node, flow)| Ok([numeric(flow).to_owned(), solver_node(*node)?.to_string()]))
        .collect::<R<Vec<_>>>()?;
    columns(
        &mut out,
        &initial
            .iter()
            .flatten()
            .map(String::as_str)
            .collect::<Vec<_>>(),
    )?;
    out.push_str(
        "Flow and Seasonal Roughness Flag (plan)\n       F       F\n       2       0       0\n",
    );
    columns(&mut out, &["3", "0", numeric(event.slope)])?;
    writeln!(
        out,
        "{counts}Project Title, Plan Title and Plan ShortID\n{}\n{}\n{short:<64}",
        value(&project, "Proj Title")?,
        value(&plan, "Plan Title")?
    )?;
    junction_boundary::job_control_with_warmup(
        &mut out,
        &plan,
        "Ungaged_area.dss",
        if event.laterals.is_some() {
            AUTOMATIC_WARMUP
        } else {
            "0.25"
        },
    )?;
    writeln!(
        out,
        "Computational Time Window\n  Start Date/Time       = {}\n  End Date/Time         = {}",
        event_date(event.start),
        event_date(event.end)
    )?;
    out.push_str(concat!(
        "Initial Conditions (use restart file?)\n       F\n",
        "Log File Information\n       T-3.4E+38 3.4E+38\n",
        "Computation Level Output\n",
        "       F-3.4E+38 3.4E+38       F       F       F       F       F       F       F       F       F",
    ));
    columns(&mut out, &[value(&plan, "Mapping Interval")?])?;
    out.push_str("Mixed Flow - Acceleration term reduction based on Froude number\n");
    columns(
        &mut out,
        &[
            "F",
            value(&plan, "UNET Froude Power")?,
            numeric(value(&plan, "UNET Froude Limit")?),
            "1",
        ],
    )?;
    out.push_str(concat!(
        "Number of Gate Groups and Internal Boundaries with Gates\n       0       0       0       0\n",
        "Breach Data\n       0\nHydrograph Data\n       1\n",
        "       F       F       T       F       F               F\n",
    ));
    writeln!(out, "Upstream Flow Hydrograph - {}", reach.label(1))?;
    write_series(&mut out, &event.inflow)?;
    out.push_str(" 3.4E+38\n       F       F       F       T       F\nDownstream Normal Depth\n");
    columns(&mut out, &[numeric(event.slope)])?;
    out.push_str("Internal Observed Stage/Flow Boundaries\n");
    if event.laterals.is_some() {
        columns(&mut out, &["0"])?;
    }
    #[cfg(feature = "dss")]
    if let Some(observations) = &observations {
        observations.boundary_records(&mut out)?;
    }
    out.push_str(concat!(
        "Ground Water Interflows\n       0\nOld River Diversions\n       F\n",
        "Lateral Inflows, Ungaged Lateral Inflows, Outlet TS, and Observed DSS\n",
    ));
    if let Some(laterals) = &event.laterals {
        columns(&mut out, &[&laterals.len().to_string(), "0", "0", "0"])?;
        for lateral in laterals {
            lateral.write(&mut out, &reach)?;
        }
    } else {
        columns(&mut out, &["0", "2", "0", "0"])?;
    }
    out.push_str("Stage and Flow Boundary and Ungaged Areas\n");
    if event.laterals.is_some() {
        columns(&mut out, &["0", "0"])?;
    }
    #[cfg(feature = "dss")]
    if let Some(observations) = &observations {
        observations.ungaged_records(&mut out, &plan)?;
    }
    out.push_str("Time Slicing Parameters\n       F\nHYDROGRAPH LOCATIONS\n");
    let mut requests = plan
        .lines()
        .filter_map(|line| line.strip_prefix("Stage Flow Hydrograph="))
        .map(|location| reach.node(location))
        .collect::<R<Vec<_>>>()?;
    requests.extend([1, reach.sections.len()]);
    let mut requests = requests
        .into_iter()
        .map(solver_node)
        .collect::<R<Vec<_>>>()?;
    requests.sort_unstable();
    requests.dedup();
    writeln!(out, " {} ", requests.len())?;
    for row in requests.chunks(10) {
        let fields = row.iter().map(ToString::to_string).collect::<Vec<_>>();
        columns(
            &mut out,
            &fields.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    out.push_str("Rules (number of rule sets, number of lookbacks, number of tables)\n       0       0       0\nExtra Commands\n       0\n");
    Ok(out.replace('\n', "\r\n").into_bytes())
}
