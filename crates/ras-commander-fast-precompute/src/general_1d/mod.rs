//! General 1D route: HEC-RAS 6.6 finite-difference plans inside a checked feature set, without
//! a pinned plan identity.
//!
//! The compiled geometry supplies the numbers of the execution sidecar, because native writes
//! the same binary32 values to both. The geometry text supplies what native does not compile
//! and proves that both describe the same model. A record, table or value this route does not
//! know is refused by name before anything is published. See docs/usage.md for the scope.

mod authored;
mod boundary;
mod compiled;
mod deck;
mod emit;
mod execution;
mod flow;
mod outline;
mod plan;
mod structures;
mod table;

#[cfg(test)]
mod tests;

use crate::{
    Encoder, R,
    general_2d::{
        self, FEATURE, Refusal, Release, refuse_as,
        text::{Document, records},
    },
    host_cores, run_writer, source, stage_publication,
};
use serde_json::{Value, json};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

const PLAN: &str = "general_1d.plan";
/// The plan text and the plan HDF of an earlier run disagree on the short identifier.
const SHORT_ID: &str = "general_1d.short_id";
const FLOW: &str = "general_1d.flow";
const GEOMETRY: &str = "general_1d.geometry";
const COMPILED: &str = "general_1d.compiled_geometry";
const CROSS_SECTION: &str = "general_1d.cross_section";
const BRIDGE: &str = "general_1d.bridge";
const CULVERT: &str = "general_1d.culvert";
const GATE: &str = "general_1d.gate";
const INLINE: &str = "general_1d.inline_structure";
const LATERAL: &str = "general_1d.lateral_structure";
const STORAGE: &str = "general_1d.storage_area";
const JUNCTION: &str = "general_1d.junction";
const BREACH: &str = "general_1d.breach";
/// Inputs that belong to no other key, such as the project file.
const INPUT: &str = "general_1d.input";

/// Project records that choose what the interface exports. They do not reach a bundle.
const EXPORTS: &[&str] = &[
    "DSS Caption Additional Text",
    "GIS Export SA",
    "GIS Export Reach",
];

/// Choices the caller makes.
#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    /// Set the 1D core card to this count. Default: the plan's own card.
    pub cores: Option<u32>,
    /// Processors of the host that runs the solver. Default: the environment, else this host.
    pub host_processors: Option<u32>,
    /// Write the short identifier of the plan HDF next to the plan (`.pNN.hdf`), not the one
    /// of the plan text. Without this a difference between the two is refused.
    pub short_id_from_hdf: bool,
}

/// Give a refusal of a reader shared with the 2D route the key of this route.
fn rekey<T>(key: &'static str, result: R<T>) -> R<T> {
    result.map_err(|error| match error.downcast::<Refusal>() {
        Ok(refusal) if refusal.key == FEATURE => Box::new(Refusal {
            key,
            detail: refusal.detail,
        }),
        Ok(refusal) => refusal,
        Err(error) => error,
    })
}

/// Text as a binary32 number. A value that type cannot hold is none.
fn number(text: &str) -> Option<f32> {
    let exact = general_2d::text::number(text)?;
    let value = exact as f32;
    (value.is_finite() && (value != 0.0 || exact == 0.0)).then_some(value)
}

/// The path, size and hash of a file, or nothing when there is no such file.
fn state(path: &Path) -> R<Option<Value>> {
    Ok(if path.try_exists()? {
        Some(source::assessment(path)?)
    } else {
        None
    })
}

/// File references come from the records, never from the prose of a description.
fn resolve(project: &Path, selected: &str) -> R<source::ProjectSources> {
    source::resolve_records(project, selected, &|role, text| {
        let doc = Document::decode(role, text.into_bytes())?;
        let rows = if role == "flow" {
            flow::rows(&doc)?
        } else {
            records(&doc, "BEGIN DESCRIPTION:", "END DESCRIPTION:")?
        };
        Ok(rows.iter().flat_map(|row| [row.text, "\n"]).collect())
    })
}

/// The path of `name` in the folder of the project file.
fn sibling(project: &str, name: &str) -> String {
    let folder = project.rfind(['/', '\\']).map_or("", |at| &project[..=at]);
    format!("{folder}{name}")
}

