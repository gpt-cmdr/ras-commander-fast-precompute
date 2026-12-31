//! RAS Commander fast-precompute: a Rust reproduction of HEC-RAS "Completing Geometry, Flow and
//! Plan" for qualified plans. It writes the temporary plan HDF (`.pNN.tmp.hdf`) and the `.bNN`
//! and `.xNN` sidecars the unsteady solver reads.
//!
//! Support is profile based: each build path accepts only the project, plan and input revisions
//! it was qualified on, and refuses everything else before publishing anything.

// The first version of this crate predates the pinned toolchain's lint set. These style lints are
// allowed crate-wide rather than rewritten, so the qualified byte-for-byte behaviour is not
// disturbed by a mechanical refactor. Removing them is tracked in docs/known-gaps.md.
#![allow(
    clippy::chunks_exact_to_as_chunks,
    clippy::collapsible_if,
    clippy::comparison_to_empty,
    clippy::double_ended_iterator_last,
    clippy::filter_map_bool_then,
    clippy::large_enum_variant,
    clippy::manual_range_patterns,
    clippy::match_ref_pats,
    clippy::needless_borrow,
    clippy::needless_question_mark,
    clippy::too_many_arguments,
    clippy::type_complexity,
    clippy::useless_concat
)]

use chrono::{Duration, NaiveDateTime};
use serde_json::{Value, json};
use std::{fs, io, path::Path};

mod bald_eagle_1d;
mod bald_eagle_1d_execution;
mod bald_eagle_event;
mod bald_eagle_g01;
mod bald_eagle_g01_x;
mod bald_eagle_g09_geometry;
mod bald_eagle_g12_geometry;
mod bald_eagle_geometry_refresh;
mod bald_eagle_legacy_execution;
mod bald_eagle_legacy_plan;
mod bald_eagle_p05;
mod bald_eagle_p05_execution;
mod bald_eagle_p13;
mod bald_eagle_p15;
mod bald_eagle_p17;
mod bald_eagle_p18;
mod bald_eagle_plan;
mod bald_eagle_primary_geometry;
#[cfg(feature = "dss")]
mod bald_eagle_rain;
mod bald_eagle_sidecar;
mod bald_eagle_storage_x;
mod baxter_execution;
mod baxter_plan;
mod beaver_crossings_execution;
mod beaver_crossings_plan;
mod breach;
mod chippewa_plan;
mod chippewa_sediment;
mod chippewa_sidecar;
mod contexp_execution;
mod contexp_plan;
mod critical_boundary;
mod davis_hdf;
mod davis_sidecars;
mod diamond_execution;
mod diamond_plan;
#[cfg(feature = "dss")]
mod dss7_grid;
#[cfg(feature = "dss")]
mod dss7_weights;
#[cfg(feature = "dss")]
mod dss_lateral;
mod encroachment_execution;
mod encroachment_plan;
mod external_faces;
mod frozen_geometry;
mod gate_user_curve;
mod general_1d;
mod general_2d;
mod geometry_source;
mod grid_weights;
mod groundwater_interac;
mod hager_execution;
mod hager_plan;
pub mod host_cores;
mod ib_stage_full;
mod inline_crest_envelope;
mod inline_gate_geometry_refresh;
mod inline_gate_loss_settings;
mod inline_gates_full;
mod internal_stage_flow;
mod junction_boundary;
mod junction_execution;
mod junction_hdf;
#[cfg(feature = "dss")]
mod klawitter_hdf;
#[cfg(feature = "dss")]
mod klawitter_sidecars;
mod l40_levee_execution;
mod l40_levee_plan;
mod legacy66;
#[cfg(feature = "dss")]
mod legacy66_rain;
mod legacy66_sidecars;
#[cfg(feature = "dss")]
mod legacy66_texas;
mod levee_breach_plan;
mod lwi_1d_bindings;
#[cfg(feature = "dss")]
mod mannings_calibration_boundary;
#[cfg(feature = "dss")]
mod mannings_calibration_event;
#[cfg(feature = "dss")]
mod mannings_calibration_execution;
mod mannings_calibration_plan;
#[cfg(feature = "dss")]
mod mannings_calibration_storage;
#[cfg(feature = "dss")]
mod mannings_calibration_structures;
mod mixed_flow_execution;
mod mixed_flow_plan;
mod modpuls_execution;
mod modpuls_plan;
mod modpuls_settings;
mod muncie_event;
mod muncie_hdf;
mod muncie_sidecars;
mod navigation_dam_execution;
mod navigation_dam_plan;
mod one_core;
mod one_core_features;
mod one_core_source_settings;
mod orleans_boundary;
mod orleans_execution;
mod orleans_lateral;
mod orleans_plan;
mod overflow_complex_execution;
mod overflow_complex_plan;
mod overflow_execution;
mod overflow_plan;
mod project_revision;
mod provenance_pin;
mod pumps_execution;
mod pumps_plan;
mod pumps_rules;
mod registry;
mod rule_stock_execution;
mod rule_stock_plan;
mod same_area;
mod sedrulelat_plan;
mod sedrulelat_sidecars;
mod sidecar;
mod siletz;
mod source;
mod startup_restart;
mod stock_1d;
mod stock_1d_execution;
mod stock_1d_inline_gates;
mod stock_crossings_plan;
mod stock_gate_execution;
mod stock_gate_plans;
mod stock_geometry_refresh;
mod structure_edit_clamp;
mod three_reaches;
mod three_reaches_execution;
mod three_reaches_full_x;
mod three_reaches_x_sections;
mod three_unsteady;
mod toro_negro_plan;
mod toro_negro_upper_plan;
mod two_gates;
mod two_gates_execution;
mod ungaged_execution;
mod ungaged_plan;
mod upgu1_boundaries;
#[cfg(feature = "dss")]
mod wa2_dss;
#[cfg(feature = "dss")]
mod wa2_event;
mod wa2_execution;
#[cfg(feature = "dss")]
mod wa2_metadata;
mod weise_plan;
mod weise_sediment;
mod weise_sidecar;

pub use general_1d::{Options as General1dOptions, build_general_1d};
pub use general_2d::{Options as General2dOptions, Refusal, build_general_2d};
pub use structure_edit_clamp::geometry_time_refusal_message;
/// Start of the refusal that only the missing native Toro Negro Upper capture can lift.
pub use toro_negro_upper_plan::PENDING_NATIVE_PREFIX;

/// Compiler result.
pub type R<T> = Result<T, Box<dyn std::error::Error>>;

const F32: &str = "030011201f000400000000002000170800177f000000";
const I32: &str = "0300100800000400000000002000";
const AREA: &str = "DebrisFlowArea";
const CONDITIONS: &str = "/Event Conditions/Unsteady/Boundary Conditions";

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn value<'a>(text: &'a str, key: &str) -> R<&'a str> {
    text.lines()
        .filter_map(|line| line.split_once('='))
        .find_map(|(name, item)| (name.trim() == key).then_some(item.trim()))
        .ok_or_else(|| invalid(key).into())
}

fn from_hex(text: &str) -> R<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return Err(invalid("odd hex length").into());
    }
    Ok((0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16))
        .collect::<Result<_, _>>()?)
}

struct Encoder<'a> {
    dir: &'a Path,
    next: usize,
}

impl Encoder<'_> {
    fn data(
        &mut self,
        name: &str,
        shape: Option<Vec<usize>>,
        dtype: &str,
        size: usize,
        raw: &[u8],
    ) -> R<Value> {
        let filename = format!("ras-overlay-{:03}.bin", self.next);
        self.next += 1;
        fs::write(self.dir.join(&filename), raw)?;
        Ok(json!({"name": name, "shape": shape, "dtype_hex": dtype,
                  "size": size, "data": filename}))
    }

    fn string(&mut self, name: &str, values: &[&str], vector: bool) -> R<Value> {
        let width = values.iter().map(|x| x.len()).max().unwrap_or(0);
        if width == 0 || width > i32::MAX as usize || values.iter().any(|s| !s.is_ascii()) {
            return Err(invalid("expected a nonempty ASCII HDF string").into());
        }
        let data = values
            .iter()
            .flat_map(|s| s.bytes().chain(std::iter::repeat_n(0, width - s.len())))
            .collect::<Vec<_>>();
        let width_hex = (width as u32)
            .to_le_bytes()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        self.data(
            name,
            vector.then(|| vec![values.len()]),
            &format!("030013000000{width_hex}"),
            width,
            &data,
        )
    }

    fn i32s(&mut self, name: &str, items: &[i32], vector: bool) -> R<Value> {
        let raw = items
            .iter()
            .flat_map(|x| x.to_le_bytes())
            .collect::<Vec<_>>();
        self.data(name, vector.then(|| vec![items.len()]), I32, 4, &raw)
    }

    fn f32s(&mut self, name: &str, items: &[f32], shape: Option<Vec<usize>>) -> R<Value> {
        let raw = items
            .iter()
            .flat_map(|x| x.to_le_bytes())
            .collect::<Vec<_>>();
        self.data(name, shape, F32, 4, &raw)
    }
}

fn group(name: &str, attrs: Vec<Value>) -> Value {
    json!({"name": name, "attrs": attrs})
}

fn dataset(mut item: Value, attrs: Vec<Value>) -> Value {
    item["attrs"] = json!(attrs);
    item["chunks"] = item["shape"].clone();
    item["max_shape"] = item["shape"].clone();
    item["deflate"] = json!(1);
    item
}

fn parameter_defaults(encoder: &mut Encoder<'_>) -> R<Vec<Value>> {
    let items: Vec<Value> =
        serde_json::from_str(include_str!("ether_hollow_plan_parameter_defaults.json"))?;
    items
        .iter()
        .map(|item| {
            let shape = serde_json::from_value(item["shape"].clone())?;
            let raw = from_hex(
                item["hex"]
                    .as_str()
                    .ok_or_else(|| invalid("missing default bytes"))?,
            )?;
            encoder.data(
                item["name"]
                    .as_str()
                    .ok_or_else(|| invalid("missing default name"))?,
                shape,
                item["dtype_hex"]
                    .as_str()
                    .ok_or_else(|| invalid("missing default type"))?,
                item["size"]
                    .as_u64()
                    .ok_or_else(|| invalid("missing default width"))? as usize,
                &raw,
            )
        })
        .collect()
}

fn parse_dates(plan: &str) -> R<(NaiveDateTime, NaiveDateTime)> {
    let items: Vec<_> = value(plan, "Simulation Date")?
        .split(',')
        .map(str::trim)
        .collect();
    let [date, time, end_date, end_time] = items.as_slice() else {
        return Err(invalid("expected four simulation date fields").into());
    };
    let parse = |d: &str, t: &str| -> R<NaiveDateTime> {
        if matches!(t, "2400" | "24:00") {
            return NaiveDateTime::parse_from_str(&format!("{d} 0000"), "%d%b%Y %H%M")?
                .checked_add_signed(Duration::days(1))
                .ok_or_else(|| invalid("simulation date overflow").into());
        }
        let t = if t == "0" { "0000" } else { t };
        let format = if t.contains(':') {
            "%d%b%Y %H:%M"
        } else {
            "%d%b%Y %H%M"
        };
        Ok(NaiveDateTime::parse_from_str(&format!("{d} {t}"), format)?)
    };
    Ok((parse(date, time)?, parse(end_date, end_time)?))
}

fn event_date(date: NaiveDateTime) -> String {
    if date.format("%H%M").to_string() == "0000" {
        (date - Duration::days(1)).format("%d%b%Y 2400").to_string()
    } else {
        date.format("%d%b%Y %H%M").to_string()
    }
}

