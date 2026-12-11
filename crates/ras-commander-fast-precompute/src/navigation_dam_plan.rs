//! Event datasets and navigation-control boundary records for the stock dams.

use crate::{
    CONDITIONS, Encoder, R, dataset, event_date, geometry_source, group, invalid,
    junction_boundary, junction_hdf, parse_dates,
    pumps_plan::{Location, Nodes, fields, records},
    rule_stock_plan::inline_series,
    source::{ProjectSources, read_ras_text},
    stock_1d::BANNER,
    stock_1d_execution::{columns, fixed_fields, numeric, series_field},
    value,
};
use chrono::NaiveDateTime;
use hdf5_reader::Hdf5File;
use serde_json::{Value, json};
use std::{fmt::Write, path::Path};

pub(crate) const PROFILE: &str = "stock-navigation-dams-7.0.2-1d";

const AUTHORED: &[(&str, &str, [&str; 4], &str)] = &[
    (
        "StPaul.prj",
        "03",
        [
            "5b4e42fda8f9321d12d3be5599823f53fd3ddc0cccc2ca399b0c48f5b1e5d21a",
            "57b7e7de8bafe1c4b903a4cf787ec35ef5d4b6a15f9d4648ab2b9e0e9b70339a",
            "38bc85a3df563baff4ca3c9af3baff23e7152865e8667f981e194e579a0af703",
            "974c011c1ac86c7fc45bf326daa9c373dc96e186f761cae767a783c094d10075",
        ],
        "a6ab45c82d26b5256fa19d25105f22f951c920789c4a7ed26eefc71bcb0e5b79",
    ),
    (
        "ROCK_TEST.prj",
        "02",
        [
            "f0adc2a9434dfe134b58c36113181825c4734c6e1264fb18b196e4d791e6a63c",
            "52cd207bbb4daddfb9b7b14a03837def8354243c1998ee56c2458637a8f151f1",
            "d3cd9776d87fbc644c861a71b28181ffcedd46436fe953b2c5add98554ab655b",
            "90e8c17b52e4e86744f3e3466ebbe3b00240ace54a6a33c291cedf5f842b373d",
        ],
        "4b772b5c1e8b5b04fe4cd188011b0256371e913a22e5b0675a4ea0c3edbc83c2",
    ),
];

pub(crate) fn require_profile(sources: &ProjectSources, manifest: &Value) -> R<()> {
    let model = sources.project.file_name().and_then(|name| name.to_str());
    let roles = ["project", "plan", "geometry", "unsteady"];
    if sources.geometry_number != "02"
        || !sources.english
        || sources.sediment_active
        || sources.projection.is_some()
        || sources.gridded_dss.is_some()
        || !AUTHORED.iter().any(|(name, plan, hashes, _)| {
            model == Some(*name)
                && sources.plan_number == *plan
                && roles
                    .iter()
                    .zip(hashes)
                    .all(|(role, hash)| manifest["inputs"][role]["sha256"] == *hash)
        })
    {
        return Err(invalid("unqualified stock navigation dam model").into());
    }
    Ok(())
}

pub(crate) fn require_geometry(
    schema: &Value,
    directory: &Path,
    sources: &ProjectSources,
) -> R<()> {
    let model = sources.project.file_name().and_then(|name| name.to_str());
    let digest = geometry_source::schema_fingerprint_with_fill_values(schema, directory)?;
    if !AUTHORED.iter().any(|(name, plan, _, hash)| {
        model == Some(*name) && sources.plan_number == *plan && digest == *hash
    }) {
        return Err(
            invalid("stock navigation plan requires its refreshed 7.0.2 geometry cache").into(),
        );
    }
    Ok(())
}

enum Outlet<'a> {
    Rating(Vec<&'a str>),
    Depth(&'a str),
}

struct Event<'a> {
    start: NaiveDateTime,
    end: NaiveDateTime,
    headwater: Location<'a>,
    inflow: Vec<f32>,
    downstream: Location<'a>,
    outlet: Outlet<'a>,
    dams: Vec<(Location<'a>, &'a str)>,
}

