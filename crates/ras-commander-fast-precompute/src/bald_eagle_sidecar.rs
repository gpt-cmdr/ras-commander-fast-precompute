//! 7.0.1 sidecar encoder for the unchanged Bald Eagle g09 fixture.
//!
//! The constant records describe the native synthetic 1D scaffold and
//! compiled g09 connections. Fixture verification constrains their use to the
//! source geometry from the two observed native captures.

use crate::{bald_eagle_g01::Release, breach, sidecar::Sidecars};
use chrono::{Duration, NaiveDate, NaiveDateTime, NaiveTime, Timelike};
use std::fmt::Write;

pub(crate) const RELEASE: &str = "HEC-RAS 7.0.1 June 2026";
const G09_FINGERPRINT: u64 = 0x2ca5_1ebe_10b1_90a3;

pub(crate) const BOUNDARY_PREFIX: &[&str] = &[
    "       1       1       0       0",
    "       0       0",
    "       F",
    "       1",
    "Initial Conditions Flow Information",
    "       1        Initial Profile",
    " 3.1E+38       3",
    "Flow and Seasonal Roughness Flag (plan)",
    "       F       F",
    "       2       0       0",
    "       3       0    .001",
    " 3.1E+38",
    "       1       1       0       0",
    "       0       0",
    "       F",
    "Project Title, Plan Title and Plan ShortID",
];

pub(crate) const BOUNDARY_SUFFIX: &[&str] = &[
    "Hydrograph Data",
    "       2",
    "       F       F       T       F       F               F",
    "Upstream Flow Hydrograph - River: Fake River  Reach: Fake Reach  RS: 100",
    "       2",
    "       0     100    8760     100",
    " 3.4E+38",
    "       F       F       F       T       F",
    "Downstream Normal Depth",
    "    .001",
    "Internal Observed Stage/Flow Boundaries",
    "       0",
    "Ground Water Interflows",
    "       0",
    "Old River Diversions",
    "       F",
    "Lateral Inflows, Ungaged Lateral Inflows, Outlet TS, and Observed DSS",
    "       0       0       0       0",
    "Stage and Flow Boundary and Ungaged Areas",
    "       0       0",
    "Time Slicing Parameters",
    "       F",
    "HYDROGRAPH LOCATIONS",
    " 0 ",
    "Rules (number of rule sets, number of lookbacks, number of tables)",
    "       0       0       0",
    "Extra Commands",
    "       0",
];