fn read_series(unsteady: &str, label: &str) -> R<Vec<f32>> {
    let mut lines = unsteady.lines();
    let header = lines
        .find_map(|line| line.strip_prefix(label).and_then(|v| v.strip_prefix('=')))
        .ok_or_else(|| invalid(label))?;
    let count: usize = header.trim().parse()?;
    let mut values = Vec::with_capacity(count);
    for line in lines {
        for item in line.as_bytes().chunks(8) {
            let input = std::str::from_utf8(item)?.trim();
            values.push(input.parse()?);
        }
        if values.len() >= count {
            break;
        }
    }
    if values.len() != count {
        return Err(invalid("inline series count mismatch").into());
    }
    Ok(values)
}

fn series_rows(series: &[f32], minutes: usize, duration: i64) -> R<Vec<f32>> {
    let step = minutes * 60;
    if duration < 0 || !(duration as usize).is_multiple_of(step) {
        return Err(invalid("fixture requires interval-aligned event window").into());
    }
    let count = duration as usize / step + 1;
    let series = series
        .get(..count)
        .ok_or_else(|| invalid("short inline boundary series"))?;
    Ok(series
        .iter()
        .enumerate()
        .flat_map(|(i, v)| [(i * step) as f32 / 86_400.0, *v])
        .collect())
}

fn source_payload(schema: &Value, directory: &Path, name: &str) -> R<Vec<u8>> {
    let datasets = schema["datasets"]
        .as_array()
        .ok_or_else(|| invalid("missing datasets"))?;
    let dataset = datasets
        .iter()
        .find(|item| item["name"] == name)
        .ok_or_else(|| invalid(name))?;
    let data = dataset["data"]
        .as_str()
        .ok_or_else(|| invalid("missing geometry payload"))?;
    Ok(fs::read(directory.join(data))?)
}

fn external_faces(encoder: &mut Encoder<'_>, schema: &Value, id: i32) -> R<Vec<Value>> {
    let raw = source_payload(
        schema,
        encoder.dir,
        "/Geometry/Boundary Condition Lines/External Faces",
    )?;
    let mut indices = Vec::new();
    let mut points = Vec::new();
    for row in raw.as_chunks::<24>().0 {
        let read = |offset| i32::from_le_bytes(row[offset..offset + 4].try_into().unwrap());
        if read(0) == id {
            if points.is_empty() {
                points.push(read(8));
            } else if points.last() != Some(&read(8)) {
                return Err(invalid("noncontiguous boundary faces").into());
            }
            indices.push(read(4));
            points.push(read(12));
        }
    }

    // Exact fractions from the 7.0.1 Ether Hollow reference. The float32 source
    // station endpoints alone do not recover the original high-precision fractions.
    let reference: (&[i32], &[f32]) = if id == 0 {
        (
            &[20784, 8968, 8103, 8540, 7668, 7211, 7213, 7660],
            &[0.99999297, 1., 1., 1., 1., 1., 1., 0.21458688],
        )
    } else {
        (
            &[
                18993, 18991, 18994, 18996, 18167, 18803, 18387, 18380, 16072,
            ],
            &[
                f32::from_bits(1037459271),
                1.,
                1.,
                1.,
                1.,
                1.,
                1.,
                1.,
                0.46453393,
            ],
        )
    };
    if indices != reference.0 || raw.len() % 24 != 0 {
        return Err(invalid("boundary faces differ from the Ether Hollow fixture").into());
    }
    Ok(vec![
        encoder.f32s("Face Fraction", reference.1, Some(vec![indices.len()]))?,
        encoder.i32s("Face Indexes", &indices, true)?,
        encoder.i32s("Face Point Indexes", &points, true)?,
    ])
}

fn add_plan(
    encoder: &mut Encoder<'_>,
    schema: &mut Value,
    project_path: &Path,
    plan_path: &Path,
    geometry_path: &Path,
    unsteady_path: &Path,
) -> R<()> {
    let plan = fs::read_to_string(plan_path)?;
    let project = fs::read_to_string(project_path)?;
    let unsteady = fs::read_to_string(unsteady_path)?;
    let geometry = fs::read_to_string(geometry_path)?;
    if value(&plan, "UNET D2 Equation")? != "1"
        || value(&unsteady, "Use Restart")? != "0"
        || value(&unsteady, "Precipitation Mode")? != "Disable"
        || value(&unsteady, "Wind Mode")? != "Disable"
        || !unsteady
            .lines()
            .filter(|line| line.starts_with("Use DSS="))
            .all(|line| line.trim_end() == "Use DSS=False")
    {
        return Err(invalid("unsupported Ether Hollow options").into());
    }
    let (start, end) = parse_dates(&plan)?;
    let start_plan = start.format("%d%b%Y %H:%M:%S").to_string();
    let end_plan = end.format("%d%b%Y %H:%M:%S").to_string();
    let window = format!("{start_plan} to {end_plan}");
    let start_event = event_date(start);
    let end_event = event_date(end);
    let project_string = project_path
        .to_str()
        .ok_or_else(|| invalid("project path encoding"))?;
    let filename = |path: &Path| -> R<String> {
        Ok(path
            .file_name()
            .and_then(|x| x.to_str())
            .ok_or_else(|| invalid("filename encoding"))?
            .into())
    };
    let flow_file = filename(unsteady_path)?;
    let geometry_file = filename(geometry_path)?;
    let plan_file = filename(plan_path)?;
    let plan_title = value(&plan, "Plan Title")?;
    let short_id = value(&plan, "Short ID")?;
    let info_values = [
        ("Base Output Interval", value(&plan, "Output Interval")?),
        (
            "Computation Time Step Base",
            value(&plan, "Computation Interval")?,
        ),
        ("Flow Filename", &flow_file),
        ("Flow Title", value(&unsteady, "Flow Title")?),
        ("Geometry Filename", &geometry_file),
        ("Geometry Title", value(&geometry, "Geom Title")?),
        ("Plan Filename", &plan_file),
        ("Plan Name", plan_title),
        ("Plan ShortID", short_id),
        ("Plan Title", plan_title),
        ("Project Filename", project_string),
        ("Project Title", value(&project, "Proj Title")?),
        ("Simulation End Time", &end_plan),
        ("Simulation Start Time", &start_plan),
        ("Time Window", &window),
    ];
    let info = info_values
        .iter()
        .map(|(key, v)| encoder.string(key, &[*v], false))
        .collect::<R<Vec<_>>>()?;
    let mut parameters = parameter_defaults(encoder)?;
    parameters.push(encoder.i32s(
        "1D Cores",
        &[value(&plan, "UNET D1 Cores")?.parse()?],
        false,
    )?);
    parameters.push(encoder.i32s(
        "2D Cores (per mesh)",
        &[value(&plan, "UNET D2 Cores")?.parse()?],
        true,
    )?);
    parameters.push(encoder.string("2D Names", &[AREA], true)?);
    let extra_variables: Vec<_> = plan
        .lines()
        .filter_map(|line| line.strip_prefix("HDF Additional Output Variable="))
        .map(str::trim)
        .collect();
    parameters.push(encoder.string("HDF Additional Output Variables", &extra_variables, true)?);
    let event_attrs = vec![
        encoder.string("Completed Successfully", &["True"], false)?,
        // A deterministic compilation timestamp placeholder. Solver validation checks
        // whether this metadata can differ from the native wall clock.
        encoder.string("Date Processed", &["1/1/2000 12:00:00 AM"], false)?,
    ];
    let startup = encoder.string("Startup Mode", &["Computed"], false)?;
    let groups = schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing geometry groups"))?;
    groups.extend([
        group("/Plan Data", vec![]),
        group("/Plan Data/Plan Information", info),
        group("/Plan Data/Plan Parameters", parameters),
        group("/Event Conditions", event_attrs),
        group("/Event Conditions/Unsteady", vec![]),
        group(
            "/Event Conditions/Unsteady/Initial Conditions",
            vec![startup],
        ),
        group(CONDITIONS, vec![]),
    ]);
    for role in [
        "Flow Hydrographs",
        "Normal Depths",
        "Precipitation Hydrographs",
    ] {
        groups.push(group(&format!("{CONDITIONS}/{role}"), vec![]));
    }

    let mut inflow = external_faces(encoder, schema, 0)?;
    let mut outflow = external_faces(encoder, schema, 1)?;
    for (name, extra) in [("Inflow", &mut inflow), ("Outflow", &mut outflow)] {
        extra.push(encoder.string("2D Flow Area", &[AREA], false)?);
        extra.push(encoder.string("BC Line", &[name], false)?);
        extra.push(encoder.string("Check TW Stage", &["False"], false)?);
        extra.push(encoder.i32s("Node Index", &[1], false)?);
    }
    inflow.push(encoder.f32s("EG Slope For Distributing Flow", &[0.0], None)?);
    let mut rain = vec![
        encoder.string("2D Flow Area", &[AREA], false)?,
        encoder.i32s("Node Index", &[1], false)?,
    ];
    for (data_type, attrs) in [("INST-VAL", &mut inflow), ("PER-CUM", &mut rain)] {
        attrs.push(encoder.string("Data Type", &[data_type], false)?);
        attrs.push(encoder.string("Start Date", &[&start_event], false)?);
        attrs.push(encoder.string("End Date", &[&end_event], false)?);
        attrs.push(encoder.string("Interval", &["Days"], false)?);
    }
    let duration = (end - start).num_seconds();
    let flow_rows = series_rows(&read_series(&unsteady, "Flow Hydrograph")?, 1, duration)?;
    let rain_rows = series_rows(
        &read_series(&unsteady, "Precipitation Hydrograph")?,
        5,
        duration,
    )?;
    let slope: f32 = value(&unsteady, "Friction Slope")?
        .split(',')
        .next()
        .unwrap()
        .parse()?;
    let data = [
        (
            "Flow Hydrographs/2D: DebrisFlowArea BCLine: Inflow",
            flow_rows,
            inflow,
            Some(2),
        ),
        (
            "Normal Depths/2D: DebrisFlowArea BCLine: Outflow",
            vec![slope],
            outflow,
            None,
        ),
        (
            "Precipitation Hydrographs/2D: DebrisFlowArea",
            rain_rows,
            rain,
            Some(2),
        ),
    ];
    let datasets = schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing geometry datasets"))?;
    for (path, values, attrs, columns) in data {
        let dimensions = match columns {
            Some(columns) => vec![values.len() / columns, columns],
            None => vec![values.len()],
        };
        let item = encoder.f32s(&format!("{CONDITIONS}/{path}"), &values, Some(dimensions))?;
        datasets.push(dataset(item, attrs));
    }
    Ok(())
}

/// Commands that write component-only (partial) output or are otherwise outside the qualified
/// release surface. A release build refuses every one of them; they exist only when the
/// `component-commands` feature is enabled, for qualification work on the source tree.
pub const COMPONENT_COMMANDS: &[&str] = &[
    "bald-eagle-1d-components",
    "bald-eagle-2d-bridge-components",
    "bald-eagle-breach",
    "bald-eagle-g01-components",
    "bald-eagle-p18-component",
    "bald-eagle-storage-components",
    "bald-eagle-weights",
    "critical-boundary-components",
    "davis-hdf",
    "dss-1d-bindings",
    "dss-lateral-ordinates",
    "dss7-rain-grid",
    "dss7-rain-grid-weights",
    "inline-gate-sections",
    "internal-stage-flow",
    "klawitter-hdf",
    "muncie-hdf",
    "restart-startup-components",
    "upgu1-normal-depths",
    "wa2-dss6-inputs",
    "wa2-sidecars",
];

/// The command surface of a release build: `build` (full, qualified bundles) and `inspect`
/// (read-only input manifest).
const RELEASE_COMMANDS: &[&str] = &["build", "inspect"];