fn location(record: &str) -> R<Location<'_>> {
    let mut parts = record.split(',');
    let [Some(river), Some(reach), Some(station)] = [parts.next(), parts.next(), parts.next()]
    else {
        return Err(invalid("missing stock navigation station").into());
    };
    let station = station.get(..8).unwrap_or(station).trim();
    if [river.trim(), reach.trim(), station]
        .iter()
        .any(|name| name.is_empty())
    {
        return Err(invalid("blank stock navigation station").into());
    }
    Ok(Location {
        river: river.trim(),
        reach: reach.trim(),
        station,
    })
}

impl<'a> Event<'a> {
    fn read(plan: &str, flow: &'a str) -> R<Self> {
        if value(flow, "Use Restart")? != "0" {
            return Err(invalid("stock navigation requires computed initial conditions").into());
        }
        let (start, end) = parse_dates(plan)?;
        let mut headwater = None;
        let mut outlet = None;
        let mut dams = Vec::new();
        for block in flow.split("\nBoundary Location=").skip(1) {
            let (record, body) = block
                .split_once('\n')
                .ok_or_else(|| invalid("invalid stock navigation boundary"))?;
            let place = location(record)?;
            if records(body, "Flow Hydrograph").next().is_some() && headwater.is_none() {
                if value(body, "Interval")? != "6HOUR" {
                    return Err(invalid("unqualified stock navigation flow interval").into());
                }
                let duration = (end - start).num_seconds();
                let bracket = 6 * 3600;
                let duration = ((duration + bracket - 1) / bracket) * bracket;
                headwater = Some((place, inline_series(body, "Flow Hydrograph", duration)?));
            } else if records(body, "Navigation Dam").next().is_some() {
                dams.push((place, body));
            } else if let Some(slope) = records(body, "Friction Slope").next()
                && outlet.is_none()
            {
                outlet = Some((place, Outlet::Depth(slope)));
            } else if let Some(count) = records(body, "Rating Curve").next()
                && outlet.is_none()
            {
                if ["Use DSS", "Use Fixed Start Time", "Is Critical Boundary"]
                    .iter()
                    .any(|key| value(body, key).ok() != Some("False"))
                {
                    return Err(invalid("unqualified stock navigation rating source").into());
                }
                let count = count.parse::<usize>()?;
                outlet = Some((
                    place,
                    Outlet::Rating(fixed_fields(body, "Rating Curve", count * 2, 10, 8)?),
                ));
            } else {
                return Err(invalid("unqualified stock navigation boundary").into());
            }
        }
        if dams.is_empty() {
            return Err(invalid("expected stock navigation control structure").into());
        }
        let (downstream, outlet) =
            outlet.ok_or_else(|| invalid("missing stock navigation outlet"))?;
        let (headwater, inflow) =
            headwater.ok_or_else(|| invalid("missing stock navigation inflow"))?;
        Ok(Self {
            start,
            end,
            headwater,
            inflow,
            downstream,
            outlet,
            dams,
        })
    }
}

fn label(place: Location<'_>) -> String {
    format!(
        "River: {}  Reach: {}  RS: {}",
        place.river, place.reach, place.station
    )
}

