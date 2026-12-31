//! Fail-closed CLI contract, without HEC-RAS or model data.

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const EXE: &str = env!("CARGO_BIN_EXE_fast-precompute");
const WRITER: &str = env!("CARGO_BIN_EXE_fast-precompute-hdf-writer");

/// A small, syntactically complete unsteady project that matches no qualified profile.
fn project(dir: &Path) -> PathBuf {
    let files = [
        (
            "Demo.prj",
            "Proj Title=Demo\nCurrent Plan=p01\nDefault Exp/Contr=0.3,0.1\nEnglish Units\n\
             Geom File=g01\nUnsteady File=u01\nPlan File=p01\n",
        ),
        (
            "Demo.p01",
            "Plan Title=Demo plan\nProgram Version=7.00\nShort Identifier=Demo\n\
             Simulation Date=01JAN2020,0000,02JAN2020,0000\nGeom File=g01\nFlow File=u01\n\
             Computation Interval=1MIN\nOutput Interval=1HOUR\n",
        ),
        (
            "Demo.g01",
            "Geom Title=Demo geometry\nProgram Version=7.00\n",
        ),
        (
            "Demo.u01",
            "Flow Title=Demo flow\nProgram Version=7.00\nUse Restart= 0 \n",
        ),
    ];
    for (name, text) in files {
        fs::write(dir.join(name), text).unwrap();
    }
    dir.join("Demo.p01")
}

fn snapshot(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut files: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_file())
        .map(|p| {
            (
                p.file_name().unwrap().to_string_lossy().into_owned(),
                fs::read(&p).unwrap(),
            )
        })
        .collect();
    files.sort();
    files
}

fn run(args: &[&std::ffi::OsStr]) -> Output {
    Command::new(EXE)
        .args(args)
        .env("FAST_PRECOMPUTE_HDF_WRITER", WRITER)
        .output()
        .unwrap()
}

