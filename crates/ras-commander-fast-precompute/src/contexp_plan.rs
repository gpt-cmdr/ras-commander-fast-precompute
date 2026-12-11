//! HEC-RAS 7.0.2 events for the stock ContExp contraction and minor-loss plans.
use crate::{
    CONDITIONS, Encoder, R, dataset, event_date, geometry_source, group, invalid,
    junction_boundary, junction_hdf, parse_dates, read_series, series_rows,
    source::ProjectSources,
    stock_1d::{BANNER, coordinates, decimal},
    stock_1d_execution::{Section, columns, fixed_fields},
    value,
};
use chrono::NaiveDateTime;
use hdf5_reader::Hdf5File;
use serde_json::Value;
use std::{fmt::Write, fs, path::Path};

pub(crate) const PROFILE: &str = "contexp-minor-loss-7.0.2-1d";

struct SourceRevision {
    plan: &'static str,
    geometry: &'static str,
    cache: &'static str,
}

fn revision(sources: &ProjectSources) -> R<SourceRevision> {
    let (plan, geometry, cache) = match (
        sources.plan_number.as_str(),
        sources.geometry_number.as_str(),
    ) {
        ("01", "01") => (
            "b364d741980d42a6bc11d62b044e2b556cd475b745bf86e95646a8ed4b1c30f9",
            "acf7a311066b35c849e2315bf3aad749cc4368bbad01ef023ac74d7fba9e8bcd",
            "0ade4f91034e3171b9d848c1e15c4cdef33e05b7d142db0eddee856df9ae54e2",
        ),
        ("03", "02") => (
            "5f742e564b390455fec7113ed69d1908903b2f4254bd47589b49cfd82e4b9bc2",
            "ad0dbec481006da65bf2bb2d3c7263f01c3385ce9c93ca0aed4bdd65e4f81bad",
            "b15c136cadd6508c3d46d4d21afcac50328e175e70c9b161f287d85f373660a2",
        ),
        ("04", "03") => (
            "f240b142d746b80128cbf9045f3b2b6b4212846441a868f3882654d6e20d361c",
            "f5d5593fca3ce7df83185ed9a361b7e392e9bbaa3da1ba8938b92a736d555b8a",
            "e3e9a730a50fbaae3742cdae6623b110077b54e2ef7eb1bde9794f9d77cca20b",
        ),
        _ => return Err(invalid("unsupported ContExp plan and geometry pair").into()),
    };
    Ok(SourceRevision {
        plan,
        geometry,
        cache,
    })
}

pub(crate) fn require_profile(sources: &ProjectSources, manifest: &Value) -> R<()> {
    if !sources.english
        || sources.sediment_active
        || sources.projection.is_some()
        || sources.gridded_dss.is_some()
        || sources.project.file_name().and_then(|name| name.to_str()) != Some("ContExp.prj")
    {
        return Err(invalid("unsupported ContExp source settings").into());
    }
    let revision = revision(sources)?;
    for (role, hash) in [
        (
            "project",
            "c4d2d9df9dffb76a80d0e4009b5f07122ce7907621a1a9891cd8eb52a780d0f0",
        ),
        ("plan", revision.plan),
        ("geometry", revision.geometry),
        (
            "unsteady",
            "165cfcaaee4a6318a8e3fcee3913ded540267183ddcd0b05ee2d9d4e04858067",
        ),
    ] {
        if !crate::project_revision::role_matches(sources, manifest, role, hash) {
            return Err(invalid(&format!(
                "unqualified ContExp p{} {role} revision",
                sources.plan_number
            ))
            .into());
        }
    }
    Ok(())
}

pub(crate) fn require_geometry(
    schema: &Value,
    directory: &Path,
    sources: &ProjectSources,
) -> R<()> {
    let row = crate::provenance_pin::contexp_row(&sources.plan_number, &sources.geometry_number);
    if geometry_source::schema_fingerprint_with_fill_values(schema, directory)?
        != revision(sources)?.cache
        && !match row {
            Some(row) => crate::provenance_pin::admits(row, schema, directory)?,
            None => false,
        }
    {
        return Err(invalid("ContExp requires its qualified HEC-RAS 7.0.2 geometry cache").into());
    }
    Ok(())
}

