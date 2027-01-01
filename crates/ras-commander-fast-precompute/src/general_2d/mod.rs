//! General 2D route: any model inside a checked feature set, without a pinned plan identity.
//!
//! The pinned routes accept exact input revisions. This route accepts any project whose text
//! records and compiled geometry are all on a known list with a supported value, and refuses
//! the rest by name before anything is published. See docs/usage.md for the scope.
//!
//! Every output is written from one typed reading of the inputs, so the plan HDF, both sidecars
//! and the staged plan cannot disagree.

mod boundaries;
mod compiled;
mod decks;
mod emit;
mod flow;
mod geometry_text;
mod mesh;
pub(crate) mod plan;
pub(crate) mod text;

#[cfg(test)]
pub(crate) mod tests;

use crate::{Encoder, R, host_cores, legacy66, run_writer, source, stage_publication};
use serde_json::{Value, json};
use std::{collections::BTreeSet, fmt, fs, io, path::Path};
use text::{Cards, Document, decimal, records};

/// `Program Version=` values whose record layout is known.
const TEXT_VERSIONS: &[&str] = &["6.31", "6.60"];
pub(crate) const FEATURE: &str = "general_2d.feature";

/// The general route found an input outside its feature set. Nothing was published.
#[derive(Debug)]
pub struct Refusal {
    /// Stable feature key for reports.
    pub key: &'static str,
    /// One line that names the record, dataset or feature.
    pub detail: String,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.detail)
    }
}

impl std::error::Error for Refusal {}

pub(crate) fn refuse_as<T>(key: &'static str, detail: impl Into<String>) -> R<T> {
    let detail = detail.into();
    Err(Box::new(Refusal { key, detail }))
}

fn refuse<T>(detail: impl Into<String>) -> R<T> {
    refuse_as(FEATURE, detail)
}

/// The HEC-RAS release that compiled the geometry. The bundle is written for the same release.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Release {
    V702,
    V66,
}

impl Release {
    const fn banner(self) -> &'static str {
        match self {
            Self::V702 => "HEC-RAS 7.0.2 October 2026",
            Self::V66 => "HEC-RAS 6.6 September 2024",
        }
    }

    const fn geometry_version(self) -> &'static str {
        match self {
            Self::V702 => "1.0.22 (07Apr2026)",
            Self::V66 => "1.0.20 (20Sep2024)",
        }
    }

    const fn profile(self) -> &'static str {
        match self {
            Self::V702 => "general-2d-7.0.2",
            Self::V66 => "general-2d-6.6",
        }
    }
}

/// Choices the caller makes for the target host.
#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    /// Set every core card to this count. Default: the plan's own cards.
    pub cores: Option<u32>,
    /// Processors of the host that runs the solver. Default: the environment, else this host.
    pub host_processors: Option<u32>,
}

pub(crate) struct Project {
    pub(crate) title: String,
    losses: (String, String),
    /// File references outside the description: key and value.
    files: BTreeSet<(String, String)>,
}

impl Project {
    /// The selected plan and the files it names must be members of the project.
    pub(crate) fn declares(&self, selected: &str, geometry: &str, flow: &str) -> R<()> {
        for (key, file) in [
            ("Plan File", selected),
            ("Geom File", geometry),
            ("Unsteady File", flow),
        ] {
            if !self.files.contains(&(key.to_owned(), file.to_owned())) {
                return refuse(format!("the project has no record {key}={file}"));
            }
        }
        Ok(())
    }
}

