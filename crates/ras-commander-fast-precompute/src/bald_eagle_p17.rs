//! Authored pre-solve boundary data for the stock Bald Eagle 2D-to-1D case.

use crate::{
    CONDITIONS, Encoder, R,
    bald_eagle_1d::{
        self,
        boundary::{node_records, time_rows},
    },
    dataset, event_date, external_faces, geometry_source, group, invalid, junction_boundary,
    junction_hdf, parse_dates, read_series, series_rows,
    sidecar::Sidecars,
    source::{ProjectSources, read_ras_text},
    stock_1d::BANNER,
    stock_1d_execution::{columns, fixed_fields, numeric},
    value, weise_plan,
};
use chrono::NaiveDateTime;
use hdf5_reader::Hdf5File;
use serde_json::Value;
use std::{
    collections::BTreeSet,
    fmt::Write,
    path::{Path, PathBuf},
};

pub(crate) const PROFILE: &str = "bald-eagle-7.0.2-g10-p17";
const AREA: &str = "Upstream2D";
const LINE: &str = "USFlow";
const NODE_TABLE: &str = "/Geometry/GeomPreprocess/Node Info/Node Attributes";
const INITIAL: &str = "/Event Conditions/Unsteady/Initial Conditions";
const BREACH: &str = "/Plan Data/Breach Data";

pub(crate) fn require_profile(sources: &ProjectSources, manifest: &Value) -> R<()> {
    if sources.plan_number != "17"
        || sources.geometry_number != "10"
        || !sources.english
        || sources.sediment_active
        || sources.gridded_dss.is_some()
    {
        return Err(invalid("unsupported p17 2D-to-1D profile").into());
    }
    for (role, hash) in [
        (
            "project",
            "a112974c1216382971d60926aaf5f1d0324a4b3da0fe0309bd58e8d13f61a082",
        ),
        (
            "plan",
            "1d45d712610bb108ea053eaecad11a44e8d5f4e355f51c85d6650e3868a7d0f5",
        ),
        (
            "geometry",
            "ac6d177444aba561790e9c653e1c4a59496bde47f1c6f86671d73a8c480b2496",
        ),
        (
            "unsteady",
            "846bee31cceabe1405a2f63d353d4e90f5c963c04062512067d0b0ccd93e988a",
        ),
        (
            "mapper",
            "3addd19b8a231a3bdd1ffae41f8cce5059745d5080758c29118da061512bca53",
        ),
        (
            "projection",
            "2a9f311e4f888ebb17c49fb71d1152dbc9f993378f38eda19f2fb107944a9cc4",
        ),
    ] {
        if !crate::project_revision::role_matches(sources, manifest, role, hash) {
            return Err(invalid(&format!("unqualified p17 {role} revision")).into());
        }
    }
    Ok(())
}

pub(crate) fn require_geometry(schema: &Value, directory: &Path) -> R<()> {
    let actual = geometry_source::schema_fingerprint_with_fill_values(schema, directory)?;
    if actual != "899cdb6bb9abf850845b0c656c74358e95dd1b8672863a165a5cc8d746015e3f"
        && !crate::provenance_pin::admits(crate::provenance_pin::BALD_EAGLE_P17, schema, directory)?
    {
        return Err(invalid("p17 requires its qualified refreshed 7.0.2 geometry").into());
    }
    Ok(())
}

pub(crate) fn dss_input(sources: &ProjectSources) -> R<(PathBuf, Value)> {
    bald_eagle_1d::signed_dss(
        sources,
        "8620624578666100ceeb119093602fc3929e42822f725597f48eaa30ec47e258",
    )
}

fn fields<const N: usize>(text: &str) -> R<[&str; N]> {
    text.split(',')
        .map(str::trim)
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| invalid("invalid p17 record fields").into())
}