fn refuse_component_command(args: &[std::ffi::OsString]) -> R<()> {
    let command = args.first().and_then(|command| command.to_str());
    if command.is_some_and(|command| RELEASE_COMMANDS.contains(&command)) {
        return Ok(());
    }
    let shown = command.unwrap_or("(unreadable)");
    Err(invalid(&format!(
        "profile.unqualified: '{shown}' is not a release command. Only {} are available: component commands write partial output and are not part of a qualified bundle",
        RELEASE_COMMANDS.join(" and ")
    ))
    .into())
}

/// Run the compiler with command-line style arguments (without the program name).
///
/// A release build accepts `build PROJECT PLAN WRITER DIRECTORY` and `inspect PROJECT PLAN`.
/// Every build path checks the plan identity and the fingerprints of its inputs and returns an
/// error for anything outside a qualified profile. The component commands are refused unless the
/// `component-commands` feature is enabled ([`COMPONENT_COMMANDS`]).
pub fn run<I: IntoIterator<Item = std::ffi::OsString>>(args: I) -> R<()> {
    let args: Vec<_> = args.into_iter().collect();
    if !cfg!(feature = "component-commands") {
        refuse_component_command(&args)?;
    }
    if let [command, flow, sha256, writer, output] = args.as_slice()
        && command == "restart-startup-components"
    {
        return startup_restart::build_components(
            Path::new(flow),
            sha256
                .to_str()
                .ok_or_else(|| invalid("invalid restart SHA-256"))?,
            Path::new(writer),
            Path::new(output),
        );
    }

    if let [command, plan, flow, geometry, writer, output] = args.as_slice()
        && command == "critical-boundary-components"
    {
        return critical_boundary::build_components(
            Path::new(plan),
            Path::new(flow),
            Path::new(geometry),
            Path::new(writer),
            Path::new(output),
        );
    }

    if let [command, flow, geometry] = args.as_slice()
        && command == "dss-1d-bindings"
    {
        let report = lwi_1d_bindings::bindings(Path::new(flow), Path::new(geometry))?;
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }
    if let [command, project, plan, output] = args.as_slice()
        && (command == "dss7-rain-grid" || command == "dss7-rain-grid-weights")
    {
        #[cfg(feature = "dss")]
        return dss7_grid::build(
            Path::new(project),
            plan.to_str()
                .ok_or_else(|| invalid("invalid plan number"))?,
            Path::new(output),
            command == "dss7-rain-grid-weights",
        );
        #[cfg(not(feature = "dss"))]
        {
            let _ = (project, plan, output);
            return Err(invalid(DSS_BUILD_REQUIRED).into());
        }
    }

    if let [command, project, plan, destination] = args.as_slice()
        && command == "wa2-sidecars"
    {
        let sources = source::resolve(
            Path::new(project),
            plan.to_str()
                .ok_or_else(|| invalid("invalid plan number"))?,
        )?;
        let inputs = sources.manifest()?;
        let destination = Path::new(destination);
        let (_lock, stage) = stage_publication(destination)?;
        let output = stage.path().join("sidecars");
        fs::create_dir(&output)?;
        let boundary = output.join("WA2.b01");
        let execution = output.join("WA2.x01");
        fs::write(
            &boundary,
            davis_sidecars::wa2_boundary(&sources, &same_area::WA2)?,
        )?;
        fs::write(
            &execution,
            wa2_execution::compile(&sources, &same_area::WA2)?,
        )?;
        let outputs = [&boundary, &execution]
            .into_iter()
            .map(|path| {
                let mut record = source::assessment(path)?;
                record["path"] = json!(path.file_name());
                Ok(record)
            })
            .collect::<R<Vec<_>>>()?;
        if sources.manifest()? != inputs {
            return Err(invalid("source inputs changed during WA2 sidecar assembly").into());
        }
        fs::write(
            output.join("sidecars.json"),
            serde_json::to_vec_pretty(&json!({"inputs": inputs, "outputs": outputs}))?,
        )?;
        fs::rename(output, destination)?;
        return Ok(());
    }

    if let [command, plan, flow, destination] = args.as_slice()
        && command == "wa2-dss6-inputs"
    {
        #[cfg(feature = "dss")]
        return wa2_dss::build(Path::new(plan), Path::new(flow), Path::new(destination));
        #[cfg(not(feature = "dss"))]
        {
            let _ = (plan, flow, destination);
            return Err(invalid(DSS_BUILD_REQUIRED).into());
        }
    }

    if let [command, plan, flow, destination] = args.as_slice()
        && command == "dss-lateral-ordinates"
    {
        #[cfg(feature = "dss")]
        return dss_lateral::build(Path::new(plan), Path::new(flow), Path::new(destination));
        #[cfg(not(feature = "dss"))]
        {
            let _ = (plan, flow, destination);
            return Err(invalid(DSS_BUILD_REQUIRED).into());
        }
    }

    if let [command, project, writer, destination] = args.as_slice()
        && command == "bald-eagle-p18-component"
    {
        return bald_eagle_p18::build(
            &source::resolve(Path::new(project), "18")?,
            Path::new(writer),
            Path::new(destination),
        );
    }
    if let [command, geometry, destination] = args.as_slice()
        && command == "bald-eagle-weights"
    {
        return grid_weights::export(Path::new(geometry), Path::new(destination));
    }
    if let [command, project, plan, destination] = args.as_slice()
        && command == "bald-eagle-breach"
    {
        let sources = source::resolve(
            Path::new(project),
            plan.to_str()
                .ok_or_else(|| invalid("invalid plan number"))?,
        )?;
        return bald_eagle_breach_components(&sources, Path::new(destination));
    }
    if let [command, project, plan] = args.as_slice()
        && command == "inspect"
    {
        let resolved = source::resolve(
            Path::new(project),
            plan.to_str()
                .ok_or_else(|| invalid("invalid plan number"))?,
        )?;
        println!("{}", serde_json::to_string_pretty(&resolved.manifest()?)?);
        return Ok(());
    }
    if let [command, project, plan, destination] = args.as_slice()
        && matches!(
            command.to_str(),
            Some("internal-stage-flow" | "inline-gate-sections")
        )
    {
        let selected = plan
            .to_str()
            .ok_or_else(|| invalid("invalid plan number"))?;
        let sources = source::resolve(Path::new(project), selected)?;
        let destination = Path::new(destination);
        return if command == "internal-stage-flow" {
            internal_stage_flow::build(&sources, destination)
        } else {
            stock_1d_inline_gates::build(&sources, destination)
        };
    }
    if let [command, project, plan, writer, destination] = args.as_slice()
        && command == "upgu1-normal-depths"
    {
        let selected = plan
            .to_str()
            .ok_or_else(|| invalid("invalid plan number"))?;
        let sources = source::resolve(Path::new(project), selected)?;
        return upgu1_boundaries::build(&sources, Path::new(writer), Path::new(destination));
    }
    if let [command, project, plan, writer, destination] = args.as_slice()
        && command == "klawitter-hdf"
    {
        let selected = plan
            .to_str()
            .ok_or_else(|| invalid("invalid plan number"))?;
        return build_klawitter(
            Path::new(project),
            selected,
            Path::new(writer),
            Path::new(destination),
            false,
        );
    }
    if let [command, project, plan, writer, destination] = args.as_slice()
        && command == "davis-hdf"
    {
        let selected = plan
            .to_str()
            .ok_or_else(|| invalid("invalid plan number"))?;
        let sources = source::resolve(Path::new(project), selected)?;
        return davis_hdf::build(&sources, Path::new(writer), Path::new(destination));
    }
    if let [command, project, plan, writer, destination] = args.as_slice()
        && matches!(
            command.to_str(),
            Some("bald-eagle-g01-components" | "bald-eagle-storage-components")
        )
    {
        let selected = plan
            .to_str()
            .ok_or_else(|| invalid("invalid plan number"))?;
        let sources = source::resolve(Path::new(project), selected)?;
        let (plans, error) = if command == "bald-eagle-g01-components" {
            (["01", "02"], "Bald Eagle g01 components require p01 or p02")
        } else {
            (
                ["04", "19"],
                "Bald Eagle storage components require p04 or p19",
            )
        };
        if !plans.contains(&sources.plan_number.as_str()) {
            return Err(invalid(error).into());
        }
        return bald_eagle_g01::build(
            &sources,
            Path::new(writer),
            Path::new(destination),
            false,
            false,
            None,
            false,
        );
    }
    if let [command, project, plan, writer, destination] = args.as_slice()
        && (command == "bald-eagle-1d-components" || command == "bald-eagle-2d-bridge-components")
    {
        let plan = plan
            .to_str()
            .ok_or_else(|| invalid("invalid plan identifier"))?;
        let sources = source::resolve(Path::new(project), plan)?;
        let build = if command == "bald-eagle-1d-components" {
            bald_eagle_1d::build_components
        } else {
            bald_eagle_p05::build_components
        };
        return build(&sources, Path::new(writer), Path::new(destination));
    }
    if let [command, project, plan, writer, destination] = args.as_slice()
        && command == "muncie-hdf"
    {
        let selected = plan
            .to_str()
            .ok_or_else(|| invalid("invalid plan number"))?;
        let sources = source::resolve(Path::new(project), selected)?;
        return muncie_hdf::build(&sources, Path::new(writer), Path::new(destination));
    }
    if let [command, project, plan, writer, destination, options @ ..] = args.as_slice()
        && command == "build"
    {
        let (options, frozen_ledger) = match options {
            [options @ .., flag, path] if flag == "--frozen-geometry-ledger" => {
                (options, Some(Path::new(path)))
            }
            _ => (options, None),
        };
        let (one_core, geometry_refresh, primary_geometry) = match options {
            [] => (false, None, false),
            [flag, count] if flag == "--cores" && count == "1" => (true, None, false),
            [flag, count, primary]
                if flag == "--cores" && count == "1" && primary == "--primary-geometry" =>
            {
                (true, None, true)
            }
            [flag, count, refresh, path]
                if flag == "--cores" && count == "1" && refresh == "--geometry-refresh" =>
            {
                (true, Some(Path::new(path)), false)
            }
            _ => {
                return Err(invalid(
                    "expected --cores 1 [--geometry-refresh CACHE | --primary-geometry] [--frozen-geometry-ledger FILE]",
                )
                .into());
            }
        };
        let project = Path::new(project);
        let selected = plan
            .to_str()
            .ok_or_else(|| invalid("invalid plan number"))?;
        if let Some(ledger) = frozen_ledger {
            if !one_core || primary_geometry {
                return Err(invalid(
                    "--frozen-geometry-ledger requires --cores 1 without --primary-geometry",
                )
                .into());
            }
            let resolved = source::resolve(project, selected)?;
            let admission = one_core_features::verify(&resolved, ledger)?;
            admission.recipe.validate_refresh(geometry_refresh)?;
            return build_bundle(
                &resolved,
                Path::new(writer),
                Path::new(destination),
                true,
                geometry_refresh,
                false,
                Some(admission),
            );
        }
        // Legacy geometry is a complete, fingerprinted input. Refuse
        // refresh substitutions and retain the 7.x stock routes unchanged.
        if geometry_refresh.is_none()
            && (matches!(
                project.file_name().and_then(|v| v.to_str()),
                Some(
                    "BaldEagleDamBrk.prj"
                        | "Chippewa_2D.prj"
                        | "Amite_WA3.prj"
                        | "MIDG02.prj"
                        | "UPGU3.prj"
                )
            ) || same_area::is_inline_inflow_project(project))
            && matches!(selected, "01" | "02" | "06" | "18" | "19")
            && let Ok(legacy) = source::resolve(project, selected)
            && legacy66::is_legacy(&legacy)?
        {
            return legacy66::build(&legacy, Path::new(writer), Path::new(destination));
        }
        if one_core
            && project.file_name().and_then(|name| name.to_str()) != Some("BaldEagleDamBrk.prj")
            && !(geometry_refresh.is_some()
                && stock_geometry_refresh::Profile::for_plan(project, selected).is_some())
        {
            return Err(invalid(
                "--cores 1 requires --frozen-geometry-ledger for feature admission; legacy stock profiles may require --geometry-refresh",
            )
            .into());
        }
        if registry::is_direct(
            registry::KLAWITTER,
            project.file_name().and_then(|name| name.to_str()),
        ) {
            return build_klawitter(
                project,
                selected,
                Path::new(writer),
                Path::new(destination),
                true,
            );
        }
        let resolved = source::resolve(project, selected)?;
        return build_bundle(
            &resolved,
            Path::new(writer),
            Path::new(destination),
            one_core,
            geometry_refresh,
            primary_geometry,
            None,
        );
    }
    let [source, geometry_schema, bundle] = args.as_slice() else {
        return Err(invalid(
            "usage: fast-precompute prototype inspect PROJECT PLAN | build PROJECT PLAN WRITER DIRECTORY [--cores 1 [--geometry-refresh CACHE | --primary-geometry]] | dss-lateral-ordinates PLAN_FILE UNSTEADY_FILE DIRECTORY | dss-1d-bindings UNSTEADY_FILE GEOMETRY_HDF | dss7-rain-grid PROJECT PLAN DIRECTORY | dss7-rain-grid-weights PROJECT PLAN DIRECTORY | wa2-sidecars PROJECT PLAN DIRECTORY | wa2-dss6-inputs PLAN_FILE UNSTEADY_FILE DIRECTORY | bald-eagle-g01-components PROJECT PLAN WRITER DIRECTORY | bald-eagle-storage-components PROJECT PLAN WRITER DIRECTORY | bald-eagle-p18-component PROJECT WRITER DIRECTORY | muncie-hdf PROJECT PLAN WRITER DIRECTORY | davis-hdf PROJECT PLAN WRITER FILE | klawitter-hdf PROJECT PLAN WRITER DIRECTORY | restart-startup-components UNSTEADY_FILE SHA256 WRITER DIRECTORY | critical-boundary-components PLAN_FILE UNSTEADY_FILE GEOMETRY_FILE WRITER DIRECTORY | internal-stage-flow PROJECT PLAN DIRECTORY | inline-gate-sections PROJECT PLAN DIRECTORY | upgu1-normal-depths PROJECT PLAN WRITER DIRECTORY | SOURCE_DIR GEOMETRY_SCHEMA BUNDLE_DIR",
        )
        .into());
    };
    let source = Path::new(source);
    let geometry_schema = Path::new(geometry_schema);
    let bundle = Path::new(bundle);
    let (_lock, stage) = stage_publication(bundle)?;
    let parent = geometry_schema
        .parent()
        .ok_or_else(|| invalid("missing geometry directory"))?;
    let mut schema: Value = serde_json::from_slice(&fs::read(geometry_schema)?)?;
    let project = source.join("EtherHollow.prj");
    let plan = source.join("EtherHollow.p01");
    let geometry = source.join("EtherHollow.g01");
    let unsteady = source.join("EtherHollow.u01");
    let sidecars = sidecar::compile(&project, &plan, &geometry, &unsteady)
        .map_err(|message| invalid(&message))?;
    add_plan(
        &mut Encoder {
            dir: parent,
            next: 0,
        },
        &mut schema,
        &project,
        &plan,
        &geometry,
        &unsteady,
    )?;
    let prepared = stage.path().join("bundle");
    fs::create_dir(&prepared)?;
    fs::write(prepared.join("EtherHollow.b01"), sidecars.boundary)?;
    fs::write(prepared.join("EtherHollow.x01"), sidecars.execution)?;
    fs::write(
        parent.join("rust-plan-schema.json"),
        serde_json::to_vec_pretty(&schema)?,
    )?;
    fs::rename(prepared, bundle)?;
    Ok(())
}