pub(crate) fn append(enc: &mut Encoder<'_>, schema: &mut Value, sources: &ProjectSources) -> R<()> {
    let plan = read_ras_text(&sources.plan)?;
    let flow = read_ras_text(&sources.unsteady)?;
    let event = Event::read(&plan, &flow)?;
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let nodes = Nodes::read(&file)?;
    junction_hdf::append_plan_with_output_interval(enc, schema, sources, "Mapping Interval")?;

    let (category, values, shape) = match event.outlet {
        Outlet::Rating(terms) => (
            "Rating Curves",
            terms
                .iter()
                .map(|term| term.parse::<f32>())
                .collect::<Result<Vec<_>, _>>()?,
            vec![terms.len() / 2, 2],
        ),
        Outlet::Depth(slope) => ("Normal Depths", vec![slope.parse()?], vec![1]),
    };
    schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing stock navigation HDF groups"))?
        .extend([
            group(&format!("{CONDITIONS}/Flow Hydrographs"), vec![]),
            group(&format!("{CONDITIONS}/{category}"), vec![]),
        ]);
    let datasets = schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing stock navigation HDF datasets"))?;
    for (category, place, data, shape) in [
        (
            "Flow Hydrographs",
            event.headwater,
            event.inflow.as_slice(),
            vec![event.inflow.len() / 2, 2],
        ),
        (category, event.downstream, values.as_slice(), shape),
    ] {
        let node = nodes.lookup(place, "Cross Section")?;
        let mut attrs = vec![
            enc.i32s("Node Index", &[i32::try_from(node)?], false)?,
            enc.string("River", &[place.river], false)?,
            enc.string("Reach", &[place.reach], false)?,
            enc.string("RS", &[place.station], false)?,
        ];
        if category == "Flow Hydrographs" {
            attrs.extend([
                enc.string("Data Type", &["INST-VAL"], false)?,
                enc.string("Interval", &["Days"], false)?,
                enc.string("Start Date", &[&event_date(event.start)], false)?,
                enc.string("End Date", &[&event_date(event.end)], false)?,
            ]);
        }
        datasets.push(dataset(
            enc.f32s(
                &format!("{CONDITIONS}/{category}/{}", label(place)),
                data,
                Some(shape),
            )?,
            attrs,
        ));
    }
    append_observed(enc, schema, sources, &flow, &nodes)
}

fn observed_dataset(
    enc: &mut Encoder<'_>,
    path: &str,
    count: usize,
    width: usize,
    dtype: &str,
    data: &[u8],
    attrs: Vec<Value>,
    chunk: usize,
) -> R<Value> {
    let mut item = dataset(
        enc.data(path, Some(vec![count]), dtype, width, data)?,
        attrs,
    );
    item["chunks"] = json!([chunk]);
    item["max_shape"] = json!([u64::MAX]);
    item["deflate"] = json!(1);
    item["shuffle"] = json!(false);
    Ok(item)
}

