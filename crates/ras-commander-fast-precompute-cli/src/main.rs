//! `fast-precompute`: command-line driver for the RAS Commander fast-precompute engine.
//!
//! Exit codes: 0 success; 1 usage or I/O error; 2 invalid or missing input; 3 refused (the plan
//! or its inputs are outside every qualified profile; nothing was written).

mod plan;

use plan::{PlanRef, Snapshot};
use ras_commander_fast_precompute::{
    General1dOptions, General2dOptions, Refusal, build_general_1d, build_general_2d, host_cores,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const ENGINE: &str = "ras-commander-fast-precompute";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const EXIT_INVALID: u8 = 2;
const EXIT_REFUSED: u8 = 3;
const WRITER_ENV: &str = "FAST_PRECOMPUTE_HDF_WRITER";

const USAGE: &str = "\
ras-commander-fast-precompute: HEC-RAS plan pre-compute (temporary plan HDF and .b/.x sidecars)
Experimental. Not for regulatory use.

USAGE:
  fast-precompute capabilities <PLAN> [--writer PATH] [--report FILE] [--cores 1 [--geometry-refresh CACHE | --primary-geometry] [--frozen-geometry-ledger FILE]] [--host-processors N]
      Decide whether the plan and its exact input revisions fall inside a qualified profile.
      Runs the complete build into a private temporary directory and discards it. Prints a
      JSON report (schema fast-precompute-capabilities/v1). Exit 3 when refused, with a
      one-line reason per refused feature.
  fast-precompute build <PLAN> --out <DIR> [--writer PATH] [--report FILE] [--cores 1 [--geometry-refresh CACHE | --primary-geometry] [--frozen-geometry-ledger FILE]] [--host-processors N]
      Write <name>.pNN.tmp.hdf, the .bNN boundary sidecar, the .xNN execution sidecar, a copy
      of the plan and build-receipt.json into the new directory DIR. The bundle is staged
      beside DIR and renamed into place only when complete; DIR must not exist. Inputs are
      never modified. Prints a JSON report (schema fast-precompute-build/v1). Exit 3 when
      refused; nothing is written.
  fast-precompute capabilities <PLAN> --general-2d [--writer PATH] [--report FILE] [--cores N] [--host-processors N]
  fast-precompute build <PLAN> --out <DIR> --general-2d [--writer PATH] [--report FILE] [--cores N] [--host-processors N]
      The same for the general 2D route, which has no pinned plan. See below.
  fast-precompute capabilities <PLAN> --general-1d [--writer PATH] [--report FILE] [--cores N] [--host-processors N] [--short-id-from-hdf]
  fast-precompute build <PLAN> --out <DIR> --general-1d [--writer PATH] [--report FILE] [--cores N] [--host-processors N] [--short-id-from-hdf]
      The same for the general 1D route (HEC-RAS 6.6). See below.
  fast-precompute prototype inspect <PROJECT.prj> <PLAN_NUMBER>
      Print the input manifest (paths, sizes and SHA-256 of the plan's source files) as JSON.
      Read-only. Every other `prototype` command writes component-only output and is refused.
      Unstable; not part of the release contract.
  fast-precompute --version | --help

<PLAN> is a plan file (Project.p01, with Project.prj beside it) or a project file and plan
number (Project.prj 01).

With --cores 1, build and capabilities select primary geometry automatically when the
BaldEagle inputs and geometry match a qualified HEC-RAS 7.0.2 fingerprint. The run report
records why it fell back to the pinned profile if the inputs differ. Explicit
--primary-geometry requires a match. --geometry-refresh selects the pinned profile.
Chippewa_2D p02, Weise p01, Muncie p01/p03/p04 and DavisStormSystem p02 require an
explicit --geometry-refresh cache qualified for that one-core plan.
--frozen-geometry-ledger selects feature admission and checks the selected compiled geometry
against a qualified HEC-RAS 7.0.2 ledger. Feature sets without a qualified compiler refuse.
Other positive --cores values use the existing pinned core setting without an override.

--host-processors N resolves the host-dependent core counts in the plan HDF (automatic
UNET D1/D2 Cores=0 and explicit counts above the host) for an N-processor host, as native
HEC-RAS 7.0.2 does. Default: $FAST_PRECOMPUTE_HOST_PROCESSORS, else this host's active
processors. Qualified for 1..=8 processors on single-group Windows hosts without simultaneous
multithreading; other hosts refuse unless N is given. Every report records the count and its
source.

--general-2d accepts any plan inside one feature set instead of a pinned plan: a single 2D
flow area with the diffusion wave equations, inline flow hydrographs on external or internal
boundary lines, normal-depth outlets or one stage-hydrograph outlet (7.0.2: a constant stage),
fixed or Courant time steps, and geometry compiled by HEC-RAS 7.0.2 or 6.6. Every text record and every compiled
geometry table must be known and consistent. Anything else is refused by name with key
general_2d.feature. With it, --cores N sets every core card in the plan HDF and in the bundle's
plan copy (6.6: only 1), and --host-processors accepts any positive N on Windows and Linux.

--general-1d accepts any HEC-RAS 6.6 plan inside one feature set instead of a pinned plan: 1D finite
difference unsteady flow on one reach or on reaches that join or split at junctions, with storage areas and their connections,
lateral and inline structures with sluice or radial gates on a time series, bridges, culverts and
multiple openings. Flow comes from inline series or DSS 7 records. The geometry must be compiled by
HEC-RAS 6.6. Anything else is refused by name with a general_1d.* key. --cores N sets the 1D core
count in the plan HDF and in the bundle's plan copy. When a plan HDF (.pNN.hdf) of an earlier run
stands next to the plan and its Plan ShortID is not the plan's Short Identifier, the build is
refused with general_1d.short_id; --short-id-from-hdf writes the identifier of that HDF instead.

--report FILE saves the JSON report. FILE cannot be a project file, a path in DIR or an existing file
that is not an earlier report. Without its report, no bundle is published.

--writer selects the HDF writer executable. Default: $FAST_PRECOMPUTE_HDF_WRITER, else
fast-precompute-hdf-writer next to this executable.
";

fn main() -> ExitCode {
    let argv: Vec<OsString> = std::env::args_os().skip(1).collect();
    run(&argv)
}

fn run(argv: &[OsString]) -> ExitCode {
    let Some(cmd) = argv.first().and_then(|c| c.to_str()) else {
        eprint!("{USAGE}");
        return ExitCode::from(1);
    };
    match cmd {
        "--help" | "-h" | "help" => {
            print!("{USAGE}");
            ExitCode::SUCCESS
        }
        "--version" | "-V" => {
            println!("fast-precompute {VERSION}");
            ExitCode::SUCCESS
        }
        "prototype" => match ras_commander_fast_precompute::run(argv[1..].iter().cloned()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => fail(1, e),
        },
        "capabilities" | "build" => {
            let args = match Args::parse(&argv[1..]) {
                Ok(a) => a,
                Err(e) => return fail(1, format!("{e}\n\n{USAGE}")),
            };
            if cmd == "capabilities" {
                capabilities(&args)
            } else {
                build(&args)
            }
        }
        other => fail(1, format!("unknown command '{other}'\n\n{USAGE}")),
    }
}

#[derive(Debug, Default)]
struct Args {
    positional: Vec<OsString>,
    out: Option<PathBuf>,
    writer: Option<PathBuf>,
    report: Option<PathBuf>,
    cores: Option<u32>,
    geometry_refresh: Option<PathBuf>,
    frozen_geometry_ledger: Option<PathBuf>,
    primary_geometry: bool,
    host_processors: Option<u32>,
    general: Option<General>,
    short_id_from_hdf: bool,
}

/// A route that checks features instead of a pinned plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum General {
    OneD,
    TwoD,
}

impl General {
    const fn flag(self) -> &'static str {
        match self {
            Self::OneD => "--general-1d",
            Self::TwoD => "--general-2d",
        }
    }

    const fn route(self) -> &'static str {
        match self {
            Self::OneD => "general_1d",
            Self::TwoD => "general_2d",
        }
    }

    /// Feature key of a supported plan.
    const fn feature(self) -> &'static str {
        match self {
            Self::OneD => "general_1d.feature",
            Self::TwoD => "general_2d.feature",
        }
    }
}

