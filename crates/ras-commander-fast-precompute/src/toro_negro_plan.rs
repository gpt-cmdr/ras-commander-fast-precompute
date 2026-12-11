//! ScienceBase Toro Negro Lower p08 (Lago El Guineo release) on HEC-RAS 7.0.2.
//!
//! One English-unit reach of 58 cross sections, an upstream flow hydrograph, three
//! point lateral inflows, a downstream normal depth, and a restart startup from the
//! qualified 7.0.2 regeneration of the p01 restart file. The compiled geometry is the
//! native-refreshed cache from the same strict capture; geometry generation is not
//! part of this profile.
use crate::{
    CONDITIONS, Encoder, R,
    critical_boundary::{self, CriticalSetting},
    dataset, event_date, geometry_source, group, invalid, junction_boundary, junction_hdf,
    mixed_flow_execution::Reach,
    parse_dates,
    source::ProjectSources,
    startup_restart::RestartInput,
    stock_1d::BANNER,
    stock_1d_execution::{columns, numeric},
    value,
};
use serde_json::Value;
use std::{fmt::Write, fs, path::Path};

pub(crate) const PROFILE: &str = "sciencebase-toro-negro-lower-7.0.2-1d-restart";

/// Qualified 7.0.2 regeneration of `ToroNegroLowerReach.p01.16AUG1998 1800.rst`.
pub(crate) const RESTART_SHA256: &str =
    "b442c712f455cdf449a5f6b623083fb01b5b3366cfe932cde66b5e544b1424fc";

pub(crate) fn require_profile(sources: &ProjectSources, manifest: &Value) -> R<()> {
    if !sources.english
        || sources.sediment_active
        || sources.projection.is_some()
        || sources.gridded_dss.is_some()
        || sources.project.file_name().and_then(|name| name.to_str())
            != Some("ToroNegroLowerReach.prj")
        || sources.plan_number != "08"
        || sources.geometry_number != "01"
    {
        return Err(invalid("unsupported Toro Negro Lower source settings").into());
    }
    // The single-plan roster and the plan as consumed by the strict capture
    // (RAS Commander sets Write Detailed= 1 before launch).
    for (role, hash) in [
        (
            "project",
            "92cd8856b657e80068b04debea38b4eea596d8cf2395039cb98b16df1201dcd0",
        ),
        (
            "plan",
            "ba88732de8881d65fbae6aacef24bd8188461576cd9660455a2acc1f3166a07e",
        ),
        (
            "geometry",
            "11e8c71909c3c45642de429ca1ad4b364be8c6a462c0a70f30565410fd961ebe",
        ),
        (
            "unsteady",
            "3d0849f304922327fc50eae63fd36db4f9dedc85831e3c451e59652a9e410b69",
        ),
    ] {
        if manifest["inputs"][role]["sha256"] != hash {
            return Err(
                invalid(&format!("unqualified Toro Negro Lower p08 {role} revision")).into(),
            );
        }
    }
    Ok(())
}

pub(crate) fn require_geometry(schema: &Value, directory: &Path) -> R<()> {
    let found = geometry_source::schema_fingerprint_with_fill_values(schema, directory)?;
    if found != GEOMETRY_FINGERPRINT {
        return Err(invalid(&format!(
            "Toro Negro Lower requires its qualified HEC-RAS 7.0.2 geometry cache ({found})"
        ))
        .into());
    }
    Ok(())
}

const GEOMETRY_FINGERPRINT: &str =
    "845d7b31356f0e57c28b8826f664d2ec6aa8de2c7f1abc9ffe911baf191394e6";

/// The restart dependency, recorded in the input manifest and staged in the bundle.
pub(crate) fn restart(sources: &ProjectSources) -> R<RestartInput> {
    RestartInput::resolve(&sources.unsteady, RESTART_SHA256)
}

/// The 4.10 plan predates the mapping interval. Native 7.0.2 then uses 1HOUR for
/// both the HDF base output interval and the `.b##` computation-level card.
pub(crate) fn mapping_interval(plan: &str) -> &str {
    value(plan, "Mapping Interval").unwrap_or("1HOUR")
}

struct Event<'a> {
    minutes: usize,
    inflow: Vec<f32>,
    critical: CriticalSetting,
    initial_flow: &'a str,
    slope: &'a str,
}