pub(crate) const EXECUTION_LAYOUT: &[&str] = &[
    "       1       1       0       7      20       F",
    "       4       7       0       1       0       0       1       0",
    "       0       1       0       F       T       1       0       0       1       0       0       0",
    "       1       0       F       F       0       0       0       F       0       0       F",
    "       0",
    "       1       1       0       F       T       F       0       4      30       T       T       F       0",
    "       0     .01       F     .01      20      .3     .01       T       5       T       F",
    "Section - Expansion and Contraction Coefficients",
    "       0       0       3",
    "Section - Expansion and Contraction Coefficients (Unsteady)",
    "       2",
    "       0       0       0       0",
    "Section - Minor Loss Coefficients (Geometry)",
    "       2",
    "       0       0",
    "Section - Job Control",
    "       1       1       1       F       F       1",
    "Section - Junction Information",
    "Section - Reach Boundaries",
    "       T       T       3       4        Fake River             F       F",
    "Section - Encroachment Data",
    "Section - Observed Water Surface Data",
    "Section - Roughness Change Factors",
    "Section - Breach Data",
    "Section - Storage Area Data",
    "SA     8                                                        BaldEagleCr     ",
    "       0       0       0     537       T",
    "Section - Storage Area Connection Data",
    "Conn   6                                                        Sayers Dam      ",
    "       T     3.1     .98       F              20       F       F       F       F",
    "     3.1       7       T       4               T       1       F     .02       F       F       F       F                      80               F       T       1",
    "       T       1       F       0       F       F       F       0       0       F      28      28       T",
    "   19315-8.0E-02   19316262.2394   19317504.0602   19318 737.709   19319962.6063",
    "   193201193.435   193211448.144   193221762.955   193231965.452   145132211.492",
    "   193242365.105   193252672.695   193262948.621   193273194.104   193283399.234",
    "   193293649.621   193303866.878   193314143.806   193324392.894   193334669.135",
    "   193344953.609   14836 5202.64   193355456.686   193365898.522   193376144.399",
    "   193386390.276   193396635.674   193406823.917",
    "   17727   17729   17731   17733   17735   17737   17739   17741   17743   17745",
    "   17747   17749   17751   17753   17755   17757   17759   17761   17763   17765",
    "   17767   13520   17771   17773   17775   17777   17779",
    "   19315-8.0E-02   19316262.2394   19317504.0602   19318 737.709   19319962.6063",
    "   193201193.435   193211448.144   193221762.955   193231965.452   145132211.492",
    "   193242365.105   193252672.695   193262948.621   193273194.104   193283399.234",
    "   193293649.621   193303866.878   193314143.806   193324392.894   193334669.135",
    "   193344953.609   14836 5202.64   193355456.686   193365898.522   193376144.399",
    "   193386390.276   193396635.674   193406823.917",
    "   17726   17728   17730   17732   17734   17736   17738   17740   17742   17744",
    "   17746   17748   17750   17752   17754   17756   17758   17760   17762   17764",
    "   17766   17721   17770   17772   17774   17776   17778",
    "-8.0E-02     683       0     683  1774.3     683  1774.3     657  2374.3     657",
    "  2374.3     6836823.917     683",
    " 3.4E+38",
    "Section - Gate Data",
    "Gate #1               15       7     593      .8       F       2       F       F",
    "Section - Hydraulic Gate Computation Data",
    "       0     .65       0       1      .5       3               F       F       F",
    "       F       F       F       1        ",
    "Section - Gate Opening Data",
    "       2      15",
    "Section - Gate Centerline Data",
    "       2",
    "    5258    5278",
];

const SYNTHETIC_NODES: &[&str] = &[
    "NODE   1Fake Reach      100                  100               0                                                ",
    "NODE   1Fake Reach      0                                      0                                                ",
];

const SYNTHETIC_XS: &[&str] = &[
    "       1       F",
    "       4",
    "       0      10       0       0     100       0     100      10",
    "Section - XS Manning's/Roughness Data",
    "       1       F       F       0",
    "       0     .03",
];

const SYNTHETIC_LOSSES_701: &[&str] = &[
    "       0       0       0       0       F       F       0     100       F       F       0       0       0       0",
    "       1       0       F",
    "       0     100       0",
    "       0       T",
    "       0       0       0",
];

const SYNTHETIC_LOSSES_702: &[&str] = &[
    "                                       F       F       0     100       F       F      .1      .3                ",
    "       0       0       F",
    "       0       F",
];

fn value<'a>(text: &'a str, key: &str) -> Result<&'a str, String> {
    text.lines()
        .filter_map(|line| line.split_once('='))
        .find_map(|(candidate, item)| (candidate.trim() == key).then_some(item.trim()))
        .ok_or_else(|| format!("missing {key}"))
}

fn normalized_geometry_fingerprint(geometry: &str) -> u64 {
    // FNV-1a is an accidental-change check for the literal compiled layout.
    // Source and qualification captures have the same newline-normalized bytes.
    geometry
        .replace("\r\n", "\n")
        .bytes()
        .fold(14_695_981_039_346_656_037, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(1_099_511_628_211)
        })
}