impl Args {
    fn parse(argv: &[OsString]) -> Result<Self, String> {
        let mut args = Args::default();
        let mut it = argv.iter();
        while let Some(a) = it.next() {
            let mut value = |name: &str| {
                it.next()
                    .map(PathBuf::from)
                    .ok_or_else(|| format!("{name} needs a value"))
            };
            match a.to_str() {
                Some("--out") => args.out = Some(value("--out")?),
                Some("--writer") => args.writer = Some(value("--writer")?),
                Some("--report") => args.report = Some(value("--report")?),
                Some("--cores") => {
                    let count = value("--cores")?;
                    args.cores = Some(
                        count
                            .to_str()
                            .and_then(|count| count.parse().ok())
                            .filter(|count| *count > 0)
                            .ok_or("--cores needs a positive integer")?,
                    );
                }
                Some(flag @ ("--general-1d" | "--general-2d")) => {
                    let general = if flag == General::OneD.flag() {
                        General::OneD
                    } else {
                        General::TwoD
                    };
                    if args.general.is_some_and(|other| other != general) {
                        return Err("--general-1d and --general-2d are mutually exclusive".into());
                    }
                    args.general = Some(general);
                }
                Some("--short-id-from-hdf") => args.short_id_from_hdf = true,
                Some("--primary-geometry") => args.primary_geometry = true,
                Some("--host-processors") => {
                    let count = value("--host-processors")?;
                    args.host_processors = Some(
                        count
                            .to_str()
                            .and_then(|count| count.parse().ok())
                            .filter(|count| *count > 0)
                            .ok_or("--host-processors needs a positive integer")?,
                    );
                }
                Some("--frozen-geometry-ledger") => {
                    args.frozen_geometry_ledger = Some(value("--frozen-geometry-ledger")?)
                }
                Some("--geometry-refresh") => {
                    args.geometry_refresh = Some(value("--geometry-refresh")?)
                }
                Some(flag) if flag.starts_with("--") => {
                    return Err(format!("unknown option '{flag}'"));
                }
                _ => args.positional.push(a.clone()),
            }
        }
        if args.positional.is_empty() || args.positional.len() > 2 {
            return Err("expected <PLAN> or <PROJECT.prj> <PLAN_NUMBER>".into());
        }
        if let Some(general) = args.general
            && (args.geometry_refresh.is_some()
                || args.frozen_geometry_ledger.is_some()
                || args.primary_geometry)
        {
            return Err(match general {
                General::OneD => {
                    "--general-1d combines only with --cores, --host-processors and \
                     --short-id-from-hdf"
                }
                General::TwoD => "--general-2d combines only with --cores and --host-processors",
            }
            .into());
        }
        if args.short_id_from_hdf && args.general != Some(General::OneD) {
            return Err("--short-id-from-hdf requires --general-1d".into());
        }
        if args.geometry_refresh.is_some() && args.cores != Some(1) {
            return Err("--geometry-refresh requires --cores 1".into());
        }
        if args.primary_geometry && args.cores != Some(1) {
            return Err("--primary-geometry requires --cores 1".into());
        }
        if args.primary_geometry && args.geometry_refresh.is_some() {
            return Err("--primary-geometry and --geometry-refresh are mutually exclusive".into());
        }
        if args.frozen_geometry_ledger.is_some() && (args.cores != Some(1) || args.primary_geometry)
        {
            return Err(
                "--frozen-geometry-ledger requires --cores 1 without --primary-geometry".into(),
            );
        }
        Ok(args)
    }
}