/// Compile a plan bundle for any project inside the general 1D feature set.
///
/// `destination` is created only when the bundle is complete. An input outside the feature set
/// returns a [`Refusal`]; a missing file returns the I/O error.
pub fn build_general_1d(
    project: &Path,
    plan: &str,
    writer: &Path,
    destination: &Path,
    options: &Options,
) -> R<()> {
    build_with(
        project,
        plan,
        &|args| run_writer(writer, args),
        &|project| general_2d::runtime_project(Release::V66, project),
        destination,
        options,
    )
}

fn build_with(
    project: &Path,
    plan: &str,
    writer: &dyn Fn(&[&Path]) -> R<()>,
    runtime: &dyn Fn(&Path) -> R<String>,
    destination: &Path,
    options: &Options,
) -> R<()> {
    let built = compile(project, plan, writer, runtime, destination, options);
    rekey(INPUT, built).map_err(|error| {
        if error.is::<Refusal>() {
            return error;
        }
        // Another process holds the publication lock. That says nothing about the inputs.
        let error = match error.downcast::<fs::TryLockError>() {
            Ok(busy) => return Box::new(io::Error::from(*busy)),
            Err(error) => error,
        };
        // Shared readers report malformed content with their own error types.
        match error.downcast_ref::<io::Error>().map(io::Error::kind) {
            Some(kind) if kind != io::ErrorKind::InvalidData => error,
            _ => Box::new(Refusal {
                key: INPUT,
                detail: error.to_string(),
            }),
        }
    })
}

/// Everything the outputs are written from.
struct Model {
    plan: plan::Plan,
    geometry: compiled::Compiled,
    authored: authored::Authored,
    flow: flow::Flow<flow::Ordinates>,
    /// The path, size and hash of each DSS file before it was read.
    dss: Vec<Value>,
}

fn admit(sources: &source::ProjectSources, plan: plan::Plan) -> R<Model> {
    let text = rekey(GEOMETRY, general_2d::read("geometry", &sources.geometry))?;
    let authored = authored::parse(&text)?;
    let mut geometry = compiled::Compiled::read(&sources.geometry_hdf)?;
    authored.matches(&mut geometry)?;
    let text = rekey(FLOW, general_2d::read("flow", &sources.unsteady))?;
    let root = sources.unsteady.parent().unwrap_or(Path::new("."));
    let (flow, dss) = flow::parse(&text)?.load(root, &plan)?;
    Ok(Model {
        plan,
        geometry,
        authored,
        flow,
        dss,
    })
}

/// The 1D core count for the plan HDF, and the count to write into the plan copy.
fn cores(authored: i32, requested: Option<u32>, host: u32) -> R<(i32, Option<i32>)> {
    let limit = i32::try_from(host).unwrap_or(i32::MAX);
    let wanted = match requested {
        Some(0) => {
            return refuse_as(
                "host.processors",
                "a requested core count must be positive; leave it out for automatic cards",
            );
        }
        Some(count) => i32::try_from(count).unwrap_or(i32::MAX),
        None => authored,
    };
    if wanted > limit {
        return refuse_as(
            "host.processors",
            format!(
                "{wanted} 1D cores are above the {host} processors of the target host; pass \
                 --cores or --host-processors"
            ),
        );
    }
    Ok((wanted, requested.map(|_| wanted)))
}

/// Where an earlier run leaves its plan HDF.
fn plan_hdf(plan: &Path) -> PathBuf {
    let mut name = plan.as_os_str().to_owned();
    name.push(".hdf");
    PathBuf::from(name)
}

/// Refuse a plan HDF that is there but cannot be checked.
fn unreadable<T>(hdf: &Path, error: &dyn std::error::Error) -> R<T> {
    let name = general_2d::file_name(hdf)?;
    refuse_as(
        SHORT_ID,
        format!("{name} has no readable Plan ShortID to check the plan against: {error}"),
    )
}