fn parse_dates(plan: &str) -> Result<(NaiveDateTime, NaiveDateTime), String> {
    let parts: Vec<_> = value(plan, "Simulation Date")?
        .split(',')
        .map(str::trim)
        .collect();
    let [date, time, end_date, end_time] = parts.as_slice() else {
        return Err("expected four simulation date fields".into());
    };
    let parse = |date: &str, time: &str| {
        let day = NaiveDate::parse_from_str(date, "%d%b%Y").map_err(|e| e.to_string())?;
        if time == "2400" {
            day.succ_opt()
                .and_then(|d| d.and_hms_opt(0, 0, 0))
                .ok_or_else(|| "simulation date overflow".to_owned())
        } else {
            let time = NaiveTime::parse_from_str(time, "%H%M").map_err(|e| e.to_string())?;
            Ok(day.and_time(time))
        }
    };
    Ok((parse(date, time)?, parse(end_date, end_time)?))
}

pub(crate) fn ras_date(date: NaiveDateTime) -> Result<String, String> {
    if date.hour() == 0 && date.minute() == 0 {
        let prior = date
            .checked_sub_signed(Duration::days(1))
            .ok_or("simulation window start outside supported calendar")?;
        Ok(prior.format("%d%b%Y 2400").to_string())
    } else {
        Ok(date.format("%d%b%Y %H%M").to_string())
    }
}

pub(crate) fn line(out: &mut String, content: &str) {
    out.push_str(content);
    out.push_str("\r\n");
}

pub(crate) fn extend_lines(out: &mut String, contents: &[&str]) {
    for content in contents {
        line(out, content);
    }
}

fn checked_field(value: &str, label: &str, width: usize) -> Result<(), String> {
    if value.is_empty()
        || value.len() > width
        || !value.bytes().all(|c| c == b' ' || c.is_ascii_graphic())
    {
        return Err(format!("invalid {label} field"));
    }
    Ok(())
}

fn numeric_field(value: &str) -> Result<String, String> {
    let numeric = value
        .parse::<f32>()
        .map_err(|_| format!("invalid numeric setting {value:?}"))?;
    if !numeric.is_finite() {
        return Err(format!("nonfinite numeric setting {value:?}"));
    }
    let format = numeric.to_string();
    let format = if let Some(rest) = format.strip_prefix("0.") {
        format!(".{rest}")
    } else if let Some(rest) = format.strip_prefix("-0.") {
        format!("-.{rest}")
    } else {
        format
    };
    checked_field(&format, "numeric", 8)?;
    Ok(format)
}

pub(crate) fn job_control(
    out: &mut String,
    plan: &str,
    restart: Option<i64>,
    legacy_warmup: bool,
) -> Result<(), String> {
    line(out, "Job Control Information");
    for (label, key) in [
        ("  Computation Interval  =", "Computation Interval"),
        ("  Warmup Interval       =", "UNET DtIC"),
        ("  Instantaneous Profile =", "Instantaneous Interval"),
        ("  Hydrograph Interval   =", "Output Interval"),
    ] {
        let setting = value(plan, key)?;
        checked_field(setting, key, 8)?;
        if key == "UNET DtIC" {
            if setting != "0" && !(legacy_warmup && setting == "0.01") {
                return Err("the observed g09 sidecar profile has no warmup interval".into());
            }
            line(out, &format!("  Warmup Interval       =  {setting} "));
        } else {
            line(out, &format!("{label} {setting}"));
        }
    }
    for (label, key) in [
        ("  Theta Simulation      =", "UNET Theta"),
        ("  Theta Warmup          =", "UNET Theta Warmup"),
        (
            "  Friction Slope Method =",
            "Unsteady Friction Slope Method",
        ),
        ("  Maximum Iterations    =", "UNET MxIter"),
        ("  Max Iter WOImprovement=", "UNET Max Iter WO Improvement"),
        ("  Number Warmup Steps   =", "UNET MaxInSteps"),
        ("  Abort DZ Tolerance    =", "UNET DZMax Abort"),
        ("  DZ Tolerance          =", "UNET ZTol"),
        ("  DZSA Tolerance        =", "UNET ZSATol"),
        ("  DQ Tolerance          =", "UNET QTol"),
        ("  Weir Flow Stability   =", "UNET WFStab"),
        ("  Spillway Stability    =", "UNET SFStab"),
    ] {
        let setting = value(plan, key)?;
        let number = if key == "UNET QTol" && setting.is_empty() {
            "3.1E+38".to_owned()
        } else {
            numeric_field(setting)?
        };
        line(out, &format!("{label} {number:>8}"));
    }
    if let Some(hours) = restart {
        line(out, "  Write Restart File    =        T       F");
        let time = format!("{hours}.");
        checked_field(&time, "restart hours", 8)?;
        line(out, &format!("  Time to write IC      = {time:>8}       0"));
    } else {
        line(out, "  Write Restart File    =        F       F");
    }
    for (label, key) in [
        ("  Echo Input TS         =", "Echo Input"),
        ("  Echo Parameters       =", "Echo Parameters"),
        ("  Echo Output TS        =", "Echo Output"),
    ] {
        let flag = match value(plan, key)? {
            "True" => 'T',
            "False" => 'F',
            _ => return Err(format!("invalid {key} flag")),
        };
        line(out, &format!("{label} {flag:>8}"));
    }
    let messages = numeric_field(value(plan, "UNET DSS MLevel")?)?;
    line(out, &format!("  DSS Message Level     = {messages:>8}"));
    extend_lines(
        out,
        &[
            "  Write HDF5 File       =        T",
            "  Write DSS File        =        T",
        ],
    );
    Ok(())
}