fn fail(code: u8, msg: impl std::fmt::Display) -> ExitCode {
    eprintln!("fast-precompute: {msg}");
    ExitCode::from(code)
}

/// Decide where the report goes before the build starts. It may not replace anything but an
/// earlier report, and it may not take the name of a project file or a place in the bundle.
fn report_path(args: &Args, plan: &PlanRef) -> Result<Option<PathBuf>, String> {
    let Some(file) = &args.report else {
        return Ok(None);
    };
    let fold = |path: &Path| {
        let text = path.to_string_lossy().into_owned();
        PathBuf::from(if cfg!(windows) {
            text.to_lowercase()
        } else {
            text
        })
    };
    let real = |path: &Path| -> Result<PathBuf, String> {
        let name = path
            .file_name()
            .ok_or_else(|| format!("{} is not a file name", path.display()))?;
        let parent = match path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent,
            _ => Path::new("."),
        };
        match fs::canonicalize(parent) {
            Ok(parent) if parent.is_dir() => Ok(parent.join(name)),
            _ => Err(format!("directory {} does not exist", parent.display())),
        }
    };
    let inside = |file: &Path, out: &Path| fold(file).starts_with(fold(out));
    let collision = |out: &Path| {
        format!(
            "--report {} collides with the output bundle {}",
            file.display(),
            out.display()
        )
    };
    let lexical = |path: &Path| std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    if let Some(out) = &args.out
        && inside(&lexical(file), &lexical(out))
    {
        return Err(collision(out));
    }
    let target = real(file).map_err(|error| format!("--report {}: {error}", file.display()))?;
    if let Some(out) = &args.out
        && inside(&target, &real(out)?)
    {
        return Err(collision(out));
    }
    let stem = plan.project.with_extension("");
    let reserved = |path: &Path| fold(Path::new(path.file_name().unwrap_or_default()));
    let project_file = plan::is_inside(&target, &plan.project_dir)
        && reserved(&target)
            .to_string_lossy()
            .starts_with(&format!("{}.", reserved(&stem).display()));
    if project_file {
        return Err(format!(
            "--report {} has the name of a project file",
            file.display()
        ));
    }
    if fs::symlink_metadata(&target).is_ok() {
        let earlier = target.is_file()
            && fs::read(&target).is_ok_and(|bytes| {
                bytes.is_empty()
                    || serde_json::from_slice::<Value>(&bytes).is_ok_and(|report| {
                        report["schema"]
                            .as_str()
                            .is_some_and(|schema| schema.starts_with("fast-precompute-"))
                    })
            });
        if !earlier {
            return Err(format!(
                "--report {} exists and is not an earlier report; it will not be replaced",
                file.display()
            ));
        }
    }
    Ok(Some(target))
}

/// Write the report beside its final name. The caller moves it into place.
fn stage_report(report: &Value, file: &Path) -> io::Result<tempfile::NamedTempFile> {
    let mut builder = tempfile::Builder::new();
    builder.prefix(".fast-precompute-report-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // The process umask applies, as for any new file.
        builder.permissions(fs::Permissions::from_mode(0o666));
    }
    let mut staged = builder.tempfile_in(file.parent().unwrap_or(Path::new(".")))?;
    writeln!(staged, "{}", text(report))?;
    staged.as_file().sync_all()?;
    Ok(staged)
}

fn text(report: &Value) -> String {
    serde_json::to_string_pretty(report).expect("report serializes")
}

fn print(report: &Value) -> io::Result<()> {
    let mut out = io::stdout().lock();
    writeln!(out, "{}", text(report))?;
    out.flush()
}

fn emit(report: &Value, file: Option<&Path>) -> io::Result<()> {
    if let Some(file) = file {
        stage_report(report, file)?.persist(file)?;
    }
    print(report)
}

/// Move the bundle into place together with its report. When either report cannot be delivered,
/// the bundle is withdrawn, so no published bundle is without its report.
fn publish(
    bundle: &Path,
    out: &Path,
    report: &Value,
    file: Option<&Path>,
    print: impl FnOnce(&Value) -> io::Result<()>,
) -> Result<(), String> {
    let staged = match file {
        Some(file) => Some((
            stage_report(report, file)
                .map_err(|e| format!("could not write --report {}: {e}", file.display()))?,
            file,
        )),
        None => None,
    };
    fs::rename(bundle, out).map_err(|e| format!("could not publish {}: {e}", out.display()))?;
    let delivered = staged
        .map_or(Ok(()), |(staged, file)| {
            staged.persist(file).map(|_| ()).map_err(|e| e.error)
        })
        .and_then(|()| {
            print(report).inspect_err(|_| {
                if let Some(file) = file {
                    // It names a bundle that is about to disappear.
                    let _ = fs::remove_file(file);
                }
            })
        });
    delivered.map_err(|error| match fs::rename(out, bundle) {
        Ok(()) => format!("could not deliver the report, nothing was published: {error}"),
        Err(kept) => format!(
            "could not deliver the report: {error}; {} could not be withdrawn: {kept}",
            out.display()
        ),
    })
}

