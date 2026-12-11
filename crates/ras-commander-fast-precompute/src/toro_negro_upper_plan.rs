//! ScienceBase Toro Negro Upper p05 (Lago El Guineo release) on HEC-RAS 7.0.2.
//!
//! One English-unit reach of 295 cross sections and one inline structure (a user-curve
//! gate under a flat crest, node 104), an upstream flow hydrograph, a downstream stage
//! hydrograph, one point lateral inflow, an hourly gate schedule, and a computed
//! (`Use Restart= 0`) startup that writes its restart file at the end of the run.
//!
//! # Status: pinned to one strict one-core capture
//!
//! Every text-derived product here is built from the plan and model text and unit-tested
//! against synthetic text. The pins below come from the strict one-core 7.0.2 pre-solve
//! capture (the evidence index in `docs/equivalence.md` lists its receipt),
//! and `harness/compare_bundle.py` reports an exact match under `DEFAULT_ALLOWLIST`
//! (see [`PARITY_RECEIPT`]). The layout decisions were first derived from the 2026-12-01
//! full native 7.0.2 run of the same plan (development reference only) and are confirmed
//! by that match.
//!
//! # Pins
//!
//! The four constants below were `PENDING-NATIVE(TU05)` until that capture. While one is
//! `None` the profile refuses with the typed pending refusal (see [`pending_pin`]).
use crate::{
    CONDITIONS, Encoder, R,
    bald_eagle_1d::boundary::time_rows,
    contexp_plan::{Reach, fields},
    critical_boundary::{self, CriticalSetting},
    dataset, event_date,
    gate_user_curve::UserCurveGate,
    geometry_source, group, inline_crest_envelope, invalid, junction_boundary,
    junction_execution::{intersection, polylines, table_attributes},
    junction_hdf,
    mixed_flow_execution::normalize_manning,
    parse_dates, read_series,
    source::ProjectSources,
    stock_1d::BANNER,
    stock_1d_execution::{Section, columns, cross_section, fixed_fields, node_header, numeric},
    toro_negro_plan::mapping_interval,
    value,
};
use chrono::NaiveDateTime;
use hdf5_reader::Hdf5File;
use serde_json::Value;
use std::{fmt::Write, fs, path::Path};

pub(crate) const PROFILE: &str = "sciencebase-toro-negro-upper-7.0.2-1d";

/// Start of every refusal that only the missing native capture can lift.
pub const PENDING_NATIVE_PREFIX: &str = "pending native capture (TU05):";

/// The raw ScienceBase `RioToroNegroUpperReach.prj` (4af09eb8...). The capture consumed a
/// project file trimmed to the selected plan's roster (018df60b...); that variant is admitted
/// through the `project_revision::QUALIFIED` row for plan `05`, whose canonical SHA-256 is the
/// same for both files. The profile reads only the project file name and units from the
/// `.prj`, so the raw ScienceBase file and the trimmed capture file build identical bundles.
pub(crate) const PROJECT_REVISION_PIN: Option<&str> =
    Some("4af09eb887ad14df625eb420a6fcaf4ab80fcc901ae81ba1b1be2446947bc11c");
/// Plan, geometry and unsteady SHA-256 as the capture consumed them (`inputs_sha256` of the
/// capture record). The authored plan already carried `Write Detailed= 1`, so the plan hash
/// equals the ScienceBase file and the one-core staging changed nothing (`UNET D1 Cores= 1`).
pub(crate) const QUALIFIED_INPUT_HASHES: Option<[&str; 3]> = Some([
    "92764e28145e81069327f8f1f23d9f42cc8010650fd20cf6e2ffae7221e605c2",
    "0bc1eb5954306e7309e57a19fd5329f16120cece8701846245e1df15884124b6",
    "a4f4cac53cc7056125bde9f2b84bff0e3752b572dab5e2cb4a991e15f661a681",
]);
/// `geometry_source::schema_fingerprint_with_fill_values` of the capture's native-refreshed
/// geometry cache (`RioToroNegroUpperReach.g01.hdf`, file SHA-256 ef478e4e...).
pub(crate) const GEOMETRY_CACHE_FINGERPRINT: Option<&str> =
    Some("4abfd29495173016ab4540ab97a8f6bcf6b7b93d5179770a1e2f23ed37000c12");
/// The `compare_bundle.py` parity receipt (`p05.tmp.hdf`, `b05`, `x01` exact under
/// `DEFAULT_ALLOWLIST`) that justifies removing the refusal.
pub(crate) const PARITY_RECEIPT: Option<&str> = Some(
    "compare_bundle.py DEFAULT_ALLOWLIST (harness at efb26b9, container_only rule), --host-processors 1: p05.tmp.hdf (native 909a921a, 105 datasets, no differences outside the allowlist), b05 d5a486a9 and x01 5fd6b630 byte-identical, against the one-core capture of that plan (receipt SHA-256 in docs/equivalence.md)",
);

/// The first pin that is not yet recorded, in the order the refusal reports them.
pub(crate) fn pending_pin() -> Option<&'static str> {
    [
        (
            PROJECT_REVISION_PIN.is_none(),
            "the project revision pin (raw and canonical .prj SHA-256 and a project_revision::QUALIFIED row)",
        ),
        (
            QUALIFIED_INPUT_HASHES.is_none(),
            "the plan, geometry and unsteady SHA-256 as consumed by the capture",
        ),
        (
            GEOMETRY_CACHE_FINGERPRINT.is_none(),
            "the native-refreshed geometry cache fingerprint",
        ),
        (
            PARITY_RECEIPT.is_none(),
            "the compare_bundle.py parity receipt for p05.tmp.hdf, b05 and x01",
        ),
    ]
    .into_iter()
    .find_map(|(missing, pin)| missing.then_some(pin))
}

fn pending(pin: &str) -> Box<dyn std::error::Error> {
    invalid(&format!(
        "{PENDING_NATIVE_PREFIX} {pin} is not recorded; the Toro Negro Upper p05 profile stays unqualified until the strict native pre-solve capture is compared"
    ))
    .into()
}

fn sources_text(sources: &ProjectSources) -> R<[String; 4]> {
    Ok([
        fs::read_to_string(&sources.project)?,
        fs::read_to_string(&sources.plan)?,
        fs::read_to_string(&sources.geometry)?,
        fs::read_to_string(&sources.unsteady)?,
    ])
}

pub(crate) fn require_profile(sources: &ProjectSources, manifest: &Value) -> R<()> {
    if !sources.english
        || sources.sediment_active
        || sources.projection.is_some()
        || sources.gridded_dss.is_some()
        || sources.project.file_name().and_then(|name| name.to_str())
            != Some("RioToroNegroUpperReach.prj")
        || sources.plan_number != "05"
        || sources.geometry_number != "01"
    {
        return Err(invalid("unsupported Toro Negro Upper source settings").into());
    }
    // Structural checks on the model text come first, so a changed model reports its own
    // unsupported feature rather than the missing pin.
    let [_, plan, geometry, flow] = sources_text(sources)?;
    Model::read(&plan, &geometry, &flow)?;
    qualify(sources, manifest)
}