/// Project records. A file reference may repeat with another file; each other record may appear
/// once.
/// Read the project file. `selections` names more records of a caller that only choose exports.
pub(crate) fn project(doc: &Document, selections: &[&str]) -> R<Project> {
    const REFERENCES: &[&str] = &[
        "Geom File",
        "Plan File",
        "Unsteady File",
        "Flow File",
        "QuasiSteady File",
        "Sediment File",
        "Water Quality File",
        "Hydraulic Design File",
    ];
    const SINGLE: &[&str] = &[
        "Proj Title",
        "Current Plan",
        "Default Exp/Contr",
        "Y Axis Title",
        "X Axis Title(PF)",
        "X Axis Title(XS)",
        "DSS Start Date",
        "DSS Start Time",
        "DSS End Date",
        "DSS End Time",
        "DSS Export Filename",
        "DSS Export Rating Curves",
        "DSS Export Rating Curve Sorted",
        "DSS Export Volume Flow Curves",
        "DXF Filename",
        "DXF OffsetX",
        "DXF OffsetY",
        "DXF ScaleX",
        "DXF ScaleY",
        "GIS Export Profiles",
    ];
    let mut cards = Cards::default();
    let mut files = BTreeSet::new();
    let mut english = false;
    for row in records(doc, "BEGIN DESCRIPTION:", "END DESCRIPTION:")? {
        match row.card() {
            // HEC-RAS writes the input and the output DSS name under one key.
            Some(("DSS File", _)) => {}
            Some((key, _)) if selections.contains(&key) => {}
            Some((key, value)) if REFERENCES.contains(&key) => {
                let value = value.trim();
                if !files.insert((key.to_owned(), value.to_owned())) {
                    return refuse(format!(
                        "duplicate project record {key}={value} on line {}",
                        row.line + 1
                    ));
                }
            }
            Some((key, value)) if SINGLE.contains(&key) => {
                cards.insert("project", key, value, row.line)?;
            }
            None if row.text.trim().is_empty() => {}
            None if row.text.trim() == "English Units" && !english => english = true,
            _ => {
                return refuse(format!(
                    "unknown project record {:?} on line {}",
                    row.text.trim(),
                    row.line + 1
                ));
            }
        }
    }
    if !english {
        return refuse("the project is not in US Customary units");
    }
    let losses = cards.need("project", "Default Exp/Contr")?;
    let split = losses
        .split_once(',')
        .map(|(a, b)| (a.trim(), b.trim()))
        .filter(|(a, b)| {
            [a, b]
                .iter()
                .all(|text| decimal(text).is_some_and(|n| (0.0..=1.0).contains(&n)))
        });
    let Some((expansion, contraction)) = split else {
        return refuse(format!(
            "project record Default Exp/Contr={losses} is not two coefficients from 0 to 1"
        ));
    };
    Ok(Project {
        title: plan::title("project title", cards.need("project", "Proj Title")?, 80)?,
        losses: (expansion.to_owned(), contraction.to_owned()),
        files,
    })
}

/// The DSS file the boundary sidecar names. Only the last `.prj` is the extension.
pub(crate) fn dss_name(release: Release, stem: &str, runtime: &str) -> String {
    match release {
        Release::V702 => format!("{stem}.dss"),
        Release::V66 => format!("{}.dss", runtime.strip_suffix(".prj").unwrap_or(runtime)),
    }
}