fn invoke_writer(writer: &Path, args: &[&Path]) -> R<()> {
    // Every route hands its plan schema to the writer here, so the host-dependent core
    // counts are rebased once for all routes (identity on the qualified 8-processor host).
    if let [schema, _] = args
        && schema.extension().is_some_and(|ext| ext == "json")
    {
        host_cores::rebase_schema_file(schema, host_cores::host_processors()?.count)?;
    }
    run_writer(writer, args)
}

/// Run the HDF writer on a schema whose core counts are already final.
fn run_writer(writer: &Path, args: &[&Path]) -> R<()> {
    let status = std::process::Command::new(writer).args(args).status()?;
    if !status.success() {
        // Not `InvalidData`: a failed writer says nothing about the model.
        return Err(io::Error::other(format!("HDF writer failed with {status}")).into());
    }
    Ok(())
}

fn stage_publication(destination: &Path) -> R<(fs::File, tempfile::TempDir)> {
    let parent = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let name = destination
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| invalid("invalid destination name"))?;
    let lock_path = parent.join(format!(".{name}.publish.lock"));
    let lock = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)?;
    lock.try_lock()?;
    if destination.exists() {
        return Err(invalid("bundle destination already exists").into());
    }
    let stage = tempfile::Builder::new()
        .prefix(".ras-precompute-")
        .tempdir_in(parent)?;
    Ok((lock, stage))
}

#[cfg(feature = "dss")]
fn build_klawitter(
    project: &Path,
    plan: &str,
    writer: &Path,
    destination: &Path,
    full_bundle: bool,
) -> R<()> {
    let (_lock, stage) = stage_publication(destination)?;
    let bundle = stage.path().join("bundle");
    fs::create_dir(&bundle)?;
    let hdf_name = "KLW_2D.p01.tmp.hdf";
    let hdf = bundle.join(hdf_name);
    let (inputs, release) = klawitter_hdf::compile(project, plan, writer, &hdf)?;
    let mut names = vec![hdf_name];
    if full_bundle {
        let sidecars = klawitter_hdf::compile_sidecars(project, plan, &inputs, release)?;
        fs::write(bundle.join("KLW_2D.b01"), sidecars.boundary)?;
        fs::write(bundle.join("KLW_2D.x01"), sidecars.execution)?;
        let plan_path = inputs["plan"]["path"]
            .as_str()
            .ok_or_else(|| invalid("missing Klawitter plan path"))?;
        let staged_plan = bundle.join("KLW_2D.p01");
        fs::copy(plan_path, &staged_plan)?;
        if source::assessment(&staged_plan)?["sha256"] != inputs["plan"]["sha256"] {
            return Err(invalid("Klawitter plan changed during staging").into());
        }
        names.extend(["KLW_2D.b01", "KLW_2D.x01", "KLW_2D.p01"]);
    }
    let profile = match (release, full_bundle) {
        (davis_hdf::DavisRelease::V701, true) => "klawitter-7.0.1-dss7",
        (davis_hdf::DavisRelease::V701, false) => "klawitter-7.0.1-dss7-hdf",
        (davis_hdf::DavisRelease::V702, true) => "klawitter-7.0.2-dss7",
        (davis_hdf::DavisRelease::V702, false) => "klawitter-7.0.2-dss7-hdf",
    };
    let outputs = names
        .into_iter()
        .map(|name| {
            let mut entry = source::assessment(&bundle.join(name))?;
            entry["path"] = json!(name);
            Ok(entry)
        })
        .collect::<R<Vec<_>>>()?;
    let receipt = json!({
        "schema_version": 1,
        "profile": profile,
        "input_manifest": inputs,
        "outputs": outputs,
    });
    fs::write(
        bundle.join("build-receipt.json"),
        serde_json::to_vec_pretty(&receipt)?,
    )?;
    fs::rename(bundle, destination)?;
    Ok(())
}

#[cfg(not(feature = "dss"))]
const DSS_BUILD_REQUIRED: &str =
    "this profile requires the optional DSS-enabled experimental compiler";

#[cfg(not(feature = "dss"))]
fn build_klawitter(
    _project: &Path,
    _plan: &str,
    _writer: &Path,
    _destination: &Path,
    _full_bundle: bool,
) -> R<()> {
    Err(invalid(DSS_BUILD_REQUIRED).into())
}