fn writer_path(args: &Args) -> Result<PathBuf, String> {
    if let Some(w) = &args.writer {
        return Ok(w.clone());
    }
    if let Some(w) = std::env::var_os(WRITER_ENV) {
        return Ok(PathBuf::from(w));
    }
    let exe = std::env::current_exe().map_err(|e| format!("cannot locate this executable: {e}"))?;
    let name = format!("fast-precompute-hdf-writer{}", std::env::consts::EXE_SUFFIX);
    let candidate = exe.with_file_name(name);
    if candidate.is_file() {
        Ok(candidate)
    } else {
        Err(format!(
            "HDF writer not found at {}; pass --writer or set {WRITER_ENV}",
            candidate.display()
        ))
    }
}

/// Classify a compiler error into a stable feature key. The compiler stops at the first guard
/// that fails, so a refused report carries one refused feature.
fn refusal_key(message: &str) -> &'static str {
    let m = message.to_ascii_lowercase();
    // Checked first: these messages contain "profile" but are lifted by a native capture,
    // not by a change to the profile table.
    if m.starts_with(&ras_commander_fast_precompute::PENDING_NATIVE_PREFIX.to_ascii_lowercase()) {
        "profile.pending_native"
    } else if m.contains("--host-processors") {
        "host.processors"
    } else if m.starts_with("plan equation:") {
        "plan.equation_set"
    } else if m.starts_with("plan turbulence formulation:") {
        "plan.turbulence_formulation"
    } else if m.starts_with("plan turbulence block:") {
        "plan.turbulence_block"
    } else if m.starts_with("unqualified one-core feature set:") {
        "one_core.feature_set"
    } else if m.starts_with("capture pending:") {
        "profile.capture_pending"
    } else if m.starts_with("frozen geometry pin:")
        || m.contains("requires --frozen-geometry-ledger")
    {
        "one_core.frozen_geometry_pin"
    } else if m.contains("dss-enabled") || m.contains("optional dss") {
        "build.dss_feature"
    } else if m.contains("unsupported") || m.contains("profile") {
        "profile.unqualified"
    } else if m.contains("changed")
        || m.contains("sha")
        || m.contains("fingerprint")
        || is_geometry_cache_mismatch(&m)
    {
        "input.fingerprint"
    } else if m.contains("revision") || m.contains("version") || m.contains("release") {
        "input.revision"
    } else {
        "input.refused"
    }
}

/// A geometry HDF whose content is not the profile's pinned native cache. The engine words
/// these refusals "requires qualified refreshed ... geometry", "unqualified ... geometry cache"
/// and similar; they all report `input.fingerprint`, the key the equivalence document lists.
/// A missing `--geometry-refresh` argument and a source-revision refusal are not cache
/// mismatches.
fn is_geometry_cache_mismatch(lowercase_message: &str) -> bool {
    let m = lowercase_message;
    m.contains("geometry")
        && !m.contains("--geometry-refresh")
        && !m.contains("revision")
        && ["requires", "unqualified", "differ", "does not match"]
            .iter()
            .any(|word| m.contains(word))
}

fn one_line(message: &str) -> String {
    message.lines().next().unwrap_or("").trim().to_string()
}

impl Outcome {
    /// A refusal whose key follows from its wording.
    fn refused(message: String) -> Self {
        Self::Refused(refusal_key(&message), message)
    }
}