/// Compares every recorded pin, then reports the first one still missing.
fn qualify(sources: &ProjectSources, manifest: &Value) -> R<()> {
    if let Some(pin) = PROJECT_REVISION_PIN
        && !crate::project_revision::role_matches(sources, manifest, "project", pin)
    {
        return Err(invalid("unqualified Toro Negro Upper p05 project revision").into());
    }
    if let Some(hashes) = QUALIFIED_INPUT_HASHES {
        for (role, hash) in ["plan", "geometry", "unsteady"].into_iter().zip(hashes) {
            if !crate::project_revision::role_matches(sources, manifest, role, hash) {
                return Err(
                    invalid(&format!("unqualified Toro Negro Upper p05 {role} revision")).into(),
                );
            }
        }
    }
    pending_pin().map_or(Ok(()), |pin| Err(pending(pin)))
}

pub(crate) fn require_geometry(schema: &Value, directory: &Path) -> R<()> {
    let Some(pin) = GEOMETRY_CACHE_FINGERPRINT else {
        return Err(pending("the native-refreshed geometry cache fingerprint"));
    };
    let found = geometry_source::schema_fingerprint_with_fill_values(schema, directory)?;
    if found != pin {
        return Err(invalid(&format!(
            "Toro Negro Upper requires its qualified HEC-RAS 7.0.2 geometry cache ({found})"
        ))
        .into());
    }
    Ok(())
}

fn check_plan(plan: &str) -> R<()> {
    let short = value(plan, "Short Identifier")?;
    if short.len() > 64
        || !short.is_ascii()
        || value(plan, "DSS File")? != "dss"
        || value(plan, "UNET Froude Reduction")? != "True"
        || plan
            .lines()
            .any(|line| line.trim_end().starts_with("Stage Flow Hydrograph="))
    {
        return Err(
            invalid("unsupported Toro Negro Upper job identifiers or flow settings").into(),
        );
    }
    // `Breach Data 0` is the only qualified breach record.
    if let Ok(breach) = value(plan, "Breach Loc")
        && breach.rsplit(',').next().map(str::trim) != Some("False")
    {
        return Err(invalid("unsupported Toro Negro Upper breach plan").into());
    }
    Ok(())
}

struct Event<'a> {
    start: NaiveDateTime,
    end: NaiveDateTime,
    /// `(authored flow, node)` for each initial flow location, upstream first.
    initial: [(&'a str, usize); 2],
    inflow: Vec<f32>,
    minutes: usize,
    critical: CriticalSetting,
    stage: Vec<f32>,
    openings: Vec<f32>,
}

fn boundary_checks(body: &str) -> R<()> {
    for (key, expected) in [("Use DSS", "False"), ("Use Fixed Start Time", "False")] {
        if value(body, key)? != expected {
            return Err(invalid(&format!("unsupported Toro Negro Upper boundary {key}")).into());
        }
    }
    Ok(())
}

impl<'a> Event<'a> {
    fn read(plan: &str, flow: &'a str, reach: &Reach<'_>, gate: &UserCurveGate<'_>) -> R<Self> {
        let (start, end) = parse_dates(plan)?;
        let seconds = (end - start).num_seconds();
        if value(flow, "Use Restart")? != "0" || seconds <= 0 || seconds % 3600 != 0 {
            return Err(invalid("expected a computed hourly Toro Negro Upper event").into());
        }
        let last = reach.nodes.len();
        let initial = flow
            .lines()
            .filter_map(|line| line.strip_prefix("Initial Flow Loc="))
            .map(|record| {
                let (location, discharge) = record
                    .rsplit_once(',')
                    .ok_or_else(|| invalid("missing Toro Negro Upper initial flow"))?;
                let discharge = discharge.trim();
                if !discharge.parse::<f32>().is_ok_and(f32::is_finite) {
                    return Err(invalid("invalid Toro Negro Upper initial flow").into());
                }
                Ok((discharge, reach.node(location)?))
            })
            .collect::<R<Vec<_>>>()?;
        let &[first, second] = initial.as_slice() else {
            return Err(invalid("expected two Toro Negro Upper initial flow locations").into());
        };
        if first.1 != 1 || second.1 != last {
            return Err(invalid("unsupported Toro Negro Upper initial flow locations").into());
        }

        let (mut upstream, mut stage, mut lateral, mut gate_block) = (None, None, 0, None);
        for block in flow.split("\nBoundary Location=").skip(1) {
            let (location, body) = block
                .split_once('\n')
                .ok_or_else(|| invalid("incomplete Toro Negro Upper boundary"))?;
            let node = reach.node(location)?;
            let duplicate = if value(body, "Flow Hydrograph").is_ok() {
                node != 1 || upstream.replace(body).is_some()
            } else if value(body, "Stage Hydrograph").is_ok() {
                node != last || stage.replace(body).is_some()
            } else if value(body, "Lateral Inflow Hydrograph").is_ok() {
                lateral += 1;
                node == 1 || node == reach.dam || node == last || lateral > 1
            } else if value(body, "Gate Name").is_ok() {
                node != reach.dam || gate_block.replace(body).is_some()
            } else {
                true
            };
            if duplicate {
                return Err(invalid("unsupported Toro Negro Upper boundary layout").into());
            }
        }
        let (Some(upstream), Some(stage), Some(gate_body)) = (upstream, stage, gate_block) else {
            return Err(invalid("missing Toro Negro Upper boundary").into());
        };
        if lateral != 1 {
            return Err(invalid("expected one Toro Negro Upper lateral inflow").into());
        }
        boundary_checks(upstream)?;
        boundary_checks(stage)?;
        let minutes = critical_boundary::minutes(value(upstream, "Interval")?)?;
        let step = i64::try_from(minutes)? * 60;
        if minutes == 0
            || critical_boundary::minutes(value(stage, "Interval")?)? != minutes
            || seconds % step != 0
        {
            return Err(invalid("unsupported Toro Negro Upper boundary interval").into());
        }
        let stage_setting = CriticalSetting::read(stage)?;
        if stage_setting.critical || stage_setting.flow.is_some() {
            return Err(invalid("unsupported Toro Negro Upper stage boundary").into());
        }
        let count = usize::try_from(seconds / step)? + 1;
        let stage = read_series(stage.trim_end_matches('\r'), "Stage Hydrograph")?;
        if stage.len() < count || stage.iter().any(|item| !item.is_finite()) {
            return Err(invalid("invalid Toro Negro Upper stage hydrograph").into());
        }

        // The gate schedule is one value per hour.
        if value(gate_body, "Gate Name")? != gate.name
            || value(gate_body, "Gate Time Interval")? != "1HOUR"
            || value(gate_body, "Gate Use DSS")? != "False"
            || value(gate_body, "Gate Use Fixed Start Time")? != "False"
        {
            return Err(invalid("unsupported Toro Negro Upper gate schedule").into());
        }
        let hours = usize::try_from(seconds / 3600)? + 1;
        let mut openings = read_series(gate_body.trim_end_matches('\r'), "Gate Openings")?;
        let (lowest, highest) = (
            gate.curve.openings[0].parse::<f32>()?,
            gate.curve.openings[gate.curve.openings.len() - 1].parse::<f32>()?,
        );
        if openings.len() < hours
            || openings
                .iter()
                .take(hours)
                .any(|item| !item.is_finite() || *item < lowest || *item > highest)
        {
            return Err(invalid("invalid Toro Negro Upper gate openings").into());
        }
        openings.truncate(hours);

        Ok(Self {
            start,
            end,
            initial: [first, second],
            inflow: critical_boundary::adjusted_series(upstream, "Flow Hydrograph")?,
            minutes,
            critical: CriticalSetting::read(upstream)?,
            stage,
            openings,
        })
    }
}

struct Model<'a> {
    reach: Reach<'a>,
    gate: UserCurveGate<'a>,
    event: Event<'a>,
}

