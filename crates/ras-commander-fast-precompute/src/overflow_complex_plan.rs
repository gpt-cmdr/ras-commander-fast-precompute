//! HEC-RAS 7.0.2 event records for the stock Overflow p05 complex network.
use crate::{
    CONDITIONS, Encoder, R, dataset, event_date, geometry_source, group, invalid,
    junction_boundary, junction_hdf, parse_dates, read_series, series_rows,
    source::ProjectSources,
    stock_1d::{BANNER, coordinates, decimal},
    stock_1d_execution::{Section, columns, numeric},
    value,
};
use chrono::NaiveDateTime;
use hdf5_reader::Hdf5File;
use serde_json::Value;
use std::{fmt::Write, fs, path::Path};

pub(crate) const PROFILE: &str = "overflow-complex-gates-7.0.2-1d";

pub(crate) fn require_profile(sources: &ProjectSources, manifest: &Value) -> R<()> {
    if !sources.english
        || sources.sediment_active
        || sources.projection.is_some()
        || sources.gridded_dss.is_some()
        || sources.project.file_name().and_then(|name| name.to_str()) != Some("Overflow.prj")
        || sources.plan_number != "05"
        || sources.geometry_number != "03"
    {
        return Err(invalid("unsupported Overflow complex-network source settings").into());
    }
    for (role, hash) in [
        (
            "project",
            "65806d7859e37384dc0313592ca9f3e0badcae83451fda8f996b6e4464809a69",
        ),
        (
            "plan",
            "ea6cbf4cba986f6b3377f54ca19e2a3f571e33922297729b3046878010ce81dc",
        ),
        (
            "geometry",
            "e61bd949b215a3940bb15d87a5b84af61864fad23b92e0f0dcaf6c1dfabcec4e",
        ),
        (
            "unsteady",
            "2a58448529bb7c6d6efb9c93b1239dea375360d788ad061ff6b6def7fa4c70bd",
        ),
    ] {
        if !crate::project_revision::role_matches(sources, manifest, role, hash) {
            return Err(invalid(&format!("unqualified Overflow p05 {role} revision")).into());
        }
    }
    Ok(())
}

pub(crate) fn require_geometry(schema: &Value, directory: &Path) -> R<()> {
    if geometry_source::schema_fingerprint_with_fill_values(schema, directory)?
        != "5e4da78c5d6a2750deb1a130a5490e9a5f1e7ec15fac0ff230934534e34c937d"
    {
        return Err(
            invalid("Overflow p05 requires its qualified HEC-RAS 7.0.2 geometry cache").into(),
        );
    }
    Ok(())
}

pub(crate) fn fields<const N: usize>(record: &str) -> R<[&str; N]> {
    record
        .split(',')
        .map(str::trim)
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| invalid("unexpected Overflow complex-network record width").into())
}

pub(crate) struct Network<'a> {
    pub(crate) river: &'a str,
    pub(crate) reach: &'a str,
    pub(crate) nodes: Vec<(u8, Section<'a>)>,
    pub(crate) areas: Vec<(&'a str, &'a str)>,
    pub(crate) connection: (&'a str, &'a str),
}