enum Outcome {
    /// Built and verified: (staged bundle directory, receipt).
    Built(PathBuf, Value),
    /// The plan or inputs were refused: (feature key, message).
    Refused(&'static str, String),
    /// Missing or unreadable input, or a usage problem.
    Invalid(String),
}

/// Sort a compiler error. A general route reports unusable content as a [`Refusal`], so an I/O
/// error that reaches this point is about a file or the writer, not about the model.
fn classify(error: Box<dyn std::error::Error>, general: bool) -> Outcome {
    let message = error.to_string();
    match error.downcast_ref::<io::Error>().map(io::Error::kind) {
        Some(kind) if general || kind == io::ErrorKind::NotFound => Outcome::Invalid(message),
        _ => match error.downcast_ref::<Refusal>() {
            Some(refusal) => Outcome::Refused(refusal.key, message),
            None => Outcome::refused(message),
        },
    }
}

type Compilation = Result<(), Box<dyn std::error::Error>>;

fn compile_geometry(
    args: &Args,
    mut compile: impl FnMut(bool) -> Compilation,
) -> (Compilation, Value) {
    if args.frozen_geometry_ledger.is_some() {
        return (
            compile(false),
            json!({"route": "frozen_geometry", "requested_cores": 1}),
        );
    }
    if args.geometry_refresh.is_some() {
        return (
            compile(false),
            json!({
                "route": "pinned_cache", "reason": "explicit geometry refresh"
            }),
        );
    }
    if args.cores != Some(1) {
        return (
            compile(false),
            json!({
                "route": "pinned_cache", "requested_cores": args.cores,
                "reason": "primary geometry requires the qualified one-core profile"
            }),
        );
    }
    match compile(true) {
        Ok(()) => (
            Ok(()),
            json!({
                "route": "primary", "requested_cores": 1, "explicit": args.primary_geometry
            }),
        ),
        Err(error) if args.primary_geometry => {
            let reason = one_line(&error.to_string());
            (
                Err(error),
                json!({"route": "refused", "requested_cores": 1, "reason": reason}),
            )
        }
        Err(error) => (
            compile(false),
            json!({
                "route": "pinned_cache", "requested_cores": 1,
                "reason": one_line(&error.to_string())
            }),
        ),
    }
}

/// Build into <stage_parent>/<private temp>/bundle. The temporary directory is returned so the
/// caller controls its lifetime.
fn build_staged(
    plan: &PlanRef,
    writer: &Path,
    stage_parent: &Path,
    args: &Args,
) -> io::Result<(tempfile::TempDir, Outcome, Value)> {
    let stage = tempfile::Builder::new()
        .prefix(".fast-precompute-stage-")
        .tempdir_in(stage_parent)?;
    let bundle = stage.path().join("bundle");
    let before = Snapshot::take(&plan.project_dir)?;
    let mut command = vec![
        OsString::from("build"),
        plan.project.clone().into_os_string(),
        OsString::from(&plan.number),
        writer.as_os_str().to_owned(),
        bundle.clone().into_os_string(),
    ];
    if args.cores == Some(1) {
        command.extend([OsString::from("--cores"), OsString::from("1")]);
    }
    if let Some(cache) = &args.geometry_refresh {
        command.extend([
            OsString::from("--geometry-refresh"),
            cache.as_os_str().to_owned(),
        ]);
    }
    if let Some(ledger) = &args.frozen_geometry_ledger {
        command.extend([
            OsString::from("--frozen-geometry-ledger"),
            ledger.as_os_str().to_owned(),
        ]);
    }
    let (result, geometry_route) = if let Some(general) = args.general {
        let (project, number) = (&plan.project, &plan.number);
        (
            match general {
                General::OneD => {
                    let options = General1dOptions {
                        cores: args.cores,
                        host_processors: args.host_processors,
                        short_id_from_hdf: args.short_id_from_hdf,
                    };
                    build_general_1d(project, number, writer, &bundle, &options)
                }
                General::TwoD => {
                    let options = General2dOptions {
                        cores: args.cores,
                        host_processors: args.host_processors,
                    };
                    build_general_2d(project, number, writer, &bundle, &options)
                }
            },
            json!({"route": general.route(), "requested_cores": args.cores}),
        )
    } else {
        compile_geometry(args, |primary| {
            let mut invocation = command.clone();
            if primary {
                invocation.push(OsString::from("--primary-geometry"));
            }
            ras_commander_fast_precompute::run(invocation)
        })
    };
    let after = Snapshot::take(&plan.project_dir)?;
    if before != after {
        return Ok((
            stage,
            Outcome::Invalid(
                "input files changed during the build; the result was discarded".into(),
            ),
            geometry_route,
        ));
    }
    let outcome = match result {
        Err(e) => classify(e, args.general.is_some()),
        Ok(()) => match verify_bundle(&bundle, plan) {
            Ok(receipt)
                if geometry_route["route"] == "primary"
                    && receipt.get("primary_geometry_admission").is_none() =>
            {
                Outcome::refused("compiler did not record primary geometry admission".into())
            }
            Ok(receipt) => Outcome::Built(bundle, receipt),
            Err(message) => Outcome::refused(message),
        },
    };
    Ok((stage, outcome, geometry_route))
}

/// The bundle must hold exactly one temporary plan HDF and one boundary and execution sidecar.
fn verify_bundle(bundle: &Path, plan: &PlanRef) -> Result<Value, String> {
    let names: Vec<String> = fs::read_dir(bundle)
        .map_err(|e| format!("bundle not written: {e}"))?
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    let hdf = format!(".p{}.tmp.hdf", plan.number);
    let count = |pred: &dyn Fn(&str) -> bool| names.iter().filter(|n| pred(n)).count();
    let tmp = count(&|n| n.ends_with(&hdf));
    let b = count(&|n| plan::sidecar_suffix(n, 'b').is_some());
    let x = count(&|n| plan::sidecar_suffix(n, 'x').is_some());
    if tmp != 1 || b != 1 || x != 1 {
        return Err(format!(
            "incomplete bundle: {tmp} temporary plan HDF, {b} boundary and {x} execution sidecars"
        ));
    }
    let receipt = bundle.join("build-receipt.json");
    match fs::read(&receipt) {
        Ok(bytes) => {
            serde_json::from_slice(&bytes).map_err(|e| format!("invalid build receipt: {e}"))
        }
        Err(_) => Ok(Value::Null),
    }
}

fn file_entries(dir: &Path) -> io::Result<Vec<Value>> {
    let mut names: Vec<_> = fs::read_dir(dir)?
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_file())
        .map(|e| e.file_name())
        .collect();
    names.sort();
    names
        .into_iter()
        .map(|name| {
            let bytes = fs::read(dir.join(&name))?;
            Ok(json!({
                "name": name.to_string_lossy(),
                "bytes": bytes.len(),
                "sha256": format!("{:x}", Sha256::digest(&bytes)),
            }))
        })
        .collect()
}

fn base_report(schema: &str, plan: &PlanRef) -> Value {
    json!({
        "schema": schema,
        "engine": {"name": ENGINE, "version": VERSION, "dss": cfg!(feature = "dss")},
        "input": {"project": plan.project.display().to_string(), "plan": plan.number},
    })
}

/// `fast-preprocess` when the build removed the fast-preprocess root attribute to match the
/// pinned native cache, otherwise `native`. Routes that do not record it are `native`.
fn geometry_source(receipt: &Value) -> Value {
    match receipt.get("geometry_source").and_then(Value::as_str) {
        Some("fast-preprocess") => json!("fast-preprocess"),
        _ => json!("native"),
    }
}