fn pairs<'a>(body: &'a str, key: &str) -> R<Vec<[&'a str; 2]>> {
    let count: usize = value(body, key)?.parse()?;
    Ok(fixed_fields(body, key, count * 2, 10, 8)?
        .chunks_exact(2)
        .map(|pair| [pair[0], pair[1]])
        .collect())
}

impl<'a> Model<'a> {
    fn read(plan: &str, geometry: &'a str, flow: &'a str) -> R<Self> {
        check_plan(plan)?;
        let reach = Reach::read(geometry)?;
        let dam: &'a str = reach.nodes[reach.dam - 1].body;
        let gate = UserCurveGate::read(dam)?;
        let event = Event::read(plan, flow, &reach, &gate)?;
        // Surface a crest layout with no witness before any product is written.
        inline_crest_envelope::envelope(
            &pairs(dam, "#Inline Weir SE")?,
            &pairs(reach.nodes[reach.dam - 2].body, "#Sta/Elev")?,
        )?;
        Ok(Self { reach, gate, event })
    }
}

pub(crate) fn append(enc: &mut Encoder<'_>, schema: &mut Value, sources: &ProjectSources) -> R<()> {
    let [_, plan, geometry, flow] = sources_text(sources)?;
    let model = Model::read(&plan, &geometry, &flow)?;
    let (reach, event) = (&model.reach, &model.event);
    junction_hdf::append_plan(enc, schema, sources)?;
    let groups = schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing plan groups"))?;
    let information = groups
        .iter_mut()
        .find(|item| item["name"] == "/Plan Data/Plan Information")
        .and_then(|item| item["attrs"].as_array_mut())
        .ok_or_else(|| invalid("missing Toro Negro Upper plan information"))?;
    let base = information
        .iter_mut()
        .find(|item| item["name"] == "Base Output Interval")
        .ok_or_else(|| invalid("missing Toro Negro Upper base output interval"))?;
    *base = enc.string("Base Output Interval", &[mapping_interval(&plan)], false)?;
    let parameters = groups
        .iter_mut()
        .find(|item| item["name"] == "/Plan Data/Plan Parameters")
        .and_then(|item| item["attrs"].as_array_mut())
        .ok_or_else(|| invalid("missing Toro Negro Upper plan parameters"))?;
    // The plan authors an explicit 1D core count; native records it as written (not the
    // 8 that `append_plan` writes for automatic counts). `host_cores` still clamps it.
    let cores: i32 = value(&plan, "UNET D1 Cores")?.parse()?;
    if !(1..=8).contains(&cores) {
        return Err(invalid("Toro Negro Upper needs an explicit UNET D1 Cores of 1 to 8").into());
    }
    let one_d = parameters
        .iter_mut()
        .find(|item| item["name"] == "1D Cores")
        .ok_or_else(|| invalid("missing Toro Negro Upper 1D cores"))?;
    *one_d = enc.i32s("1D Cores", &[cores], false)?;
    for (attr, key) in [
        ("1D Partial Inertia Limit", "UNET Froude Limit"),
        ("1D Partial Inertia Power", "UNET Froude Power"),
    ] {
        parameters.push(enc.f32s(attr, &[value(&plan, key)?.parse()?], None)?);
    }
    for category in ["Flow Hydrographs", "Stage Hydrographs"] {
        groups.push(group(&format!("{CONDITIONS}/{category}"), vec![]));
    }
    let duration = (event.end - event.start).num_seconds();
    let last = reach.nodes.len();
    let mut datasets = Vec::new();
    for (category, node, series, critical) in [
        (
            "Flow Hydrographs",
            1,
            &event.inflow,
            event.critical.hdf_attribute(enc)?,
        ),
        ("Stage Hydrographs", last, &event.stage, None),
    ] {
        let rows = critical_boundary::day_rows(series, event.minutes, duration)?;
        let mut attrs = critical.into_iter().collect::<Vec<_>>();
        attrs.extend([
            enc.string("Start Date", &[&event_date(event.start)], false)?,
            enc.string("End Date", &[&event_date(event.end)], false)?,
            enc.string("Interval", &["Days"], false)?,
            enc.string("Data Type", &["INST-VAL"], false)?,
            enc.i32s("Node Index", &[i32::try_from(node)?], false)?,
            enc.string("River", &[reach.river], false)?,
            enc.string("Reach", &[reach.name], false)?,
            enc.string("RS", &[reach.nodes[node - 1].station], false)?,
        ]);
        datasets.push(dataset(
            enc.f32s(
                &format!("{CONDITIONS}/{category}/{}", reach.label(node)),
                &rows,
                Some(vec![rows.len() / 2, 2]),
            )?,
            attrs,
        ));
    }
    schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing geometry datasets"))?
        .extend(datasets);
    Ok(())
}