/// The short identifier in the plan HDF an earlier run left next to the plan.
fn compiled_short_id(plan: &Path) -> R<Option<(PathBuf, String)>> {
    let path = plan_hdf(plan);
    if !path.try_exists()? {
        return Ok(None);
    }
    let read = || -> R<String> {
        let file = hdf5_reader::Hdf5File::open(&path)?;
        let group = file.group("/Plan Data/Plan Information")?;
        Ok(group.attribute("Plan ShortID")?.read_string()?)
    };
    match read() {
        Ok(text) => {
            let text = text.trim_matches([' ', '\0']);
            let text = general_2d::plan::title("Plan ShortID", text, 64);
            Ok(Some((path, rekey(SHORT_ID, text)?)))
        }
        Err(error) => unreadable(&path, &*error),
    }
}

/// Settle the short identifier. A solver that finds a plan HDF next to the plan compares the
/// identifiers in both sidecars with it, so a renamed plan must not pass in silence.
fn short_id(plan: &mut plan::Plan, path: &Path, from_hdf: bool) -> R<Option<Value>> {
    let Some((hdf, compiled)) = compiled_short_id(path)? else {
        if from_hdf {
            return refuse_as(
                SHORT_ID,
                "--short-id-from-hdf needs the plan HDF next to the plan",
            );
        }
        return Ok(None);
    };
    if compiled == plan.short_id {
        return Ok(None);
    }
    let name = general_2d::file_name(&hdf)?;
    if !from_hdf {
        return refuse_as(
            SHORT_ID,
            format!(
                "the plan text has Short Identifier={:?} but {name} has Plan ShortID {compiled:?}; \
                 pass --short-id-from-hdf to write {compiled:?}, or run the plan again in HEC-RAS",
                plan.short_id
            ),
        );
    }
    let authored = std::mem::replace(&mut plan.short_id, compiled.clone());
    Ok(Some(
        json!({"plan_text": authored, "plan_hdf": name, "used": compiled}),
    ))
}

/// What the solver will read must be what the model says.
fn read_back(hdf: &Path, cores: i32) -> R<()> {
    let file = hdf5_reader::Hdf5File::open(hdf)?;
    let banner = file
        .root_group()?
        .attribute("File Version")?
        .read_string()?;
    let parameters = file.group("/Plan Data/Plan Parameters")?;
    if banner.trim_end_matches([' ', '\0']) == compiled::BANNER
        && parameters.attribute("1D Cores")?.raw_data == cores.to_le_bytes()
    {
        Ok(())
    } else {
        refuse_as(
            INPUT,
            "the written plan HDF does not hold the release and the core count",
        )
    }
}