fn build_bundle(
    resolved: &source::ProjectSources,
    writer: &Path,
    destination: &Path,
    one_core: bool,
    geometry_refresh: Option<&Path>,
    primary_geometry: bool,
    feature_admission: Option<one_core_features::Admission>,
) -> R<()> {
    if feature_admission.is_none()
        && registry::is_direct(
            same_area::WA2.name,
            resolved.project.file_name().and_then(|name| name.to_str()),
        )
    {
        #[cfg(feature = "dss")]
        return wa2_event::build(resolved, writer, destination, &same_area::WA2, None);
        #[cfg(not(feature = "dss"))]
        return Err(invalid(DSS_BUILD_REQUIRED).into());
    }
    if let Some(admission) = &feature_admission
        && matches!(admission.recipe, one_core_features::Recipe::SameMeshWeirs)
    {
        if resolved.manifest()?["inputs"]["geometry_hdf"]["sha256"] != admission.pin.sha256 {
            return Err(invalid(
                "frozen geometry pin: compiled geometry changed before compilation",
            )
            .into());
        }
        #[cfg(feature = "dss")]
        return wa2_event::build(
            resolved,
            writer,
            destination,
            &same_area::WA3,
            Some(&admission.evidence()),
        );
        #[cfg(not(feature = "dss"))]
        return Err(invalid(DSS_BUILD_REQUIRED).into());
    }

    let is_bald_1d_source = feature_admission.is_none() && bald_eagle_1d::matches(resolved);
    if primary_geometry {
        bald_eagle_primary_geometry::check_sources(resolved)?;
    }
    if one_core && is_bald_1d_source {
        return Err(invalid("--cores 1 is scoped to BaldEagleCrkMulti2D").into());
    }
    if feature_admission.is_none()
        && !is_bald_1d_source
        && registry::is_bald_eagle_g01(
            resolved.project.file_name().and_then(|name| name.to_str()),
            resolved.plan_number.as_str(),
        )
    {
        return bald_eagle_g01::build(
            resolved,
            writer,
            destination,
            true,
            one_core,
            geometry_refresh,
            primary_geometry,
        );
    }
    #[cfg(not(feature = "dss"))]
    if resolved.gridded_dss.is_some() {
        return Err(invalid(DSS_BUILD_REQUIRED).into());
    }
    let feature_profile = feature_admission
        .as_ref()
        .map(|admission| admission.recipe.profile());
    let profile = match feature_profile {
        Some(profile) => profile,
        None => registry::select(
            resolved.project.file_name().and_then(|name| name.to_str()),
            resolved.plan_number.as_str(),
            resolved.sediment_active,
            resolved.english,
            is_bald_1d_source,
            resolved.gridded_dss.is_some(),
        )
        .ok_or_else(|| invalid("unsupported full-bundle build profile"))?,
    };
    #[cfg(not(feature = "dss"))]
    if (profile == ungaged_plan::PROFILE && resolved.plan_number == "02")
        || profile == mannings_calibration_plan::PROFILE
    {
        return Err(invalid(DSS_BUILD_REQUIRED).into());
    }
    let input_manifest = || -> R<Value> {
        let mut manifest = resolved.manifest()?;
        if profile == ungaged_plan::PROFILE
            && let Some(dss) = ungaged_plan::dss_input(resolved)?
        {
            manifest["inputs"]["observed_dss"] = dss;
        }
        if profile == bald_eagle_1d::PROFILE
            && let Some((_, dss)) = bald_eagle_1d::dss_input(resolved)?
        {
            manifest["inputs"]["boundary_dss"] = dss;
        }
        if profile == encroachment_plan::PROFILE {
            manifest["inputs"]["encroachment_base_result"] =
                encroachment_plan::base_assessment(resolved)?;
        }
        if profile == mannings_calibration_plan::PROFILE {
            manifest["inputs"]["calibration_dss"] =
                mannings_calibration_plan::dss_assessment(resolved)?;
        }
        if profile == bald_eagle_p17::PROFILE {
            let (_, dss) = bald_eagle_p17::dss_input(resolved)?;
            manifest["inputs"]["boundary_dss"] = dss;
        }
        if profile == bald_eagle_p13::PROFILE {
            let (_, dss) = bald_eagle_p13::dss_input(resolved)?;
            manifest["inputs"]["boundary_dss"] = dss;
        }
        if profile == toro_negro_plan::PROFILE {
            manifest["inputs"]["restart"] = toro_negro_plan::restart(resolved)?.identity();
        }
        Ok(manifest)
    };
    let (_lock, stage) = stage_publication(destination)?;
    let input_receipt = input_manifest()?;
    if let Some(admission) = &feature_admission
        && input_receipt["inputs"]["geometry_hdf"]["sha256"] != admission.pin.sha256
    {
        return Err(
            invalid("frozen geometry pin: compiled geometry changed before compilation").into(),
        );
    }
    let is_ether = profile == registry::ETHER_HOLLOW;
    let is_chippewa = profile == registry::CHIPPEWA;
    let is_siletz = profile == registry::SILETZ;
    let is_davis = profile == registry::DAVIS;
    let is_muncie = profile == registry::MUNCIE;
    let is_levee_breach = profile == levee_breach_plan::PROFILE;
    let is_l40_levee = profile == l40_levee_plan::PROFILE;
    let is_navigation = profile == navigation_dam_plan::PROFILE;
    let is_bald_legacy = profile == bald_eagle_legacy_plan::PROFILE;
    let is_junction = profile == registry::JUNCTION;
    let is_beaver_crossings = profile == beaver_crossings_plan::PROFILE;
    let is_beaver = profile == stock_1d::PROFILE;
    let is_groundwater = profile == groundwater_interac::PROFILE;
    let is_stock_rules = profile == rule_stock_plan::PROFILE;
    let is_two_gates = profile == two_gates::PROFILE;
    let is_three_reaches = profile == three_reaches::PROFILE;
    let is_three_unsteady = profile == three_unsteady::PROFILE;
    let is_ib = profile == ib_stage_full::PROFILE;
    let is_inline_gates = profile == inline_gates_full::PROFILE;
    let is_mixed_flow = profile == mixed_flow_plan::PROFILE;
    let is_toro_negro = profile == toro_negro_plan::PROFILE;
    let is_toro_negro_upper = profile == toro_negro_upper_plan::PROFILE;
    let is_stock_crossings = profile == stock_crossings_plan::PROFILE;
    let is_bald_p18 = profile == bald_eagle_p18::PROFILE;
    let is_bald_p15 = profile == bald_eagle_p15::PROFILE;
    let is_bald_p17 = profile == bald_eagle_p17::PROFILE;
    let is_bald_p13 = profile == bald_eagle_p13::PROFILE;
    let is_bald_p05 = profile == bald_eagle_p05::PROFILE;
    let is_diamond = profile == diamond_plan::PROFILE;
    let is_baxter = profile == baxter_plan::PROFILE;
    let is_orleans = profile == orleans_plan::PROFILE;
    let is_encroachment = profile == encroachment_plan::PROFILE;
    let is_mannings_calibration = profile == mannings_calibration_plan::PROFILE;
    let is_bald_1d = profile == bald_eagle_1d::PROFILE;
    let is_sedrulelat = profile == sedrulelat_plan::PROFILE;
    let is_weise = profile == weise_plan::PROFILE;
    let is_ungaged = profile == ungaged_plan::PROFILE;
    let is_pumps = profile == pumps_plan::PROFILE;
    let is_stock_gates = profile == stock_gate_plans::PROFILE;
    let is_contexp = profile == contexp_plan::PROFILE;
    let is_hager = profile == hager_plan::PROFILE;
    let is_modpuls = profile == modpuls_plan::PROFILE;
    let is_overflow_complex = profile == overflow_complex_plan::PROFILE;
    let is_overflow = profile == overflow_plan::PROFILE;
    let mut bald_release = None;
    let mut profile = profile;
    let ether_release = if is_ether {
        Some(require_ether_hollow_revision(&input_receipt, resolved)?)
    } else {
        None
    };
    let chippewa_release = if is_chippewa {
        Some(chippewa_plan::require_profile(&input_receipt)?)
    } else {
        None
    };
    if let Some(release) = ether_release {
        profile = release.profile();
    } else if let Some(release) = chippewa_release {
        profile = release.profile();
    } else if is_siletz {
        profile = siletz::require_profile(&input_receipt)?;
    } else if is_davis {
        davis_hdf::require_profile(resolved, &input_receipt)?;
    } else if is_muncie {
        muncie_hdf::require_profile(resolved, &input_receipt)?;
    } else if is_levee_breach {
        levee_breach_plan::require_profile(resolved, &input_receipt)?;
    } else if is_l40_levee {
        l40_levee_plan::require_profile(resolved, &input_receipt)?;
    } else if is_navigation {
        navigation_dam_plan::require_profile(resolved, &input_receipt)?;
    } else if is_bald_legacy {
        bald_eagle_legacy_plan::require_profile(resolved, &input_receipt)?;
    } else if is_junction {
        junction_hdf::require_profile(resolved, &input_receipt)?;
    } else if is_beaver_crossings {
        beaver_crossings_plan::require_profile(resolved, &input_receipt)?;
    } else if is_stock_rules {
        rule_stock_plan::require_profile(resolved, &input_receipt)?;
    } else if is_beaver {
        stock_1d::require_profile(resolved, &input_receipt)?;
    } else if is_groundwater {
        groundwater_interac::require_profile(resolved, &input_receipt)?;
    } else if is_two_gates {
        two_gates::require_profile(resolved, &input_receipt)?;
    } else if is_three_reaches {
        three_reaches::require_profile(resolved, &input_receipt)?;
    } else if is_three_unsteady {
        three_unsteady::require_profile(resolved, &input_receipt)?;
    } else if is_ib {
        ib_stage_full::require_profile(resolved, &input_receipt)?;
    } else if is_inline_gates {
        inline_gates_full::require_profile(resolved, &input_receipt)?;
    } else if is_mixed_flow {
        mixed_flow_plan::require_profile(resolved, &input_receipt)?;
    } else if is_toro_negro {
        toro_negro_plan::require_profile(resolved, &input_receipt)?;
    } else if is_toro_negro_upper {
        toro_negro_upper_plan::require_profile(resolved, &input_receipt)?;
    } else if is_stock_crossings {
        stock_crossings_plan::require_profile(resolved, &input_receipt)?;
    } else if is_bald_1d {
        bald_eagle_1d::require_profile(resolved, &input_receipt)?;
    } else if is_bald_p15 {
        bald_eagle_p15::require_profile(resolved, &input_receipt)?;
    } else if is_bald_p17 {
        bald_eagle_p17::require_profile(resolved, &input_receipt)?;
    } else if is_mannings_calibration {
        mannings_calibration_plan::require_profile(resolved, &input_receipt)?;
    } else if is_encroachment {
        encroachment_plan::require_profile(resolved, &input_receipt)?;
    } else if is_orleans {
        orleans_plan::require_profile(resolved, &input_receipt)?;
    } else if is_baxter {
        baxter_plan::require_profile(resolved, &input_receipt)?;
    } else if is_diamond {
        diamond_plan::require_profile(resolved, &input_receipt)?;
    } else if is_bald_p05 {
        bald_eagle_p05::require_profile(resolved, &input_receipt)?;
    } else if is_bald_p13 {
        bald_eagle_p13::require_profile(resolved, &input_receipt)?;
    } else if is_bald_p18 {
        bald_eagle_p18::require_profile(resolved, &input_receipt)?;
    } else if is_sedrulelat {
        sedrulelat_plan::require_profile(resolved, &input_receipt)?;
    } else if is_weise {
        weise_plan::require_profile(resolved, &input_receipt)?;
    } else if is_ungaged {
        ungaged_plan::require_profile(resolved, &input_receipt)?;
    } else if is_pumps {
        pumps_plan::require_profile(resolved, &input_receipt)?;
    } else if is_stock_gates {
        stock_gate_plans::require_profile(resolved, &input_receipt)?;
    } else if is_contexp {
        if feature_admission.is_none() {
            contexp_plan::require_profile(resolved, &input_receipt)?;
        }
    } else if is_hager {
        hager_plan::require_profile(resolved, &input_receipt)?;
    } else if is_modpuls {
        if feature_admission.is_none() {
            modpuls_plan::require_profile(resolved, &input_receipt)?;
        }
    } else if is_overflow_complex {
        overflow_complex_plan::require_profile(resolved, &input_receipt)?;
    } else if is_overflow {
        overflow_plan::require_profile(resolved, &input_receipt)?;
    } else {
        let release = bald_eagle_plan::require_profile(resolved, &input_receipt)?;
        if matches!(release, bald_eagle_g01::Release::V702) {
            profile = match resolved.plan_number.as_str() {
                "03" => "bald-eagle-7.0.2-breach",
                "06" => "bald-eagle-7.0.2-dss6",
                _ => return Err(invalid("unknown Bald Eagle g09 7.0.2 profile").into()),
            };
        }
        bald_release = Some(release);
    }
    let pinned_schema_dir = stage.path().join("schema");
    invoke_writer(
        writer,
        &[
            Path::new("export"),
            &resolved.geometry_hdf,
            &pinned_schema_dir,
        ],
    )?;
    let path = pinned_schema_dir.join("schema.json");
    let mut schema: Value = serde_json::from_slice(&fs::read(path)?)?;
    // Plain route only: a fast-preprocess geometry HDF carries one extra root attribute.
    // It is ignored for the content comparison and nothing else (see
    // `geometry_source::remove_fast_preprocess_producer`). The refresh and frozen-geometry
    // routes keep refusing such a file.
    let fast_preprocess = geometry_refresh.is_none()
        && feature_admission.is_none()
        && geometry_source::remove_fast_preprocess_producer(&mut schema);
    let feature_refresh = feature_admission.as_ref().and(geometry_refresh);
    let stock_refresh = geometry_refresh
        .filter(|_| feature_admission.is_none())
        .and_then(|cache| {
            stock_geometry_refresh::Profile::for_plan(&resolved.project, &resolved.plan_number)
                .map(|profile| (profile, cache))
        });
    let schema_dir = if stock_refresh.is_some() || feature_refresh.is_some() {
        stage.path().join("refreshed-schema")
    } else {
        pinned_schema_dir.clone()
    };
    let feature_refresh_identity = if let Some(cache) = feature_refresh {
        let (refreshed, identity) = inline_gate_geometry_refresh::export(
            writer,
            &resolved.geometry_hdf,
            &pinned_schema_dir,
            &schema,
            cache,
            &schema_dir,
        )?;
        schema = refreshed;
        Some(identity)
    } else {
        None
    };
    let mut stock_identity = None;
    let mut use_stock_refresh = |schema: &mut Value, qualified_source: bool| -> R<()> {
        if let Some((profile, cache)) = &stock_refresh {
            if !qualified_source {
                return Err(invalid(
                    "single-core refresh requires the qualified 7.0.2 stock source",
                )
                .into());
            }
            // Use the verified compiled geometry before assembling plan and event data.
            // This retains the cache's typed attributes and compound edit fields.
            let (refreshed, identity) = profile.export(writer, cache, &schema_dir)?;
            *schema = refreshed;
            stock_identity = Some(identity);
        }
        Ok(())
    };
    let admitted_primary = primary_geometry
        .then(|| bald_eagle_primary_geometry::verify(resolved, &schema, &schema_dir))
        .transpose()?;
    let mut encoder = Encoder {
        dir: &schema_dir,
        next: 0,
    };
    let mut structure_edit_clamp = None;
    let sidecars = if let Some(release) = ether_release {
        if release == sidecar::EtherRelease::V702
            && geometry_source::schema_fingerprint(&schema, &schema_dir)?
                != "f328e983392ad0566162b36928d93e3a93f365fd650c59816ca3257cb0655bc6"
        {
            return Err(
                invalid("Ether Hollow p01 requires the qualified 7.0.2 geometry payload").into(),
            );
        }
        let sidecars = sidecar::compile_for(
            &resolved.project,
            &resolved.plan,
            &resolved.geometry,
            &resolved.unsteady,
            release,
        )
        .map_err(|error| invalid(&error))?;
        add_plan(
            &mut encoder,
            &mut schema,
            &resolved.project,
            &resolved.plan,
            &resolved.geometry,
            &resolved.unsteady,
        )?;
        sidecars
    } else if is_siletz {
        siletz::compile(&mut encoder, &mut schema, resolved)?
    } else if is_davis {
        let release = davis_hdf::require_geometry(&input_receipt, &schema, &pinned_schema_dir)?;
        use_stock_refresh(&mut schema, release == davis_hdf::DavisRelease::V702)?;
        profile = release.profile();
        davis_hdf::append(&mut encoder, &mut schema, resolved, release)?;
        davis_sidecars::compile_for(resolved, release)?
    } else if is_muncie {
        let release =
            muncie_hdf::require_geometry(resolved, &input_receipt, &schema, &pinned_schema_dir)?;
        use_stock_refresh(
            &mut schema,
            matches!(release, muncie_hdf::MuncieRelease::V702),
        )?;
        profile = release.profile();
        muncie_hdf::append(&mut encoder, &mut schema, resolved)?;
        muncie_sidecars::compile(resolved, release.banner())?
    } else if is_levee_breach {
        levee_breach_plan::require_geometry(&schema, &schema_dir, resolved)?;
        levee_breach_plan::append(&mut encoder, &mut schema, resolved)?;
        sidecar::Sidecars {
            boundary: levee_breach_plan::boundary(resolved)?,
            execution: beaver_crossings_execution::compile_levee(resolved)?,
        }
    } else if is_l40_levee {
        l40_levee_plan::require_geometry(&schema, &schema_dir)?;
        l40_levee_plan::append(&mut encoder, &mut schema, resolved)?;
        sidecar::Sidecars {
            boundary: l40_levee_plan::boundary(resolved)?,
            execution: l40_levee_execution::compile(resolved)?,
        }
    } else if is_navigation {
        navigation_dam_plan::require_geometry(&schema, &schema_dir, resolved)?;
        navigation_dam_plan::append(&mut encoder, &mut schema, resolved)?;
        sidecar::Sidecars {
            boundary: navigation_dam_plan::boundary(resolved)?,
            execution: navigation_dam_execution::compile(resolved)?,
        }
    } else if is_bald_legacy {
        bald_eagle_legacy_plan::require_geometry(&schema, &schema_dir, resolved)?;
        bald_eagle_legacy_plan::append(&mut encoder, &mut schema, resolved)?;
        sidecar::Sidecars {
            boundary: bald_eagle_legacy_plan::boundary(resolved)?,
            execution: bald_eagle_legacy_execution::compile(resolved)?,
        }
    } else if is_junction {
        let release = junction_hdf::require_geometry(&schema, &schema_dir, resolved)?;
        profile = release.profile();
        junction_hdf::append(&mut encoder, &mut schema, resolved)?;
        sidecar::Sidecars {
            boundary: junction_boundary::compile(resolved, release.banner())?,
            execution: junction_execution::compile(resolved, release.banner())?,
        }
    } else if is_beaver_crossings {
        beaver_crossings_plan::require_geometry(&schema, &schema_dir, resolved)?;
        beaver_crossings_plan::append(&mut encoder, &mut schema, resolved)?;
        sidecar::Sidecars {
            boundary: beaver_crossings_plan::boundary(resolved)?,
            execution: beaver_crossings_execution::compile(resolved)?,
        }
    } else if is_stock_rules {
        rule_stock_plan::require_geometry(&schema, &schema_dir, resolved)?;
        rule_stock_plan::append(&mut encoder, &mut schema, resolved)?;
        sidecar::Sidecars {
            boundary: rule_stock_plan::boundary(resolved)?,
            execution: rule_stock_execution::compile(resolved)?,
        }
    } else if is_beaver {
        stock_1d::require_geometry(&schema, &schema_dir)?;
        stock_1d::append(&mut encoder, &mut schema, resolved)?;
        sidecar::Sidecars {
            boundary: stock_1d::boundary(resolved)?,
            execution: stock_1d_execution::compile(resolved)?,
        }
    } else if is_groundwater {
        groundwater_interac::require_geometry(&schema, &schema_dir, resolved)?;
        groundwater_interac::append(&mut encoder, &mut schema, resolved)?;
        sidecar::Sidecars {
            boundary: groundwater_interac::boundary(resolved)?,
            execution: if resolved.geometry_number == "02" {
                three_reaches_full_x::compile_groundwater_crossings(resolved)?
            } else {
                three_reaches_full_x::compile_groundwater(resolved)?
            },
        }
    } else if is_two_gates {
        structure_edit_clamp = Some(two_gates::require_geometry(&schema, &schema_dir, resolved)?);
        two_gates::append(&mut encoder, &mut schema, resolved)?;
        sidecar::Sidecars {
            boundary: two_gates::boundary(resolved)?,
            execution: two_gates_execution::compile(resolved)?,
        }
    } else if is_three_reaches {
        three_reaches::require_geometry(&schema, &schema_dir)?;
        three_reaches::append(&mut encoder, &mut schema, resolved)?;
        sidecar::Sidecars {
            boundary: three_reaches::boundary(resolved)?,
            execution: three_reaches_full_x::compile(resolved)?,
        }
    } else if is_three_unsteady {
        three_unsteady::require_geometry(&schema, &schema_dir)?;
        three_unsteady::append(&mut encoder, &mut schema, resolved)?;
        sidecar::Sidecars {
            boundary: three_unsteady::boundary(resolved)?,
            execution: three_unsteady::execution(resolved)?,
        }
    } else if is_ib {
        ib_stage_full::require_geometry(&schema, &schema_dir)?;
        ib_stage_full::append(&mut encoder, &mut schema, resolved)?;
        sidecar::Sidecars {
            boundary: ib_stage_full::boundary(resolved)?,
            execution: ib_stage_full::execution(resolved)?,
        }
    } else if is_inline_gates {
        inline_gates_full::require_geometry(&schema, &schema_dir)?;
        inline_gates_full::append(&mut encoder, &mut schema, resolved)?;
        sidecar::Sidecars {
            boundary: inline_gates_full::boundary(resolved)?,
            execution: inline_gates_full::execution(resolved)?,
        }
    } else if is_toro_negro {
        toro_negro_plan::require_geometry(&schema, &schema_dir)?;
        toro_negro_plan::append(&mut encoder, &mut schema, resolved)?;
        sidecar::Sidecars {
            boundary: toro_negro_plan::boundary(resolved)?,
            execution: mixed_flow_execution::compile(resolved)?,
        }
    } else if is_toro_negro_upper {
        toro_negro_upper_plan::require_geometry(&schema, &schema_dir)?;
        toro_negro_upper_plan::append(&mut encoder, &mut schema, resolved)?;
        sidecar::Sidecars {
            boundary: toro_negro_upper_plan::boundary(resolved)?,
            execution: toro_negro_upper_plan::execution(resolved)?,
        }
    } else if is_mixed_flow {
        mixed_flow_plan::require_geometry(&schema, &schema_dir)?;
        mixed_flow_plan::append(&mut encoder, &mut schema, resolved)?;
        sidecar::Sidecars {
            boundary: mixed_flow_plan::boundary(resolved)?,
            execution: mixed_flow_execution::compile(resolved)?,
        }
    } else if is_stock_crossings {
        stock_crossings_plan::require_geometry(&schema, &schema_dir, resolved)?;
        stock_crossings_plan::append(&mut encoder, &mut schema, resolved)?;
        sidecar::Sidecars {
            boundary: stock_crossings_plan::boundary(resolved)?,
            execution: stock_crossings_plan::execution(resolved)?,
        }
    } else if is_bald_1d {
        bald_eagle_1d::require_geometry(&schema, &schema_dir, resolved)?;
        let dss = input_receipt["inputs"]["boundary_dss"]["path"]
            .as_str()
            .map(Path::new);
        bald_eagle_1d::compile(&mut encoder, &mut schema, resolved, dss)?
    } else if is_bald_p15 {
        bald_eagle_p15::compile(&mut encoder, &mut schema, resolved)?
    } else if is_bald_p17 {
        bald_eagle_p17::require_geometry(&schema, &schema_dir)?;
        let dss = input_receipt["inputs"]["boundary_dss"]["path"]
            .as_str()
            .ok_or_else(|| invalid("missing signed p17 lateral input"))?;
        bald_eagle_p17::compile(&mut encoder, &mut schema, resolved, Path::new(dss))?
    } else if is_mannings_calibration {
        mannings_calibration_plan::require_geometry(&schema, &schema_dir, resolved)?;
        #[cfg(feature = "dss")]
        {
            mannings_calibration_event::append(&mut encoder, &mut schema, resolved)?;
            sidecar::Sidecars {
                boundary: mannings_calibration_boundary::compile(resolved)?,
                execution: mannings_calibration_execution::compile(resolved)?,
            }
        }
        #[cfg(not(feature = "dss"))]
        return Err(invalid(DSS_BUILD_REQUIRED).into());
    } else if is_encroachment {
        encroachment_plan::require_geometry(&schema, &schema_dir)?;
        encroachment_plan::append(&mut encoder, &mut schema, resolved)?;
        sidecar::Sidecars {
            boundary: encroachment_plan::boundary(resolved)?,
            execution: encroachment_execution::compile(resolved)?,
        }
    } else if is_orleans {
        orleans_plan::require_geometry(&schema, &schema_dir)?;
        orleans_plan::compile(&mut encoder, &mut schema, resolved)?
    } else if is_baxter {
        baxter_plan::require_geometry(&schema, &schema_dir)?;
        baxter_plan::append(&mut encoder, &mut schema, resolved)?;
        sidecar::Sidecars {
            boundary: baxter_plan::boundary(resolved)?,
            execution: baxter_execution::compile(resolved)?,
        }
    } else if is_diamond {
        diamond_plan::require_geometry(&schema, &schema_dir)?;
        diamond_plan::append(&mut encoder, &mut schema, resolved)?;
        sidecar::Sidecars {
            boundary: diamond_plan::boundary(resolved)?,
            execution: diamond_execution::compile(resolved)?,
        }
    } else if is_bald_p05 {
        if admitted_primary.is_none() {
            bald_eagle_p05::require_geometry(&schema, &schema_dir)?;
        }
        bald_eagle_p05::append(&mut encoder, &mut schema, resolved)?;
        sidecar::Sidecars {
            boundary: bald_eagle_p05::boundary(resolved)?,
            execution: bald_eagle_p05_execution::compile(resolved)?,
        }
    } else if is_bald_p13 {
        bald_eagle_p13::require_geometry(&schema, &schema_dir)?;
        let dss = input_receipt["inputs"]["boundary_dss"]["path"]
            .as_str()
            .ok_or_else(|| invalid("missing signed p13 lateral input"))?;
        bald_eagle_p13::compile(&mut encoder, &mut schema, resolved, Path::new(dss))?
    } else if is_bald_p18 {
        bald_eagle_p18::compile(
            &mut encoder,
            &mut schema,
            resolved,
            admitted_primary.is_some(),
        )?
    } else if is_sedrulelat {
        sedrulelat_plan::require_geometry(&schema, &schema_dir)?;
        sedrulelat_plan::append(&mut encoder, &mut schema, resolved)?;
        sedrulelat_sidecars::compile(resolved)?
    } else if is_weise {
        weise_plan::require_geometry(&schema, &pinned_schema_dir)?;
        use_stock_refresh(&mut schema, true)?;
        weise_plan::append(&mut encoder, &mut schema, resolved)?;
        weise_sediment::append(&mut encoder, &mut schema, resolved)?;
        weise_sidecar::compile(resolved)?
    } else if is_ungaged {
        ungaged_plan::require_geometry(&schema, &schema_dir, resolved)?;
        ungaged_plan::append(&mut encoder, &mut schema, resolved)?;
        sidecar::Sidecars {
            boundary: ungaged_plan::boundary(resolved)?,
            execution: ungaged_execution::compile(resolved)?,
        }
    } else if is_pumps {
        pumps_plan::require_geometry(&schema, &schema_dir, resolved)?;
        pumps_plan::append(&mut encoder, &mut schema, resolved)?;
        sidecar::Sidecars {
            boundary: pumps_plan::boundary(resolved)?,
            execution: pumps_execution::compile(resolved)?,
        }
    } else if is_stock_gates {
        stock_gate_plans::require_geometry(&schema, &schema_dir, resolved)?;
        stock_gate_plans::append(&mut encoder, &mut schema, resolved)?;
        sidecar::Sidecars {
            boundary: stock_gate_plans::boundary(resolved)?,
            execution: stock_gate_execution::compile(resolved)?,
        }
    } else if is_contexp {
        if feature_admission.is_none() {
            contexp_plan::require_geometry(&schema, &schema_dir, resolved)?;
        }
        contexp_plan::append(&mut encoder, &mut schema, resolved)?;
        sidecar::Sidecars {
            boundary: contexp_plan::boundary(resolved)?,
            execution: contexp_execution::compile(resolved)?,
        }
    } else if is_hager {
        hager_plan::require_geometry(&schema, &schema_dir, resolved)?;
        hager_plan::append(&mut encoder, &mut schema, resolved)?;
        sidecar::Sidecars {
            boundary: hager_plan::boundary(resolved)?,
            execution: hager_execution::compile(resolved)?,
        }
    } else if is_modpuls {
        if feature_admission.is_none() {
            modpuls_plan::require_geometry(&schema, &schema_dir, resolved)?;
        }
        modpuls_plan::append(&mut encoder, &mut schema, resolved)?;
        sidecar::Sidecars {
            boundary: modpuls_plan::boundary(resolved)?,
            execution: modpuls_execution::compile(resolved)?,
        }
    } else if is_overflow_complex {
        overflow_complex_plan::require_geometry(&schema, &schema_dir)?;
        overflow_complex_plan::append(&mut encoder, &mut schema, resolved)?;
        sidecar::Sidecars {
            boundary: overflow_complex_plan::boundary(resolved)?,
            execution: overflow_complex_execution::compile(resolved)?,
        }
    } else if is_overflow {
        overflow_plan::require_geometry(&schema, &schema_dir, resolved)?;
        overflow_plan::append(&mut encoder, &mut schema, resolved)?;
        sidecar::Sidecars {
            boundary: overflow_plan::boundary(resolved)?,
            execution: overflow_execution::compile(resolved)?,
        }
    } else if let Some(release) = chippewa_release {
        chippewa_plan::require_geometry(&schema, &pinned_schema_dir, release)?;
        use_stock_refresh(
            &mut schema,
            release == chippewa_plan::ChippewaRelease::V702
                && input_receipt["inputs"]["plan"]["sha256"] == chippewa_plan::STOCK_PLAN,
        )?;
        let plan = fs::read_to_string(&resolved.plan)?;
        let unsteady = fs::read_to_string(&resolved.unsteady)?;
        let sediment = fs::read_to_string(
            resolved
                .sediment
                .as_ref()
                .ok_or_else(|| invalid("missing sediment source"))?,
        )?;
        let (start, end) = parse_dates(&plan)?;
        chippewa_plan::append(&mut encoder, &mut schema, resolved, start, end)?;
        chippewa_sediment::append(&mut encoder, &mut schema, resolved)?;
        chippewa_sidecar::compile_for(
            &resolved.project,
            &resolved.plan,
            &resolved.geometry,
            &unsteady,
            &sediment,
            release,
        )?
    } else {
        let project = fs::read_to_string(&resolved.project)?;
        let plan = fs::read_to_string(&resolved.plan)?;
        let geometry = fs::read_to_string(&resolved.geometry)?;
        let unsteady = fs::read_to_string(&resolved.unsteady)?;
        let file = hdf5_reader::Hdf5File::open(&resolved.geometry_hdf)?;
        let ids = geometry_source::connection_ids(&file)?;
        let bindings: Vec<_> = ids.iter().map(|(name, id)| (name.as_str(), *id)).collect();
        let release = bald_release.ok_or_else(|| invalid("missing Bald Eagle release profile"))?;
        if admitted_primary.is_none() {
            bald_eagle_plan::require_geometry(
                &schema,
                &schema_dir,
                release,
                resolved,
                geometry_refresh.is_some(),
            )?;
        }
        let sidecars = bald_eagle_sidecar::compile(
            release,
            "BaldEagleDamBrk",
            &project,
            &plan,
            &geometry,
            &unsteady,
            &bindings,
        )
        .map_err(|error| invalid(&error))?;
        let (start, end) = parse_dates(&plan)?;
        bald_eagle_plan::append(&mut encoder, &mut schema, resolved, start, end)?;
        bald_eagle_event::append(&mut encoder, &mut schema, resolved, start, end)?;
        #[cfg(feature = "dss")]
        if resolved.gridded_dss.is_some() {
            bald_eagle_rain::append(&mut encoder, &mut schema, resolved)?;
        }
        sidecars
    };
    if one_core {
        if matches!(bald_release, Some(bald_eagle_g01::Release::V701)) {
            return Err(invalid("--cores 1 requires a 7.0.2 BaldEagleCrkMulti2D profile").into());
        }
        let cores = if feature_admission.is_some() {
            one_core::CoreParameters::OneDimensional
        } else {
            stock_refresh
                .as_ref()
                .map_or(one_core::CoreParameters::Mesh, |(profile, _)| profile.cores)
        };
        one_core::apply(&mut encoder, &mut schema, cores)?;
    }
    let refreshed = if feature_admission.is_some() {
        feature_refresh_identity
    } else if stock_refresh.is_some() {
        Some(stock_identity.ok_or_else(|| invalid("stock refresh was not applied"))?)
    } else {
        geometry_refresh
            .map(|cache| {
                bald_eagle_geometry_refresh::apply(
                    writer,
                    &resolved.geometry_hdf,
                    cache,
                    &schema_dir,
                    &mut schema,
                    bald_eagle_g09_geometry::applies_to(
                        &resolved.plan_number,
                        &resolved.geometry_number,
                    )
                    .then_some(resolved),
                )
            })
            .transpose()?
    };
    let writer_schema = schema_dir.join("rust-plan-schema.json");
    fs::write(&writer_schema, serde_json::to_vec_pretty(&schema)?)?;
    let bundle = stage.path().join("bundle");
    fs::create_dir(&bundle)?;
    let [hdf_name, b_name, x_name] = resolved.solver_names()?;
    let hdf = bundle.join(&hdf_name);
    invoke_writer(writer, &[&writer_schema, &hdf])?;
    fs::write(bundle.join(&b_name), sidecars.boundary)?;
    fs::write(bundle.join(&x_name), sidecars.execution)?;
    let plan_name = resolved
        .plan
        .file_name()
        .ok_or_else(|| invalid("missing plan filename"))?;
    if one_core {
        one_core::stage_plan(&resolved.plan, &bundle.join(plan_name))?;
    } else {
        fs::copy(&resolved.plan, bundle.join(plan_name))?;
    }

    let mut names = vec![hdf_name, b_name, x_name, plan_name.to_owned()];
    if let Some(source_dss) = &resolved.gridded_dss {
        let rel = Path::new("Precipitation").join("precip.2018.09.dss");
        fs::create_dir(bundle.join("Precipitation"))?;
        fs::copy(source_dss, bundle.join(&rel))?;
        names.push(rel.into_os_string());
    }
    if let Some(path) = input_receipt["inputs"]["observed_dss"]["path"]
        .as_str()
        .or_else(|| input_receipt["inputs"]["boundary_dss"]["path"].as_str())
        .or_else(|| input_receipt["inputs"]["calibration_dss"]["path"].as_str())
        .or_else(|| input_receipt["inputs"]["encroachment_base_result"]["path"].as_str())
    {
        let source = Path::new(path);
        let name = source
            .file_name()
            .ok_or_else(|| invalid("invalid observed DSS filename"))?;
        fs::copy(source, bundle.join(name))?;
        names.push(name.to_os_string());
    }
    if profile == toro_negro_plan::PROFILE {
        let staged = toro_negro_plan::restart(resolved)?.stage_dependency(&bundle)?;
        let name = staged["path"]
            .as_str()
            .ok_or_else(|| invalid("invalid staged restart name"))?;
        names.push(name.into());
    }
    let outputs = names
        .into_iter()
        .map(|name| {
            let mut evidence = source::assessment(&bundle.join(&name))?;
            evidence["path"] = json!(Path::new(&name));
            Ok(evidence)
        })
        .collect::<R<Vec<_>>>()?;
    if input_manifest()? != input_receipt {
        return Err(invalid("source inputs changed during compilation").into());
    }
    let mut receipt = json!({
        "schema_version": 1,
        "profile": profile,
        "input_manifest": input_receipt,
        "outputs": outputs,
    });
    fs::write(bundle.join("build-receipt.json"), {
        if one_core {
            receipt["core_override"] = json!(1);
        }
        receipt["geometry_source"] = json!(if fast_preprocess {
            "fast-preprocess"
        } else {
            "native"
        });
        if let Some(identity) = refreshed {
            receipt["geometry_refresh"] = identity;
        }
        if let Some(evidence) = structure_edit_clamp {
            receipt["structure_edit_clamp"] = evidence;
        }
        if let Some(identity) = admitted_primary {
            receipt["primary_geometry_admission"] = identity;
        }
        if let Some(admission) = feature_admission {
            let mut evidence = json!({
                "features": admission.features,
                "frozen_geometry_key": admission.pin.key,
                "frozen_geometry_sha256": admission.pin.sha256,
                "cold_run_gate_credit": false,
            });
            match admission.recipe {
                one_core_features::Recipe::InlineGateLosses => {
                    evidence["geometry_refresh_dependency"] = json!("carrier dependency");
                    evidence["last_edited_source"] = json!("supplied geometry refresh HDF");
                }
                one_core_features::Recipe::ModifiedPuls => {
                    evidence["geometry_dependency"] = json!("carrier dependency");
                    evidence["routing_records_source"] = json!("authored geometry");
                    evidence["last_edited_source"] = json!("verified frozen geometry HDF");
                }
                // Built and returned by the same-area compiler before this point.
                one_core_features::Recipe::SameMeshWeirs => evidence = admission.evidence(),
            }
            receipt["one_core_feature_admission"] = evidence;
        }
        serde_json::to_vec_pretty(&receipt)?
    })?;
    fs::rename(bundle, destination)?;
    Ok(())
}

