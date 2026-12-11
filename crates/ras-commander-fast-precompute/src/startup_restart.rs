//! The pre-compute records and opaque input file for qualified 1D restart startup.

use crate::{
    Encoder, R, group, invalid, invoke_writer,
    source::{assessment, local_reference, read_ras_text},
    stage_publication,
};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};

const INITIAL_CONDITIONS: &str = "/Event Conditions/Unsteady/Initial Conditions";
const BOUNDARY_LABEL: &str = "Initial Conditions (use restart file?)";

pub(crate) struct RestartInput {
    filename: String,
    source: PathBuf,
    identity: Value,
}

impl RestartInput {
    pub(crate) fn resolve(flow: &Path, expected_sha256: &str) -> R<Self> {
        if expected_sha256.len() != 64
            || !expected_sha256
                .bytes()
                .all(|value| value.is_ascii_hexdigit())
        {
            return Err(invalid("expected the qualified restart file's SHA-256").into());
        }
        let text = read_ras_text(flow)?;
        let filename = active_filename(&text)?;
        let directory = flow
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let source = local_reference(directory, filename)?;
        let identity = assessment(&source)?;
        if identity["bytes"].as_u64().unwrap_or(0) == 0
            || !identity["sha256"]
                .as_str()
                .unwrap_or_default()
                .eq_ignore_ascii_case(expected_sha256)
        {
            return Err(invalid("restart file does not match its qualified SHA-256").into());
        }
        Ok(Self {
            filename: filename.to_owned(),
            source,
            identity,
        })
    }

    /// The verified restart file's size, SHA-256 and source path.
    pub(crate) fn identity(&self) -> Value {
        let mut identity = self.identity.clone();
        identity["path"] = json!(self.source);
        identity
    }

    pub(crate) fn hdf_group(&self, enc: &mut Encoder<'_>) -> R<Value> {
        Ok(group(
            INITIAL_CONDITIONS,
            vec![
                enc.string("Startup Mode", &["Restart File"], false)?,
                enc.string("Restart Filename", &[&self.filename], false)?,
            ],
        ))
    }

    pub(crate) fn boundary_records(&self) -> String {
        format!(
            "{BOUNDARY_LABEL}\r\n       T\r\nRestart File\r\n{}\r\n",
            self.filename
        )
    }

    pub(crate) fn stage_dependency(&self, directory: &Path) -> R<Value> {
        let target = directory.join(&self.filename);
        fs::copy(&self.source, &target)?;
        let mut copied = assessment(&target)?;
        if copied["bytes"] != self.identity["bytes"]
            || copied["sha256"] != self.identity["sha256"]
            || assessment(&self.source)? != self.identity
        {
            return Err(invalid("restart file changed during bundle staging").into());
        }
        copied["path"] = json!(self.filename);
        Ok(copied)
    }
}

fn active_filename(flow: &str) -> R<&str> {
    let field = |name| -> R<&str> {
        let mut matches = flow.lines().filter_map(|line| {
            let (key, value) = line.split_once('=')?;
            (key.trim() == name).then_some(value.trim())
        });
        let found = matches
            .next()
            .ok_or_else(|| invalid(&format!("missing {name}")))?;
        if matches.next().is_some() {
            return Err(invalid(&format!("multiple {name} records")).into());
        }
        Ok(found)
    };
    if !matches!(
        field("Use Restart")?.to_ascii_lowercase().as_str(),
        "-1" | "1" | "true"
    ) {
        return Err(invalid("restart components require an active restart input").into());
    }
    let filename = field("Restart Filename")?;
    if !filename.is_ascii()
        || filename.contains(['/', '\\', ':'])
        || filename.bytes().any(|value| value.is_ascii_control())
        || !filename.to_ascii_lowercase().ends_with(".rst")
        || filename.len() <= 4
    {
        return Err(invalid("expected an ASCII project-local restart filename").into());
    }
    Ok(filename)
}

pub(crate) fn build_components(
    flow: &Path,
    expected_sha256: &str,
    writer: &Path,
    destination: &Path,
) -> R<()> {
    let flow_identity = assessment(flow)?;
    let restart = RestartInput::resolve(flow, expected_sha256)?;
    let (_lock, stage) = stage_publication(destination)?;
    let schema_dir = stage.path().join("schema");
    let bundle = stage.path().join("components");
    fs::create_dir(&schema_dir)?;
    fs::create_dir(&bundle)?;
    let mut encoder = Encoder {
        dir: &schema_dir,
        next: 0,
    };
    let schema = json!({
        "groups": [
            group("/", vec![]),
            group("/Event Conditions", vec![]),
            group("/Event Conditions/Unsteady", vec![]),
            restart.hdf_group(&mut encoder)?,
        ],
        "datasets": [],
    });
    let spec = schema_dir.join("initial-conditions.json");
    fs::write(&spec, serde_json::to_vec(&schema)?)?;
    let hdf_name = "initial-conditions.hdf";
    let boundary_name = "restart-startup.b";
    invoke_writer(writer, &[&spec, &bundle.join(hdf_name)])?;
    fs::write(bundle.join(boundary_name), restart.boundary_records())?;
    let mut outputs = [hdf_name, boundary_name]
        .into_iter()
        .map(|name| {
            let mut item = assessment(&bundle.join(name))?;
            item["path"] = json!(name);
            Ok(item)
        })
        .collect::<R<Vec<_>>>()?;
    outputs.push(restart.stage_dependency(&bundle)?);
    if assessment(flow)? != flow_identity {
        return Err(invalid("restart selection changed during bundle staging").into());
    }
    let receipt = json!({
        "schema_version": 1,
        "profile": "restart-startup-components",
        "scope": "1D HDF initial-conditions group, boundary startup records and verified restart payload",
        "inputs": {"unsteady": flow_identity, "restart": restart.identity},
        "outputs": outputs,
    });
    fs::write(
        bundle.join("build-receipt.json"),
        serde_json::to_vec_pretty(&receipt)?,
    )?;
    fs::rename(bundle, destination)?;
    Ok(())
}