fn append_observed(
    enc: &mut Encoder<'_>,
    schema: &mut Value,
    sources: &ProjectSources,
    flow: &str,
    nodes: &Nodes,
) -> R<()> {
    let Some((_, observation)) = flow.split_once("\nObserved DSS Loc=") else {
        return Ok(());
    };
    let (record, body) = observation
        .split_once('\n')
        .ok_or_else(|| invalid("missing navigation observation"))?;
    let place = location(record)?;
    nodes.lookup(place, "Cross Section")?;
    let filename = value(body, "Observed DSS Filename")?;
    let source = Path::new(filename);
    if source.file_name().and_then(|name| name.to_str()) != Some(filename)
        || value(body, "Observed DSS Dn Dist")? != "0"
        || records(body, "Observed DSS Loc").next().is_some()
    {
        return Err(invalid("unqualified stock navigation observation").into());
    }
    let parent = sources
        .project
        .parent()
        .ok_or_else(|| invalid("missing navigation source folder"))?;
    for entry in std::fs::read_dir(parent)? {
        if entry?
            .file_name()
            .to_str()
            .is_some_and(|candidate| candidate.eq_ignore_ascii_case(filename))
        {
            return Err(invalid("stock navigation observed DSS samples require an independently qualified decoder path").into());
        }
    }
    let path = value(body, "Observed DSS Pathname")?
        .split('/')
        .collect::<Vec<_>>();
    let ["", a, b, "ELEV", _, e, f, ""] = path.as_slice() else {
        return Err(invalid("invalid navigation observed stage path").into());
    };
    let dss_path = format!("/{a}/{b}/ELEV//{e}/{f}/");
    let name = format!("{}, {} ({})", place.river, place.reach, place.station);
    let label = format!("XS: {name}");
    let base = "/Event Conditions/Observed Data";
    let stage = format!("{base}/Stage");
    let groups = schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing observed HDF groups"))?;
    groups.extend([
        group(base, vec![]),
        group(
            &stage,
            vec![enc.string("Data Type", &["Time Series"], false)?],
        ),
    ]);
    let mut location_record = Vec::new();
    for (value, width) in [("XS", 16), (name.as_str(), 35), (label.as_str(), 35)] {
        if value.len() > width || !value.is_ascii() {
            return Err(invalid("invalid stock navigation observation name").into());
        }
        location_record.extend(value.as_bytes());
        location_record.resize(location_record.len() + width - value.len(), 0);
    }
    const ATTRIBUTES: &str = "030016030000560000005479706500000000000000000000000000000000000000000000000000000000000000000000000013000000100000004e616d650000000010000000000000000000000000000000000000000000000000000000000000001300000023000000446174617365740033000000000000000000000000000000000000000000000000000000000000001300000023000000";
    const SAMPLES: &str = "0300160300002200000044617465000000000000000000000000000000000000000000000000000000000000000000000000130000001600000053696d756c6174696f6e2054696d6500160000000000000000000000000000000000000000000000000000000000000011203f000800000000004000340b0034ff03000056616c75650000001e0000000000000000000000000000000000000000000000000000000000000011201f000400000000002000170800177f000000";
    let attrs = vec![
        enc.string("Source", &["DSS"], false)?,
        enc.string("DSS Filename", &[filename], false)?,
        enc.string("DSS Pathname", &[&dss_path], false)?,
    ];
    schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing observed HDF dataset list"))?
        .extend([
            observed_dataset(
                enc,
                &format!("{stage}/Attributes"),
                1,
                86,
                ATTRIBUTES,
                &location_record,
                vec![],
                1,
            )?,
            observed_dataset(
                enc,
                &format!("{stage}/{label}"),
                0,
                34,
                SAMPLES,
                &[],
                attrs,
                100,
            )?,
        ]);
    Ok(())
}

pub(crate) fn write_control(
    out: &mut String,
    nodes: &Nodes,
    place: Location<'_>,
    body: &str,
) -> R<usize> {
    let nav = nodes.lookup(place, "Inline Weir")?;
    let terms = fields(value(body, "Navigation Dam")?);
    let [
        limit,
        control,
        discharge,
        tolerance,
        opening,
        closing,
        mode @ ("0" | "2" | "3"),
        depth,
    ] = terms.as_slice()
    else {
        return Err(invalid("unsupported stock navigation state").into());
    };
    let option = mode.parse::<usize>()?;
    let sft = value(body, "Navigation Dam SFT")?.parse::<usize>()?;
    let monitor = nodes.lookup(
        location(value(body, "Navigation Dam Flow Monitor RRR")?)?,
        "Cross Section",
    )?;
    writeln!(
        out,
        "Navigation Dam Data for: {:<16}{:<16}{:<8}",
        place.river, place.reach, place.station
    )?;
    columns(out, &[&nav.to_string(), &(option + 1).to_string()])?;
    columns(
        out,
        &[
            &option.max(1).to_string(),
            &sft.to_string(),
            numeric(discharge),
            numeric(limit),
            numeric(control),
            "T",
            "T",
            numeric(tolerance),
            numeric(depth),
            "1",
            "",
            "",
            "",
            "",
        ],
    )?;
    columns(out, &[&monitor.to_string()])?;
    columns(out, &[numeric(opening), numeric(closing)])?;
    if sft > 0 {
        let rows = body
            .lines()
            .skip_while(|row| !row.starts_with("Navigation Dam SFT="))
            .skip(1)
            .collect::<Vec<_>>();
        let mut values = Vec::new();
        let rows_per_axis = sft.div_ceil(10);
        for axis in rows.chunks(rows_per_axis).take(3) {
            let values_for_axis = axis
                .iter()
                .flat_map(|row| row.as_bytes().chunks(8))
                .take(sft)
                .map(|field| std::str::from_utf8(field).map(str::trim))
                .collect::<Result<Vec<_>, _>>()?;
            if values_for_axis.len() != sft {
                return Err(invalid("invalid stock navigation regulating table").into());
            }
            values.push(values_for_axis);
        }
        if values.len() != 3 {
            return Err(invalid("missing stock navigation regulating table").into());
        }
        for index in (0..sft).step_by(3) {
            let packed = (index..(index + 3).min(sft))
                .flat_map(|k| {
                    [
                        numeric(values[0][k]),
                        numeric(values[1][k]),
                        numeric(values[2][k]),
                    ]
                })
                .collect::<Vec<_>>();
            columns(out, &packed)?;
        }
    }
    for key in [
        "Navigation Dam CP Hinge Point",
        "Navigation Dam CP Min Pool",
        "Navigation Dam CP Max Pool",
    ] {
        let terms = fields(value(body, key)?);
        if terms.iter().all(|value| value.is_empty()) {
            continue;
        }
        if terms.len() != 15 || terms.iter().any(|v| v.parse::<f32>().is_err()) {
            return Err(invalid("unqualified stock navigation pool profile").into());
        }
        let node = if key == "Navigation Dam CP Hinge Point" {
            nodes.lookup(
                location(value(body, "Navigation Dam Hinge Point RRR")?)?,
                "Cross Section",
            )?
        } else {
            nav - 1
        };
        columns(out, &[&node.to_string()])?;
        for row in terms.chunks(9) {
            columns(out, &row.iter().map(|val| numeric(val)).collect::<Vec<_>>())?;
        }
    }
    Ok(nav)
}