struct Inputs<'a> {
    outlet: [&'a str; 3],
    slope: &'a str,
    inflow: &'a str,
    lateral: [&'a str; 3],
    lateral_data: &'a str,
    breach: [&'a str; 3],
    breach_data: &'a str,
}

impl<'a> Inputs<'a> {
    fn read(plan: &'a str, flow: &'a str) -> R<Self> {
        if value(flow, "Use Restart")? != "0" {
            return Err(invalid("p17 requires computed initial conditions").into());
        }
        let (mut outlet, mut inflow, mut lateral) = (None, None, None);
        for block in flow.split("\nBoundary Location=").skip(1) {
            let (location, body) = block
                .split_once('\n')
                .ok_or_else(|| invalid("missing p17 boundary settings"))?;
            match fields(location)? {
                ["", "", "", "", "", AREA, "", LINE] if inflow.is_none() => inflow = Some(body),
                [r, n, rs, "", "", "", "", ""]
                    if outlet.is_none() && value(body, "Friction Slope").is_ok() =>
                {
                    outlet = Some(([r, n, rs], value(body, "Friction Slope")?));
                }
                [r, n, rs, "", "", "", "", ""]
                    if lateral.is_none() && value(body, "Lateral Inflow Hydrograph").is_ok() =>
                {
                    lateral = Some(([r, n, rs], body));
                }
                _ => return Err(invalid("unrecognized p17 boundary location").into()),
            }
        }
        let (outlet, slope) = outlet.ok_or_else(|| invalid("missing p17 downstream boundary"))?;
        let (lateral, lateral_data) =
            lateral.ok_or_else(|| invalid("missing p17 lateral boundary"))?;
        let inflow = inflow.ok_or_else(|| invalid("missing p17 2D inflow boundary"))?;
        if value(inflow, "Use DSS")? != "False"
            || value(inflow, "Interval")? != "1HOUR"
            || value(inflow, "Is Critical Boundary")? != "False"
            || value(inflow, "Use Fixed Start Time")? != "False"
        {
            return Err(invalid("unsupported p17 inflow schedule").into());
        }
        let mut enabled = plan.split("\nBreach Loc=").skip(1).filter_map(|block| {
            let (line, body) = block.split_once('\n')?;
            match fields(line).ok()? {
                [r, n, rs, "True", ""] => Some(([r, n, rs], body)),
                _ => None,
            }
        });
        let (breach, breach_data) = enabled
            .next()
            .ok_or_else(|| invalid("missing p17 breach"))?;
        if enabled.next().is_some() {
            return Err(invalid("multiple active p17 breaches").into());
        }
        Ok(Self {
            outlet,
            slope,
            inflow,
            lateral,
            lateral_data,
            breach,
            breach_data,
        })
    }
}

fn storage_initials(flow: &str) -> R<Vec<[&str; 2]>> {
    flow.lines()
        .filter_map(|line| line.strip_prefix("Initial Storage Elev="))
        .map(fields)
        .collect()
}

fn append(
    enc: &mut Encoder<'_>,
    schema: &mut Value,
    sources: &ProjectSources,
    file: &Hdf5File,
    plan: &str,
    flow: &str,
    inputs: &Inputs<'_>,
    start: NaiveDateTime,
    end: NaiveDateTime,
) -> R<()> {
    junction_hdf::append_plan_with_output_interval(enc, schema, sources, "Mapping Interval")?;
    weise_plan::append_2d_parameters(enc, plan, schema, &[AREA])?;
    let parameters = schema["groups"]
        .as_array_mut()
        .and_then(|groups| {
            groups
                .iter_mut()
                .find(|g| g["name"] == "/Plan Data/Plan Parameters")
        })
        .and_then(|g| g["attrs"].as_array_mut())
        .ok_or_else(|| invalid("missing p17 plan parameters"))?;
    let only = parameters
        .iter_mut()
        .find(|item| item["name"] == "2D Only")
        .ok_or_else(|| invalid("missing p17 2D Only flag"))?;
    *only = enc.string("2D Only", &["False"], false)?;
    let cores = parameters
        .iter_mut()
        .find(|item| item["name"] == "2D Cores (per mesh)")
        .ok_or_else(|| invalid("missing p17 per-mesh thread count"))?;
    let authored: i32 = value(plan, "UNET D2 Cores")?.parse()?;
    *cores = enc.i32s(
        "2D Cores (per mesh)",
        &[if authored == 0 { 8 } else { authored }],
        true,
    )?;
    let slope: f32 = value(inputs.inflow, "Flow Hydrograph Slope")?.parse()?;
    let data = read_series(inputs.inflow, "Flow Hydrograph")?;
    let rows = series_rows(&data, 60, (end - start).num_seconds())?;
    let faces = external_faces::read_clipped(file, AREA)?
        .remove(LINE)
        .ok_or_else(|| invalid("missing qualified p17 inflow face bindings"))?;
    let node = geometry_source::area_node(file, AREA)?;
    let in_group = format!("{CONDITIONS}/Flow Hydrographs");
    let out_group = format!("{CONDITIONS}/Normal Depths");
    let in_path = format!("{in_group}/2D: {AREA} BCLine: {LINE}");
    let in_attrs = vec![
        enc.string("2D Flow Area", &[AREA], false)?,
        enc.string("BC Line", &[LINE], false)?,
        enc.string("Check TW Stage", &["False"], false)?,
        enc.string("Data Type", &["INST-VAL"], false)?,
        enc.string("Interval", &["Days"], false)?,
        enc.string("Start Date", &[&event_date(start)], false)?,
        enc.string("End Date", &[&event_date(end)], false)?,
        enc.i32s("Node Index", &[node], false)?,
        enc.f32s("EG Slope For Distributing Flow", &[slope], None)?,
        enc.i32s("Face Indexes", &faces.faces, true)?,
        enc.i32s("Face Point Indexes", &faces.points, true)?,
        enc.f32s(
            "Face Fraction",
            &faces.fractions,
            Some(vec![faces.fractions.len()]),
        )?,
    ];
    let [river, reach, rs] = inputs.outlet;
    let out_path = format!("{out_group}/River: {river}  Reach: {reach}  RS: {rs}");
    let outlet = dataset(
        enc.f32s(&out_path, &[inputs.slope.parse()?], Some(vec![1]))?,
        bald_eagle_1d::binding(enc, file, inputs.outlet)?,
    );
    let storages = storage_initials(flow)?;
    let &[[name, elevation], [AREA, _]] = storages.as_slice() else {
        return Err(invalid("unexpected p17 storage and 2D startup inputs").into());
    };
    let storage_name = format!("{name:<16}");
    let [river, reach, rs] = inputs.breach;
    let breach_name = format!("Lateral Structure|{river}|{reach}|{rs}");
    let [_, width, _, left, right, _, _, _, _, _] =
        fields(value(inputs.breach_data, "Breach Geom")?)?;
    schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing p17 HDF groups"))?
        .extend([
            group(&in_group, vec![]),
            group(&out_group, vec![]),
            group(BREACH, vec![]),
        ]);
    schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing p17 HDF datasets"))?
        .extend([
            dataset(
                enc.f32s(&in_path, &rows, Some(vec![rows.len() / 2, 2]))?,
                in_attrs,
            ),
            outlet,
            dataset(
                enc.string(
                    &format!("{INITIAL}/Storage Area Names"),
                    &[&storage_name],
                    true,
                )?,
                vec![],
            ),
            dataset(
                enc.f32s(
                    &format!("{INITIAL}/Storage Area Elevations"),
                    &[elevation.parse()?],
                    Some(vec![1]),
                )?,
                vec![],
            ),
            dataset(
                enc.data(
                    &format!("{INITIAL}/Storage Area Fixed"),
                    Some(vec![1]),
                    "0300100000000100000000000800",
                    1,
                    &[0],
                )?,
                vec![],
            ),
            dataset(
                enc.string(&format!("{BREACH}/Names"), &[&breach_name], true)?,
                vec![],
            ),
            dataset(
                enc.f32s(
                    &format!("{BREACH}/Bottom Widths"),
                    &[width.parse()?],
                    Some(vec![1]),
                )?,
                vec![],
            ),
            dataset(
                enc.f32s(
                    &format!("{BREACH}/Side Slopes"),
                    &[left.parse()?, right.parse()?],
                    Some(vec![1, 2]),
                )?,
                vec![],
            ),
        ]);
    Ok(())
}

fn boundary(
    project: &str,
    plan: &str,
    flow: &str,
    file: &Hdf5File,
    dss: &Path,
    inputs: &Inputs<'_>,
    start: NaiveDateTime,
    end: NaiveDateTime,
) -> R<Vec<u8>> {
    let nodes = file.dataset(NODE_TABLE)?;
    let raw = nodes.read_raw_bytes()?;
    let layout = node_records(&nodes, &raw)?;
    let node = |position: [&str; 3]| -> R<usize> {
        layout
            .iter()
            .position(|row| row[..3] == position)
            .map(|i| i + 1)
            .ok_or_else(|| invalid("missing p17 node binding").into())
    };
    let mut initial = Vec::new();
    for line in flow
        .lines()
        .filter_map(|line| line.strip_prefix("Initial Flow Loc="))
    {
        let [r, n, rs, q] = fields(line)?;
        initial.extend([q.to_owned(), node([r, n, rs])?.to_string()]);
    }
    let count = initial.len() / 2;
    let header = format!("       1{count:>8}       0       0\n       0       0\n       F\n");
    let mut out = format!(
        "{BANNER}\n{header}       1\nInitial Conditions Flow Information\n{count:>8}        Initial Profile\n"
    );
    columns(
        &mut out,
        &initial.iter().map(String::as_str).collect::<Vec<_>>(),
    )?;
    out.push_str("Flow and Seasonal Roughness Flag (plan)\n       F       F\n");
    columns(&mut out, &["3", "0", numeric(inputs.slope)])?;
    let storage_data = storage_initials(flow)?;
    for row in layout.iter().take_while(|row| row[0].is_empty()) {
        let elevation = storage_data
            .iter()
            .find_map(|[name, elevation]| (*name == row[4]).then_some(*elevation))
            .unwrap_or("3.1E+38");
        columns(&mut out, &[numeric(elevation)])?;
    }
    let short = value(plan, "Short Identifier")?;
    writeln!(
        out,
        "{header}Project Title, Plan Title and Plan ShortID\n{}\n{}\n{short:<64}",
        value(project, "Proj Title")?,
        value(plan, "Plan Title")?
    )?;
    junction_boundary::job_control(&mut out, plan, "BaldEagleDamBrk.dss")?;
    let interval = value(plan, "Mapping Interval")?;
    writeln!(
        out,
        "Computational Time Window\n  Start Date/Time       = {}\n  End Date/Time         = {}\nInitial Conditions (use restart file?)\n       F\nLog File Information\n       T-3.4E+38 3.4E+38\nComputation Level Output\n       F-3.4E+38 3.4E+38       F       F       F       F       F       F       F       F       F{interval:>8}",
        event_date(start),
        event_date(end)
    )?;
    out.push_str("Mixed Flow - Acceleration term reduction based on Froude number\n");
    columns(
        &mut out,
        &[
            "F",
            value(plan, "UNET Froude Power")?,
            value(plan, "UNET Froude Limit")?,
            "1",
        ],
    )?;
    out.push_str("Number of Gate Groups and Internal Boundaries with Gates\n       0       0       0       0\nBreach Data\n       1\n");
    write_lateral_breach(&mut out, inputs.breach_data, node(inputs.breach)?)?;
    out.push_str(concat!(
        "Hydrograph Data\n       1\n       F       F       F       T       F\nDownstream Normal Depth\n",
    ));
    columns(&mut out, &[numeric(inputs.slope)])?;
    out.push_str(concat!(
        "Internal Observed Stage/Flow Boundaries\n       0\n",
        "Ground Water Interflows\n       0\nOld River Diversions\n       F\n",
        "Lateral Inflows, Ungaged Lateral Inflows, Outlet TS, and Observed DSS\n       1       0       0       0\n",
    ));
    let start_node = node(inputs.lateral)?;
    let downstream = layout[start_node..]
        .iter()
        .find(|row| row[..2] == inputs.lateral[..2] && row[3] == "Cross Section")
        .ok_or_else(|| invalid("missing p17 downstream lateral node"))?;
    let first = layout
        .iter()
        .position(|row| row[..2] == inputs.lateral[..2] && row[3] == "Cross Section")
        .ok_or_else(|| invalid("missing p17 upstream reach node"))?;
    columns(
        &mut out,
        &[
            &start_node.to_string(),
            &first.to_string(),
            "F",
            "F",
            "",
            "",
            "F",
        ],
    )?;
    let [r, n, rs] = inputs.lateral;
    writeln!(
        out,
        "Lateral Inflow Time Series - River: {r}  Reach: {n}  RS: {rs} to {}",
        downstream[2]
    )?;
    let (step, data) = bald_eagle_1d::series(
        inputs.lateral_data,
        "Lateral Inflow Hydrograph",
        Some(dss),
        start,
        end,
    )?;
    time_rows(&mut out, &data, step, (end - start).num_seconds())?;
    out.push_str(concat!(
        " 3.4E+38\nStage and Flow Boundary and Ungaged Areas\n       0       0\n",
        "Time Slicing Parameters\n       F\nHYDROGRAPH LOCATIONS\n",
    ));
    let mut ids = BTreeSet::from([first + 1, node(inputs.outlet)?]);
    for (i, row) in layout.iter().enumerate() {
        if row[3] == "Bridge" {
            ids.extend([i, i + 2]);
        }
    }
    for line in plan
        .lines()
        .filter_map(|line| line.strip_prefix("Stage Flow Hydrograph="))
    {
        ids.insert(node(fields(line)?)?);
    }
    writeln!(out, " {} ", ids.len())?;
    let values = ids.iter().map(usize::to_string).collect::<Vec<_>>();
    for row in values.chunks(10) {
        columns(
            &mut out,
            &row.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    out.push_str(concat!(
        "Rules (number of rule sets, number of lookbacks, number of tables)\n       0       0       0\n",
        "Extra Commands\n       0\n",
    ));
    Ok(out.replace('\n', "\r\n").into_bytes())
}

pub(crate) fn write_lateral_breach(out: &mut String, b: &str, node_id: usize) -> R<()> {
    let [
        center,
        width,
        bottom,
        left,
        right,
        "False",
        coefficient,
        "",
        hours,
        weir,
    ] = fields(value(b, "Breach Geom")?)?
    else {
        return Err(invalid("unexpected p17 lateral breach geometry").into());
    };
    let (method, mass) = (
        value(b, "Breach Method")?,
        value(b, "Mass Wasting Options")?,
    );
    columns(
        out,
        &[
            &node_id.to_string(),
            center,
            numeric(coefficient),
            "T",
            "F",
            "",
            "",
            "",
            weir,
            method,
            "T",
            "T",
            value(b, "Starting Notch Depth")?,
            mass,
        ],
    )?;
    columns(
        out,
        &[
            width,
            bottom,
            "",
            numeric(left),
            numeric(right),
            "F",
            "T",
            value(b, "Breach User Defined Growth Ratio")?,
        ],
    )?;
    let trigger = value(b, "Breach Start")?
        .split(',')
        .map(str::trim)
        .collect::<Vec<_>>();
    let stage = match trigger.as_slice() {
        &["True", stage, "", "", "False", "", ""]
        | &["True", stage, "", "", "False", "", "", "0"] => stage,
        _ => return Err(invalid("unexpected Bald Eagle lateral breach trigger").into()),
    };
    columns(
        out,
        &[
            stage,
            "0.",
            numeric(hours),
            "",
            "T",
            "F",
            "F",
            "",
            "",
            "F",
            "F",
        ],
    )?;
    let count: usize = value(b, "Breach Progression")?.parse()?;
    columns(out, &[&count.to_string()])?;
    for row in fixed_fields(b, "Breach Progression", count * 2, 10, 8)?.chunks(10) {
        columns(out, row)?;
    }
    Ok(())
}

pub(crate) fn compile(
    enc: &mut Encoder<'_>,
    schema: &mut Value,
    sources: &ProjectSources,
    dss: &Path,
) -> R<Sidecars> {
    let project = read_ras_text(&sources.project)?;
    let plan = read_ras_text(&sources.plan)?;
    let flow = read_ras_text(&sources.unsteady)?;
    let (start, end) = parse_dates(&plan)?;
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let inputs = Inputs::read(&plan, &flow)?;
    append(
        enc, schema, sources, &file, &plan, &flow, &inputs, start, end,
    )?;
    Ok(Sidecars {
        boundary: boundary(&project, &plan, &flow, &file, dss, &inputs, start, end)?,
        execution: crate::bald_eagle_1d_execution::compile(sources)?,
    })
}