fn report(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|e| {
        panic!(
            "stdout is not a JSON report ({e}): {}\nstderr: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

#[test]
fn build_refuses_an_unqualified_plan_and_writes_nothing() {
    let model = tempfile::tempdir().unwrap();
    let plan = project(model.path());
    let before = snapshot(model.path());
    let work = tempfile::tempdir().unwrap();
    let out = work.path().join("bundle");
    let output = run(&[
        "build".as_ref(),
        plan.as_os_str(),
        "--out".as_ref(),
        out.as_os_str(),
    ]);
    assert_eq!(output.status.code(), Some(3), "{output:?}");
    let r = report(&output);
    assert_eq!(r["schema"], "fast-precompute-build/v1");
    assert_eq!(r["verdict"], "refused");
    assert_eq!(r["output_written"], false);
    let feature = &r["features"][0];
    assert_eq!(feature["support"], "refused");
    assert!(!feature["detail"].as_str().unwrap().is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("refused:"));
    assert!(!out.exists(), "nothing may be published on refusal");
    let leftovers: Vec<_> = fs::read_dir(work.path()).unwrap().collect();
    assert!(
        leftovers.is_empty(),
        "staging must be removed: {leftovers:?}"
    );
    assert_eq!(snapshot(model.path()), before, "inputs must not change");
}

#[test]
fn capabilities_refuses_with_exit_3_and_a_report() {
    let model = tempfile::tempdir().unwrap();
    let plan = project(model.path());
    let before = snapshot(model.path());
    let work = tempfile::tempdir().unwrap();
    let file = work.path().join("caps.json");
    let output = run(&[
        "capabilities".as_ref(),
        plan.as_os_str(),
        "--report".as_ref(),
        file.as_os_str(),
    ]);
    assert_eq!(output.status.code(), Some(3), "{output:?}");
    let r = report(&output);
    assert_eq!(r["schema"], "fast-precompute-capabilities/v1");
    assert_eq!(r["verdict"], "refused");
    assert_eq!(r["output_written"], false);
    let saved: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(saved, r);
    assert_eq!(snapshot(model.path()), before);
}

#[test]
fn project_and_number_form_is_accepted() {
    let model = tempfile::tempdir().unwrap();
    project(model.path());
    let prj = model.path().join("Demo.prj");
    let output = run(&["capabilities".as_ref(), prj.as_os_str(), "1".as_ref()]);
    assert_eq!(output.status.code(), Some(3), "{output:?}");
    assert_eq!(report(&output)["input"]["plan"], "01");
}

#[test]
fn missing_project_is_invalid_input() {
    let dir = tempfile::tempdir().unwrap();
    let plan = dir.path().join("Absent.p01");
    let output = run(&["capabilities".as_ref(), plan.as_os_str()]);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
}

#[test]
fn existing_output_directory_is_rejected() {
    let model = tempfile::tempdir().unwrap();
    let plan = project(model.path());
    let work = tempfile::tempdir().unwrap();
    let output = run(&[
        "build".as_ref(),
        plan.as_os_str(),
        "--out".as_ref(),
        work.path().as_os_str(),
    ]);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
}

#[test]
fn output_inside_the_project_is_rejected() {
    let model = tempfile::tempdir().unwrap();
    let plan = project(model.path());
    let out = model.path().join("bundle");
    let output = run(&[
        "build".as_ref(),
        plan.as_os_str(),
        "--out".as_ref(),
        out.as_os_str(),
    ]);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(!out.exists());
}

#[test]
fn usage_and_version() {
    let help = run(&["--help".as_ref()]);
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("Not for regulatory use"));
    let version = run(&["--version".as_ref()]);
    assert!(String::from_utf8_lossy(&version.stdout).starts_with("fast-precompute "));
    assert_eq!(run(&["bogus".as_ref()]).status.code(), Some(1));
    assert_eq!(run(&[]).status.code(), Some(1));
}

/// Run the general route on the demo project and expect a typed refusal and no output.
fn general_refusal(change: impl Fn(&Path), extra: &[&str]) -> Value {
    let model = tempfile::tempdir().unwrap();
    let project_dir = model.path().join("two words");
    fs::create_dir(&project_dir).unwrap();
    let plan = project(&project_dir);
    fs::write(project_dir.join("Demo.g01.hdf"), b"not HDF").unwrap();
    change(&project_dir);
    let before = snapshot(&project_dir);
    let work = tempfile::tempdir().unwrap();
    let out = work.path().join("bundle");
    let mut args = vec![
        "build".as_ref(),
        plan.as_os_str(),
        "--out".as_ref(),
        out.as_os_str(),
        "--general-2d".as_ref(),
    ];
    args.extend(extra.iter().map(std::ffi::OsStr::new));
    let output = run(&args);
    assert_eq!(output.status.code(), Some(3), "{output:?}");
    let r = report(&output);
    assert_eq!(r["verdict"], "refused");
    assert_eq!(r["output_written"], false);
    assert_eq!(r["geometry_route"]["route"], "general_2d");
    assert_eq!(r["features"][0]["key"], "general_2d.feature");
    let host = &r["host_processors"];
    match extra.iter().position(|arg| *arg == "--host-processors") {
        Some(at) => {
            assert_eq!(host["count"].to_string(), extra[at + 1]);
            assert_eq!(host["source"], "injected");
        }
        None => assert!(host["count"].as_u64().unwrap() > 0, "{host}"),
    }
    assert_eq!(fs::read_dir(work.path()).unwrap().count(), 0);
    assert_eq!(snapshot(&project_dir), before);
    r["features"][0]["detail"].clone()
}

#[test]
fn general_route_refuses_by_record_name_and_writes_nothing() {
    let edit = |name: &'static str, from: &'static str, to: &'static str| {
        move |dir: &Path| {
            let path = dir.join(name);
            let text = fs::read_to_string(&path).unwrap();
            assert!(text.contains(from));
            fs::write(path, text.replace(from, to)).unwrap();
        }
    };
    for (name, from, to, wanted) in [
        (
            "Demo.p01",
            "Program Version=7.00",
            "Later=1",
            "unknown plan record Later= on line 2",
        ),
        (
            "Demo.p01",
            "Title=Demo plan",
            "Title=Demo\rUNET D2 Theta=0.6",
            "plan text line 1 holds a bare carriage return inside a record",
        ),
        (
            "Demo.p01",
            "Program Version=7.00",
            "Program Version=6.60",
            "missing plan record K Sum by GR=",
        ),
        (
            "Demo.prj",
            "English Units",
            "SI Units",
            "unknown project record \"SI Units\" on line 4",
        ),
        (
            "Demo.prj",
            "Plan File=p01",
            "Plan File=p01\nPlan File=p01",
            "duplicate project record Plan File=p01 on line 8",
        ),
    ] {
        for extra in [&[][..], &["--cores", "1", "--host-processors", "96"]] {
            assert_eq!(general_refusal(edit(name, from, to), extra), wanted);
        }
    }
}

#[test]
fn general_route_does_not_combine_with_the_pinned_routes() {
    let model = tempfile::tempdir().unwrap();
    let plan = project(model.path());
    let output = run(&[
        "capabilities".as_ref(),
        plan.as_os_str(),
        "--general-2d".as_ref(),
        "--primary-geometry".as_ref(),
        "--cores".as_ref(),
        "1".as_ref(),
    ]);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stderr).contains("--general-2d combines only"));
}