pub(crate) fn fields<const N: usize>(text: &str) -> R<[&str; N]> {
    text.split(',')
        .map(str::trim)
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| invalid("unexpected ContExp record fields").into())
}

pub(crate) struct Reach<'a> {
    pub(crate) river: &'a str,
    pub(crate) name: &'a str,
    pub(crate) nodes: Vec<Section<'a>>,
    pub(crate) dam: usize,
}

impl<'a> Reach<'a> {
    pub(crate) fn read(geometry: &'a str) -> R<Self> {
        let [river, name] = fields(value(geometry, "River Reach")?)?;
        let mut nodes = Vec::new();
        let mut dam = None;
        for record in geometry.split("\nType RM Length L Ch R =").skip(1) {
            let (header, body) = record
                .split_once('\n')
                .ok_or_else(|| invalid("missing ContExp node body"))?;
            let [kind, station, left, channel, right] = fields(header)?;
            match kind {
                "1" => {}
                "5" if dam.is_none() => dam = Some(nodes.len() + 1),
                _ => return Err(invalid("unsupported ContExp node layout").into()),
            }
            nodes.push(Section {
                station,
                lengths: [left, channel, right],
                body,
            });
        }
        let dam = dam
            .filter(|index| *index > 1 && *index < nodes.len())
            .ok_or_else(|| invalid("missing ContExp inline dam and approach sections"))?;
        Ok(Self {
            river,
            name,
            nodes,
            dam,
        })
    }

    pub(crate) fn node(&self, location: &str) -> R<usize> {
        let items = location.split(',').map(str::trim).collect::<Vec<_>>();
        let &[river, name, station, ref rest @ ..] = items.as_slice() else {
            return Err(invalid("missing ContExp location fields").into());
        };
        if river != self.river || name != self.name || rest.iter().any(|field| !field.is_empty()) {
            return Err(invalid("unsupported ContExp location").into());
        }
        self.nodes
            .iter()
            .position(|node| node.station == station)
            .map(|index| index + 1)
            .ok_or_else(|| invalid("unknown ContExp station").into())
    }

    pub(crate) fn label(&self, node: usize) -> String {
        format!(
            "River: {}  Reach: {}  RS: {}",
            self.river,
            self.name,
            self.nodes[node - 1].station
        )
    }
}

struct Event<'a> {
    start: NaiveDateTime,
    end: NaiveDateTime,
    initial: &'a str,
    inflow: Vec<f32>,
    gate: &'a str,
    openings: Vec<f32>,
    rating: Vec<f32>,
}

fn inline_hourly(text: &str, label: &str, count: usize) -> R<Vec<f32>> {
    let mut data = read_series(text.trim_end_matches('\r'), label)?;
    if data.len() < count || data.iter().any(|val| !val.is_finite() || *val < 0.0) {
        return Err(invalid("invalid ContExp hourly series").into());
    }
    data.truncate(count);
    Ok(data)
}