fn ether_hollow_flow_source_digest(unsteady: &str) -> R<String> {
    use sha2::{Digest, Sha256};

    // Keep the inflow schedule, its startup ordinates, and surrounding source
    // byte-pinned. Allow only the fifth ordinate and the normal-depth slope.
    let inflow_key = "\nFlow Hydrograph= 481 \r\n    0.00    0.00    0.00    0.00";
    let (before_inflow, inflow_tail) = unsteady
        .split_once(inflow_key)
        .ok_or_else(|| invalid("missing guarded Ether Hollow inflow prefix"))?;
    let field = inflow_tail
        .get(..8)
        .ok_or_else(|| invalid("invalid Ether Hollow inflow field width"))?;
    let (whole, fractional) = field
        .trim_start_matches(' ')
        .split_once('.')
        .ok_or_else(|| invalid("invalid Ether Hollow inflow ordinate"))?;
    if whole.is_empty()
        || fractional.len() != 2
        || !whole
            .bytes()
            .chain(fractional.bytes())
            .all(|byte| byte.is_ascii_digit())
        || field.trim().parse::<f32>()? <= 0.0
    {
        return Err(invalid(
            "Ether Hollow inflow ordinate requires a positive fixed-width decimal",
        )
        .into());
    }

    let key = "\nFriction Slope=";
    let (before, value_and_tail) = inflow_tail[8..]
        .split_once(key)
        .ok_or_else(|| invalid("missing Ether Hollow outflow slope"))?;
    let (value, after) = value_and_tail
        .split_once(',')
        .ok_or_else(|| invalid("missing Ether Hollow slope flag"))?;
    let slope: f32 = value.parse()?;
    if !slope.is_finite()
        || slope <= 0.0
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'.')
    {
        return Err(invalid("Ether Hollow outflow slope must be positive finite decimal").into());
    }
    let mut normalized = Sha256::new();
    for part in [
        before_inflow,
        inflow_key,
        "    1.94",
        before,
        key,
        "0.08621,",
        after,
    ] {
        normalized.update(part);
    }
    Ok(format!("{:x}", normalized.finalize()))
}