impl<'a> Network<'a> {
    pub(crate) fn read(geometry: &'a str) -> R<Self> {
        let [river, reach] = fields(value(geometry, "River Reach")?)?;
        let (reach_body, storage) = geometry
            .split_once("\nStorage Area=")
            .ok_or_else(|| invalid("missing Overflow storage areas"))?;
        let (storage, connection) = storage
            .split_once("\nConnection=")
            .ok_or_else(|| invalid("missing Overflow storage connection"))?;
        let named_body = |block: &'a str| -> R<(&'a str, &'a str)> {
            let (header, body) = block
                .split_once('\n')
                .ok_or_else(|| invalid("missing Overflow area or connection body"))?;
            let [name, _, _] = fields(header)?;
            Ok((name, body))
        };
        let areas = storage
            .split("\nStorage Area=")
            .map(named_body)
            .collect::<R<Vec<_>>>()?;
        let connection = named_body(connection)?;
        let mut nodes = Vec::new();
        for record in reach_body.split("\nType RM Length L Ch R =").skip(1) {
            let (header, body) = record
                .split_once('\n')
                .ok_or_else(|| invalid("missing Overflow reach node body"))?;
            let [kind, station, left, channel, right] = fields(header)?;
            let kind = kind.parse()?;
            if !matches!(kind, 1 | 5 | 6) {
                return Err(invalid("unsupported Overflow reach node type").into());
            }
            nodes.push((
                kind,
                Section {
                    station,
                    lengths: [left, channel, right],
                    body,
                },
            ));
        }
        if areas.len() != 2
            || nodes.first().map(|node| node.0) != Some(1)
            || nodes.last().map(|node| node.0) != Some(1)
        {
            return Err(invalid("unexpected Overflow complex-network layout").into());
        }
        Ok(Self {
            river,
            reach,
            nodes,
            areas,
            connection,
        })
    }

    pub(crate) fn solver_node(&self, index: usize) -> usize {
        // Initial solver nodes are the storage areas and their sole connection.
        self.areas.len() + 2 + index
    }

    pub(crate) fn area_index(&self, name: &str) -> R<usize> {
        self.areas
            .iter()
            .position(|(area, _)| *area == name)
            .map(|index| index + 1)
            .ok_or_else(|| invalid("missing Overflow storage area").into())
    }

    fn location(&self, text: &str) -> R<usize> {
        let values = text.split(',').map(str::trim).collect::<Vec<_>>();
        let &[river, reach, station, ref extra @ ..] = values.as_slice() else {
            return Err(invalid("invalid Overflow boundary location").into());
        };
        if river != self.river || reach != self.reach || extra.iter().any(|field| !field.is_empty())
        {
            return Err(invalid("invalid Overflow boundary reach").into());
        }
        self.nodes
            .iter()
            .position(|(_, section)| section.station == station)
            .ok_or_else(|| invalid("missing Overflow boundary station").into())
    }

    fn label(&self, index: usize) -> String {
        format!(
            "River: {}  Reach: {}  RS: {}",
            self.river, self.reach, self.nodes[index].1.station
        )
    }
}

struct ScheduledGate<'a> {
    index: usize,
    schedules: Vec<(&'a str, Vec<f32>)>,
}

struct ElevationGate<'a> {
    name: &'a str,
    options: [&'a str; 7],
    areas: [usize; 2],
    diff_flags: [&'a str; 2],
}

struct Event<'a> {
    start: NaiveDateTime,
    end: NaiveDateTime,
    initial_flow: &'a str,
    elevations: Vec<f32>,
    inflow: Vec<f32>,
    slope: &'a str,
    schedules: Vec<ScheduledGate<'a>>,
    elevation_gate: ElevationGate<'a>,
}

fn hourly(body: &str, key: &str, count: usize) -> R<Vec<f32>> {
    let mut data = read_series(body, key)?;
    if data.len() < count || data.iter().any(|value| !value.is_finite() || *value < 0.0) {
        return Err(invalid("invalid Overflow hourly ordinates").into());
    }
    data.truncate(count);
    Ok(data)
}

fn read_scheduled<'a>(
    location: &str,
    body: &'a str,
    count: usize,
    network: &Network<'_>,
) -> R<ScheduledGate<'a>> {
    let index = network.location(location)?;
    if !matches!(network.nodes[index].0, 5 | 6) {
        return Err(invalid("expected Overflow inline or lateral schedule location").into());
    }
    let body = body
        .strip_prefix("Gate Name=")
        .ok_or_else(|| invalid("missing Overflow opening schedules"))?;
    let mut schedules = Vec::new();
    for gate in body.split("\nGate Name=") {
        let (name, record) = gate
            .split_once('\n')
            .ok_or_else(|| invalid("missing Overflow schedule record"))?;
        let name = name.trim();
        let geometry_name = network.nodes[index].1.body.lines().any(|line| {
            line.split_once(',')
                .is_some_and(|(key, _)| key.trim() == name)
        });
        if !geometry_name || !name.is_ascii() || name.len() > 12 {
            return Err(invalid("unknown Overflow scheduled gate").into());
        }
        if value(record, "Gate Time Interval")? != "1HOUR"
            || value(record, "Gate Use DSS")? != "False"
            || value(record, "Gate Use Fixed Start Time")? != "False"
        {
            return Err(invalid("unsupported Overflow gate schedule").into());
        }
        schedules.push((
            name,
            hourly(record.trim_end_matches('\r'), "Gate Openings", count)?,
        ));
    }
    Ok(ScheduledGate { index, schedules })
}