/// The project path the plan HDF records.
///
/// 7.0.2 names its DSS file relative to the project, so any absolute path serves, POSIX
/// included. The 6.6 sidecar holds an absolute Windows path, which a build on another system
/// takes from the same environment variable as the pinned 6.6 routes.
pub(crate) fn runtime_project(release: Release, project: &Path) -> R<String> {
    let absolute = |path: &Path| -> R<String> {
        match std::path::absolute(path)?.to_str() {
            Some(text) => Ok(match text.strip_prefix(r"\\?\UNC\") {
                Some(rest) => format!(r"\\{rest}"),
                None => text.strip_prefix(r"\\?\").unwrap_or(text).to_owned(),
            }),
            None => refuse("the project path is not Unicode"),
        }
    };
    let path = match release {
        Release::V702 => absolute(project)?,
        Release::V66 => {
            let path = match std::env::var_os(legacy66::RUNTIME_PROJECT) {
                Some(path) => match path.into_string() {
                    Ok(path) => path,
                    Err(_) => return refuse("the 6.6 runtime project path is not Unicode"),
                },
                None => absolute(project)?,
            };
            let name = project
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default();
            legacy66::checked_project_path(&path, name)?
        }
    };
    if path.bytes().all(|b| (b' '..=b'~').contains(&b)) {
        Ok(path)
    } else {
        refuse(format!(
            "the project path {path:?} is not printable ASCII, which the plan HDF requires"
        ))
    }
}

pub(crate) fn read(role: &'static str, path: &Path) -> R<Document> {
    Document::decode(role, fs::read(path)?)
}

pub(crate) fn file_name(path: &Path) -> R<String> {
    match path.file_name().and_then(|name| name.to_str()) {
        Some(name) => Ok(name.to_owned()),
        None => refuse(format!("{} has no Unicode file name", path.display())),
    }
}

/// Check the flow text and the compiled geometry against the authored plan and geometry.
fn admit(
    compiled: &compiled::Compiled,
    plan: &plan::Plan,
    geometry: &geometry_text::Geometry,
    flow: &Document,
) -> R<(flow::Flow, Vec<Option<boundaries::Faces>>)> {
    let flow = flow::parse(flow, plan, compiled.release)?;
    compiled.inventory(geometry)?;
    let mesh = mesh::verify(compiled, geometry)?;
    let faces = boundaries::verify(compiled, geometry, &mesh, &flow)?;
    Ok((flow, faces))
}

/// What the solver will read must be what the staged plan text says.
fn read_back(hdf: &Path, release: Release, cores: plan::Cores) -> R<()> {
    let file = hdf5_reader::Hdf5File::open(hdf)?;
    let root = file.root_group()?;
    let banner = root.attribute("File Version")?.read_string()?;
    let parameters = file.group("/Plan Data/Plan Parameters")?;
    let count = |name: &str| -> R<Vec<u8>> { Ok(parameters.attribute(name)?.raw_data.clone()) };
    let same = banner.trim_end_matches([' ', '\0']) == release.banner()
        && count("1D Cores")? == cores.one_d.to_le_bytes()
        && count("2D Cores (per mesh)")? == cores.mesh.to_le_bytes();
    if same {
        Ok(())
    } else {
        refuse("the written plan HDF does not hold the resolved release and core counts")
    }
}

/// Compile a plan bundle for any project inside the general 2D feature set.
///
/// `destination` is created only when the bundle is complete. An input outside the feature set
/// returns a [`Refusal`]; a missing file returns the I/O error.
pub fn build_general_2d(
    project: &Path,
    plan: &str,
    writer: &Path,
    destination: &Path,
    options: &Options,
) -> R<()> {
    compile(project, plan, writer, destination, options).map_err(|error| {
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
                key: FEATURE,
                detail: error.to_string(),
            }),
        }
    })
}

/// File references come from the records, never from the prose of a description.
fn resolve(project: &Path, selected: &str) -> R<source::ProjectSources> {
    source::resolve_records(project, selected, &|role, text| {
        let doc = Document::decode(role, text.into_bytes())?;
        let rows = records(&doc, "BEGIN DESCRIPTION:", "END DESCRIPTION:")?;
        Ok(rows.iter().flat_map(|row| [row.text, "\n"]).collect())
    })
}

