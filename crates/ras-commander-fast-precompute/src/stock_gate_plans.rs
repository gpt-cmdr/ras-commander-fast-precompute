//! Stock 7.0.2 gate-control event and plan handoffs.
use crate::{
    CONDITIONS, Encoder, R,
    contexp_plan::fields,
    dataset, event_date, geometry_source, group, invalid, junction_boundary, junction_hdf,
    parse_dates, read_series, series_rows,
    source::ProjectSources,
    stock_1d::{BANNER, coordinates, decimal},
    stock_1d_execution::{Section, columns, fixed_fields, numeric},
    value,
};
use chrono::NaiveDateTime;
use hdf5_reader::Hdf5File;
use serde_json::Value;
use std::{fmt::Write, fs, path::Path};

pub(crate) const PROFILE: &str = "stock-connected-gates-7.0.2-1d";

struct Revision {
    inputs: [&'static str; 4],
    cache: &'static str,
}

fn revision(sources: &ProjectSources) -> R<Revision> {
    let (inputs, cache) = match sources.project.file_name().and_then(|name| name.to_str()) {
        Some("ElevControledGates.prj") => (
            [
                "aed43aa3b2c29bb3aa2b98cc4af8e73c894927ffbc61e83adc4da151a5f34186",
                "5973365a68ca1c12ae167a9c434d6d0600faa8714d888757d9c186f38c83beff",
                "2bffe8f218dd970f745902491328b193c842449416f1c8d9fb6898445e0eab0d",
                "e76d4487449e7eccf834576dba544478ec3cf972d6590f3f4ad3fa53f1d677c5",
            ],
            "01a3e4f92a005bcec215aa31d271dbe3a122d31dbcae7dd1d3fe42d682809314",
        ),
        Some("InlineStructureE.prj") => (
            [
                "212db1543a8152b0d7ffbc7426248f7c726230e4d10372b2c01804bf6039bcf8",
                "bb5220ef0897da18d88b3c18356e97c401af98212620a3b27f78f4a64ea378a3",
                "eaeec70f8ec26057178fea82616ae64f95f8d399cf064c1aa82b6c9ce4ba5209",
                "76a4abb1258ee5c83ea127959469c8d8c7a4bbc99dfb124816c800d70be54b8b",
            ],
            "38e05c261c710665d0c97099cff67a13bff1147f3fcbf187b3c174d8d3c11d03",
        ),
        _ => return Err(invalid("unsupported stock gate project").into()),
    };
    Ok(Revision { inputs, cache })
}

pub(crate) fn require_profile(sources: &ProjectSources, manifest: &Value) -> R<()> {
    if !sources.english
        || sources.sediment_active
        || sources.projection.is_some()
        || sources.gridded_dss.is_some()
        || sources.plan_number != "01"
        || sources.geometry_number != "01"
    {
        return Err(invalid("unsupported stock gate source settings").into());
    }
    for (role, hash) in ["project", "plan", "geometry", "unsteady"]
        .into_iter()
        .zip(revision(sources)?.inputs)
    {
        if manifest["inputs"][role]["sha256"] != hash {
            return Err(invalid(&format!("unqualified stock gate p01 {role} revision")).into());
        }
    }
    Ok(())
}

pub(crate) fn require_geometry(
    schema: &Value,
    directory: &Path,
    sources: &ProjectSources,
) -> R<()> {
    if geometry_source::schema_fingerprint_with_fill_values(schema, directory)?
        != revision(sources)?.cache
    {
        return Err(
            invalid("stock gate p01 requires its qualified HEC-RAS 7.0.2 geometry cache").into(),
        );
    }
    Ok(())
}

pub(crate) struct Reach<'a> {
    pub(crate) river: &'a str,
    pub(crate) name: &'a str,
    pub(crate) sections: Vec<(u8, Section<'a>)>,
    pub(crate) gate: usize,
    pub(crate) storage: Option<(&'a str, &'a str)>,
}

impl<'a> Reach<'a> {
    pub(crate) fn read(geometry: &'a str) -> R<Self> {
        let [river, name] = fields(value(geometry, "River Reach")?)?;
        let (reach, storage) =
            if let Some((reach, storage)) = geometry.split_once("\nStorage Area=") {
                let (head, body) = storage
                    .split_once('\n')
                    .ok_or_else(|| invalid("missing stock gate storage area body"))?;
                let [area, _, _] = fields(head)?;
                (reach, Some((area, body)))
            } else {
                (geometry, None)
            };
        let mut sections = Vec::new();
        let mut gate = None;
        for record in reach.split("\nType RM Length L Ch R =").skip(1) {
            let (head, body) = record
                .split_once('\n')
                .ok_or_else(|| invalid("missing stock gate node body"))?;
            let [kind, station, left, channel, right] = fields(head)?;
            let kind: u8 = kind.parse()?;
            match kind {
                1 => (),
                6 if storage.is_some() => (),
                5 if gate.is_none() => gate = Some(sections.len() + 1),
                _ => return Err(invalid("unexpected stock gate node layout").into()),
            }
            sections.push((
                kind,
                Section {
                    station,
                    lengths: [left, channel, right],
                    body,
                },
            ));
        }
        let gate = gate
            .filter(|index| *index > 1 && *index < sections.len())
            .ok_or_else(|| invalid("missing stock inline gate and approach sections"))?;
        Ok(Self {
            river,
            name,
            sections,
            gate,
            storage,
        })
    }