fn require_ether_hollow_revision(
    manifest: &Value,
    sources: &source::ProjectSources,
) -> R<sidecar::EtherRelease> {
    use sidecar::EtherRelease;

    let required = [
        (
            "project",
            "1227955de857266f14177dbcfbf64a63c74913f72518f8ec5eab996ac2edae83",
        ),
        (
            "plan",
            "d341ef9e6aee568ab4d657c0b64c6e4a03b2438135e660e3aa9dd3fef0cd65bb",
        ),
        (
            "geometry",
            "95da572f53969433b6b251f1b76e6d3654aedc9b5423a6a25d39192432fbe3e8",
        ),
    ];
    for (role, expected) in required {
        if manifest["inputs"][role]["sha256"] != expected {
            return Err(invalid(&format!(
                "unsupported Ether Hollow source revision for {role}"
            ))
            .into());
        }
    }
    let geometry = hdf5_reader::Hdf5File::open(&sources.geometry_hdf)?;
    let file_version = geometry.root_group()?.attribute("File Version")?;
    let label = geometry_source::trim_field(&file_version.raw_data)?;
    let flow_hash = "a338cad12d35eac3bf6b740808710754a66be647795a6f1b0c29bb774cf1183f";
    if label == EtherRelease::V702.label() {
        if manifest["inputs"]["unsteady"]["sha256"] != flow_hash {
            return Err(invalid("unqualified Ether Hollow 7.0.2 flow revision").into());
        }
        // The full normalized geometry payload is verified after export.
        return Ok(EtherRelease::V702);
    }
    if label != EtherRelease::V701.label()
        || manifest["inputs"]["geometry_hdf"]["sha256"]
            != "19d81c0dca31c9ec67055e444d42d407ed5b7baa177753e33657c46201b7a3c1"
    {
        return Err(invalid("unsupported Ether Hollow source revision for geometry_hdf").into());
    }
    if ether_hollow_flow_source_digest(&fs::read_to_string(&sources.unsteady)?)? != flow_hash {
        return Err(
            invalid("unsupported Ether Hollow flow revision outside the outflow slope and fifth inflow ordinate").into(),
        );
    }
    Ok(EtherRelease::V701)
}