impl<'a> Event<'a> {
    fn read(plan: &str, flow: &'a str, reach: &Reach<'_>) -> R<Self> {
        let (start, end) = parse_dates(plan)?;
        let seconds = (end - start).num_seconds();
        if value(flow, "Use Restart")? != "0" || seconds < 0 || seconds % 3600 != 0 {
            return Err(invalid("expected computed hourly ContExp boundaries").into());
        }
        let count = usize::try_from(seconds / 3600)? + 1;
        let (location, initial) = value(flow, "Initial Flow Loc")?
            .rsplit_once(',')
            .ok_or_else(|| invalid("missing ContExp initial flow"))?;
        let initial = initial.trim();
        if reach.node(location)? != 1 || !initial.parse::<f32>()?.is_finite() {
            return Err(invalid("invalid ContExp initial flow").into());
        }
        let blocks = flow
            .split("\nBoundary Location=")
            .skip(1)
            .map(|block| {
                block
                    .split_once('\n')
                    .ok_or_else(|| invalid("missing ContExp boundary settings"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let &[(up, inflow), (gate_loc, gate_settings), (down, rating)] = blocks.as_slice() else {
            return Err(
                invalid("expected ContExp inflow, inline gate and downstream rating").into(),
            );
        };
        if reach.node(up)? != 1
            || reach.node(gate_loc)? != reach.dam
            || reach.node(down)? != reach.nodes.len()
            || value(inflow, "Interval")? != "1HOUR"
            || value(gate_settings, "Gate Time Interval")? != "1HOUR"
            || value(gate_settings, "Gate Use DSS")? != "False"
            || value(gate_settings, "Gate Use Fixed Start Time")? != "False"
        {
            return Err(invalid("unsupported ContExp boundary positions or gate settings").into());
        }
        for settings in [inflow, rating] {
            if value(settings, "Use DSS")? != "False"
                || value(settings, "Use Fixed Start Time")? != "False"
                || value(settings, "Is Critical Boundary")? != "False"
            {
                return Err(invalid("expected authored ContExp boundary data").into());
            }
        }
        let gate = value(gate_settings, "Gate Name")?;
        let known_gate = reach.nodes[reach.dam - 1].body.lines().any(|line| {
            line.split_once(',')
                .is_some_and(|(name, _)| name.trim() == gate)
        });
        if !known_gate || !gate.is_ascii() || gate.len() > 12 {
            return Err(invalid("unknown ContExp gate name").into());
        }
        let rating_count: usize = value(rating, "Rating Curve")?.parse()?;
        let rating = fixed_fields(rating, "Rating Curve", rating_count * 2, 10, 8)?
            .iter()
            .map(|item| Ok(item.parse::<f32>()?))
            .collect::<R<Vec<_>>>()?;
        if rating_count < 2
            || rating.iter().any(|value| !value.is_finite())
            || rating
                .windows(4)
                .step_by(2)
                .any(|pair| pair[0] >= pair[2] || pair[1] >= pair[3])
        {
            return Err(invalid("invalid ContExp rating ordinates").into());
        }
        Ok(Self {
            start,
            end,
            initial,
            gate,
            rating,
            inflow: inline_hourly(inflow, "Flow Hydrograph", count)?,
            openings: inline_hourly(gate_settings, "Gate Openings", count)?,
        })
    }
}

pub(crate) fn append(enc: &mut Encoder<'_>, schema: &mut Value, sources: &ProjectSources) -> R<()> {
    let plan = fs::read_to_string(&sources.plan)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let flow = fs::read_to_string(&sources.unsteady)?;
    let reach = Reach::read(&geometry)?;
    let event = Event::read(&plan, &flow, &reach)?;
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    junction_hdf::append_plan(enc, schema, sources)?;
    let groups = schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing ContExp HDF groups"))?;
    for category in ["Flow Hydrographs", "Rating Curves"] {
        groups.push(group(&format!("{CONDITIONS}/{category}"), vec![]));
    }
    let rows = series_rows(&event.inflow, 60, (event.end - event.start).num_seconds())?;
    let datasets = schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing ContExp HDF datasets"))?;
    let last = reach.nodes.len();
    for (node, xs, category, values) in [
        (1, 0, "Flow Hydrographs", &rows),
        (last, last - 2, "Rating Curves", &event.rating),
    ] {
        let mut attrs = vec![
            enc.i32s("Node Index", &[i32::try_from(node)?], false)?,
            enc.string("River", &[reach.river], false)?,
            enc.string("Reach", &[reach.name], false)?,
            enc.string("RS", &[reach.nodes[node - 1].station], false)?,
            coordinates(enc, &file, xs)?,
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
        datasets.push(dataset(
            enc.f32s(&path, values, Some(vec![values.len() / 2, 2]))?,
            attrs,
        ));
    }
    Ok(())
}

fn write_fields(out: &mut String, values: impl IntoIterator<Item = String>) -> R<()> {
    let values = values.into_iter().collect::<Vec<_>>();
    for row in values.chunks(10) {
        columns(out, &row.iter().map(String::as_str).collect::<Vec<_>>())?;
    }
    Ok(())
}

fn write_series(out: &mut String, values: &[f32]) -> R<()> {
    columns(out, &[&values.len().to_string()])?;
    write_fields(
        out,
        values
            .iter()
            .enumerate()
            .flat_map(|(row, v)| [row.to_string(), decimal(*v)]),
    )
}

pub(crate) fn boundary(sources: &ProjectSources) -> R<Vec<u8>> {
    let project = fs::read_to_string(&sources.project)?;
    let plan = fs::read_to_string(&sources.plan)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let flow = fs::read_to_string(&sources.unsteady)?;
    let reach = Reach::read(&geometry)?;
    let event = Event::read(&plan, &flow, &reach)?;
    let short = value(&plan, "Short Identifier")?;
    if !short.is_ascii()
        || short.len() > 64
        || value(&plan, "DSS File")? != "dss"
        || value(&plan, "UNET Froude Reduction")? != "False"
    {
        return Err(invalid("unsupported ContExp job settings").into());
    }
    let counts = "       1       1       1       0\n       0       0\n       F\n";
    let mut out = format!(
        "{BANNER}\n{counts}       1\nInitial Conditions Flow Information\n       1        Initial Profile\n"
    );
    columns(&mut out, &[event.initial, "1"])?;
    out.push_str("Flow and Seasonal Roughness Flag (plan)\n       F       F\n       2       0       0\n       4\n");
    let nrating = (event.rating.len() / 2).to_string();
    columns(&mut out, &[&nrating])?;
    write_fields(
        &mut out,
        event.rating.iter().skip(1).step_by(2).copied().map(decimal),
    )?;
    write_fields(
        &mut out,
        event.rating.iter().step_by(2).copied().map(decimal),
    )?;
    writeln!(
        out,
        "{counts}Project Title, Plan Title and Plan ShortID\n{}\n{}\n{short:<64}",
        value(&project, "Proj Title")?,
        value(&plan, "Plan Title")?
    )?;
    let dss = sources.project.with_extension("dss");
    let dss_name = dss
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| invalid("missing DSS output filename"))?;
    junction_boundary::job_control(&mut out, &plan, dss_name)?;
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
            value(&plan, "UNET Froude Limit")?,
            "1",
        ],
    )?;
    out.push_str("Number of Gate Groups and Internal Boundaries with Gates\n");
    columns(
        &mut out,
        &["1", &event.openings.len().to_string(), "1", "0"],
    )?;
    writeln!(
        out,
        "Time Series of Gate Opening Data for:{:<16}{:<16}{:<8}",
        reach.river,
        reach.name,
        reach.nodes[reach.dam - 1].station
    )?;
    columns(&mut out, &[&reach.dam.to_string(), "1", "T", "F", "F"])?;
    writeln!(out, "Gate:{:<12}", event.gate)?;
    write_series(&mut out, &event.openings)?;
    out.push_str("Breach Data\n       0\nHydrograph Data\n       1\n       F       F       T       F       F               F\n");
    writeln!(out, "Upstream Flow Hydrograph - {}", reach.label(1))?;
    write_series(&mut out, &event.inflow)?;
    out.push_str(" 3.4E+38\n       F       F       F       F       T\nDownstream Rating Curve\n");
    columns(&mut out, &[&nrating])?;
    write_fields(&mut out, event.rating.iter().copied().map(decimal))?;
    out.push_str(concat!(
        "Internal Observed Stage/Flow Boundaries\n       0\n",
        "Ground Water Interflows\n       0\nOld River Diversions\n       F\n",
        "Lateral Inflows, Ungaged Lateral Inflows, Outlet TS, and Observed DSS\n       0       0       0       0\n",
        "Stage and Flow Boundary and Ungaged Areas\n       0       0\n",
        "Time Slicing Parameters\n       F\nHYDROGRAPH LOCATIONS\n",
    ));
    let mut output = plan
        .lines()
        .filter_map(|line| line.strip_prefix("Stage Flow Hydrograph="))
        .map(|location| reach.node(location))
        .collect::<R<Vec<_>>>()?;
    output.retain(|node| *node != reach.dam);
    output.sort_unstable();
    output.dedup();
    writeln!(out, " {} ", output.len())?;
    write_fields(&mut out, output.iter().map(ToString::to_string))?;
    out.push_str("Rules (number of rule sets, number of lookbacks, number of tables)\n       0       0       0\nExtra Commands\n       0\n");
    Ok(out.replace('\n', "\r\n").into_bytes())
}