fn compile(
    project_path: &Path,
    selected: &str,
    writer: &Path,
    destination: &Path,
    options: &Options,
) -> R<()> {
    let sources = resolve(project_path, selected)?;
    let inputs = sources.manifest()?;
    if sources.sediment_active || sources.sediment.is_some() {
        return refuse("sediment transport (Sediment File=) is not supported");
    }
    if sources.gridded_dss.is_some() {
        return refuse("gridded precipitation is not supported");
    }
    let names = [&sources.plan, &sources.geometry, &sources.unsteady]
        .map(|path| file_name(path))
        .into_iter()
        .collect::<R<Vec<_>>>()?;
    let Some(stem) = sources.project.file_stem().and_then(|name| name.to_str()) else {
        return refuse("the project has no Unicode file name");
    };
    let stem = plan::title("project file name", stem, 128)?;

    // Everything authored is read once, here.
    let project = project(&read("project", &sources.project)?, &[])?;
    let plan = plan::parse(&read("plan", &sources.plan)?)?;
    project.declares(
        &format!("p{}", sources.plan_number),
        &plan.geometry,
        &plan.flow,
    )?;
    let geometry = geometry_text::parse(&read("geometry", &sources.geometry)?)?;
    if !names[1].ends_with(&format!(".{}", plan.geometry))
        || !names[2].ends_with(&format!(".{}", plan.flow))
    {
        return refuse("the plan references differ between readers");
    }
    if plan.area != geometry.area.name {
        return refuse(format!(
            "plan record UNET D2 Name={} is not the 2D flow area {} of the geometry",
            plan.area, geometry.area.name
        ));
    }

    let (_lock, stage) = stage_publication(destination)?;
    let dir = stage.path().join("schema");
    run_writer(writer, &[Path::new("export"), &sources.geometry_hdf, &dir])?;
    let mut schema: Value = serde_json::from_slice(&fs::read(dir.join("schema.json"))?)?;
    let compiled =
        compiled::Compiled::read(&schema, &dir, &sources.geometry_hdf, &geometry.area.name)?;
    let release = compiled.release;
    let (flow, faces) = admit(
        &compiled,
        &plan,
        &geometry,
        &read("flow", &sources.unsteady)?,
    )?;
    compiled.synthetic_reach()?;

    let host = match host_cores::target_host(options.host_processors) {
        Ok(host) => host,
        Err(error) => return refuse_as("host.processors", error.to_string()),
    };
    let cores = plan.cores(release, options.cores, host.count)?;
    let runtime = runtime_project(release, &sources.project)?;
    let dss = dss_name(release, &stem, &runtime);
    let staged = plan::staged(&plan, &fs::read(&sources.plan)?, cores.rewrite)?;
    let boundary = decks::boundary(release, &plan, &project.title, &dss, flow.hydrographs());
    let execution = decks::execution(
        release,
        &plan,
        geometry.area.perimeter.len(),
        (&project.losses.0, &project.losses.1),
    )?;
    let labels = emit::Labels {
        project_title: project.title,
        project_path: runtime.clone(),
        plan_file: names[0].clone(),
        geometry_file: names[1].clone(),
        geometry_title: geometry.title.clone(),
        flow_file: names[2].clone(),
    };
    let mut encoder = Encoder { dir: &dir, next: 0 };
    emit::append(
        &mut encoder,
        &mut schema,
        release,
        &plan,
        cores,
        &flow,
        &faces,
        &labels,
    )?;
    let plan_schema = dir.join("plan.json");
    fs::write(&plan_schema, serde_json::to_vec(&schema)?)?;

    let bundle = stage.path().join("bundle");
    fs::create_dir(&bundle)?;
    let [hdf_name, b_name, x_name] = sources.solver_names()?;
    let hdf = bundle.join(&hdf_name);
    run_writer(writer, &[&plan_schema, &hdf])?;
    read_back(&hdf, release, cores)?;
    fs::write(bundle.join(&b_name), boundary)?;
    fs::write(bundle.join(&x_name), execution)?;
    fs::write(bundle.join(&names[0]), staged)?;
    let outputs = [hdf_name, b_name, x_name, names[0].clone().into()]
        .iter()
        .map(|name| {
            let mut record = source::assessment(&bundle.join(name))?;
            record["path"] = json!(Path::new(name));
            Ok(record)
        })
        .collect::<R<Vec<_>>>()?;
    if sources.manifest()? != inputs {
        return refuse("the inputs changed during the build");
    }
    let mut receipt = json!({
        "schema_version": 1,
        "profile": release.profile(),
        "scope": "feature-checked single-area 2D diffusion-wave plan and sidecars",
        "hec_ras_version": release.banner(),
        "input_manifest": inputs,
        "outputs": outputs,
        "runtime_project": runtime,
        "geometry_source": if compiled.produced { "fast-preprocess" } else { "native" },
        "text_versions": {
            "plan": plan.version, "geometry": geometry.version, "flow": flow.version
        },
        "cores": {
            "1d": cores.one_d,
            "2d_per_mesh": cores.mesh,
            "target_processors": host.count,
            "source": host.source.as_str(),
            // Whether a native capture covers automatic counts on a host like this one.
            "native_evidence": host.observed,
        },
    });
    if let Some(count) = cores.rewrite {
        receipt["core_override"] = json!(count);
    }
    fs::write(
        bundle.join("build-receipt.json"),
        serde_json::to_vec_pretty(&receipt)?,
    )?;
    fs::rename(bundle, destination)?;
    Ok(())
}