fn read_elevation<'a>(
    location: &str,
    body: &'a str,
    network: &Network<'_>,
) -> R<ElevationGate<'a>> {
    let ["", "", "", "", connection, "", ""] = fields(location)? else {
        return Err(invalid("expected Overflow storage-connection gate").into());
    };
    let [name, high, low, open, close, maximum, minimum, mode, "2"] =
        fields(value(body, "Elev Controlled Gate")?)?
    else {
        return Err(invalid("expected Overflow elevation-difference control").into());
    };
    if connection != network.connection.0
        || !network.connection.1.lines().any(|line| {
            line.split_once(',')
                .is_some_and(|(key, _)| key.trim() == name)
        })
        || fields(value(body, "Elev Controlled Gate Ref")?)? != [""; 6]
    {
        return Err(invalid("unknown Overflow elevation-difference gate or reference").into());
    }
    let [
        first_flag,
        second_flag,
        "",
        "",
        "",
        first,
        "",
        "",
        "",
        second,
    ] = fields(value(body, "Elev Controlled Gate Stage Diff")?)?
    else {
        return Err(invalid("expected Overflow storage-area stage reference").into());
    };
    let zero = |field| if field == "" { "0" } else { numeric(field) };
    Ok(ElevationGate {
        name,
        options: [high, low, open, close, maximum, minimum, mode].map(zero),
        areas: [network.area_index(first)?, network.area_index(second)?],
        diff_flags: [first_flag, second_flag],
    })
}