/// Fix an injected host processor count before building. Detection is deferred until a plan
/// schema reaches the HDF writer, so plan and input refusals keep their own reasons.
fn inject_host(args: &Args) -> Result<(), String> {
    // A general route resolves its own target host and records it in the receipt.
    match args.host_processors.filter(|_| args.general.is_none()) {
        Some(count) => host_cores::set_host_processors(count)
            .map(|_| ())
            .map_err(|e| e.to_string()),
        None => Ok(()),
    }
}

/// The host processor count this build used, when one was resolved. A general route has its
/// own target host, which a refusal reports as well.
fn host_report(args: &Args) -> Value {
    if args.general.is_some() {
        return match host_cores::target_host(args.host_processors) {
            Ok(host) => json!({
                "count": host.count,
                "source": host.source.as_str(),
                "native_evidence": host.observed,
            }),
            // Out of range: report what was asked for.
            Err(_) => args.host_processors.map_or(
                Value::Null,
                |count| json!({"count": count, "source": "injected"}),
            ),
        };
    }
    host_cores::resolved_host_processors().map_or(Value::Null, |host| {
        json!({"count": host.count, "source": host.source.as_str(),
               "reference": host_cores::REFERENCE_PROCESSORS})
    })
}

/// [`host_report`], or the target host a general-route receipt records.
fn receipt_host(receipt: &Value, args: &Args) -> Value {
    match receipt.get("cores") {
        Some(cores) => json!({
            "count": cores["target_processors"],
            "source": cores["source"],
            "native_evidence": cores["native_evidence"],
        }),
        None => host_report(args),
    }
}

/// Emit a refusal for a host whose core resolution is not qualified.
fn refuse_host(schema: &str, plan: &PlanRef, file: Option<&Path>, message: &str) -> ExitCode {
    eprintln!("refused: {}", one_line(message));
    let mut report = base_report(schema, plan);
    report["verdict"] = json!("refused");
    report["output_written"] = json!(false);
    report["features"] = json!([{"key": "host.processors", "support": "refused",
                                 "detail": one_line(message)}]);
    match emit(&report, file) {
        Ok(()) => ExitCode::from(EXIT_REFUSED),
        Err(e) => fail(1, e),
    }
}

fn refused_feature(key: &str, message: &str) -> Value {
    json!({"key": key, "support": "refused", "detail": one_line(message)})
}

fn capabilities(args: &Args) -> ExitCode {
    if args.out.is_some() {
        return fail(1, "capabilities takes no --out");
    }
    let plan = match PlanRef::resolve(&args.positional) {
        Ok(p) => p,
        Err(e) => return fail(EXIT_INVALID, e),
    };
    let file = match report_path(args, &plan) {
        Ok(file) => file,
        Err(e) => return fail(1, e),
    };
    let writer = match writer_path(args) {
        Ok(w) => w,
        Err(e) => return fail(1, e),
    };
    let scratch = match tempfile::Builder::new()
        .prefix("fast-precompute-caps-")
        .tempdir()
    {
        Ok(s) => s,
        Err(e) => return fail(1, e),
    };
    if let Err(e) = inject_host(args) {
        return refuse_host(
            "fast-precompute-capabilities/v1",
            &plan,
            file.as_deref(),
            &e,
        );
    }
    let (_stage, outcome, geometry_route) = match build_staged(&plan, &writer, scratch.path(), args)
    {
        Ok(r) => r,
        Err(e) => return fail(1, e),
    };
    let mut report = base_report("fast-precompute-capabilities/v1", &plan);
    report["host_processors"] = host_report(args);
    report["geometry_route"] = geometry_route;
    report["output_written"] = json!(false);
    let code = match outcome {
        Outcome::Built(_, receipt) => {
            let profile = receipt.get("profile").cloned().unwrap_or(Value::Null);
            report["verdict"] = json!("supported");
            report["host_processors"] = receipt_host(&receipt, args);
            report["profile"] = profile.clone();
            report["geometry_source"] = geometry_source(&receipt);
            if let Some(admission) = receipt
                .get("one_core_feature_admission")
                .or_else(|| receipt.get("primary_geometry_admission"))
            {
                report["geometry_route"]["admission"] = admission.clone();
            }
            let name = profile.as_str().unwrap_or("(unnamed)");
            report["features"] = if let Some(general) = args.general {
                json!([{
                    "key": general.feature(),
                    "support": "supported",
                    "detail": format!("every record and table is inside the feature set {name}"),
                }])
            } else {
                json!([{
                    "key": "profile.qualified",
                    "support": "supported",
                    "detail": format!("matched qualified profile {name}"),
                }])
            };
            ExitCode::SUCCESS
        }
        Outcome::Refused(key, message) => {
            eprintln!("refused: {}", one_line(&message));
            report["verdict"] = json!("refused");
            report["features"] = json!([refused_feature(key, &message)]);
            ExitCode::from(EXIT_REFUSED)
        }
        Outcome::Invalid(message) => {
            report["verdict"] = json!("invalid");
            report["error"] = json!(one_line(&message));
            ExitCode::from(EXIT_INVALID)
        }
    };
    match emit(&report, file.as_deref()) {
        Ok(()) => code,
        Err(e) => fail(1, e),
    }
}