fn compile(
    project_path: &Path,
    selected: &str,
    writer: &dyn Fn(&[&Path]) -> R<()>,
    runtime: &dyn Fn(&Path) -> R<String>,
    destination: &Path,
    options: &Options,
) -> R<()> {
    let sources = resolve(project_path, selected)?;
    let inputs = sources.manifest()?;
    if sources.sediment_active || sources.sediment.is_some() {
        return refuse_as(
            INPUT,
            "sediment transport (Sediment File=) is not supported",
        );
    }
    if sources.gridded_dss.is_some() {
        return refuse_as(INPUT, "gridded precipitation is not supported");
    }
    let [plan_name, geometry_name, flow_name] =
        [&sources.plan, &sources.geometry, &sources.unsteady]
            .map(|path| general_2d::file_name(path));
    let (plan_name, geometry_name, flow_name) = (plan_name?, geometry_name?, flow_name?);
    let Some(stem) = sources.project.file_stem().and_then(|name| name.to_str()) else {
        return refuse_as(INPUT, "the project has no Unicode file name");
    };
    let stem = general_2d::plan::title("project file name", stem, 128)?;
    let project = general_2d::project(&general_2d::read("project", &sources.project)?, EXPORTS)?;

    let mut plan = plan::parse(&general_2d::read("plan", &sources.plan)?)?;
    let earlier = plan_hdf(&sources.plan);
    let earlier_state = match state(&earlier) {
        Ok(state) => state,
        Err(error) => return unreadable(&earlier, &*error),
    };
    let renamed = short_id(&mut plan, &sources.plan, options.short_id_from_hdf)?;
    let model = admit(&sources, plan)?;
    let plan = &model.plan;
    project.declares(
        &format!("p{}", sources.plan_number),
        &plan.geometry,
        &plan.flow,
    )?;
    if !geometry_name.ends_with(&format!(".{}", plan.geometry))
        || !flow_name.ends_with(&format!(".{}", plan.flow))
    {
        return refuse_as(PLAN, "the plan references differ between readers");
    }
    let host = match host_cores::target_host(options.host_processors) {
        Ok(host) => host,
        Err(error) => return refuse_as("host.processors", error.to_string()),
    };
    let (cores, rewrite) = cores(plan.cores, options.cores, host.count)?;
    let runtime = runtime(&sources.project)?;
    let dss = match plan.dss.as_str() {
        "dss" => general_2d::dss_name(Release::V66, &stem, &runtime),
        name => sibling(&runtime, name),
    };
    let staged = plan::staged(
        plan,
        &fs::read(&sources.plan)?,
        rewrite,
        renamed.as_ref().map(|_| plan.short_id.as_str()),
    )?;
    let boundary = boundary::write(&model.geometry, plan, &model.flow, &project.title, &dss)?;
    let execution = execution::write(&model.geometry, &model.authored, plan)?;

    let (_lock, stage) = stage_publication(destination)?;
    let dir = stage.path().join("schema");
    writer(&[Path::new("export"), &sources.geometry_hdf, &dir])?;
    let mut schema: Value = serde_json::from_slice(&fs::read(dir.join("schema.json"))?)?;
    let labels = emit::Labels {
        project_title: project.title,
        project_path: runtime.clone(),
        plan_file: format!("{stem}.p{}", sources.plan_number),
        // Native composes these from the project name, not from the names on disk.
        geometry_file: format!("{stem}.{}", plan.geometry),
        geometry_title: model.geometry.title.clone(),
        flow_file: format!("{stem}.{}", plan.flow),
    };
    let mut encoder = Encoder { dir: &dir, next: 0 };
    emit::append(
        &mut encoder,
        &mut schema,
        &model.geometry,
        plan,
        cores,
        &model.flow,
        &labels,
    )?;
    let plan_schema = dir.join("plan.json");
    fs::write(&plan_schema, serde_json::to_vec(&schema)?)?;

    let bundle = stage.path().join("bundle");
    fs::create_dir(&bundle)?;
    let [hdf_name, b_name, x_name] = sources.solver_names()?;
    let hdf = bundle.join(&hdf_name);
    writer(&[&plan_schema, &hdf])?;
    read_back(&hdf, cores)?;
    fs::write(bundle.join(&b_name), boundary)?;
    fs::write(bundle.join(&x_name), execution)?;
    fs::write(bundle.join(&plan_name), staged)?;
    let outputs = [hdf_name, b_name, x_name, plan_name.into()]
        .iter()
        .map(|name| {
            let mut record = source::assessment(&bundle.join(name))?;
            record["path"] = json!(Path::new(name));
            Ok(record)
        })
        .collect::<R<Vec<_>>>()?;
    // The manifest leaves out the DSS files and the earlier plan HDF.
    let mut changed = sources.manifest()? != inputs || state(&earlier)? != earlier_state;
    for before in &model.dss {
        let path = before["path"].as_str().ok_or("DSS path")?;
        changed |= state(Path::new(path))?.as_ref() != Some(before);
    }
    if changed {
        return refuse_as(INPUT, "the inputs changed during the build");
    }
    let mut receipt = json!({
        "schema_version": 1,
        "profile": "general-1d-6.6",
        "scope": "feature-checked 1D finite-difference unsteady plan and sidecars",
        "hec_ras_version": compiled::BANNER,
        "input_manifest": inputs,
        "boundary_dss": model.dss,
        "outputs": outputs,
        "runtime_project": runtime,
        "text_versions": {
            "plan": plan.version,
            "geometry": model.authored.version,
            "flow": model.flow.version,
        },
        "cores": {
            "1d": cores,
            "target_processors": host.count,
            "source": host.source.as_str(),
        },
    });
    if let Some(names) = renamed {
        receipt["short_id_override"] = names;
    }
    if let Some(count) = rewrite {
        receipt["core_override"] = json!(count);
    }
    fs::write(
        bundle.join("build-receipt.json"),
        serde_json::to_vec_pretty(&receipt)?,
    )?;
    fs::rename(bundle, destination)?;
    Ok(())
}