/// Compile original g09 plan profiles from text and externally bound node IDs.
pub(crate) fn compile_g09_boundary(
    release: &str,
    project_name: &str,
    project: &str,
    plan: &str,
    geometry: &str,
    unsteady: &str,
    connection_ids: &[(&str, u32)],
) -> Result<Vec<u8>, String> {
    if project_name != "BaldEagleDamBrk"
        || !project.lines().any(|line| line == "English Units")
        || value(plan, "Geom File")? != "g09"
        || !matches!(value(plan, "Flow File")?, "u03" | "u13")
        || value(plan, "DSS File")? != "dss"
        || value(plan, "Run Sediment")? != "0"
        || value(plan, "Run WQNet")? != "0"
        || value(plan, "UNET Froude Reduction")? != "False"
        || value(unsteady, "Use Restart")? != "0"
        || normalized_geometry_fingerprint(geometry) != G09_FINGERPRINT
        || connection_ids != [("Sayers Dam", 2)]
    {
        return Err("unsupported Bald Eagle g09 sidecar profile".into());
    }
    compile_boundary(
        release,
        project_name,
        project,
        plan,
        geometry,
        unsteady,
        connection_ids,
        None,
        None,
    )
}

/// Compile original g09 plan profiles from text and externally bound node IDs.
pub(crate) fn compile(
    release: Release,
    project_name: &str,
    project: &str,
    plan: &str,
    geometry: &str,
    unsteady: &str,
    connection_ids: &[(&str, u32)],
) -> Result<Sidecars, String> {
    let boundary = compile_g09_boundary(
        release.banner(),
        project_name,
        project,
        plan,
        geometry,
        unsteady,
        connection_ids,
    )?;
    let short_id = value(plan, "Short Identifier").or_else(|_| value(plan, "Short ID"))?;

    let mut execution = String::new();
    line(&mut execution, release.banner());
    line(&mut execution, "Section - Arrays Sizes");
    line(&mut execution, &format!("{short_id:<64}"));
    match release {
        Release::V701 => {
            extend_lines(&mut execution, EXECUTION_LAYOUT);
            append_synthetic_execution_tail(&mut execution);
        }
        Release::V702 => {
            extend_lines(&mut execution, &EXECUTION_LAYOUT[..5]);
            line(
                &mut execution,
                "       1       1       0       F       T       F       0       4      30       F       F       F       0",
            );
            extend_lines(&mut execution, &EXECUTION_LAYOUT[6..8]);
            line(&mut execution, "      .1      .3       3");
            extend_lines(&mut execution, &EXECUTION_LAYOUT[15..]);
            append_g01_702_execution_tail(&mut execution);
        }
    }
    Ok(Sidecars {
        boundary,
        execution: execution.into_bytes(),
    })
}