/// The `.b##` text with LF endings.
fn boundary_text(
    project: &str,
    plan: &str,
    geometry: &str,
    flow: &str,
    dss_name: &str,
) -> R<String> {
    let model = Model::read(plan, geometry, flow)?;
    let (reach, event) = (&model.reach, &model.event);
    let last = reach.nodes.len();
    let short = value(plan, "Short Identifier")?;
    let duration = (event.end - event.start).num_seconds();
    let [(first_flow, first_node), (second_flow, second_node)] = event.initial;
    let counts = "       1       2       0       0\n       0       0\n       T\n";
    let mut out = format!(
        "{BANNER}\n{counts}       1\nInitial Conditions Flow Information\n       2        Initial Profile\n"
    );
    columns(
        &mut out,
        &[
            numeric(first_flow),
            &first_node.to_string(),
            numeric(second_flow),
            &second_node.to_string(),
        ],
    )?;
    let stage_start = crate::stock_1d_execution::series_field(event.stage[0])?;
    out.push_str(
        "Flow and Seasonal Roughness Flag (plan)\n       F       F\n       2       0       0\n",
    );
    columns(&mut out, &["1", stage_start.trim(), "0"])?;
    writeln!(
        out,
        "{counts}Project Title, Plan Title and Plan ShortID\n{}\n{}\n{short:<64}",
        value(project, "Proj Title")?,
        value(plan, "Plan Title")?,
    )?;
    junction_boundary::job_control_with_end_restart(&mut out, plan, dss_name)?;
    writeln!(
        out,
        "Computational Time Window\n  Start Date/Time       = {}\n  End Date/Time         = {}",
        event_date(event.start),
        event_date(event.end),
    )?;
    out.push_str(concat!(
        "Initial Conditions (use restart file?)\n       F\n",
        "Log File Information\n       T-3.4E+38 3.4E+38\n",
        "Computation Level Output\n",
        "       F-3.4E+38 3.4E+38       F       F       F       F       F       F       F       F       F",
    ));
    columns(&mut out, &[mapping_interval(plan)])?;
    out.push_str("Mixed Flow - Acceleration term reduction based on Froude number\n");
    columns(
        &mut out,
        &[
            "T",
            value(plan, "UNET Froude Power")?,
            value(plan, "UNET Froude Limit")?,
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
    writeln!(out, "Gate:{:<12}", model.gate.name)?;
    time_rows(&mut out, &event.openings, 60, duration)?;
    out.push_str("Breach Data\n       0\nHydrograph Data\n       2\n");

    let stations = reach
        .nodes
        .iter()
        .map(|node| node.station)
        .collect::<Vec<_>>();
    let records =
        critical_boundary::records_for_nodes(flow, plan, reach.river, reach.name, &stations)?;
    let (upstream, laterals) = records
        .split_once("Lateral Inflows, Ungaged Lateral Inflows, Outlet TS, and Observed DSS\n")
        .ok_or_else(|| invalid("missing Toro Negro Upper lateral block"))?;
    out.push_str(upstream);
    out.push_str("       F       T       F       F       F\n");
    writeln!(out, "Downstream Stage Hydrograph - {}", reach.label(last))?;
    time_rows(&mut out, &event.stage, event.minutes, duration)?;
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
    // Without authored output requests the list is the two boundary nodes and the
    // nodes either side of the structure.
    let mut nodes = vec![1, reach.dam - 1, reach.dam + 1, last];
    nodes.sort_unstable();
    nodes.dedup();
    writeln!(out, " {} ", nodes.len())?;
    for row in nodes.chunks(10) {
        let fields = row.iter().map(ToString::to_string).collect::<Vec<_>>();
        columns(
            &mut out,
            &fields.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    out.push_str("Rules (number of rule sets, number of lookbacks, number of tables)\n       0       0       0\nExtra Commands\n       0\n");
    Ok(out)
}

pub(crate) fn boundary(sources: &ProjectSources) -> R<Vec<u8>> {
    let [project, plan, geometry, flow] = sources_text(sources)?;
    let dss = sources.project.with_extension("dss");
    let dss = dss
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| invalid("invalid Toro Negro Upper DSS output filename"))?;
    Ok(boundary_text(&project, &plan, &geometry, &flow, dss)?
        .replace('\n', "\r\n")
        .into_bytes())
}

fn coefficient_pair<'a>(body: &'a str, key: &str) -> R<[&'a str; 2]> {
    let [expansion, contraction] = fields(value(body, key)?)?;
    Ok([numeric(contraction), numeric(expansion)])
}

fn fixed_number(value: f64, digits: usize) -> String {
    let text = format!("{value:.digits$}");
    numeric(text.trim_end_matches('0').trim_end_matches('.')).to_owned()
}

/// The inline-structure node, then the array-size contribution of its records.
fn write_dam(
    out: &mut String,
    section: &Section<'_>,
    upstream: &Section<'_>,
    gate: &UserCurveGate<'_>,
    reach: &str,
    upstream_output: &str,
) -> R<usize> {
    let body = section.body;
    let mut lines = body
        .lines()
        .skip_while(|line| *line != crate::contexp_execution::WEIR_HEADER)
        .skip(1);
    let [
        distance,
        width,
        coefficient,
        "0",
        max_submergence,
        "",
        "0",
        "",
        "",
        _,
        _,
        "",
    ] = fields(
        lines
            .next()
            .ok_or_else(|| invalid("missing Toro Negro Upper inline weir settings"))?,
    )?
    else {
        return Err(invalid("unsupported Toro Negro Upper inline weir record").into());
    };
    if value(body, "IW Pilot Flow")? != "0" {
        return Err(invalid("unsupported Toro Negro Upper pilot flow").into());
    }
    let rest =
        upstream.lengths[1].parse::<f64>()? - distance.parse::<f64>()? - width.parse::<f64>()?;
    node_header(out, 5, reach, section, None)?;
    columns(
        out,
        &[
            "F",
            numeric(coefficient),
            numeric(max_submergence),
            "F",
            "",
            "",
            "F",
            "F",
            "T",
            "F",
        ],
    )?;
    columns(
        out,
        &[
            "T",
            "1",
            numeric(distance),
            numeric(width),
            &fixed_number(rest, 2),
            "F",
            "0",
            "F",
            "F",
            "F",
            "F",
            "F",
        ],
    )?;
    out.push_str(&gate.execution_records()?);
    let weir = pairs(body, "#Inline Weir SE")?;
    let ground = pairs(upstream.body, "#Sta/Elev")?;
    let profile = inline_crest_envelope::envelope(&weir, &ground)?;
    out.push_str("       1       F\n");
    columns(out, &[&profile.len().to_string()])?;
    for row in profile.chunks(5) {
        columns(
            out,
            &row.iter().flatten().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    let offset = upstream_output
        .find("Section - XS Manning's/Roughness Data\n")
        .ok_or_else(|| invalid("missing Toro Negro Upper upstream section properties"))?;
    out.push_str(&upstream_output[offset..]);
    // The legacy allocation reserves all terrain and authored crest points before
    // their overlay is clipped to the effective profile.
    Ok(weir.len() + ground.len())
}

/// Per-cross-section values read from the compiled geometry HDF.
pub(crate) struct GeometryTables {
    /// `(start, increment, count)` of each cross section's hydraulic table.
    pub(crate) tables: Vec<(f32, f32, i32)>,
    /// Centerline and cut-line intersection of each cross section.
    pub(crate) coordinates: Vec<[f64; 2]>,
}

fn geometry_tables(sources: &ProjectSources, reach: &Reach<'_>) -> R<GeometryTables> {
    let keys = reach
        .nodes
        .iter()
        .enumerate()
        .filter(|(index, _)| index + 1 != reach.dam)
        .map(|(_, section)| [reach.river, reach.name, section.station])
        .collect::<Vec<_>>();
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let tables = table_attributes(&file, &keys)?;
    let centerline = polylines(&file, "/Geometry/River Centerlines", 1)?;
    let cutlines = polylines(&file, "/Geometry/Cross Sections", keys.len())?;
    let coordinates = cutlines
        .iter()
        .map(|cutline| {
            // The legacy schematic coordinate fields round scaled float32 midpoints away
            // from zero before rendering the three decimal columns.
            Ok(intersection(cutline, &centerline[0])?
                .map(|number| f64::from((number as f32 * 1_000.0).round()) / 1_000.0))
        })
        .collect::<R<Vec<_>>>()?;
    Ok(GeometryTables {
        tables,
        coordinates,
    })
}

/// The `.x##` text with LF endings.
fn execution_text(plan: &str, geometry: &str, derived: &GeometryTables) -> R<String> {
    let reach = Reach::read(geometry)?;
    let gate = UserCurveGate::read(reach.nodes[reach.dam - 1].body)?;
    let sections = reach.nodes.len() - 1;
    if derived.tables.len() != sections || derived.coordinates.len() != sections {
        return Err(invalid("geometry cache does not match the Toro Negro Upper reach").into());
    }
    let mut steady: Vec<[String; 3]> = Vec::new();
    let mut previous = None;
    let mut out_nodes = String::new();
    let mut previous_section = String::new();
    let mut previous_roughness = 0;
    let (mut xs, mut roughness, mut elevations) = (0, 0, 0);
    for (index, section) in reach.nodes.iter().enumerate() {
        let node = index + 1;
        if node == reach.dam {
            elevations += write_dam(
                &mut out_nodes,
                section,
                &reach.nodes[index - 1],
                &gate,
                reach.name,
                &previous_section,
            )?;
            roughness += previous_roughness;
            continue;
        }
        // Unsteady-only and geometry minor-loss coefficients have no witness here.
        if value(section.body, "Exp/Cntr(USF)").is_ok()
            || value(section.body, "Minor Loss Coefficient").is_ok()
        {
            return Err(invalid("unsupported Toro Negro Upper loss coefficients").into());
        }
        let coefficients = coefficient_pair(section.body, "Exp/Cntr")?;
        if previous != Some(coefficients) {
            steady.push([
                coefficients[0].to_owned(),
                coefficients[1].to_owned(),
                node.to_string(),
            ]);
            previous = Some(coefficients);
        }
        let (body, authored_roughness) = normalize_manning(section.body)?;
        let normalized = Section {
            body: &body,
            ..*section
        };
        previous_section.clear();
        let (_, elevation_count) = cross_section(
            &mut previous_section,
            reach.name,
            &normalized,
            derived.coordinates[xs],
            derived.tables[xs],
        )?;
        roughness += authored_roughness;
        elevations += elevation_count;
        previous_roughness = authored_roughness;
        xs += 1;
        out_nodes.push_str(&previous_section);
    }
    let short = value(plan, "Short Identifier")?;
    let count = reach.nodes.len();
    let mut out = format!("{BANNER}\nSection - Arrays Sizes\n{short:<64}\n");
    let steady_count = steady.len().to_string();
    columns(
        &mut out,
        &[
            "1",
            &steady_count,
            "0",
            &roughness.to_string(),
            &elevations.to_string(),
            "F",
        ],
    )?;
    columns(
        &mut out,
        &[
            &count.to_string(),
            &(count + 2).to_string(),
            "0",
            "0",
            "0",
            "0",
            "1",
            "0",
        ],
    )?;
    // The eighth field is 1 for a user-curve gate (0 for the sluice-gate routes). Single
    // witness; see the module notes.
    columns(
        &mut out,
        &["0", "1", "0", "F", "T", "0", "0", "1", "0", "0", "0", "0"],
    )?;
    columns(
        &mut out,
        &["0", "0", "F", "F", "0", "0", "0", "F", "0", "0", "F"],
    )?;
    columns(&mut out, &["0"])?;
    columns(
        &mut out,
        &[
            "1",
            &steady_count,
            "0",
            "F",
            "T",
            "F",
            "0",
            &count.to_string(),
            value(plan, "Split Flow NTrial")?,
            "F",
            "F",
            "F",
            "0",
        ],
    )?;
    columns(
        &mut out,
        &[
            value(plan, "K Sum by GR")?,
            numeric(value(plan, "Std Step Tol")?),
            "F",
            numeric(value(plan, "Critical Tol")?),
            value(plan, "Num of Std Step Trials")?,
            numeric(value(plan, "Max Error Tol")?),
            ".01",
            "T",
            value(geometry, "Composite Channel Slope").unwrap_or("5"),
            "T",
            "F",
        ],
    )?;
    out.push_str("Section - Expansion and Contraction Coefficients\n");
    for row in steady.chunks(3) {
        columns(
            &mut out,
            &row.iter().flatten().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    out.push_str(concat!(
        "Section - Job Control\n       1       1       1       F       F       1\n",
        "Section - Junction Information\nSection - Reach Boundaries\n",
    ));
    writeln!(
        out,
        "       T       T       1{count:>8}{:8}{:<16}       F       F",
        "", reach.river
    )?;
    out.push_str(concat!(
        "Section - Encroachment Data\nSection - Observed Water Surface Data\n",
        "Section - Roughness Change Factors\nSection - Breach Data\n",
        "Section - Storage Area Data\nSection - Storage Area Connection Data\n",
        "Section - Pump Station Data\nSection - River Reach Data\n",
    ));
    out.push_str(&out_nodes);
    Ok(out)
}

pub(crate) fn execution(sources: &ProjectSources) -> R<Vec<u8>> {
    let [_, plan, geometry, flow] = sources_text(sources)?;
    let model = Model::read(&plan, &geometry, &flow)?;
    let derived = geometry_tables(sources, &model.reach)?;
    Ok(execution_text(&plan, &geometry, &derived)?
        .replace('\n', "\r\n")
        .into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROJECT: &str = "Proj Title=Synthetic Upper\nEnglish Units\n";

    const PLAN: &str = "Plan Title=hotstart
Short Identifier=hotstart
Simulation Date=15AUG1998,0000,15AUG1998,0300
Geom File=g01
Flow File=u04
K Sum by GR= 0
Std Step Tol= 0.01
Critical Tol= 0.01
Num of Std Step Trials= 20
Max Error Tol= 0.3
Split Flow NTrial= 30
Computation Interval=15SEC
Output Interval=6MIN
UNET Theta= 1
UNET Theta Warmup= 1
UNET ZTol= 0.02
UNET ZSATol= 0.05
UNET QTol=
UNET MxIter= 20
UNET MaxInSteps= 0
UNET DtIC= 0
UNET WFStab= 2
UNET SFStab= 1
UNET DSS MLevel= 4
UNET DZMax Abort= 100
Unsteady Friction Slope Method= 2
UNET Froude Reduction=True
UNET Froude Limit= 1
UNET Froude Power= 10
Instantaneous Interval=6MIN
DSS File=dss
Write IC File= 1
Write IC File at Fixed DateTime=0
IC Time=,,
Write IC File Reoccurance=
Write IC File at Sim End=-1
Echo Input=False
Echo Parameters=False
Echo Output=False
Breach Loc=River A  ,Reach 1   ,5.5     ,False
";

    fn field(items: &[&str]) -> String {
        items.iter().map(|item| format!("{item:>8}")).collect()
    }

    fn hydrograph(label: &str, values: &[&str]) -> String {
        let mut text = format!("{label}= {} \n", values.len());
        for row in values.chunks(10) {
            for item in row {
                text.push_str(&format!("{item:>8}"));
            }
            text.push('\n');
        }
        text
    }

    fn location(station: &str) -> String {
        format!(
            "Boundary Location=River A  ,Reach 1   ,{station:<8},        ,                ,                ,      \n"
        )
    }

    const TAIL: &str = "DSS Path=\nUse DSS=False\nUse Fixed Start Time=False\nIs Critical Boundary=False\nCritical Boundary Flow=\n";

    /// Three simulated hours of four hourly ordinates, one gate and one lateral inflow.
    fn flow() -> String {
        [
            "Flow Title=Test\nProgram Version=4.10\nUse Restart= 0 \n".to_owned(),
            "Initial Flow Loc=River A  ,Reach 1   ,10      ,500\n".to_owned(),
            "Initial Flow Loc=River A  ,Reach 1   ,1       ,100\n".to_owned(),
            location("10"),
            "Interval=1HOUR\n".to_owned(),
            hydrograph("Flow Hydrograph", &["10", "20", "30", "40"]),
            "Flow Hydrograph QMin= 15 \nDSS Path=\nUse DSS=False\nUse Fixed Start Time=False\nIs Critical Boundary=True\nCritical Boundary Flow=5\n".to_owned(),
            location("1"),
            "Interval=1HOUR\n".to_owned(),
            hydrograph("Stage Hydrograph", &["50", "49.5", "49", "48.5"]),
            TAIL.to_owned(),
            location("5.5"),
            "Gate Name=Gate A     \nGate DSS Path=\nGate Use DSS=False\nGate Time Interval=1HOUR\nGate Use Fixed Start Time=False\nGate Fixed Start Date/Time=,\n".to_owned(),
            hydrograph("Gate Openings", &["1", "1", "1", "1", "1"]),
            location("3"),
            "Interval=1HOUR\n".to_owned(),
            hydrograph("Lateral Inflow Hydrograph", &["7", "7", "7", "7"]),
            TAIL.to_owned(),
        ]
        .concat()
    }

    fn cross_section_text(station: &str) -> String {
        format!(
            "Type RM Length L Ch R = 1 ,{station:<8},30,40,50
#Sta/Elev= 4
       0     110      10      90      20      90      30     110
#Mann= 2 , 0 , 0
       0     .04       0      30     .04       0
Bank Sta=10,20
XS HTab Starting El and Incr=90,1, 20
Exp/Cntr=0.3,0.1
"
        )
    }

    /// Nodes 10 and 8 upstream, a structure at 5.5, then 3 and 1 downstream.
    fn geometry() -> String {
        let structure = "Type RM Length L Ch R = 5 ,5.5     ,,,
Node Last Edited Time=Sep/19/2014 13:02:22
IW Pilot Flow=0
#Inline Weir SE= 2
      10     100      28     100
IW Dist,WD,Coef,Skew,MaxSub,Min_El,Is_Ogee,SpillHt,DesHd
1,20,2.6,0,0.95,, 0 ,,,3,3,
IW Gate Name Wd,H,Inv,GCoef,Exp_T,Exp_O,Exp_H,Type,WCoef,Is_Ogee,SpillHt,DesHd,#Openings
Gate A      ,6,4,90,,0,1,0.5, 4 ,3, 0 ,,, 1 ,0,0.8, 0 ,,Set#1,0,0,0, 0
     750
IW Gate User Curve Set=Set#1
IW Gate User Curve Set Headwater=2
      90     100
IW Gate User Curve Set Gate Opening=2
       0       1
IW Gate User Curve Set Flows
       0       0
       0     500
";
        [
            "Geom Title=T\nProgram Version=4.10\nRiver Reach=River A  ,Reach 1   \n",
            &cross_section_text("10"),
            &cross_section_text("8"),
            structure,
            &cross_section_text("3"),
            &cross_section_text("1"),
            "Composite Channel Slope=5\n",
        ]
        .concat()
    }

    fn refused(plan: &str, geometry: &str, flow: &str) -> String {
        Model::read(plan, geometry, flow)
            .err()
            .expect("the model must be refused")
            .to_string()
    }

    #[test]
    fn every_pin_is_recorded_from_the_one_core_capture() {
        // Every pin comes from the strict one-core capture. Changing any of them without a
        // new capture and parity run must fail here.
        let is_sha = |text: &str| text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit());
        assert_eq!(
            PROJECT_REVISION_PIN,
            Some("4af09eb887ad14df625eb420a6fcaf4ab80fcc901ae81ba1b1be2446947bc11c")
        );
        let hashes = QUALIFIED_INPUT_HASHES.expect("input hashes are recorded");
        assert!(hashes.into_iter().all(is_sha));
        assert_eq!(
            hashes,
            [
                "92764e28145e81069327f8f1f23d9f42cc8010650fd20cf6e2ffae7221e605c2",
                "0bc1eb5954306e7309e57a19fd5329f16120cece8701846245e1df15884124b6",
                "a4f4cac53cc7056125bde9f2b84bff0e3752b572dab5e2cb4a991e15f661a681",
            ]
        );
        assert!(GEOMETRY_CACHE_FINGERPRINT.is_some_and(is_sha));
        assert!(PARITY_RECEIPT.is_some_and(|receipt| receipt.contains("compare_bundle.py")));
        assert_eq!(pending_pin(), None);
    }

    #[test]
    fn captured_inputs_are_admitted_by_the_pins() -> R<()> {
        // Reads the capture's staged project from `FPC_TU05_CAPTURE_PROJECT` (the `.prj` path)
        // and skips when it is unset. `FPC_TU05_RAW_PRJ` optionally names the raw ScienceBase
        // `.prj`, which must hash to the pin and share the capture file's canonical form.
        let Ok(project) = std::env::var("FPC_TU05_CAPTURE_PROJECT") else {
            return Ok(());
        };
        let sources = crate::source::resolve(Path::new(&project), "05")?;
        let sha = |path: &Path| -> R<String> {
            Ok(format!(
                "{:x}",
                <sha2::Sha256 as sha2::Digest>::digest(fs::read(path)?)
            ))
        };
        let manifest = |plan: String| {
            serde_json::json!({"inputs": {
                "project": {"sha256": sha(&sources.project).unwrap()},
                "plan": {"sha256": plan},
                "geometry": {"sha256": sha(&sources.geometry).unwrap()},
                "unsteady": {"sha256": sha(&sources.unsteady).unwrap()},
            }})
        };
        qualify(&sources, &manifest(sha(&sources.plan)?))?;
        assert!(qualify(&sources, &manifest("0".repeat(64))).is_err());
        if let Ok(raw) = std::env::var("FPC_TU05_RAW_PRJ") {
            let raw = Path::new(&raw);
            assert_eq!(Some(sha(raw)?.as_str()), PROJECT_REVISION_PIN);
            assert_eq!(
                crate::project_revision::canonical_sha256(raw, &sources.plan)?,
                crate::project_revision::canonical_sha256(&sources.project, &sources.plan)?
            );
        }
        Ok(())
    }

    #[test]
    fn the_pending_refusal_is_typed_and_names_the_pin() {
        let error = pending("the example pin").to_string();
        assert!(error.starts_with(PENDING_NATIVE_PREFIX));
        assert!(error.contains("the example pin"));
    }

    #[test]
    fn reads_the_synthetic_model() {
        let (geometry, flow) = (geometry(), flow());
        let model = Model::read(PLAN, &geometry, &flow).unwrap();
        assert_eq!((model.reach.dam, model.reach.nodes.len()), (3, 5));
        assert_eq!(model.event.initial, [("500", 1), ("100", 5)]);
        assert_eq!(model.event.openings, [1.0; 4]);
        assert_eq!(model.event.minutes, 60);
        // QMin raises the first ordinate.
        assert_eq!(model.event.inflow[0], 15.0);
        assert_eq!(model.gate.name, "Gate A");
    }

    #[test]
    fn reads_crlf_sources_like_the_authored_files() {
        // The ScienceBase files use CRLF. A series that ends a boundary block keeps a lone
        // carriage return when the file is split at the next `Boundary Location=`.
        let crlf = |text: &str| text.replace('\n', "\r\n");
        let (lf_geometry, lf_flow) = (geometry(), flow());
        let (cr_plan, cr_geometry, cr_flow) = (crlf(PLAN), crlf(&lf_geometry), crlf(&lf_flow));
        Model::read(&cr_plan, &cr_geometry, &cr_flow).unwrap();
        let text = boundary_text(
            &crlf(PROJECT),
            &cr_plan,
            &cr_geometry,
            &cr_flow,
            "Synthetic.dss",
        )
        .unwrap();
        let expected =
            boundary_text(PROJECT, PLAN, &lf_geometry, &lf_flow, "Synthetic.dss").unwrap();
        assert_eq!(text, expected);
        let tables = synthetic_tables();
        assert_eq!(
            execution_text(&cr_plan, &cr_geometry, &tables).unwrap(),
            execution_text(PLAN, &lf_geometry, &tables).unwrap()
        );
    }

    #[test]
    fn refuses_unqualified_event_layouts() {
        let (geometry, flow) = (geometry(), flow());
        // Initial flows in the wrong order, or a missing one.
        let swapped = flow
            .replace("10      ,500", "@@")
            .replace("1       ,100", "10      ,500")
            .replace("@@", "1       ,100");
        assert!(refused(PLAN, &geometry, &swapped).contains("initial flow locations"));
        let single = flow.replace("Initial Flow Loc=River A  ,Reach 1   ,1       ,100\n", "");
        assert!(refused(PLAN, &geometry, &single).contains("two Toro Negro Upper initial"));
        // A restart start, a second lateral, a gate with a DSS schedule.
        let restart = flow.replace("Use Restart= 0", "Use Restart= -1");
        assert!(refused(PLAN, &geometry, &restart).contains("computed hourly"));
        let doubled = format!(
            "{flow}{}Interval=1HOUR\n{}{TAIL}",
            location("8"),
            hydrograph("Lateral Inflow Hydrograph", &["1", "1", "1", "1"])
        );
        assert!(refused(PLAN, &geometry, &doubled).contains("boundary layout"));
        let dss = flow.replace("Gate Use DSS=False", "Gate Use DSS=True");
        assert!(refused(PLAN, &geometry, &dss).contains("gate schedule"));
        // A gate opening outside the curve set's opening axis.
        let wide = flow.replace(
            "       1       1       1       1       1",
            "       2       1       1       1       1",
        );
        assert!(refused(PLAN, &geometry, &wide).contains("gate openings"));
        // A critical stage boundary.
        let critical = flow.replacen("Is Critical Boundary=False", "Is Critical Boundary=True", 1);
        assert!(refused(PLAN, &geometry, &critical).contains("critical"));
    }

    #[test]
    fn refuses_unqualified_plan_settings() {
        let (geometry, flow) = (geometry(), flow());
        for (from, to, expected) in [
            (
                "UNET Froude Reduction=True",
                "UNET Froude Reduction=False",
                "job identifiers",
            ),
            ("DSS File=dss", "DSS File=other", "job identifiers"),
            (
                "Echo Output=False",
                "Echo Output=False\nStage Flow Hydrograph=River A  ,Reach 1   ,8       ",
                "job identifiers",
            ),
            ("5.5     ,False", "5.5     ,True", "breach plan"),
        ] {
            let plan = PLAN.replace(from, to);
            assert!(
                refused(&plan, &geometry, &flow).contains(expected),
                "{from}"
            );
        }
    }

    #[test]
    fn writes_the_boundary_records_in_native_order() {
        let (geometry, flow) = (geometry(), flow());
        let text = boundary_text(PROJECT, PLAN, &geometry, &flow, "Synthetic.dss").unwrap();
        let expected = [
            BANNER.to_owned(),
            field(&["1", "2", "0", "0"]),
            field(&["0", "0"]),
            field(&["T"]),
            field(&["1"]),
            "Initial Conditions Flow Information".to_owned(),
            format!("{}{}", field(&["2"]), "        Initial Profile"),
            field(&["500", "1", "100", "5"]),
            "Flow and Seasonal Roughness Flag (plan)".to_owned(),
            field(&["F", "F"]),
            field(&["2", "0", "0"]),
            field(&["1", "50", "0"]),
        ]
        .join("\n");
        assert!(text.starts_with(&expected), "{text}");
        let lines = text.lines().collect::<Vec<_>>();
        let upstream = "Upstream Flow Hydrograph - River: River A  Reach: Reach 1  RS: 10";
        let stage = "Downstream Stage Hydrograph - River: River A  Reach: Reach 1  RS: 1";
        let gate = "Time Series of Gate Opening Data for:River A         Reach 1         5.5     ";
        for line in [
            "Project Title, Plan Title and Plan ShortID",
            "Synthetic Upper",
            "  Write Restart File    =        T       T",
            "  Time to write IC      =       3.       0",
            "Synthetic.dss",
            "  Start Date/Time       = 14Aug1998 2400",
            "  End Date/Time         = 15Aug1998 0300",
            "Mixed Flow - Acceleration term reduction based on Froude number",
            gate,
            "Gate:Gate A      ",
            upstream,
            stage,
            "Lateral Inflow Time Series - River: River A  Reach: Reach 1  RS: 3 to 1",
            " 3.4E+38",
            "HYDROGRAPH LOCATIONS",
            " 4 ",
        ] {
            assert!(lines.contains(&line), "missing {line:?}\n{text}");
        }
        let at = |needle: &str| lines.iter().position(|line| *line == needle).unwrap();
        // The gate group precedes the hydrographs, and the stage follows the inflow.
        assert_eq!(
            lines[at("Number of Gate Groups and Internal Boundaries with Gates") + 1],
            field(&["1", "4", "1", "0"])
        );
        assert_eq!(lines[at(gate) + 1], field(&["3", "1", "T", "F", "F"]));
        assert!(at("Hydrograph Data") < at(upstream));
        assert!(at(upstream) < at(stage));
        // QMin raises the first inflow ordinate; the critical limit card follows.
        assert_eq!(lines[at(upstream) + 1], field(&["4"]));
        assert_eq!(
            lines[at(upstream) + 2],
            field(&["0", "15", "1", "20", "2", "30", "3", "40"])
        );
        assert_eq!(lines[at(upstream) + 3], field(&["5"]));
        assert_eq!(
            lines[at("HYDROGRAPH LOCATIONS") + 2],
            field(&["1", "2", "4", "5"])
        );
        assert!(!text.contains('\r'));
    }

    fn synthetic_tables() -> GeometryTables {
        GeometryTables {
            tables: vec![(90.0, 1.0, 20); 4],
            coordinates: vec![[1.0, 2.0]; 4],
        }
    }

    #[test]
    fn writes_the_execution_records_around_the_structure() {
        let geometry = geometry();
        let text = execution_text(PLAN, &geometry, &synthetic_tables()).unwrap();
        let lines = text.lines().collect::<Vec<_>>();
        // Roughness: four sections of two rows plus the upstream section again for the
        // structure. Elevations: sixteen section points, two crest points, and the
        // upstream terrain again.
        assert_eq!(lines[3], field(&["1", "1", "0", "10", "22", "F"]));
        assert_eq!(lines[4], field(&["5", "7", "0", "0", "0", "0", "1", "0"]));
        assert_eq!(
            lines[5],
            field(&["0", "1", "0", "F", "T", "0", "0", "1", "0", "0", "0", "0"])
        );
        let kinds = lines
            .iter()
            .filter_map(|line| line.strip_prefix("NODE   "))
            .map(|rest| rest.chars().next().unwrap())
            .collect::<String>();
        assert_eq!(kinds, "11511");
        let dam = lines
            .iter()
            .position(|line| line.starts_with("NODE   5"))
            .unwrap();
        assert_eq!(
            lines[dam + 1],
            field(&["F", "2.6", ".95", "F", "", "", "F", "F", "T", "F"])
        );
        // 40 channel length - 1 - 20 = 19 of rest.
        assert_eq!(
            lines[dam + 2],
            field(&["T", "1", "1", "20", "19", "F", "0", "F", "F", "F", "F", "F"])
        );
        assert_eq!(lines[dam + 3], "Section - Gate Data");
        let centerline = lines
            .iter()
            .position(|line| *line == "Section - Gate Centerline Data")
            .unwrap();
        assert!(lines[dam..centerline].contains(&"Section - User Defined Gate Curve Data"));
        assert_eq!(lines[centerline + 3], field(&["1", "F"]));
        assert_eq!(lines[centerline + 4], field(&["5"]));
        assert_eq!(
            lines[centerline + 5],
            field(&[
                "0", "110", "10", "90", "10", "100", "25", "100", "30", "110"
            ])
        );
        assert_eq!(
            lines[centerline + 6],
            "Section - XS Manning's/Roughness Data"
        );
        assert!(text.ends_with('\n') && !text.contains('\r'));
    }

    #[test]
    fn refuses_geometry_that_does_not_match_the_cache() {
        let geometry = geometry();
        let mut tables = synthetic_tables();
        tables.tables.pop();
        let error = execution_text(PLAN, &geometry, &tables)
            .unwrap_err()
            .to_string();
        assert!(error.contains("does not match"));
        let loss = geometry.replacen(
            "Exp/Cntr=0.3,0.1",
            "Exp/Cntr=0.3,0.1\nMinor Loss Coefficient=0.5",
            1,
        );
        let error = execution_text(PLAN, &loss, &synthetic_tables())
            .unwrap_err()
            .to_string();
        assert!(error.contains("loss coefficients"));
    }

    /// Development diff against a full native 7.0.2 run of the same plan. It writes the
    /// compiler's `b05`, `x01` and event-condition schema next to each other so they can
    /// be compared with the native files. This is not a qualification: a stand-in geometry
    /// HDF from a finished run supplies the hydraulic tables and cut lines, and nothing here
    /// credits or pins the output.
    ///
    /// Set `FPC_TU05_PROJECT` to the staged `RioToroNegroUpperReach.prj` (with its `.p05`,
    /// `.g01`, `.u04` and a `.g01.hdf`) and `FPC_TU05_OUT` to an empty directory.
    #[test]
    #[ignore = "needs the ScienceBase model and a native 7.0.2 development reference, which are not distributed"]
    fn development_reference_products() -> R<()> {
        let project = std::env::var("FPC_TU05_PROJECT").expect("set FPC_TU05_PROJECT");
        let out =
            std::path::PathBuf::from(std::env::var("FPC_TU05_OUT").expect("set FPC_TU05_OUT"));
        let sources = crate::source::resolve(Path::new(&project), "05")?;
        fs::create_dir_all(&out)?;
        let [_, plan, geometry, flow] = sources_text(&sources)?;
        Model::read(&plan, &geometry, &flow)?;
        fs::write(out.join("b05"), boundary(&sources)?)?;
        fs::write(out.join("x01"), execution(&sources)?)?;
        let schema_dir = out.join("schema");
        fs::create_dir_all(&schema_dir)?;
        let mut encoder = Encoder {
            dir: &schema_dir,
            next: 0,
        };
        let mut schema = serde_json::json!({ "groups": [], "datasets": [] });
        append(&mut encoder, &mut schema, &sources)?;
        fs::write(out.join("schema.json"), serde_json::to_vec_pretty(&schema)?)?;
        let canonical = crate::project_revision::canonical_sha256(&sources.project, &sources.plan)?;
        println!("TU05 canonical project sha256 {canonical}");
        // The structural refusals passed above; every pin is recorded.
        println!("TU05 first pending pin: {:?}", pending_pin());
        Ok(())
    }
}