impl<'a> Event<'a> {
    fn read(plan: &str, flow: &'a str, network: &Network<'_>) -> R<Self> {
        let (start, end) = parse_dates(plan)?;
        let seconds = (end - start).num_seconds();
        if value(flow, "Use Restart")? != "0" || seconds < 0 || seconds % 3600 != 0 {
            return Err(invalid("expected computed hourly Overflow event").into());
        }
        let count = usize::try_from(seconds / 3600)? + 1;
        let (location, initial_flow) = value(flow, "Initial Flow Loc")?
            .rsplit_once(',')
            .ok_or_else(|| invalid("missing Overflow initial flow"))?;
        let initial_flow = initial_flow.trim();
        if network.location(location)? != 0 || !initial_flow.parse::<f32>()?.is_finite() {
            return Err(invalid("invalid Overflow initial flow").into());
        }
        let mut elevations = vec![f32::NAN; network.areas.len()];
        for line in flow
            .lines()
            .filter_map(|line| line.strip_prefix("Initial Storage Elev="))
        {
            let [name, raw] = fields(line)?;
            let index = network.area_index(name)? - 1;
            if elevations[index].is_finite() {
                return Err(invalid("duplicate Overflow initial elevation").into());
            }
            elevations[index] = raw.parse()?;
        }
        if elevations.iter().any(|elevation| !elevation.is_finite()) {
            return Err(invalid("invalid Overflow storage initial elevations").into());
        }
        let blocks = flow
            .split("\nBoundary Location=")
            .skip(1)
            .map(|block| {
                block
                    .split_once('\n')
                    .ok_or_else(|| invalid("missing Overflow boundary settings"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let &[
            (up, inflow),
            (gate1, schedule1),
            (gate2, schedule2),
            (down, normal),
            (conn, control),
        ] = blocks.as_slice()
        else {
            return Err(invalid("unexpected Overflow complex-network boundaries").into());
        };
        if network.location(up)? != 0
            || network.location(down)? + 1 != network.nodes.len()
            || value(inflow, "Interval")? != "1HOUR"
            || value(inflow, "Use DSS")? != "False"
            || value(inflow, "Use Fixed Start Time")? != "False"
            || value(inflow, "Is Critical Boundary")? != "False"
        {
            return Err(invalid("unsupported Overflow inflow or outlet").into());
        }
        let slope = value(normal, "Friction Slope")?;
        let parsed: f32 = slope.parse()?;
        if !parsed.is_finite() || parsed <= 0.0 {
            return Err(invalid("invalid Overflow normal-depth slope").into());
        }
        Ok(Self {
            start,
            end,
            initial_flow,
            elevations,
            inflow: hourly(inflow, "Flow Hydrograph", count)?,
            slope,
            schedules: vec![
                read_scheduled(gate1, schedule1, count, network)?,
                read_scheduled(gate2, schedule2, count, network)?,
            ],
            elevation_gate: read_elevation(conn, control, network)?,
        })
    }
}

pub(crate) fn append(enc: &mut Encoder<'_>, schema: &mut Value, sources: &ProjectSources) -> R<()> {
    let plan = fs::read_to_string(&sources.plan)?;
    let flow = fs::read_to_string(&sources.unsteady)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let network = Network::read(&geometry)?;
    let event = Event::read(&plan, &flow, &network)?;
    junction_hdf::append_plan(enc, schema, sources)?;
    let groups = schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing schema groups"))?;
    let interval = groups
        .iter_mut()
        .find(|item| item["name"] == "/Plan Data/Plan Information")
        .and_then(|item| item["attrs"].as_array_mut())
        .and_then(|attrs| {
            attrs
                .iter_mut()
                .find(|attr| attr["name"] == "Base Output Interval")
        })
        .ok_or_else(|| invalid("missing Overflow base output interval"))?;
    *interval = enc.string(
        "Base Output Interval",
        &[value(&plan, "Mapping Interval")?],
        false,
    )?;
    for category in ["Flow Hydrographs", "Normal Depths"] {
        groups.push(group(&format!("{CONDITIONS}/{category}"), vec![]));
    }
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let datasets = schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing schema datasets"))?;
    let last = network.nodes.len() - 1;
    let last_xs = network.nodes.iter().filter(|node| node.0 == 1).count() - 1;
    let rows = series_rows(&event.inflow, 60, (event.end - event.start).num_seconds())?;
    for (category, index, xs, values, shape) in [
        ("Flow Hydrographs", 0, 0, rows, vec![event.inflow.len(), 2]),
        (
            "Normal Depths",
            last,
            last_xs,
            vec![event.slope.parse()?],
            vec![1],
        ),
    ] {
        let mut attrs = vec![
            enc.i32s(
                "Node Index",
                &[i32::try_from(network.solver_node(index))?],
                false,
            )?,
            enc.string("River", &[network.river], false)?,
            enc.string("Reach", &[network.reach], false)?,
            enc.string("RS", &[network.nodes[index].1.station], false)?,
            coordinates(enc, &file, xs)?,
        ];
        if index == 0 {
            attrs.extend([
                enc.string("Data Type", &["INST-VAL"], false)?,
                enc.string("Interval", &["Days"], false)?,
                enc.string("Start Date", &[&event_date(event.start)], false)?,
                enc.string("End Date", &[&event_date(event.end)], false)?,
            ]);
        }
        let path = format!("{CONDITIONS}/{category}/{}", network.label(index));
        datasets.push(dataset(enc.f32s(&path, &values, Some(shape))?, attrs));
    }
    let initial = "/Event Conditions/Unsteady/Initial Conditions";
    let names = network
        .areas
        .iter()
        .map(|(name, _)| format!("{name:<16}"))
        .collect::<Vec<_>>();
    let names = names.iter().map(String::as_str).collect::<Vec<_>>();
    let count = names.len();
    datasets.extend([
        dataset(
            enc.f32s(
                &format!("{initial}/Storage Area Elevations"),
                &event.elevations,
                Some(vec![count]),
            )?,
            vec![],
        ),
        dataset(
            enc.data(
                &format!("{initial}/Storage Area Fixed"),
                Some(vec![count]),
                "0300100000000100000000000800",
                1,
                &vec![0; count],
            )?,
            vec![],
        ),
        dataset(
            enc.string(&format!("{initial}/Storage Area Names"), &names, true)?,
            vec![],
        ),
    ]);
    Ok(())
}

fn write_series(output: &mut String, values: &[f32]) -> R<()> {
    columns(output, &[&values.len().to_string()])?;
    for (row, chunk) in values.chunks(5).enumerate() {
        let fields = chunk
            .iter()
            .enumerate()
            .flat_map(|(index, value)| [(row * 5 + index).to_string(), decimal(*value)])
            .collect::<Vec<_>>();
        columns(
            output,
            &fields.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    Ok(())
}

fn gates(output: &mut String, network: &Network<'_>, event: &Event<'_>) -> R<()> {
    let groups = event
        .schedules
        .iter()
        .map(|gate| gate.schedules.len())
        .sum::<usize>();
    let points = event
        .schedules
        .iter()
        .flat_map(|gate| gate.schedules.iter())
        .map(|(_, points)| points.len())
        .sum::<usize>();
    columns(
        output,
        &[
            &(groups + 1).to_string(),
            &points.to_string(),
            &(event.schedules.len() + 1).to_string(),
            "0",
        ],
    )?;
    for gate in &event.schedules {
        let station = network.nodes[gate.index].1.station;
        writeln!(
            output,
            "Time Series of Gate Opening Data for:{:<16}{:<16}{station:<8}",
            network.river, network.reach
        )?;
        columns(
            output,
            &[
                &network.solver_node(gate.index).to_string(),
                &gate.schedules.len().to_string(),
                "T",
                "F",
                "F",
            ],
        )?;
        for (name, points) in &gate.schedules {
            writeln!(output, "Gate:{name:<12}")?;
            write_series(output, points)?;
        }
    }
    let gate = &event.elevation_gate;
    let connection = network.connection.0;
    writeln!(
        output,
        "Elevation Controlled Gate Data for:{connection:<16}"
    )?;
    columns(
        output,
        &[&(network.areas.len() + 1).to_string(), "1", "F", "T", "F"],
    )?;
    writeln!(output, "Gate:{:<12}", gate.name)?;
    columns(output, &gate.options)?;
    columns(
        output,
        &[
            "F",
            "T",
            &gate.areas[0].to_string(),
            &gate.areas[1].to_string(),
            gate.diff_flags[0],
            gate.diff_flags[1],
            "F",
            "F",
            "F",
            "F",
        ],
    )?;
    writeln!(output, "{:192}", "")?;
    Ok(())
}

pub(crate) fn boundary(sources: &ProjectSources) -> R<Vec<u8>> {
    let project = fs::read_to_string(&sources.project)?;
    let plan = fs::read_to_string(&sources.plan)?;
    let flow = fs::read_to_string(&sources.unsteady)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let network = Network::read(&geometry)?;
    let event = Event::read(&plan, &flow, &network)?;
    let short = value(&plan, "Short Identifier")?;
    if !short.is_ascii()
        || short.len() > 64
        || value(&plan, "DSS File")? != "dss"
        || value(&plan, "UNET Froude Reduction")? != "False"
    {
        return Err(invalid("unsupported Overflow p05 job settings").into());
    }
    let counts = "       1       1       0       0\n       0       0\n       F\n";
    let mut out = format!(
        "{BANNER}\n{counts}       1\nInitial Conditions Flow Information\n       1        Initial Profile\n"
    );
    columns(
        &mut out,
        &[event.initial_flow, &network.solver_node(0).to_string()],
    )?;
    out.push_str(
        "Flow and Seasonal Roughness Flag (plan)\n       F       F\n       2       0       0\n",
    );
    columns(&mut out, &["3", "0", numeric(event.slope)])?;
    for elevation in &event.elevations {
        columns(&mut out, &[&decimal(*elevation)])?;
    }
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
    out.push_str("Number of Gate Groups and Internal Boundaries with Gates\n");
    gates(&mut out, &network, &event)?;
    out.push_str("Breach Data\n       0\nHydrograph Data\n       1\n       F       F       T       F       F               F\n");
    writeln!(out, "Upstream Flow Hydrograph - {}", network.label(0))?;
    write_series(&mut out, &event.inflow)?;
    out.push_str(" 3.4E+38\n       F       F       F       T       F\nDownstream Normal Depth\n");
    columns(&mut out, &[numeric(event.slope)])?;
    out.push_str(concat!(
        "Internal Observed Stage/Flow Boundaries\n       0\nGround Water Interflows\n       0\n",
        "Old River Diversions\n       F\n",
        "Lateral Inflows, Ungaged Lateral Inflows, Outlet TS, and Observed DSS\n       0       0       0       0\n",
        "Stage and Flow Boundary and Ungaged Areas\n       0       0\n",
        "Time Slicing Parameters\n       F\nHYDROGRAPH LOCATIONS\n",
    ));
    let mut output = vec![
        network.solver_node(0),
        network.solver_node(network.nodes.len() - 1),
    ];
    for (index, node) in network
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, node)| node.0 == 5)
    {
        if index == 0 || index + 1 >= network.nodes.len() {
            return Err(invalid("missing Overflow inline approach sections").into());
        }
        let _ = node;
        output.extend([
            network.solver_node(index - 1),
            network.solver_node(index + 1),
        ]);
    }
    output.sort_unstable();
    output.dedup();
    writeln!(out, " {} ", output.len())?;
    let output = output.iter().map(ToString::to_string).collect::<Vec<_>>();
    for row in output.chunks(10) {
        columns(
            &mut out,
            &row.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    out.push_str("Rules (number of rule sets, number of lookbacks, number of tables)\n       0       0       0\nExtra Commands\n       0\n");
    Ok(out.replace('\n', "\r\n").into_bytes())
}