/// Indices use the native 1-based node order of the compiled source geometry.
struct StorageInflow<'a> {
    initial_node: u32,
    reservoir_node: u32,
    initial_elevation: String,
    settings: &'a str,
}

fn restart_hours(
    plan: &str,
    start: NaiveDateTime,
    end: NaiveDateTime,
) -> Result<Option<i64>, String> {
    match value(plan, "Write IC File") {
        Err(_) | Ok("0") => return Ok(None),
        Ok("1") => {}
        _ => return Err("unsupported Bald Eagle restart output flag".into()),
    }
    if value(plan, "Write IC File at Fixed DateTime")? != "-1"
        || value(plan, "Write IC File at Sim End")? != "0"
        || !value(plan, "Write IC File Reoccurance")?.is_empty()
    {
        return Err("unsupported Bald Eagle restart output schedule".into());
    }
    let fields: Vec<_> = value(plan, "IC Time")?.split(',').map(str::trim).collect();
    let ["", date, time] = fields.as_slice() else {
        return Err("expected one fixed Bald Eagle restart time".into());
    };
    let (instant, _) = parse_dates(&format!("Simulation Date={date},{time},{date},{time}"))?;
    let seconds = (instant - start).num_seconds();
    if seconds <= 0 || instant >= end || seconds % 3600 != 0 {
        return Err("unsupported Bald Eagle restart hour".into());
    }
    Ok(Some(seconds / 3600))
}

fn append_storage_inflow(
    out: &mut String,
    storage: StorageInflow<'_>,
    duration_hours: u32,
) -> Result<(), String> {
    let block = storage.settings;
    if value(block, "Interval")? != "1HOUR"
        || value(block, "Use DSS")? != "False"
        || value(block, "Use Fixed Start Time")? != "False"
        || value(block, "Is Critical Boundary")? != "False"
    {
        return Err("unsupported Reservoir Pool inflow settings".into());
    }
    let discharge = crate::read_series(block, "Lateral Inflow Hydrograph")
        .map_err(|error| error.to_string())?;
    let expected = usize::try_from(duration_hours).map_err(|err| err.to_string())? + 1;
    let values = discharge
        .get(..expected)
        .ok_or("short Reservoir Pool inflow")?;
    line(out, "       1       0       0       0");
    line(
        out,
        &format!(
            "{:>8}       0       F       F                       F",
            storage.reservoir_node
        ),
    );
    line(
        out,
        "Lateral Inflow Time Series - SA: Reservoir Pool BCLine: Upstream Q",
    );
    line(out, &format!("{expected:>8}"));
    for (group, values) in values.chunks(5).enumerate() {
        for (offset, value) in values.iter().enumerate() {
            let index = group * 5 + offset;
            let formatted = numeric_field(&value.to_string())?;
            write!(out, "{index:>8}{formatted:>8}")
                .map_err(|_| "could not write reservoir inflow")?;
        }
        out.push_str("\r\n");
    }
    line(out, " 3.4E+38");
    Ok(())
}