fn build(args: &Args) -> ExitCode {
    let Some(out) = args.out.clone() else {
        return fail(1, format!("build needs --out <DIR>\n\n{USAGE}"));
    };
    if out.exists() {
        return fail(
            1,
            format!("{} already exists; choose a new directory", out.display()),
        );
    }
    let parent = match out.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    if !parent.is_dir() {
        return fail(
            1,
            format!("parent directory {} does not exist", parent.display()),
        );
    }
    let plan = match PlanRef::resolve(&args.positional) {
        Ok(p) => p,
        Err(e) => return fail(EXIT_INVALID, e),
    };
    if plan::is_inside(&out, &plan.project_dir) {
        return fail(
            1,
            "--out must be outside the project directory; inputs are never modified",
        );
    }
    let file = match report_path(args, &plan) {
        Ok(file) => file,
        Err(e) => return fail(1, e),
    };
    let writer = match writer_path(args) {
        Ok(w) => w,
        Err(e) => return fail(1, e),
    };
    if let Err(e) = inject_host(args) {
        return refuse_host("fast-precompute-build/v1", &plan, file.as_deref(), &e);
    }
    let (stage, outcome, geometry_route) = match build_staged(&plan, &writer, &parent, args) {
        Ok(r) => r,
        Err(e) => return fail(1, e),
    };
    let mut report = base_report("fast-precompute-build/v1", &plan);
    report["host_processors"] = host_report(args);
    report["geometry_route"] = geometry_route;
    let code = match outcome {
        Outcome::Built(bundle, receipt) => {
            report["verdict"] = json!("written");
            report["host_processors"] = receipt_host(&receipt, args);
            report["output_written"] = json!(true);
            report["output"] = json!(out.display().to_string());
            report["profile"] = receipt.get("profile").cloned().unwrap_or(Value::Null);
            report["geometry_source"] = geometry_source(&receipt);
            if let Some(admission) = receipt
                .get("one_core_feature_admission")
                .or_else(|| receipt.get("primary_geometry_admission"))
            {
                report["geometry_route"]["admission"] = admission.clone();
            }
            report["files"] = match file_entries(&bundle) {
                Ok(f) => json!(f),
                Err(e) => return fail(1, e),
            };
            return match publish(&bundle, &out, &report, file.as_deref(), print) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => fail(1, e),
            };
        }
        Outcome::Refused(key, message) => {
            eprintln!("refused: {}", one_line(&message));
            report["verdict"] = json!("refused");
            report["output_written"] = json!(false);
            report["features"] = json!([refused_feature(key, &message)]);
            ExitCode::from(EXIT_REFUSED)
        }
        Outcome::Invalid(message) => {
            report["verdict"] = json!("invalid");
            report["output_written"] = json!(false);
            report["error"] = json!(one_line(&message));
            ExitCode::from(EXIT_INVALID)
        }
    };
    drop(stage);
    match emit(&report, file.as_deref()) {
        Ok(()) => code,
        Err(e) => fail(1, e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refusal_keys_are_stable() {
        assert_eq!(
            refusal_key("unsupported 7.0.1 full-bundle build profile"),
            "profile.unqualified"
        );
        assert_eq!(
            refusal_key("this profile requires the optional DSS-enabled experimental compiler"),
            "build.dss_feature"
        );
        assert_eq!(
            refusal_key("Klawitter plan changed during staging"),
            "input.fingerprint"
        );
        assert_eq!(refusal_key("something else"), "input.refused");
        // The geometry-text modified-time refusal keeps `input.refused`, whatever its wording.
        assert_eq!(
            refusal_key(
                &ras_commander_fast_precompute::geometry_time_refusal_message(
                    "30Nov2026 21:34:09",
                    "01Dec2026 09:23:07"
                )
            ),
            "input.refused"
        );
        // A geometry cache whose content is not the pinned native cache reports
        // `input.fingerprint`, the key docs/equivalence.md lists, whatever the wording.
        for message in [
            "Bald Eagle p18 requires qualified refreshed g11 geometry",
            "ModPuls p03 requires qualified 7.0.2 refreshed g02.hdf geometry",
            "p05 requires its qualified refreshed 7.0.2 bridge geometry",
            "Baxter requires its qualified refreshed 7.0.2 geometry cache",
            "unqualified Bald Eagle g09 geometry cache",
            "Muncie requires the qualified refreshed geometry for its selected plan",
            "MixedFlow hydraulic table settings differ from the geometry cache",
        ] {
            assert_eq!(refusal_key(message), "input.fingerprint", "{message}");
        }
        // Other geometry-related refusals keep their keys.
        assert_eq!(
            refusal_key("inline-gate feature compilation requires --geometry-refresh"),
            "input.refused"
        );
        assert_eq!(
            refusal_key("unsupported Ungaged_area geometry cache profile"),
            "profile.unqualified"
        );
        assert_eq!(
            refusal_key(
                "frozen geometry pin: selected compiled geometry has no qualified ledger SHA-256"
            ),
            "one_core.frozen_geometry_pin"
        );
        // The pending-capture refusal keeps its own key even though it names the profile.
        assert_eq!(
            refusal_key(&format!(
                "{} the project revision pin is not recorded; the p05 profile stays unqualified",
                ras_commander_fast_precompute::PENDING_NATIVE_PREFIX
            )),
            "profile.pending_native"
        );
        assert_eq!(
            refusal_key(
                "plan equation: UNET D2 Equation=1 is not the diffusion wave equation set (0)"
            ),
            "plan.equation_set"
        );
        assert_eq!(
            refusal_key(
                "plan turbulence formulation: UNET D2 Turbulence Formulation=Conservative is not admitted for the diffusion wave plan (only None)"
            ),
            "plan.turbulence_formulation"
        );
        assert_eq!(
            refusal_key(
                "plan turbulence block: UNET D2 Eddy Viscosity=0.3 is set without UNET D2 Turbulence Formulation"
            ),
            "plan.turbulence_block"
        );
        assert_eq!(
            refusal_key(
                "capture pending: profile wa3-7.0.2-dss6 needs native capture evidence before it can build (crest-raise: no derived rule)"
            ),
            "profile.capture_pending"
        );
        assert_eq!(
            refusal_key(
                "2 processor groups: native core resolution is not observed on multi-group hosts; pass --host-processors"
            ),
            "host.processors"
        );
    }

    #[test]
    fn options_parse() {
        let a = Args::parse(&["x.p01".into(), "--out".into(), "o".into()]).unwrap();
        assert_eq!(a.positional.len(), 1);
        assert_eq!(a.out.as_deref(), Some(Path::new("o")));
        assert!(Args::parse(&["x.p01".into(), "--bogus".into()]).is_err());
        assert!(Args::parse(&[]).is_err());
        assert!(Args::parse(&["--out".into()]).is_err());
        let a = Args::parse(&["x.p01".into(), "--host-processors".into(), "4".into()]).unwrap();
        assert_eq!(a.host_processors, Some(4));
        assert!(Args::parse(&["x.p01".into(), "--host-processors".into(), "0".into()]).is_err());
    }
}

#[cfg(test)]
mod publication_tests {
    use super::*;

    struct Work {
        dir: tempfile::TempDir,
        bundle: PathBuf,
        out: PathBuf,
    }

    fn work() -> Work {
        let dir = tempfile::tempdir().unwrap();
        let bundle = dir.path().join("bundle");
        fs::create_dir(&bundle).unwrap();
        fs::write(bundle.join("Demo.b01"), "deck").unwrap();
        let out = dir.path().join("out");
        Work { dir, bundle, out }
    }

    fn entries(dir: &Path) -> usize {
        fs::read_dir(dir).unwrap().count()
    }

    #[test]
    fn a_bundle_and_its_report_are_published_together() {
        let w = work();
        let file = w.dir.path().join("r.json");
        let report = json!({"schema": "fast-precompute-build/v1"});
        publish(&w.bundle, &w.out, &report, Some(&file), |_| Ok(())).unwrap();
        assert_eq!(fs::read(w.out.join("Demo.b01")).unwrap(), b"deck");
        let saved: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert_eq!(saved, report);
        assert_eq!(entries(w.dir.path()), 2);
    }

    #[test]
    fn no_bundle_stays_published_when_its_report_cannot_be_delivered() {
        // The report folder is gone.
        let w = work();
        let absent = w.dir.path().join("absent").join("r.json");
        assert!(publish(&w.bundle, &w.out, &json!({}), Some(&absent), |_| Ok(())).is_err());
        assert!(!w.out.exists() && entries(w.dir.path()) == 1);

        // The report name was taken by a directory after the check.
        let w = work();
        let taken = w.dir.path().join("taken");
        fs::create_dir(&taken).unwrap();
        fs::write(taken.join("x"), "").unwrap();
        assert!(publish(&w.bundle, &w.out, &json!({}), Some(&taken), |_| Ok(())).is_err());
        assert!(!w.out.exists() && entries(w.dir.path()) == 2);

        // Standard output is closed.
        let w = work();
        let file = w.dir.path().join("r.json");
        let closed = |_: &Value| Err(io::Error::from(io::ErrorKind::BrokenPipe));
        assert!(publish(&w.bundle, &w.out, &json!({}), Some(&file), closed).is_err());
        assert!(!w.out.exists() && entries(w.dir.path()) == 1);
    }

    #[test]
    fn general_route_io_failures_are_invalid_input_not_refusals() {
        use io::ErrorKind::{NotFound, PermissionDenied, WouldBlock};
        for kind in [NotFound, PermissionDenied, WouldBlock] {
            let outcome = classify(io::Error::from(kind).into(), true);
            assert!(matches!(outcome, Outcome::Invalid(_)), "{kind:?}");
        }
        let refusal = Refusal {
            key: "general_2d.feature",
            detail: "unknown plan record".into(),
        };
        let outcome = classify(Box::new(refusal), true);
        assert!(matches!(outcome, Outcome::Refused("general_2d.feature", _)));
        // The pinned routes keep their sorting.
        let outcome = classify(io::Error::from(PermissionDenied).into(), false);
        assert!(matches!(outcome, Outcome::Refused(..)));
    }
}

#[cfg(test)]
mod geometry_route_tests {
    use super::*;

    #[test]
    fn a_fingerprint_mismatch_uses_the_pinned_profile_and_is_reported() {
        let args = Args {
            cores: Some(1),
            ..Args::default()
        };
        let mut attempted_primary = Vec::new();
        let (result, report) = compile_geometry(&args, |primary| {
            attempted_primary.push(primary);
            if primary {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "primary geometry fingerprint mismatch for stock input BaldEagleDamBrk.p03",
                )
                .into());
            }
            Ok(())
        });
        assert!(result.is_ok());
        assert_eq!(attempted_primary, [true, false]);
        assert_eq!(report["route"], "pinned_cache");
        assert!(
            report["reason"]
                .as_str()
                .unwrap()
                .contains("BaldEagleDamBrk.p03")
        );
    }

    #[test]
    fn a_non_one_core_request_only_runs_the_pinned_profile() {
        let args = Args {
            cores: Some(8),
            ..Args::default()
        };
        let (result, report) = compile_geometry(&args, |primary| {
            assert!(!primary);
            Ok(())
        });
        assert!(result.is_ok());
        assert_eq!(report["route"], "pinned_cache");
        assert_eq!(report["requested_cores"], 8);
    }
}