fn bald_eagle_breach_components(resolved: &source::ProjectSources, destination: &Path) -> R<()> {
    if resolved.project.file_name().and_then(|name| name.to_str()) != Some("BaldEagleDamBrk.prj")
        || resolved.geometry_number != "09"
        || !resolved.english
        || !matches!(resolved.plan_number.as_str(), "03" | "06")
    {
        return Err(invalid("Bald Eagle components require English-unit p03/p06 and g09").into());
    }
    let plan = fs::read_to_string(&resolved.plan)?;
    let geometry = fs::read_to_string(&resolved.geometry)?;
    let unsteady = fs::read_to_string(&resolved.unsteady)?;
    let parsed = breach::parse_breaches(&plan, &geometry).map_err(|e| invalid(&e))?;
    let file = hdf5_reader::Hdf5File::open(&resolved.geometry_hdf)?;
    let ids = geometry_source::connection_ids(&file)?;
    let bindings: Vec<_> = ids.iter().map(|(name, id)| (name.as_str(), *id)).collect();
    let breach_bytes =
        breach::encode_boundary_breach_section(&parsed, &bindings).map_err(|e| invalid(&e))?;
    let (start, end) = parse_dates(&plan)?;
    let seconds = (end - start).num_seconds();
    if seconds <= 0 || seconds % 3600 != 0 {
        return Err(
            invalid("Bald Eagle gates require a positive whole-hour simulation window").into(),
        );
    }
    let gates =
        breach::encode_boundary_gate_section(&unsteady, u32::try_from(seconds / 3600)?, &bindings)
            .map_err(|e| invalid(&e))?;
    let group = parsed
        .iter()
        .map(|entry| {
            json!({
                        "name": entry.metadata_name(),
                        "bottom_width": entry.geometry.bottom_width,
                        "side_slopes": [entry.geometry.left_slope, entry.geometry.right_slope],
                        "enabled": entry.enabled,
            "resolved_connection": entry.resolved_connection,
            "active": entry.enabled && entry.resolved_connection,
                "source_records": entry.source_records,
                    })
        })
        .collect::<Vec<_>>();
    fs::create_dir(destination)?;
    fs::write(destination.join("breach-section.b"), breach_bytes)?;
    fs::write(destination.join("gate-section.b"), gates)?;
    fs::write(
        destination.join("authored-breach-records.json"),
        serde_json::to_vec_pretty(&group)?,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_legacy_midnight_token() {
        let (start, end) = parse_dates("Simulation Date=01JAN2000,0,01JAN2000,2300").unwrap();
        assert_eq!(event_date(start), "31Dec1999 2400");
        assert_eq!((end - start).num_hours(), 23);
    }

    #[test]
    fn reads_colon_delimited_times_in_authored_plan() {
        let compact = parse_dates("Simulation Date=24SEP2020,0030,21OCT2020,2400").unwrap();
        let separated = parse_dates("Simulation Date=24SEP2020,00:30,21OCT2020,24:00").unwrap();
        assert_eq!(compact, separated);
    }

    #[test]
    fn normalizes_end_of_day_but_keeps_native_event_label() {
        let (start, end) = parse_dates("Simulation Date=02APR2019,0000,02APR2019,2400").unwrap();
        assert_eq!(end - start, Duration::days(1));
        assert_eq!(event_date(end), "02Apr2019 2400");
    }

    #[test]
    fn release_builds_refuse_every_component_command() {
        if cfg!(feature = "component-commands") {
            return;
        }
        for command in COMPONENT_COMMANDS {
            let error = run([std::ffi::OsString::from(command)])
                .unwrap_err()
                .to_string();
            assert!(
                error.starts_with("profile.unqualified"),
                "{command} was not refused: {error}"
            );
        }
        // The path-argument form that wrote Ether Hollow sidecars alone is refused as well.
        let error = run(["SOURCE", "SCHEMA", "BUNDLE"].map(std::ffi::OsString::from))
            .unwrap_err()
            .to_string();
        assert!(error.starts_with("profile.unqualified"), "{error}");
    }

    #[test]
    fn every_command_in_the_dispatcher_is_audited() {
        // A command literal added to `run` without an entry in COMPONENT_COMMANDS (or the release
        // list) fails here, so a new subcommand cannot ship unaudited.
        let source = include_str!("lib.rs");
        let start = source.find("pub fn run<I").unwrap();
        let end = source[start..].find("fn invoke_writer").unwrap() + start;
        let mut found = std::collections::BTreeSet::new();
        for (index, part) in source[start..end].split('"').enumerate() {
            let literal = index % 2 == 1;
            let command_like = part.contains('-')
                && !part.starts_with('-')
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
            if literal && command_like {
                found.insert(part.to_string());
            }
        }
        // The feature name in `cfg!(feature = "component-commands")` is not a command.
        found.remove("component-commands");
        assert!(found.len() >= COMPONENT_COMMANDS.len() - 2, "{found:?}");
        for command in found {
            assert!(
                COMPONENT_COMMANDS.contains(&command.as_str()),
                "unaudited dispatcher command '{command}'"
            );
        }
        for command in COMPONENT_COMMANDS {
            assert!(
                source[start..end].contains(&format!("\"{command}\"")),
                "COMPONENT_COMMANDS lists '{command}' but run() has no such command"
            );
        }
    }

    #[test]
    fn ether_hollow_outflow_variant_preserves_other_source_bytes() {
        let baseline = "Other Setting=0\r\nFlow Hydrograph= 481 \r\n    0.00    0.00    0.00    0.00    1.94    6.79\r\nFriction Slope=0.08621,0\r\n";
        let digest = ether_hollow_flow_source_digest(baseline).unwrap();
        let slope_only = baseline.replace("0.08621", "0.09");
        assert_eq!(
            ether_hollow_flow_source_digest(&slope_only).unwrap(),
            digest
        );
        let flag_changed = slope_only.replace(",0", ",1");
        assert_ne!(
            ether_hollow_flow_source_digest(&flag_changed).unwrap(),
            digest
        );
        let other_changed = slope_only.replace("Setting=0", "Setting=1");
        assert_ne!(
            ether_hollow_flow_source_digest(&other_changed).unwrap(),
            digest
        );
        for invalid in ["NaN", "inf", "-0.09", "0", "9e-2", "0.09\r\n"] {
            assert!(
                ether_hollow_flow_source_digest(&baseline.replace("0.08621", invalid)).is_err()
            );
        }
    }

    #[test]
    fn ether_hollow_inflow_variant_pins_startup_and_other_series_values() {
        let baseline = "Flow Title=Fixture\r\nFlow Hydrograph= 481 \r\n    0.00    0.00    0.00    0.00    1.94    6.79\r\nFriction Slope=0.08621,0\r\n";
        let digest = ether_hollow_flow_source_digest(baseline).unwrap();
        let variant = baseline.replace("    1.94", "    2.94");
        assert_eq!(ether_hollow_flow_source_digest(&variant).unwrap(), digest);
        assert_ne!(
            ether_hollow_flow_source_digest(&variant.replace("6.79", "7.79")).unwrap(),
            digest
        );
        assert!(
            ether_hollow_flow_source_digest(&variant.replacen("    0.00", "    1.00", 1)).is_err()
        );
        for field in ["    0.00", "   -2.94", "   2e+00", "   2.940", "2.94    "] {
            assert!(ether_hollow_flow_source_digest(&baseline.replace("    1.94", field)).is_err());
        }
    }

    #[test]
    fn retains_the_last_aligned_boundary_value() {
        let values = series_rows(&[10.0, 20.0, 30.0], 1, 60).unwrap();
        assert_eq!(values, [0.0, 10.0, 60.0 / 86_400.0, 20.0]);
        assert!(series_rows(&[0.0], 1, 61).is_err());
    }
}