pub(crate) fn compile_g01_boundary(
    release: &str,
    project: &str,
    plan: &str,
    geometry: &str,
    unsteady: &str,
    connection_ids: &[(&str, u32)],
    initial_node: u32,
    reservoir_node: u32,
) -> Result<Vec<u8>, String> {
    let elevation = value(unsteady, "Initial Storage Elev")?;
    let (name, elevation) = elevation
        .split_once(',')
        .ok_or("missing g01 initial storage elevation")?;
    if name.trim() != "Reservoir Pool" || value(unsteady, "Use Restart")? != "0" {
        return Err("unsupported g01 initial storage settings".into());
    }
    let mut inflows = unsteady
        .split("\nBoundary Location=")
        .skip(1)
        .filter_map(|block| {
            let (location, settings) = block.split_once('\n')?;
            let parts: Vec<_> = location.trim_end().split(',').map(str::trim).collect();
            (parts == ["", "", "", "", "", "Reservoir Pool", "", "Upstream Q"]).then_some(settings)
        });
    let settings = inflows.next().ok_or("missing Reservoir Pool inflow")?;
    if inflows.next().is_some() {
        return Err("duplicate Reservoir Pool inflow".into());
    }
    compile_boundary(
        release,
        "BaldEagleDamBrk",
        project,
        plan,
        geometry,
        unsteady,
        connection_ids,
        Some(StorageInflow {
            initial_node,
            reservoir_node,
            initial_elevation: numeric_field(elevation.trim())?,
            settings,
        }),
        None,
    )
}

pub(crate) fn compile_g03_boundary(
    release: &str,
    project: &str,
    plan: &str,
    geometry: &str,
    unsteady: &str,
    connection_ids: &[(&str, u32)],
    initial_node: u32,
) -> Result<Vec<u8>, String> {
    if value(unsteady, "Use Restart")? != "0" {
        return Err("unsupported g03 startup settings".into());
    }
    compile_boundary(
        release,
        "BaldEagleDamBrk",
        project,
        plan,
        geometry,
        unsteady,
        connection_ids,
        None,
        Some((initial_node, None)),
    )
}

pub(crate) fn compile_g11_boundary(
    release: &str,
    project: &str,
    plan: &str,
    geometry: &str,
    unsteady: &str,
    connection_ids: &[(&str, u32)],
    initial_node: u32,
) -> Result<Vec<u8>, String> {
    let raw = value(unsteady, "Initial Storage Elev")?;
    let (name, elevation) = raw
        .split_once(',')
        .ok_or("missing g11 initial area elevation")?;
    if name.trim() != "Upper 2D Area" || value(unsteady, "Use Restart")? != "0" {
        return Err("unsupported g11 startup settings".into());
    }
    let upper_area = (initial_node, Some(numeric_field(elevation.trim())?));
    compile_boundary(
        release,
        "BaldEagleDamBrk",
        project,
        plan,
        geometry,
        unsteady,
        connection_ids,
        None,
        Some(upper_area),
    )
}