pub(crate) fn boundary(sources: &ProjectSources) -> R<Vec<u8>> {
    let project = read_ras_text(&sources.project)?;
    let plan = read_ras_text(&sources.plan)?;
    let flow = read_ras_text(&sources.unsteady)?;
    let event = Event::read(&plan, &flow)?;
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let nodes = Nodes::read(&file)?;
    let upstream = nodes.lookup(event.headwater, "Cross Section")?;
    let downstream = nodes.lookup(event.downstream, "Cross Section")?;
    let initial_flows = records(&flow, "Initial Flow Loc").collect::<Vec<_>>();
    let [initial_flow] = initial_flows.as_slice() else {
        return Err(invalid("unqualified stock navigation initial flows").into());
    };
    let initial = fields(initial_flow);
    let [_, _, _, initial_flow] = initial.as_slice() else {
        return Err(invalid("invalid stock navigation initial flow").into());
    };
    if nodes.lookup(location(initial_flows[0])?, "Cross Section")? != upstream {
        return Err(invalid("stock navigation initial flow must bind to headwater").into());
    }
    let rating = usize::from(matches!(event.outlet, Outlet::Rating(_)));
    let stages = records(&flow, "Initial RRR Elev").collect::<Vec<_>>();
    let mut counts = String::new();
    columns(
        &mut counts,
        &["1", "1", &rating.to_string(), &stages.len().to_string()],
    )?;
    counts.push_str("       0       0\n       F\n");
    let mut out = format!(
        "{BANNER}\n{counts}       1\nInitial Conditions Flow Information\n       1        Initial Profile\n"
    );
    columns(&mut out, &[numeric(initial_flow), &upstream.to_string()])?;
    out.push_str("Flow and Seasonal Roughness Flag (plan)\n       F       F\nSet WS Elevations\n");
    for row in stages {
        let stage = fields(row);
        let [_, _, _, value] = stage.as_slice() else {
            return Err(invalid("malformed stock navigation initial stage").into());
        };
        columns(
            &mut out,
            &[&nodes.lookup(location(row)?, "Cross Section")?.to_string()],
        )?;
        columns(&mut out, &["3", numeric(value)])?;
    }
    out.push_str("       2       0       0\n");
    match &event.outlet {
        Outlet::Depth(slope) => columns(&mut out, &["3", "0", numeric(slope)])?,
        Outlet::Rating(pairs) => {
            columns(&mut out, &["4"])?;
            columns(&mut out, &[&(pairs.len() / 2).to_string()])?;
            for column in [1, 0] {
                let values = pairs
                    .iter()
                    .skip(column)
                    .step_by(2)
                    .copied()
                    .collect::<Vec<_>>();
                for row in values.chunks(10) {
                    columns(&mut out, row)?;
                }
            }
        }
    };
    let short = value(&plan, "Short Identifier")?;
    let stem = sources
        .project
        .file_stem()
        .and_then(|name| name.to_str())
        .ok_or_else(|| invalid("missing stock navigation project stem"))?;
    if short.len() > 64 || !short.is_ascii() || value(&plan, "DSS File")? != "dss" {
        return Err(invalid("invalid stock navigation plan identifier or DSS file").into());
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
        "Initial Conditions (use restart file?)\n       F\nLog File Information\n       T-3.4E+38 3.4E+38\n",
        "Computation Level Output\n       F-3.4E+38 3.4E+38       F       F       F       F       F       F       F       F       F   1HOUR\n",
        "Mixed Flow - Acceleration term reduction based on Froude number\n",
    ));
    columns(
        &mut out,
        &[
            if value(&plan, "UNET Froude Reduction")? == "False" {
                "F"
            } else {
                "T"
            },
            value(&plan, "UNET Froude Power")?,
            value(&plan, "UNET Froude Limit")?,
            "1",
        ],
    )?;
    out.push_str("Number of Gate Groups and Internal Boundaries with Gates\n");
    columns(&mut out, &["0", "0", "0", &event.dams.len().to_string()])?;
    let mut requested = vec![upstream, downstream];
    for (place, body) in event.dams {
        let node = write_control(&mut out, &nodes, place, body)?;
        requested.extend([node - 1, node + 1]);
    }
    out.push_str("Breach Data\n       0\nHydrograph Data\n       1\n");
    writeln!(
        out,
        "       F       F       T       F       F               F\nUpstream Flow Hydrograph - {}",
        label(event.headwater)
    )?;
    columns(&mut out, &[&(event.inflow.len() / 2).to_string()])?;
    for row in event.inflow.chunks(10) {
        for sample in row.chunks_exact(2) {
            let hours = (f64::from(sample[0]) * 24.0).round();
            write!(out, "{hours:>8}{}", series_field(sample[1])?)?;
        }
        out.push('\n');
    }
    out.push_str(" 3.4E+38\n");
    match event.outlet {
        Outlet::Depth(slope) => {
            out.push_str("       F       F       F       T       F\nDownstream Normal Depth\n");
            columns(&mut out, &[numeric(slope)])?;
        }
        Outlet::Rating(pairs) => {
            out.push_str("       F       F       F       F       T\nDownstream Rating Curve\n");
            columns(&mut out, &[&(pairs.len() / 2).to_string()])?;
            for row in pairs.chunks(10) {
                columns(&mut out, row)?;
            }
        }
    }
    out.push_str(concat!(
        "Internal Observed Stage/Flow Boundaries\n       0\nGround Water Interflows\n       0\nOld River Diversions\n       F\n",
        "Lateral Inflows, Ungaged Lateral Inflows, Outlet TS, and Observed DSS\n       0       0       0       0\n",
        "Stage and Flow Boundary and Ungaged Areas\n       0       0\nTime Slicing Parameters\n       F\nHYDROGRAPH LOCATIONS\n",
    ));
    for station in records(&plan, "Stage Flow Hydrograph") {
        requested.push(nodes.lookup(location(station)?, "Cross Section")?);
    }
    requested.sort_unstable();
    requested.dedup();
    writeln!(out, " {} ", requested.len())?;
    for row in requested.chunks(10) {
        let numbers = row.iter().map(usize::to_string).collect::<Vec<_>>();
        columns(
            &mut out,
            &numbers.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    out.push_str("Rules (number of rule sets, number of lookbacks, number of tables)\n       0       0       0\nExtra Commands\n       0\n");
    Ok(out.replace('\n', "\r\n").into_bytes())
}