impl<'a> Event<'a> {
    fn read(flow: &'a str, reach: &Reach<'_>) -> R<Self> {
        let (location, initial_flow) = value(flow, "Initial Flow Loc")?
            .rsplit_once(',')
            .ok_or_else(|| invalid("missing Toro Negro initial flow"))?;
        if reach.node(location)? != 1 || !initial_flow.trim().parse::<f32>()?.is_finite() {
            return Err(invalid("invalid Toro Negro initial flow").into());
        }
        let mut upstream = None;
        let mut slope = None;
        for block in flow.split("\nBoundary Location=").skip(1) {
            let (line, body) = block.split_once('\n').unwrap_or((block, ""));
            if let Ok(friction) = value(body, "Friction Slope") {
                // 4.10 sources author a bare slope; later releases add ",0".
                let (friction, flag) = friction.split_once(',').unwrap_or((friction, "0"));
                if reach.node(line)? != reach.sections.len()
                    || flag.trim() != "0"
                    || slope.replace(friction.trim()).is_some()
                {
                    return Err(invalid("unsupported Toro Negro normal-depth boundary").into());
                }
            } else if value(body, "Flow Hydrograph").is_ok()
                && (reach.node(line)? != 1 || upstream.replace((line, body)).is_some())
            {
                return Err(invalid("unsupported Toro Negro upstream boundary").into());
            }
        }
        let (line, body) = upstream.ok_or_else(|| invalid("missing Toro Negro inflow"))?;
        let slope = slope.ok_or_else(|| invalid("missing Toro Negro normal depth"))?;
        if !slope.parse::<f32>()?.is_finite() {
            return Err(invalid("invalid Toro Negro friction slope").into());
        }
        if line
            .split(',')
            .map(str::trim)
            .skip(3)
            .any(|item| !item.is_empty())
        {
            return Err(invalid("unsupported Toro Negro upstream location").into());
        }
        Ok(Self {
            minutes: critical_boundary::minutes(value(body, "Interval")?)?,
            inflow: critical_boundary::adjusted_series(body, "Flow Hydrograph")?,
            critical: CriticalSetting::read(body)?,
            initial_flow: initial_flow.trim(),
            slope,
        })
    }
}

fn sources_text(sources: &ProjectSources) -> R<[String; 4]> {
    Ok([
        fs::read_to_string(&sources.project)?,
        fs::read_to_string(&sources.plan)?,
        fs::read_to_string(&sources.geometry)?,
        fs::read_to_string(&sources.unsteady)?,
    ])
}

pub(crate) fn append(enc: &mut Encoder<'_>, schema: &mut Value, sources: &ProjectSources) -> R<()> {
    let [_, plan, geometry, flow] = sources_text(sources)?;
    let reach = Reach::read(&geometry)?;
    let event = Event::read(&flow, &reach)?;
    let restart = restart(sources)?;
    let (start, end) = parse_dates(&plan)?;
    junction_hdf::append_plan(enc, schema, sources)?;
    let groups = schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing plan groups"))?;
    let information = groups
        .iter_mut()
        .find(|item| item["name"] == "/Plan Data/Plan Information")
        .and_then(|item| item["attrs"].as_array_mut())
        .ok_or_else(|| invalid("missing Toro Negro plan information"))?;
    let base = information
        .iter_mut()
        .find(|item| item["name"] == "Base Output Interval")
        .ok_or_else(|| invalid("missing Toro Negro base output interval"))?;
    *base = enc.string("Base Output Interval", &[mapping_interval(&plan)], false)?;
    let parameters = groups
        .iter_mut()
        .find(|item| item["name"] == "/Plan Data/Plan Parameters")
        .and_then(|item| item["attrs"].as_array_mut())
        .ok_or_else(|| invalid("missing Toro Negro plan parameters"))?;
    for (attr, key) in [
        ("1D Partial Inertia Limit", "UNET Froude Limit"),
        ("1D Partial Inertia Power", "UNET Froude Power"),
    ] {
        parameters.push(enc.f32s(attr, &[value(&plan, key)?.parse()?], None)?);
    }
    let initial = groups
        .iter_mut()
        .find(|item| item["name"] == "/Event Conditions/Unsteady/Initial Conditions")
        .ok_or_else(|| invalid("missing Toro Negro initial conditions"))?;
    *initial = restart.hdf_group(enc)?;
    for category in ["Flow Hydrographs", "Normal Depths"] {
        groups.push(group(&format!("{CONDITIONS}/{category}"), vec![]));
    }
    let last = reach.sections.len();
    let rows =
        critical_boundary::day_rows(&event.inflow, event.minutes, (end - start).num_seconds())?;
    let mut inflow_attrs = event
        .critical
        .hdf_attribute(enc)?
        .into_iter()
        .collect::<Vec<_>>();
    inflow_attrs.extend([
        enc.string("Start Date", &[&event_date(start)], false)?,
        enc.string("End Date", &[&event_date(end)], false)?,
        enc.string("Interval", &["Days"], false)?,
        enc.string("Data Type", &["INST-VAL"], false)?,
        enc.i32s("Node Index", &[1], false)?,
        enc.string("River", &[reach.river], false)?,
        enc.string("Reach", &[reach.name], false)?,
        enc.string("RS", &[reach.sections[0].station], false)?,
    ]);
    let slope_attrs = vec![
        enc.i32s("Node Index", &[i32::try_from(last)?], false)?,
        enc.string("River", &[reach.river], false)?,
        enc.string("Reach", &[reach.name], false)?,
        enc.string("RS", &[reach.sections[last - 1].station], false)?,
    ];
    let datasets = schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing geometry datasets"))?;
    datasets.push(dataset(
        enc.f32s(
            &format!("{CONDITIONS}/Flow Hydrographs/{}", reach.label(1)),
            &rows,
            Some(vec![rows.len() / 2, 2]),
        )?,
        inflow_attrs,
    ));
    datasets.push(dataset(
        enc.f32s(
            &format!("{CONDITIONS}/Normal Depths/{}", reach.label(last)),
            &[event.slope.parse()?],
            Some(vec![1]),
        )?,
        slope_attrs,
    ));
    Ok(())
}