#[test]
fn one_core_refuses_unpinned_and_self_asserted_geometry() {
    let model = tempfile::tempdir().unwrap();
    let plan = project(model.path());
    fs::write(model.path().join("Demo.g01.hdf"), b"not HDF").unwrap();
    let before = snapshot(model.path());
    let work = tempfile::tempdir().unwrap();
    let out = work.path().join("bundle");
    let ledger = work.path().join("ledger.json");
    fs::write(&ledger, r#"{"schema_version":1,"rows":[]}"#).unwrap();
    let args = [
        "build".as_ref(),
        plan.as_os_str(),
        "--out".as_ref(),
        out.as_os_str(),
        "--cores".as_ref(),
        "1".as_ref(),
    ];
    let missing_pin = run(&args);
    assert_eq!(missing_pin.status.code(), Some(3), "{missing_pin:?}");
    assert!(
        String::from_utf8_lossy(&missing_pin.stderr).contains("requires --frozen-geometry-ledger")
    );
    let fake_ledger = run(&[
        args.as_slice(),
        &["--frozen-geometry-ledger".as_ref(), ledger.as_os_str()],
    ]
    .concat());
    assert_eq!(fake_ledger.status.code(), Some(3), "{fake_ledger:?}");
    let r = report(&fake_ledger);
    assert_eq!(r["geometry_route"]["route"], "frozen_geometry");
    assert_eq!(r["verdict"], "refused");
    assert_eq!(r["output_written"], false);
    assert!(String::from_utf8_lossy(&fake_ledger.stderr).contains("unrecognized ledger SHA-256"));
    assert!(!out.exists());
    assert_eq!(snapshot(model.path()), before);
}

/// Run a build with `--report` and expect a usage error that leaves both folders as they were.
fn report_refusal(general: bool, report: impl Fn(&Path, &Path) -> PathBuf, wanted: &str) {
    let model = tempfile::tempdir().unwrap();
    let plan = project(model.path());
    fs::write(model.path().join("Demo.g01.hdf"), b"not HDF").unwrap();
    let work = tempfile::tempdir().unwrap();
    fs::write(work.path().join("notes.txt"), b"keep").unwrap();
    let before = [snapshot(model.path()), snapshot(work.path())];
    let out = work.path().join("bundle");
    let file = report(model.path(), work.path());
    let mut args = vec![
        "build".as_ref(),
        plan.as_os_str(),
        "--out".as_ref(),
        out.as_os_str(),
        "--report".as_ref(),
        file.as_os_str(),
    ];
    if general {
        args.push("--general-2d".as_ref());
    }
    let output = run(&args);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(stderr.contains(wanted), "{stderr:?} lacks {wanted:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!([snapshot(model.path()), snapshot(work.path())], before);
    assert_eq!(fs::read_dir(work.path()).unwrap().count(), 1);
}

#[test]
fn a_report_cannot_replace_an_input_or_a_bundle_file() {
    for general in [true, false] {
        for name in ["Demo.b01", "build-receipt.json", "new.json"] {
            report_refusal(
                general,
                |_, work| work.join("bundle").join(name),
                "collides with the output bundle",
            );
        }
        report_refusal(
            general,
            |_, work| work.join("bundle"),
            "collides with the output bundle",
        );
        report_refusal(
            general,
            |_, work| work.join("absent").join("r.json"),
            "does not exist",
        );
        // An input, a name an input could have, and an unrelated file.
        for name in ["Demo.u01", "Demo.u01.hdf"] {
            report_refusal(
                general,
                |model, _| model.join(name),
                "name of a project file",
            );
        }
        report_refusal(
            general,
            |_, work| work.join("notes.txt"),
            "is not an earlier report",
        );
    }
}

#[test]
fn a_report_replaces_an_earlier_report() {
    let model = tempfile::tempdir().unwrap();
    let plan = project(model.path());
    let file = model.path().join("caps.json");
    for _ in 0..2 {
        let output = run(&[
            "capabilities".as_ref(),
            plan.as_os_str(),
            "--report".as_ref(),
            file.as_os_str(),
        ]);
        assert_eq!(output.status.code(), Some(3), "{output:?}");
        let saved: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert_eq!(saved, report(&output));
    }
}
