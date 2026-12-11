//! Plan and event outputs for the qualified HEC-RAS 7.0.2 Overflow gate plans.
use crate::{
    CONDITIONS, Encoder, R, dataset, event_date, geometry_source, group, invalid,
    junction_boundary, junction_hdf, parse_dates, read_series, series_rows,
    source::ProjectSources,
    stock_1d::BANNER,
    stock_1d_execution::{columns, numeric},
    value,
};
use chrono::NaiveDateTime;
use serde_json::Value;
use std::{fmt::Write, fs, path::Path};

pub(crate) const PROFILE: &str = "overflow-gates-7.0.2-1d";

struct Profile {
    plan_hash: &'static str,
    flow_hash: &'static str,
    geometry_hash: &'static str,
    cache_hash: &'static str,
}

fn profile(sources: &ProjectSources) -> R<Profile> {
    let (plan_hash, geometry_hash, cache_hash) = match (
        sources.plan_number.as_str(),
        sources.geometry_number.as_str(),
    ) {
        ("01", "01") => (
            "cb49ff6b200017cbe22de6bb87d2c04b03b77e6fd6ba19871172c7cc61cb1dd6",
            "a9fcd2c82affc994266fbf51a082e5b1075ad22286e1df5cbaf71db9bc4307bf",
            "e8fca014c8651943f98012e762850497fa61e07adb08616c8becf46ea75e9f98",
        ),
        ("02", "02") => (
            "9e5f9c9fa539fa84cb6653d50ebced5affc7f11161ac3797f23987f99b7f5620",
            "59d180aea99d899a3a1b67fc0137f10b3bbb715f17dddf8ec00e7391c684d166",
            "964424b0016a2d3bcdbc31dafe3791d0a6bd0835dae7fac21970dc6d1deedc56",
        ),
        ("03", "01") => (
            "046b44f3cef44c8bccbdcf7b94ddb3650098768abbeff080a031c1ec8d217455",
            "a9fcd2c82affc994266fbf51a082e5b1075ad22286e1df5cbaf71db9bc4307bf",
            "e8fca014c8651943f98012e762850497fa61e07adb08616c8becf46ea75e9f98",
        ),
        ("04", "01") => (
            "a147cc924e1a90666724d339b252943b782912ff0ba24aa80712dc3360273850",
            "a9fcd2c82affc994266fbf51a082e5b1075ad22286e1df5cbaf71db9bc4307bf",
            "e8fca014c8651943f98012e762850497fa61e07adb08616c8becf46ea75e9f98",
        ),
        ("06", "04") => (
            "e0acbf96bb89c9562f03b9aa7ddd203c1e54c2ddbba1088cff56cff345885362",
            "39b473d63df4a4b4a11b27dbcff2534fcc57a1cabe9d9b13c4447e904f547d78",
            "c1a0340ae45dbfe2545a44b70ea69f486e68b17e2b0e10b96f239a053e98781e",
        ),
        ("07", "05") => (
            "954c9ee2c7358dc54ec622cca79570249dbcbb6b3e55f273c5916e9227a3cfa1",
            "81a1fe349301abe6f4d2806ff7a809d8fe48ba7148d80b3ed2e584a23590b974",
            "51bf2b919b96a0134a2af74ab735a4bf242cacbe8b040b4a509a6ff2e5d77c13",
        ),
        _ => return Err(invalid("unsupported Overflow plan and geometry pair").into()),
    };
    let flow_hash = match sources.plan_number.as_str() {
        "03" => "a70b230993f6d2d64037e7b07f3475dc3f4805c2a5d15caf4eaf7e275f080db4",
        "04" => "ad79c4ff962d0c10d23c022e61075da9cfec509b4253182196f33b1b169e0475",
        _ => "65517f42f7354fbcb2a500224e4e30803fcd61e11b4b3b0e5f5e78fe20fdd135",
    };
    Ok(Profile {
        plan_hash,
        flow_hash,
        geometry_hash,
        cache_hash,
    })
}