pub(crate) fn boundary(sources: &ProjectSources) -> R<Vec<u8>> {
    let [project, plan, geometry, flow] = sources_text(sources)?;
    let reach = Reach::read(&geometry)?;
    let event = Event::read(&flow, &reach)?;
    let restart = restart(sources)?;
    let (start, end) = parse_dates(&plan)?;
    let short = value(&plan, "Short Identifier")?;
    if short.len() > 64
        || !short.is_ascii()
        || value(&plan, "DSS File")? != "dss"
        || value(&plan, "UNET Froude Reduction")? != "True"
        || plan
            .lines()
            .any(|line| line.starts_with("Stage Flow Hydrograph="))
    {
        return Err(invalid("unsupported Toro Negro job identifiers or flow settings").into());
    }
    let counts = "       1       1       0       0\n       0       0\n       T\n";
    let mut out = format!(
        "{BANNER}\n{counts}       1\nInitial Conditions Flow Information\n       1        Initial Profile\n"
    );
    columns(&mut out, &[numeric(event.initial_flow), "1"])?;
    out.push_str(
        "Flow and Seasonal Roughness Flag (plan)\n       F       F\n       2       0       0\n",
    );
    columns(&mut out, &["3", "0", numeric(event.slope)])?;
    writeln!(
        out,
        "{counts}Project Title, Plan Title and Plan ShortID\n{}\n{}\n{short:<64}",
        value(&project, "Proj Title")?,
        value(&plan, "Plan Title")?,
    )?;
    let dss = sources.project.with_extension("dss");
    let dss = dss
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| invalid("invalid Toro Negro DSS output filename"))?;
    junction_boundary::job_control(&mut out, &plan, dss)?;
    writeln!(
        out,
        "Computational Time Window\n  Start Date/Time       = {}\n  End Date/Time         = {}",
        event_date(start),
        event_date(end),
    )?;
    out.push_str(&restart.boundary_records().replace("\r\n", "\n"));
    out.push_str(concat!(
        "Log File Information\n       T-3.4E+38 3.4E+38\n",
        "Computation Level Output\n",
        "       F-3.4E+38 3.4E+38       F       F       F       F       F       F       F       F       F"
    ));
    columns(&mut out, &[mapping_interval(&plan)])?;
    out.push_str("Mixed Flow - Acceleration term reduction based on Froude number\n");
    columns(
        &mut out,
        &[
            "T",
            value(&plan, "UNET Froude Power")?,
            value(&plan, "UNET Froude Limit")?,
            "1",
        ],
    )?;
    out.push_str(concat!(
        "Number of Gate Groups and Internal Boundaries with Gates\n       0       0       0       0\n",
        "Breach Data\n       0\nHydrograph Data\n       1\n",
    ));
    let records = critical_boundary::records(&flow, &geometry, &plan)?;
    let (upstream, laterals) = records
        .split_once("Lateral Inflows, Ungaged Lateral Inflows, Outlet TS, and Observed DSS\n")
        .ok_or_else(|| invalid("missing Toro Negro lateral block"))?;
    out.push_str(upstream);
    out.push_str("       F       F       F       T       F\nDownstream Normal Depth\n");
    columns(&mut out, &[numeric(event.slope)])?;
    out.push_str(concat!(
        "Internal Observed Stage/Flow Boundaries\n       0\n",
        "Ground Water Interflows\n       0\nOld River Diversions\n       F\n",
        "Lateral Inflows, Ungaged Lateral Inflows, Outlet TS, and Observed DSS\n",
    ));
    out.push_str(laterals);
    out.push_str(concat!(
        "Stage and Flow Boundary and Ungaged Areas\n       0       0\n",
        "Time Slicing Parameters\n       F\nHYDROGRAPH LOCATIONS\n",
    ));
    // Without authored output requests, HEC-RAS lists the two boundary nodes.
    writeln!(out, " 2 ")?;
    columns(&mut out, &["1", &reach.sections.len().to_string()])?;
    out.push_str("Rules (number of rule sets, number of lookbacks, number of tables)\n       0       0       0\nExtra Commands\n       0\n");
    Ok(out.replace('\n', "\r\n").into_bytes())
}