fn compile_boundary(
    release: &str,
    project_name: &str,
    project: &str,
    plan: &str,
    geometry: &str,
    unsteady: &str,
    connection_ids: &[(&str, u32)],
    storage: Option<StorageInflow<'_>>,
    upper_area: Option<(u32, Option<String>)>,
) -> Result<Vec<u8>, String> {
    let project_title = value(project, "Proj Title")?;
    let plan_title = value(plan, "Plan Title")?;
    let short_id = value(plan, "Short Identifier").or_else(|_| value(plan, "Short ID"))?;
    checked_field(project_title, "project title", 256)?;
    checked_field(plan_title, "plan title", 256)?;
    checked_field(short_id, "short identifier", 64)?;

    let (start, end) = parse_dates(plan)?;
    let duration = end.signed_duration_since(start).num_minutes();
    if duration <= 0 || duration % 60 != 0 {
        return Err("the g09 inline gate profile requires a positive whole-hour window".into());
    }
    let duration_hours = u32::try_from(duration / 60).map_err(|_| "simulation window too long")?;
    let gates = breach::encode_boundary_gate_section(unsteady, duration_hours, connection_ids)?;
    let breaches = breach::parse_breaches(plan, geometry)?;
    let breach_section = breach::encode_boundary_breach_section(&breaches, connection_ids)?;

    let mut boundary = String::new();
    line(&mut boundary, release);
    if let Some(storage) = &storage {
        extend_lines(&mut boundary, &BOUNDARY_PREFIX[..6]);
        line(
            &mut boundary,
            &format!(" 3.1E+38{:>8}", storage.initial_node),
        );
        extend_lines(&mut boundary, &BOUNDARY_PREFIX[7..12]);
        line(&mut boundary, &format!("{:>8}", storage.initial_elevation));
        extend_lines(&mut boundary, &BOUNDARY_PREFIX[12..]);
    } else if let Some((initial_node, elevation)) = upper_area {
        extend_lines(&mut boundary, &BOUNDARY_PREFIX[..6]);
        line(&mut boundary, &format!(" 3.1E+38{initial_node:>8}"));
        extend_lines(&mut boundary, &BOUNDARY_PREFIX[7..12]);
        if let Some(elevation) = elevation {
            line(&mut boundary, &format!("{elevation:>8}"));
        }
        extend_lines(&mut boundary, &BOUNDARY_PREFIX[12..]);
    } else {
        extend_lines(&mut boundary, BOUNDARY_PREFIX);
    }
    line(&mut boundary, project_title);
    line(&mut boundary, plan_title);
    line(&mut boundary, &format!("{short_id:<64}"));
    let restart = if storage.is_some() {
        restart_hours(plan, start, end)?
    } else {
        None
    };
    job_control(&mut boundary, plan, restart, false)?;
    line(&mut boundary, &format!("{project_name}.dss"));
    line(&mut boundary, "Computational Time Window");
    line(
        &mut boundary,
        &format!("  Start Date/Time       = {}", ras_date(start)?),
    );
    line(
        &mut boundary,
        &format!("  End Date/Time         = {}", ras_date(end)?),
    );
    extend_lines(
        &mut boundary,
        &[
            "Initial Conditions (use restart file?)",
            "       F",
            "Log File Information",
            "       T-3.4E+38 3.4E+38",
            "Computation Level Output",
        ],
    );
    let mapping_interval = value(plan, "Mapping Interval")?;
    checked_field(mapping_interval, "mapping interval", 8)?;
    write!(boundary,
        "       F-3.4E+38 3.4E+38       F       F       F       F       F       F       F       F       F{mapping_interval:>8}\r\n"
    ).map_err(|_| "could not write computation level output")?;
    extend_lines(
        &mut boundary,
        &[
            "Mixed Flow - Acceleration term reduction based on Froude number",
            "       F      10       1       1",
        ],
    );
    let gates = std::str::from_utf8(&gates).map_err(|e| e.to_string())?;
    boundary.push_str(gates);
    let breach_section = std::str::from_utf8(&breach_section).map_err(|e| e.to_string())?;
    boundary.push_str(breach_section);
    if let Some(storage) = storage {
        line(&mut boundary, BOUNDARY_SUFFIX[0]);
        line(&mut boundary, "       1");
        extend_lines(&mut boundary, &BOUNDARY_SUFFIX[2..17]);
        append_storage_inflow(&mut boundary, storage, duration_hours)?;
        extend_lines(&mut boundary, &BOUNDARY_SUFFIX[18..]);
    } else {
        extend_lines(&mut boundary, BOUNDARY_SUFFIX);
    }

    Ok(boundary.into_bytes())
}

/// The pinned g01 and g09 layouts both use the same synthetic 1D scaffold.
pub(crate) fn append_synthetic_execution_tail(out: &mut String) {
    append_synthetic_nodes(out, SYNTHETIC_LOSSES_701);
}

pub(crate) fn append_g01_702_execution_tail(out: &mut String) {
    append_synthetic_nodes(out, SYNTHETIC_LOSSES_702);
}

fn append_synthetic_nodes(out: &mut String, losses: &[&str]) {
    line(out, "Section - Pump Station Data");
    line(out, "Section - River Reach Data");
    for node in SYNTHETIC_NODES {
        line(out, node);
        extend_lines(out, SYNTHETIC_XS);
        extend_lines(out, losses);
        line(out, "      .5     .47      20");
    }
}