pub(crate) fn require_profile(sources: &ProjectSources, manifest: &Value) -> R<()> {
    if !sources.english
        || sources.sediment_active
        || sources.projection.is_some()
        || sources.gridded_dss.is_some()
        || sources.project.file_name().and_then(|name| name.to_str()) != Some("Overflow.prj")
    {
        return Err(invalid("unsupported Overflow source settings").into());
    }
    let profile = profile(sources)?;
    for (role, expected) in [
        (
            "project",
            "65806d7859e37384dc0313592ca9f3e0badcae83451fda8f996b6e4464809a69",
        ),
        ("plan", profile.plan_hash),
        ("geometry", profile.geometry_hash),
        ("unsteady", profile.flow_hash),
    ] {
        if !crate::project_revision::role_matches(sources, manifest, role, expected) {
            return Err(invalid(&format!(
                "unqualified Overflow p{} {role} revision",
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
    if geometry_source::schema_fingerprint_with_fill_values(schema, directory)?
        != profile(sources)?.cache_hash
    {
        return Err(invalid("Overflow requires its qualified 7.0.2 refreshed geometry").into());
    }
    Ok(())
}

struct Reach<'a> {
    river: &'a str,
    reach: &'a str,
    stations: Vec<&'a str>,
    gate_node: usize,
    gate_name: &'a str,
}

impl<'a> Reach<'a> {
    fn read(geometry: &'a str) -> R<Self> {
        let (river, reach) = value(geometry, "River Reach")?
            .split_once(',')
            .ok_or_else(|| invalid("missing Overflow reach"))?;
        let mut stations = Vec::new();
        let mut gate = None;
        for block in geometry.split("\nType RM Length L Ch R =").skip(1) {
            let (header, body) = block
                .split_once('\n')
                .ok_or_else(|| invalid("missing Overflow node body"))?;
            let fields = header.split(',').map(str::trim).collect::<Vec<_>>();
            let &[kind @ ("1" | "5"), station, _, _, _] = fields.as_slice() else {
                return Err(invalid("unsupported Overflow node header").into());
            };
            stations.push(station);
            if kind == "5" {
                let name = body
                    .lines()
                    .skip_while(|line| !line.starts_with("IW Gate Name "))
                    .nth(1)
                    .and_then(|line| line.split_once(',').map(|(name, _)| name.trim()))
                    .ok_or_else(|| invalid("missing Overflow gate group"))?;
                if name.is_empty()
                    || !name.is_ascii()
                    || name.len() > 12
                    || gate.replace((stations.len(), name)).is_some()
                {
                    return Err(invalid("expected one Overflow gate group").into());
                }
            }
        }
        let (gate_node, gate_name) = gate.ok_or_else(|| invalid("missing Overflow gate node"))?;
        if gate_node <= 1 || gate_node >= stations.len() {
            return Err(invalid("missing Overflow gate approach sections").into());
        }
        Ok(Self {
            river: river.trim(),
            reach: reach.trim(),
            stations,
            gate_node,
            gate_name,
        })
    }

    fn node(&self, location: &str) -> R<usize> {
        let parts = location.split(',').map(str::trim).collect::<Vec<_>>();
        let &[river, reach, station, ref tail @ ..] = parts.as_slice() else {
            return Err(invalid("invalid Overflow boundary location").into());
        };
        if river != self.river || reach != self.reach || !tail.iter().all(|item| item.is_empty()) {
            return Err(invalid("invalid Overflow boundary reach").into());
        }
        self.stations
            .iter()
            .position(|candidate| *candidate == station)
            .map(|index| index + 1)
            .ok_or_else(|| invalid("missing Overflow station").into())
    }

    fn label(&self, index: usize) -> String {
        format!(
            "River: {}  Reach: {}  RS: {}",
            self.river,
            self.reach,
            self.stations[index - 1]
        )
    }
}

fn hourly_series(text: &str, key: &str, count: usize) -> R<Vec<f32>> {
    let mut values = read_series(text, key)?;
    if values.len() < count
        || values
            .iter()
            .any(|value| !value.is_finite() || *value < 0.0)
    {
        return Err(invalid("invalid Overflow flow or gate series").into());
    }
    values.truncate(count);
    Ok(values)
}

fn records<'a, const N: usize>(body: &'a str, key: &str) -> R<[&'a str; N]> {
    value(body, key)?
        .split(',')
        .map(str::trim)
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| invalid(&format!("invalid Overflow {key} record")).into())
}

fn empty_fields(body: &str, key: &str) -> R<bool> {
    Ok(value(body, key)?
        .split(',')
        .all(|field| field.trim().is_empty()))
}

enum GateControl<'a> {
    Schedule(Vec<f32>),
    Elevation([&'a str; 7]),
    Navigation {
        control: [&'a str; 8],
        single_flow_target: &'a str,
        monitor: usize,
        hinge: usize,
        points: [&'a str; 15],
    },
}

impl<'a> GateControl<'a> {
    fn read(body: &'a str, reach: &Reach<'_>, count: usize) -> R<Self> {
        if body
            .lines()
            .any(|line| line.starts_with("Elev Controlled Gate="))
        {
            let [
                name,
                high,
                low,
                opening,
                closing,
                maximum,
                minimum,
                mode,
                "0",
            ] = records(body, "Elev Controlled Gate")?
            else {
                return Err(invalid("unsupported Overflow elevation gate mode").into());
            };
            if name != reach.gate_name
                || !empty_fields(body, "Elev Controlled Gate Ref")?
                || !empty_fields(body, "Elev Controlled Gate Stage Diff")?
            {
                return Err(invalid("unsupported Overflow elevation gate references").into());
            }
            return Ok(Self::Elevation([
                high, low, opening, closing, maximum, minimum, mode,
            ]));
        }
        if body.lines().any(|line| line.starts_with("Navigation Dam=")) {
            if !empty_fields(body, "Navigation Dam CP Min Pool")?
                || !empty_fields(body, "Navigation Dam CP Max Pool")?
            {
                return Err(invalid("unsupported Overflow navigation dam pool bounds").into());
            }
            let single_flow_target = value(body, "Navigation Dam SFT")?.trim();
            if single_flow_target != "0" {
                return Err(invalid("unsupported Overflow navigation dam flow target").into());
            }
            return Ok(Self::Navigation {
                control: records(body, "Navigation Dam")?,
                single_flow_target,
                monitor: reach.node(value(body, "Navigation Dam Flow Monitor RRR")?)?,
                hinge: reach.node(value(body, "Navigation Dam Hinge Point RRR")?)?,
                points: records(body, "Navigation Dam CP Hinge Point")?,
            });
        }
        if value(body, "Gate Name")? != reach.gate_name
            || value(body, "Gate Time Interval")? != "1HOUR"
            || value(body, "Gate Use DSS")? != "False"
            || value(body, "Gate Use Fixed Start Time")? != "False"
        {
            return Err(invalid("unsupported Overflow gate schedule settings").into());
        }
        Ok(Self::Schedule(hourly_series(body, "Gate Openings", count)?))
    }

    fn write(&self, out: &mut String, reach: &Reach<'_>) -> R<()> {
        let node = reach.gate_node.to_string();
        let station = reach.stations[reach.gate_node - 1];
        let location = format!("{:<16}{:<16}{station:<8}", reach.river, reach.reach);
        match self {
            Self::Schedule(openings) => {
                columns(out, &["1", &openings.len().to_string(), "1", "0"])?;
                writeln!(out, "Time Series of Gate Opening Data for:{location}")?;
                columns(out, &[&node, "1", "T", "F", "F"])?;
                writeln!(out, "Gate:{:<12}", reach.gate_name)?;
                write_series(out, openings)?;
            }
            Self::Elevation(values) => {
                columns(out, &["1", "0", "1", "0"])?;
                writeln!(out, "Elevation Controlled Gate Data for:{location}")?;
                columns(out, &[&node, "1", "F", "T", "F"])?;
                writeln!(out, "Gate:{:<12}", reach.gate_name)?;
                columns(out, &values.map(numeric))?;
                columns(out, &["F", "F", "0", "0", "", "", "F", "F", "F", "F"])?;
                writeln!(out, "{:192}", "")?;
            }
            Self::Navigation {
                control,
                single_flow_target,
                monitor,
                hinge,
                points,
            } => {
                let [
                    mode,
                    bias,
                    target,
                    step,
                    lower_rate,
                    upper_rate,
                    gate,
                    maximum,
                ] = *control;
                columns(out, &["0", "0", "0", "1"])?;
                writeln!(out, "Navigation Dam Data for: {location}")?;
                columns(out, &[&node, mode])?;
                columns(
                    out,
                    &[
                        step,
                        single_flow_target,
                        target,
                        mode,
                        numeric(bias),
                        "T",
                        "T",
                        gate,
                        maximum,
                        "1",
                        "",
                        "",
                        "",
                        "",
                    ],
                )?;
                columns(out, &[&monitor.to_string()])?;
                columns(out, &[numeric(lower_rate), numeric(upper_rate)])?;
                columns(out, &[&hinge.to_string()])?;
                columns(
                    out,
                    &points[..9]
                        .iter()
                        .map(|value| numeric(value))
                        .collect::<Vec<_>>(),
                )?;
                columns(
                    out,
                    &points[9..]
                        .iter()
                        .map(|value| numeric(value))
                        .collect::<Vec<_>>(),
                )?;
            }
        }
        Ok(())
    }
}

struct Event<'a> {
    start: NaiveDateTime,
    end: NaiveDateTime,
    initial: &'a str,
    inflow: Vec<f32>,
    gate: GateControl<'a>,
    slope: &'a str,
}

impl<'a> Event<'a> {
    fn read(plan: &str, flow: &'a str, reach: &Reach<'_>) -> R<Self> {
        let (start, end) = parse_dates(plan)?;
        let seconds = (end - start).num_seconds();
        if seconds < 0 || seconds % 3600 != 0 || value(flow, "Use Restart")? != "0" {
            return Err(invalid("expected a computed hourly Overflow event").into());
        }
        let count = usize::try_from(seconds / 3600)? + 1;
        let (location, initial) = value(flow, "Initial Flow Loc")?
            .rsplit_once(',')
            .ok_or_else(|| invalid("missing Overflow initial flow"))?;
        let initial = initial.trim();
        if reach.node(location)? != 1 || !initial.parse::<f32>()?.is_finite() {
            return Err(invalid("invalid Overflow initial flow").into());
        }
        let blocks = flow
            .split("\nBoundary Location=")
            .skip(1)
            .map(|block| {
                block
                    .trim_end_matches('\r')
                    .split_once('\n')
                    .ok_or_else(|| invalid("incomplete Overflow boundary"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let &[(upstream, inflow), (gate, control), (downstream, normal)] = blocks.as_slice() else {
            return Err(invalid("expected Overflow inflow, gate and normal depth").into());
        };
        if reach.node(upstream)? != 1
            || reach.node(gate)? != reach.gate_node
            || reach.node(downstream)? != reach.stations.len()
            || value(inflow, "Interval")? != "1HOUR"
            || value(inflow, "Use DSS")? != "False"
            || value(inflow, "Use Fixed Start Time")? != "False"
            || value(inflow, "Is Critical Boundary")? != "False"
        {
            return Err(invalid("unsupported Overflow boundary settings").into());
        }
        let inflow = hourly_series(inflow, "Flow Hydrograph", count)?;
        let gate = GateControl::read(control, reach, count)?;
        let slope = value(normal, "Friction Slope")?;
        let parsed_slope: f32 = slope.parse()?;
        if !parsed_slope.is_finite() || parsed_slope <= 0.0 {
            return Err(invalid("invalid Overflow normal-depth slope").into());
        }
        Ok(Self {
            start,
            end,
            initial,
            inflow,
            gate,
            slope,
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
        .ok_or_else(|| invalid("missing plan groups"))?;
    let output_interval = groups
        .iter_mut()
        .find(|item| item["name"] == "/Plan Data/Plan Information")
        .and_then(|item| item["attrs"].as_array_mut())
        .and_then(|attrs| {
            attrs
                .iter_mut()
                .find(|attr| attr["name"] == "Base Output Interval")
        })
        .ok_or_else(|| invalid("missing base output interval"))?;
    *output_interval = enc.string(
        "Base Output Interval",
        &[value(&plan, "Mapping Interval")?],
        false,
    )?;
    for category in ["Flow Hydrographs", "Normal Depths"] {
        groups.push(group(&format!("{CONDITIONS}/{category}"), vec![]));
    }

    let datasets = schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing geometry datasets"))?;
    let inflow = series_rows(&event.inflow, 60, (event.end - event.start).num_seconds())?;
    for (category, index, rows, shape) in [
        ("Flow Hydrographs", 1, inflow, vec![event.inflow.len(), 2]),
        (
            "Normal Depths",
            reach.stations.len(),
            vec![event.slope.parse()?],
            vec![1],
        ),
    ] {
        let path = format!("{CONDITIONS}/{category}");
        let mut attrs = vec![
            enc.i32s("Node Index", &[i32::try_from(index)?], false)?,
            enc.string("River", &[reach.river], false)?,
            enc.string("Reach", &[reach.reach], false)?,
            enc.string("RS", &[reach.stations[index - 1]], false)?,
        ];
        if index == 1 {
            attrs.extend([
                enc.string("Data Type", &["INST-VAL"], false)?,
                enc.string("Interval", &["Days"], false)?,
                enc.string("Start Date", &[&event_date(event.start)], false)?,
                enc.string("End Date", &[&event_date(event.end)], false)?,
            ]);
        }
        let label = reach.label(index);
        datasets.push(dataset(
            enc.f32s(&format!("{path}/{label}"), &rows, Some(shape))?,
            attrs,
        ));
    }
    Ok(())
}

fn write_series(output: &mut String, values: &[f32]) -> R<()> {
    writeln!(output, "{:>8}", values.len())?;
    for (row, values) in values.chunks(5).enumerate() {
        let mut fields = Vec::with_capacity(values.len() * 2);
        for (index, value) in values.iter().enumerate() {
            fields.push((row * 5 + index).to_string());
            let text = format!("{value:.2}");
            fields.push(numeric(text.trim_end_matches('0').trim_end_matches('.')).to_owned());
        }
        columns(
            output,
            &fields.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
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
    if short.len() > 64
        || !short.is_ascii()
        || value(&plan, "DSS File")? != "dss"
        || value(&plan, "UNET Froude Reduction")? != "False"
    {
        return Err(invalid("unsupported Overflow job identifiers or flow settings").into());
    }
    let counts = "       1       1       0       0\n       0       0\n       F\n";
    let mut out = format!(
        "{BANNER}\n{counts}       1\nInitial Conditions Flow Information\n       1        Initial Profile\n"
    );
    columns(&mut out, &[event.initial, "1"])?;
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
    junction_boundary::job_control(&mut out, &plan, "Overflow.dss")?;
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
        "       F-3.4E+38 3.4E+38       F       F       F       F       F       F       F       F       F"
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
    event.gate.write(&mut out, &reach)?;
    out.push_str("Breach Data\n       0\nHydrograph Data\n       1\n       F       F       T       F       F               F\n");
    writeln!(out, "Upstream Flow Hydrograph - {}", reach.label(1))?;
    write_series(&mut out, &event.inflow)?;
    out.push_str(" 3.4E+38\n       F       F       F       T       F\nDownstream Normal Depth\n");
    columns(&mut out, &[numeric(event.slope)])?;
    out.push_str(concat!(
        "Internal Observed Stage/Flow Boundaries\n       0\n",
        "Ground Water Interflows\n       0\nOld River Diversions\n       F\n",
        "Lateral Inflows, Ungaged Lateral Inflows, Outlet TS, and Observed DSS\n       0       0       0       0\n",
        "Stage and Flow Boundary and Ungaged Areas\n       0       0\n",
        "Time Slicing Parameters\n       F\nHYDROGRAPH LOCATIONS\n"
    ));
    let output_nodes = [
        1,
        reach.gate_node - 1,
        reach.gate_node + 1,
        reach.stations.len(),
    ];
    writeln!(out, " {} ", output_nodes.len())?;
    let nodes = output_nodes.map(|index| index.to_string());
    columns(&mut out, &nodes.each_ref().map(String::as_str))?;
    out.push_str("Rules (number of rule sets, number of lookbacks, number of tables)\n       0       0       0\nExtra Commands\n       0\n");
    Ok(out.replace('\n', "\r\n").into_bytes())
}