    fn node(&self, location: &str) -> R<usize> {
        let parts = location.split(',').map(str::trim).collect::<Vec<_>>();
        let &[river, name, station, ref extra @ ..] = parts.as_slice() else {
            return Err(invalid("invalid stock gate location fields").into());
        };
        if river != self.river || name != self.name || extra.iter().any(|field| !field.is_empty()) {
            return Err(invalid("unknown stock gate boundary reach").into());
        }
        self.sections
            .iter()
            .position(|(_, section)| section.station == station)
            .map(|idx| idx + 1)
            .ok_or_else(|| invalid("unknown stock gate boundary station").into())
    }

    pub(crate) fn solver_node(&self, index: usize) -> usize {
        index + usize::from(self.storage.is_some())
    }

    fn label(&self, index: usize) -> String {
        format!(
            "River: {}  Reach: {}  RS: {}",
            self.river,
            self.name,
            self.sections[index - 1].1.station
        )
    }
}

enum GateControl<'a> {
    Elevation([&'a str; 7]),
    Schedule(Vec<f32>),
}

struct Event<'a> {
    start: NaiveDateTime,
    end: NaiveDateTime,
    initial: &'a str,
    inflow: Vec<f32>,
    rating: Vec<f32>,
    gate_name: &'a str,
    gate: GateControl<'a>,
    storage_elevation: Option<f32>,
    outlet: Option<(&'a str, Vec<f32>)>,
}

fn require_inline(data: &str) -> R<()> {
    for setting in ["Use DSS", "Use Fixed Start Time", "Is Critical Boundary"] {
        if value(data, setting)? != "False" {
            return Err(invalid(&format!("unsupported stock gate {setting} setting")).into());
        }
    }
    Ok(())
}

fn rating(data: &str) -> R<Vec<f32>> {
    let count: usize = value(data, "Rating Curve")?.parse()?;
    let rating = fixed_fields(data, "Rating Curve", count * 2, 10, 8)?
        .into_iter()
        .map(|field| Ok(field.parse::<f32>()?))
        .collect::<R<Vec<_>>>()?;
    if count < 2
        || rating.iter().any(|value| !value.is_finite())
        || rating
            .windows(4)
            .step_by(2)
            .any(|pair| pair[0] >= pair[2] || pair[1] >= pair[3])
    {
        return Err(invalid("invalid stock gate rating curve").into());
    }
    Ok(rating)
}

fn hourly(data: &str, label: &str, count: usize) -> R<Vec<f32>> {
    let mut values = read_series(data.trim_end_matches('\r'), label)?;
    if values.len() < count || values.iter().any(|q| !q.is_finite() || *q < 0.0) {
        return Err(invalid("invalid stock gate hourly ordinates").into());
    }
    values.truncate(count);
    Ok(values)
}

impl<'a> Event<'a> {
    fn read(plan: &str, flow: &'a str, reach: &Reach<'a>) -> R<Self> {
        let (start, end) = parse_dates(plan)?;
        let duration = (end - start).num_seconds();
        if value(flow, "Use Restart")? != "0" || duration < 0 || duration % 3600 != 0 {
            return Err(invalid("expected computed hourly stock gate event").into());
        }
        let count = usize::try_from(duration / 3600)? + 1;
        let (location, initial) = value(flow, "Initial Flow Loc")?
            .rsplit_once(',')
            .ok_or_else(|| invalid("missing stock gate initial flow"))?;
        let initial = initial.trim();
        if reach.node(location)? != 1 || !initial.parse::<f32>()?.is_finite() {
            return Err(invalid("invalid stock gate initial flow").into());
        }
        let blocks = flow
            .split("\nBoundary Location=")
            .skip(1)
            .map(|block| {
                block
                    .split_once('\n')
                    .ok_or_else(|| invalid("missing stock gate boundary settings"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let ((upper, inflow), (lower, downstream), (gate, controls), outlet) =
            match blocks.as_slice() {
                &[upper, gate, lower] if reach.storage.is_none() => (upper, lower, gate, None),
                &[upper, lower, gate, outlet] if reach.storage.is_some() => {
                    (upper, lower, gate, Some(outlet))
                }
                _ => return Err(invalid("unexpected stock gate boundary layout").into()),
            };
        if reach.node(upper)? != 1
            || reach.node(gate)? != reach.gate
            || reach.node(lower)? != reach.sections.len()
            || value(inflow, "Interval")? != "1HOUR"
        {
            return Err(invalid("unsupported stock gate boundary locations or interval").into());
        }
        require_inline(inflow)?;
        require_inline(downstream)?;
        let gate_body = reach.sections[reach.gate - 1].1.body;
        let (gate_name, gate) = if reach.storage.is_some() {
            if value(controls, "Gate Time Interval")? != "1HOUR"
                || value(controls, "Gate Use DSS")? != "False"
                || value(controls, "Gate Use Fixed Start Time")? != "False"
            {
                return Err(invalid("unsupported stock gate schedule").into());
            }
            (
                value(controls, "Gate Name")?,
                GateControl::Schedule(hourly(controls, "Gate Openings", count)?),
            )
        } else {
            let [name, high, low, opening, closing, max, min, mode] =
                fields(value(controls, "Elev Controlled Gate")?)?;
            if controls.lines().count() != 1 {
                return Err(invalid("unsupported elevation-controlled gate references").into());
            }
            (
                name,
                GateControl::Elevation([high, low, opening, closing, max, min, mode]),
            )
        };
        if gate_name.len() > 12
            || !gate_name.is_ascii()
            || !gate_body.lines().any(|line| {
                line.split_once(',')
                    .is_some_and(|(name, _)| name.trim() == gate_name)
            })
        {
            return Err(invalid("unknown stock gate control identity").into());
        }
        let storage_elevation = if let Some((area, _)) = reach.storage {
            let [name, raw] = fields(value(flow, "Initial Storage Elev")?)?;
            let elevation: f32 = raw.parse()?;
            if name != area || !elevation.is_finite() {
                return Err(invalid("invalid stock gate initial storage elevation").into());
            }
            Some(elevation)
        } else {
            None
        };
        let outlet = if let Some((location, data)) = outlet {
            let name = value(gate_body, "IW Outlet Time Series")?;
            if reach.node(location)? != reach.gate
                || value(data, "Interval")? != "1HOUR"
                || !name.is_ascii()
                || name.len() > 16
            {
                return Err(invalid("unsupported stock gate outlet time series").into());
            }
            require_inline(data)?;
            Some((name, hourly(data, "Flow Hydrograph", count)?))
        } else {
            None
        };
        Ok(Self {
            start,
            end,
            initial,
            inflow: hourly(inflow, "Flow Hydrograph", count)?,
            rating: rating(downstream)?,
            gate_name,
            gate,
            storage_elevation,
            outlet,
        })
    }
}

pub(crate) fn append(enc: &mut Encoder<'_>, schema: &mut Value, sources: &ProjectSources) -> R<()> {
    let plan = fs::read_to_string(&sources.plan)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let flow = fs::read_to_string(&sources.unsteady)?;
    let reach = Reach::read(&geometry)?;
    let event = Event::read(&plan, &flow, &reach)?;
    junction_hdf::append_plan(enc, schema, sources)?;
    let groups = schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing stock gate groups"))?;
    let interval = groups
        .iter_mut()
        .find(|item| item["name"] == "/Plan Data/Plan Information")
        .and_then(|item| item["attrs"].as_array_mut())
        .and_then(|attrs| {
            attrs
                .iter_mut()
                .find(|attr| attr["name"] == "Base Output Interval")
        })
        .ok_or_else(|| invalid("missing stock gate base output interval"))?;
    *interval = enc.string(
        "Base Output Interval",
        &[value(&plan, "Mapping Interval")?],
        false,
    )?;
    for category in ["Flow Hydrographs", "Rating Curves"] {
        groups.push(group(&format!("{CONDITIONS}/{category}"), vec![]));
    }
    let duration = (event.end - event.start).num_seconds();
    let mut entries = vec![
        (
            1,
            "Flow Hydrographs",
            series_rows(&event.inflow, 60, duration)?,
            None,
        ),
        (
            reach.sections.len(),
            "Rating Curves",
            event.rating.clone(),
            None,
        ),
    ];
    if let Some((name, values)) = &event.outlet {
        entries.push((
            reach.gate,
            "Flow Hydrographs",
            series_rows(values, 60, duration)?,
            Some(*name),
        ));
    }
    let datasets = schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing stock gate datasets"))?;
    let cache = if reach.storage.is_some() {
        Some(Hdf5File::open(&sources.geometry_hdf)?)
    } else {
        None
    };
    for (index, category, raw, outlet) in entries {
        let mut attrs = vec![
            enc.i32s(
                "Node Index",
                &[i32::try_from(reach.solver_node(index))?],
                false,
            )?,
            enc.string("River", &[reach.river], false)?,
            enc.string("Reach", &[reach.name], false)?,
            enc.string("RS", &[reach.sections[index - 1].1.station], false)?,
        ];
        if outlet.is_none()
            && let Some(cache) = &cache
        {
            let xs = if index == 1 {
                0
            } else {
                reach.sections.iter().filter(|(kind, _)| *kind == 1).count() - 1
            };
            attrs.push(coordinates(enc, cache, xs)?);
        }
        if category == "Flow Hydrographs" {
            attrs.extend([
                enc.string("Data Type", &["INST-VAL"], false)?,
                enc.string("Interval", &["Days"], false)?,
                enc.string("Start Date", &[&event_date(event.start)], false)?,
                enc.string("End Date", &[&event_date(event.end)], false)?,
            ]);
        }
        let mut path = format!("{CONDITIONS}/{category}/{}", reach.label(index));
        if let Some(name) = outlet {
            write!(path, " (Outlet TS: {name})")?;
        }
        datasets.push(dataset(
            enc.f32s(&path, &raw, Some(vec![raw.len() / 2, 2]))?,
            attrs,
        ));
    }
    if let (Some((area, _)), Some(elevation)) = (reach.storage, event.storage_elevation) {
        let initial = "/Event Conditions/Unsteady/Initial Conditions";
        datasets.extend([
            dataset(
                enc.f32s(
                    &format!("{initial}/Storage Area Elevations"),
                    &[elevation],
                    Some(vec![1]),
                )?,
                vec![],
            ),
            dataset(
                enc.data(
                    &format!("{initial}/Storage Area Fixed"),
                    Some(vec![1]),
                    "0300100000000100000000000800",
                    1,
                    &[0],
                )?,
                vec![],
            ),
            dataset(
                enc.string(
                    &format!("{initial}/Storage Area Names"),
                    &[&format!("{area:<16}")],
                    true,
                )?,
                vec![],
            ),
        ]);
    }
    Ok(())
}

fn write_fields(out: &mut String, fields: impl IntoIterator<Item = String>) -> R<()> {
    let fields = fields.into_iter().collect::<Vec<_>>();
    for row in fields.chunks(10) {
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
            .flat_map(|(hour, val)| [hour.to_string(), decimal(*val)]),
    )
}

pub(crate) fn boundary(sources: &ProjectSources) -> R<Vec<u8>> {
    let project = fs::read_to_string(&sources.project)?;
    let plan = fs::read_to_string(&sources.plan)?;
    let flow = fs::read_to_string(&sources.unsteady)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let reach = Reach::read(&geometry)?;
    let event = Event::read(&plan, &flow, &reach)?;
    let short = value(&plan, "Short Identifier")?;
    let stem = sources
        .project
        .file_stem()
        .and_then(|name| name.to_str())
        .ok_or_else(|| invalid("invalid stock gate project name"))?;
    if !short.is_ascii()
        || short.len() > 64
        || value(&plan, "DSS File")? != "dss"
        || value(&plan, "UNET Froude Reduction")? != "False"
    {
        return Err(invalid("unsupported stock gate job settings").into());
    }
    let counts = "       1       1       1       0\n       0       0\n       F\n";
    let mut out = format!(
        "{BANNER}\n{counts}       1\nInitial Conditions Flow Information\n       1        Initial Profile\n"
    );
    columns(
        &mut out,
        &[event.initial, &reach.solver_node(1).to_string()],
    )?;
    out.push_str("Flow and Seasonal Roughness Flag (plan)\n       F       F\n       2       0       0\n       4\n");
    let rating_count = (event.rating.len() / 2).to_string();
    columns(&mut out, &[&rating_count])?;
    write_fields(
        &mut out,
        event.rating.iter().skip(1).step_by(2).copied().map(decimal),
    )?;
    write_fields(
        &mut out,
        event.rating.iter().step_by(2).copied().map(decimal),
    )?;
    if let Some(elevation) = event.storage_elevation {
        columns(&mut out, &[&decimal(elevation)])?;
    }
    writeln!(
        out,
        "{counts}Project Title, Plan Title and Plan ShortID\n{}\n{}\n{short:<64}",
        value(&project, "Proj Title")?,
        value(&plan, "Plan Title")?
    )?;
    junction_boundary::job_control(&mut out, &plan, &format!("{stem}.dss"))?;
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
            numeric(value(&plan, "UNET Froude Power")?),
            numeric(value(&plan, "UNET Froude Limit")?),
            "1",
        ],
    )?;
    out.push_str("Number of Gate Groups and Internal Boundaries with Gates\n");
    let (description, count, flags) = match &event.gate {
        GateControl::Elevation(_) => ("Elevation Controlled Gate Data for:", 0, ["F", "T", "F"]),
        GateControl::Schedule(points) => (
            "Time Series of Gate Opening Data for:",
            points.len(),
            ["T", "F", "F"],
        ),
    };
    columns(&mut out, &["1", &count.to_string(), "1", "0"])?;
    writeln!(
        out,
        "{description}{:<16}{:<16}{:<8}",
        reach.river,
        reach.name,
        reach.sections[reach.gate - 1].1.station
    )?;
    columns(
        &mut out,
        &[
            &reach.solver_node(reach.gate).to_string(),
            "1",
            flags[0],
            flags[1],
            flags[2],
        ],
    )?;
    writeln!(out, "Gate:{:<12}", event.gate_name)?;
    match &event.gate {
        GateControl::Elevation(options) => {
            columns(&mut out, &options.map(numeric))?;
            columns(
                &mut out,
                &["F", "F", "0", "0", "0", "0", "F", "F", "F", "F"],
            )?;
            writeln!(out, "{:192}", "")?;
        }
        GateControl::Schedule(points) => write_series(&mut out, points)?,
    }
    out.push_str("Breach Data\n       0\nHydrograph Data\n       1\n       F       F       T       F       F               F\n");
    writeln!(out, "Upstream Flow Hydrograph - {}", reach.label(1))?;
    write_series(&mut out, &event.inflow)?;
    out.push_str(" 3.4E+38\n       F       F       F       F       T\nDownstream Rating Curve\n");
    columns(&mut out, &[&rating_count])?;
    write_fields(&mut out, event.rating.iter().copied().map(decimal))?;
    out.push_str(concat!(
        "Internal Observed Stage/Flow Boundaries\n       0\nGround Water Interflows\n       0\n",
        "Old River Diversions\n       F\n",
        "Lateral Inflows, Ungaged Lateral Inflows, Outlet TS, and Observed DSS\n",
    ));
    columns(
        &mut out,
        &[
            "0",
            "0",
            if event.outlet.is_some() { "1" } else { "0" },
            "0",
        ],
    )?;
    if let Some((name, points)) = &event.outlet {
        let node = reach.solver_node(reach.gate);
        writeln!(out, "{node:>8}       1       F       T{name:<16}       F")?;
        writeln!(
            out,
            "Outlet TS - {} (Outlet TS: {name})",
            reach.label(reach.gate)
        )?;
        write_series(&mut out, points)?;
        out.push_str(" 3.4E+38\n");
    }
    out.push_str(concat!(
        "Stage and Flow Boundary and Ungaged Areas\n       0       0\n",
        "Time Slicing Parameters\n       F\nHYDROGRAPH LOCATIONS\n",
    ));
    let mut nodes = plan
        .lines()
        .filter_map(|line| line.strip_prefix("Stage Flow Hydrograph="))
        .map(|label| reach.node(label))
        .collect::<R<Vec<_>>>()?;
    nodes.retain(|index| *index != reach.gate);
    if reach.storage.is_some() {
        nodes.extend([1, reach.gate - 1, reach.gate + 1, reach.sections.len()]);
    }
    let mut nodes = nodes
        .into_iter()
        .map(|index| reach.solver_node(index))
        .collect::<Vec<_>>();
    nodes.sort_unstable();
    nodes.dedup();
    writeln!(out, " {} ", nodes.len())?;
    write_fields(&mut out, nodes.iter().map(ToString::to_string))?;
    out.push_str("Rules (number of rule sets, number of lookbacks, number of tables)\n       0       0       0\nExtra Commands\n       0\n");
    Ok(out.replace('\n', "\r\n").into_bytes())
}
