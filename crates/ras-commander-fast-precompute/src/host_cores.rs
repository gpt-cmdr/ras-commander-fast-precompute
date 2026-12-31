//! Host-dependent core counts in the plan pre-compute HDF.
//!
//! A plan card `UNET D1 Cores=0` / `UNET D2 Cores=0` asks HEC-RAS to choose the core count, and
//! native 7.0.2 writes the resolved number into `/Plan Data/Plan Parameters` ("1D Cores",
//! "2D Cores (per mesh)", "PS Cores"). An explicit card larger than the host is clamped (Bald
//! Eagle p02/p06 ask for 12 and p05 for 10; an 8-processor host writes 8).
//!
//! Every pinned profile in this crate was qualified against natives captured on 8-processor
//! hosts, so each route writes the value native writes on such a host. This module rebases
//! those values to the host the bundle is built for, at the one point every route shares: the
//! schema handed to the HDF writer.
//!
//! Observed (native 7.0.2, Ras.exe 1681d635):
//! - the count follows the host's active processors, not the process affinity mask
//!   (an 8-processor host, Ras.exe pinned to 0xf: still 8);
//! - on a 4-processor host the automatic count is 4, and an explicit 2D card above the host
//!   is clamped to the host (4-processor host captures).
//!
//! Not observed, and therefore refused unless the count is injected: hosts with simultaneous
//! multithreading (logical and physical counts differ), hosts with more than one processor
//! group, hosts with more than 8 processors (an 8 written for the reference host is then
//! ambiguous between "automatic" and "explicit 8 or more"), and non-Windows hosts.

use crate::{R, invalid};
use serde_json::Value;
use std::{fs, path::Path, sync::OnceLock};

/// Processor count of the hosts every pinned profile was qualified on.
pub const REFERENCE_PROCESSORS: u32 = 8;
/// Environment variable that injects the host processor count.
pub const HOST_PROCESSORS_ENV: &str = "FAST_PRECOMPUTE_HOST_PROCESSORS";
const CORE_ATTRIBUTES: [&str; 3] = ["1D Cores", "2D Cores (per mesh)", "PS Cores"];

/// How the host processor count was chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// `set_host_processors` (the CLI `--host-processors` option).
    Injected,
    /// The `FAST_PRECOMPUTE_HOST_PROCESSORS` environment variable.
    Environment,
    /// Detected from this host's processor topology.
    Detected,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Injected => "injected",
            Self::Environment => "environment",
            Self::Detected => "detected",
        }
    }
}

/// The processor count the bundle's core attributes are resolved for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostProcessors {
    pub count: u32,
    pub source: Source,
}

/// Processor topology as the operating system reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Topology {
    pub active_processors: u32,
    pub physical_cores: u32,
    pub processor_groups: u32,
}

static HOST: OnceLock<HostProcessors> = OnceLock::new();

/// Fix the host processor count for this process. Fails if a different count is already in use.
pub fn set_host_processors(count: u32) -> R<HostProcessors> {
    let wanted = HostProcessors {
        count: validated(count)?,
        source: Source::Injected,
    };
    let chosen = *HOST.get_or_init(|| wanted);
    if chosen.count != count {
        return Err(invalid(&format!(
            "host processor count already resolved to {} ({})",
            chosen.count,
            chosen.source.as_str()
        ))
        .into());
    }
    Ok(chosen)
}

/// The host processor count already in use by this process, without detecting one.
pub fn resolved_host_processors() -> Option<HostProcessors> {
    HOST.get().copied()
}

/// The host processor count: injected, else from the environment, else detected.
pub fn host_processors() -> R<HostProcessors> {
    if let Some(host) = HOST.get() {
        return Ok(*host);
    }
    let resolved = resolve(std::env::var(HOST_PROCESSORS_ENV).ok().as_deref(), detect)?;
    Ok(*HOST.get_or_init(|| resolved))
}

fn validated(count: u32) -> R<u32> {
    if count == 0 {
        return Err(invalid("host processor count must be positive").into());
    }
    if count > REFERENCE_PROCESSORS {
        return Err(invalid(&format!(
            "host processor count {count} is above {REFERENCE_PROCESSORS}: native core resolution \
             there is not qualified (pass --host-processors {REFERENCE_PROCESSORS} to reproduce the \
             qualified reference host)"
        ))
        .into());
    }
    Ok(count)
}

fn resolve(env: Option<&str>, detect: impl FnOnce() -> R<Topology>) -> R<HostProcessors> {
    if let Some(text) = env {
        let count = text.trim().parse().map_err(|_| {
            invalid(&format!(
                "{HOST_PROCESSORS_ENV} must be a positive integer, got {text:?}"
            ))
        })?;
        return Ok(HostProcessors {
            count: validated(count)?,
            source: Source::Environment,
        });
    }
    let topology = detect()?;
    Ok(HostProcessors {
        count: validated(from_topology(topology)?)?,
        source: Source::Detected,
    })
}

/// The processor count native would use on a host with this topology, where it has been observed.
pub fn from_topology(topology: Topology) -> R<u32> {
    if topology.processor_groups != 1 {
        return Err(invalid(&format!(
            "{} processor groups: native core resolution is not observed on multi-group hosts; \
             pass --host-processors",
            topology.processor_groups
        ))
        .into());
    }
    if topology.active_processors != topology.physical_cores {
        return Err(invalid(&format!(
            "{} logical processors on {} physical cores: native core resolution is not observed \
             with simultaneous multithreading; pass --host-processors",
            topology.active_processors, topology.physical_cores
        ))
        .into());
    }
    Ok(topology.active_processors)
}

/// Rebase one core attribute, written for the reference host, to a host with `host` processors.
pub fn rebase(name: &str, values: &[i32], host: u32) -> R<Vec<i32>> {
    validated(host)?;
    let host = host as i32;
    let reference = REFERENCE_PROCESSORS as i32;
    values
        .iter()
        .map(|&value| {
            if !(1..=reference).contains(&value) {
                return Err(invalid(&format!(
                    "{name} value {value} is outside the qualified 1..={reference} range"
                ))
                .into());
            }
            Ok(value.min(host))
        })
        .collect()
}

/// Rebase the core attributes in a writer schema file in place for `host` processors.
/// Schemas without `/Plan Data/Plan Parameters` are left untouched.
pub(crate) fn rebase_schema_file(path: &Path, host: u32) -> R<bool> {
    if host == REFERENCE_PROCESSORS {
        return Ok(false);
    }
    let mut schema: Value = serde_json::from_slice(&fs::read(path)?)?;
    let base = path.parent().unwrap_or_else(|| Path::new("."));
    if !rebase_schema(&mut schema, base, host)? {
        return Ok(false);
    }
    fs::write(path, serde_json::to_vec_pretty(&schema)?)?;
    Ok(true)
}

fn rebase_schema(schema: &mut Value, base: &Path, host: u32) -> R<bool> {
    let Some(groups) = schema.get_mut("groups").and_then(Value::as_array_mut) else {
        return Ok(false);
    };
    let mut changed = false;
    let mut overlays = 0usize;
    for group in groups
        .iter_mut()
        .filter(|group| group["name"] == "/Plan Data/Plan Parameters")
    {
        let Some(attrs) = group.get_mut("attrs").and_then(Value::as_array_mut) else {
            return Err(invalid("plan parameters without attributes").into());
        };
        for attr in attrs.iter_mut().filter(|attr| {
            attr["name"]
                .as_str()
                .is_some_and(|name| CORE_ATTRIBUTES.contains(&name))
        }) {
            let name = attr["name"].as_str().unwrap_or_default().to_owned();
            let raw = attribute_bytes(attr, base)?;
            if raw.len() % 4 != 0 || raw.is_empty() {
                return Err(invalid(&format!("{name} is not a 32-bit integer attribute")).into());
            }
            let values: Vec<i32> = raw
                .chunks_exact(4)
                .map(|chunk| i32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
                .collect();
            let rebased = rebase(&name, &values, host)?;
            if rebased != values {
                // The writer reads attribute payloads from overlay files beside the schema.
                let file = format!("ras-host-cores-{overlays:02}.bin");
                overlays += 1;
                let raw: Vec<u8> = rebased
                    .iter()
                    .flat_map(|value| value.to_le_bytes())
                    .collect();
                fs::write(base.join(&file), raw)?;
                let object = attr
                    .as_object_mut()
                    .ok_or_else(|| invalid("malformed attribute"))?;
                object.remove("hex");
                object.insert("data".into(), Value::String(file));
                changed = true;
            }
        }
    }
    Ok(changed)
}

fn attribute_bytes(attr: &Value, base: &Path) -> R<Vec<u8>> {
    if attr["size"] != 4 || attr["dtype_hex"] != crate::I32 {
        return Err(invalid(&format!(
            "{} is not a 32-bit integer attribute",
            attr["name"]
        ))
        .into());
    }
    match (
        attr.get("hex").and_then(Value::as_str),
        attr.get("data").and_then(Value::as_str),
    ) {
        (Some(hex), None) => {
            if hex.len() % 2 != 0 {
                return Err(invalid("odd-length attribute hex").into());
            }
            (0..hex.len())
                .step_by(2)
                .map(|at| {
                    u8::from_str_radix(&hex[at..at + 2], 16)
                        .map_err(|_| invalid("invalid attribute hex").into())
                })
                .collect()
        }
        (None, Some(file)) => Ok(fs::read(base.join(file))?),
        _ => Err(invalid(&format!("{} has no single data source", attr["name"])).into()),
    }
}

/// The processor count of the host a general-route bundle is built for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TargetHost {
    pub count: u32,
    pub source: Source,
    /// Whether a native capture covers automatic counts on a host like this one.
    pub observed: bool,
}

/// Host processor counts whose automatic core cards have a native capture.
const OBSERVED_PROCESSORS: [u32; 2] = [4, REFERENCE_PROCESSORS];

/// Largest processor count the general route accepts.
const TARGET_LIMIT: u32 = 1024;

/// The target host: injected, else from the environment, else this host.
///
/// Unlike [`host_processors`] this needs no reference host, because the general route writes
/// authored counts and never rebases a pinned one. It therefore accepts any positive count and
/// Linux hosts, and reports whether native evidence covers the case.
pub fn target_host(injected: Option<u32>) -> R<TargetHost> {
    let environment = std::env::var(HOST_PROCESSORS_ENV).ok();
    target(injected, environment.as_deref(), active_processors)
}

fn target(
    injected: Option<u32>,
    environment: Option<&str>,
    detect: impl FnOnce() -> R<(u32, bool)>,
) -> R<TargetHost> {
    let (count, source, observed) = match (injected, environment) {
        (Some(count), _) => (Some(count), Source::Injected, true),
        (None, Some(text)) => (text.trim().parse().ok(), Source::Environment, true),
        (None, None) => {
            let (count, observed) = detect()?;
            (Some(count), Source::Detected, observed)
        }
    };
    match count.filter(|count| (1..=TARGET_LIMIT).contains(count)) {
        Some(count) => Ok(TargetHost {
            count,
            source,
            observed: observed && OBSERVED_PROCESSORS.contains(&count),
        }),
        None => Err(invalid(&format!(
            "host processor count must be from 1 to {TARGET_LIMIT}; pass --host-processors or set \
             {HOST_PROCESSORS_ENV}"
        ))
        .into()),
    }
}

/// Processors online on this host, whatever this process may use, and whether native captures
/// cover its topology.
fn active_processors() -> R<(u32, bool)> {
    if cfg!(windows) {
        let topology = detect()?;
        return Ok((topology.active_processors, from_topology(topology).is_ok()));
    }
    let listed = fs::read_to_string("/sys/devices/system/cpu/online")
        .ok()
        .and_then(|text| online(text.trim()));
    match listed {
        Some(count) => Ok((count, false)),
        None => Ok((
            std::thread::available_parallelism()?.get().try_into()?,
            false,
        )),
    }
}

/// Count a kernel processor list such as `0-3,8`.
fn online(text: &str) -> Option<u32> {
    text.split(',').try_fold(0u32, |total, part| {
        let (first, last) = part.split_once('-').unwrap_or((part, part));
        let (first, last): (u32, u32) = (first.parse().ok()?, last.parse().ok()?);
        total.checked_add(last.checked_sub(first)?.checked_add(1)?)
    })
}

/// Detect this host's processor topology.
pub fn detect() -> R<Topology> {
    imp::detect()
}

#[cfg(windows)]
mod imp {
    use super::Topology;
    use crate::{R, invalid};

    const ALL_PROCESSOR_GROUPS: u16 = 0xffff;
    const RELATION_PROCESSOR_CORE: i32 = 0;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetActiveProcessorCount(group: u16) -> u32;
        fn GetActiveProcessorGroupCount() -> u16;
        fn GetLogicalProcessorInformationEx(
            relationship: i32,
            buffer: *mut u8,
            returned_length: *mut u32,
        ) -> i32;
    }

    pub(super) fn detect() -> R<Topology> {
        // SAFETY: plain Win32 queries; the buffer is sized by the first call and only read
        // within the length the second call reports.
        unsafe {
            let active_processors = GetActiveProcessorCount(ALL_PROCESSOR_GROUPS);
            let processor_groups = u32::from(GetActiveProcessorGroupCount());
            let mut length = 0u32;
            GetLogicalProcessorInformationEx(
                RELATION_PROCESSOR_CORE,
                std::ptr::null_mut(),
                &mut length,
            );
            let mut buffer = vec![0u8; length as usize];
            if length == 0
                || GetLogicalProcessorInformationEx(
                    RELATION_PROCESSOR_CORE,
                    buffer.as_mut_ptr(),
                    &mut length,
                ) == 0
            {
                return Err(invalid("cannot read the processor core topology").into());
            }
            let mut physical_cores = 0u32;
            let mut offset = 0usize;
            while offset + 8 <= length as usize {
                let size = u32::from_le_bytes(buffer[offset + 4..offset + 8].try_into()?) as usize;
                if size == 0 {
                    return Err(invalid("malformed processor core topology").into());
                }
                physical_cores += 1;
                offset += size;
            }
            if active_processors == 0 || processor_groups == 0 {
                return Err(invalid("cannot read the active processor count").into());
            }
            Ok(Topology {
                active_processors,
                physical_cores,
                processor_groups,
            })
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::Topology;
    use crate::{R, invalid};

    pub(super) fn detect() -> R<Topology> {
        Err(invalid(
            "native core resolution is observed only on Windows hosts; pass --host-processors \
             (or set FAST_PRECOMPUTE_HOST_PROCESSORS)",
        )
        .into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn topology(active: u32, physical: u32, groups: u32) -> Topology {
        Topology {
            active_processors: active,
            physical_cores: physical,
            processor_groups: groups,
        }
    }

    #[test]
    fn reference_host_is_identity() -> R<()> {
        for values in [vec![8], vec![4], vec![6], vec![1], vec![8, 8, 2]] {
            assert_eq!(rebase("2D Cores (per mesh)", &values, 8)?, values);
        }
        Ok(())
    }

    #[test]
    fn smaller_host_clamps_automatic_and_explicit_counts() -> R<()> {
        assert_eq!(rebase("1D Cores", &[8], 4)?, [4]);
        assert_eq!(rebase("2D Cores (per mesh)", &[4], 4)?, [4]);
        assert_eq!(rebase("2D Cores (per mesh)", &[6], 4)?, [4]);
        assert_eq!(rebase("2D Cores (per mesh)", &[8, 2], 4)?, [4, 2]);
        assert_eq!(rebase("PS Cores", &[1], 4)?, [1]);
        Ok(())
    }

    #[test]
    fn unqualified_values_and_hosts_refuse() {
        assert!(rebase("1D Cores", &[0], 4).is_err());
        assert!(rebase("1D Cores", &[9], 4).is_err());
        assert!(rebase("1D Cores", &[8], 0).is_err());
        assert!(rebase("1D Cores", &[8], 16).is_err());
    }

    #[test]
    fn detection_refuses_unobserved_topologies() -> R<()> {
        assert_eq!(from_topology(topology(8, 8, 1))?, 8);
        assert_eq!(from_topology(topology(4, 4, 1))?, 4);
        assert!(from_topology(topology(16, 8, 1)).is_err());
        assert!(from_topology(topology(8, 8, 2)).is_err());
        assert!(resolve(None, || Ok(topology(16, 16, 1))).is_err());
        Ok(())
    }

    #[test]
    fn environment_wins_over_detection() -> R<()> {
        let host = resolve(Some("4"), || Err(invalid("detection must not run").into()))?;
        assert_eq!(
            host,
            HostProcessors {
                count: 4,
                source: Source::Environment
            }
        );
        assert!(resolve(Some("four"), || Ok(topology(8, 8, 1))).is_err());
        assert!(resolve(Some("0"), || Ok(topology(8, 8, 1))).is_err());
        let detected = resolve(None, || Ok(topology(4, 4, 1)))?;
        assert_eq!(
            detected,
            HostProcessors {
                count: 4,
                source: Source::Detected
            }
        );
        Ok(())
    }

    #[test]
    fn a_target_host_may_have_any_positive_count() -> R<()> {
        let never = || -> R<(u32, bool)> { Err(invalid("detection must not run").into()) };
        let host = target(Some(16), Some("4"), never)?;
        assert_eq!((host.count, host.source), (16, Source::Injected));
        assert!(!host.observed);
        assert!(!target(Some(6), None, never)?.observed);
        let host = target(None, Some(" 4 "), never)?;
        assert_eq!((host.count, host.source), (4, Source::Environment));
        assert!(host.observed);
        let host = target(None, None, || Ok((48, false)))?;
        assert_eq!((host.count, host.source), (48, Source::Detected));
        for (injected, environment) in [(Some(0), None), (None, Some("0")), (None, Some("x"))] {
            let error = target(injected, environment, never)
                .unwrap_err()
                .to_string();
            assert!(error.contains("--host-processors"), "{error}");
        }
        assert!(target_host(None)?.count >= 1);
        Ok(())
    }

    #[test]
    fn kernel_processor_lists_are_counted() {
        assert_eq!(online("0-7"), Some(8));
        assert_eq!(online("0"), Some(1));
        assert_eq!(online("0-3,8,10-11"), Some(7));
        for bad in ["", "3-1", "a", "0-"] {
            assert_eq!(online(bad), None, "{bad}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn detects_a_consistent_windows_topology() -> R<()> {
        let found = detect()?;
        assert!(found.processor_groups >= 1);
        assert!(found.physical_cores >= 1);
        assert!(found.active_processors >= found.physical_cores);
        Ok(())
    }

    fn schema(dir: &Path) -> R<std::path::PathBuf> {
        fs::write(dir.join("ras-overlay-000.bin"), 8i32.to_le_bytes())?;
        let path = dir.join("schema.json");
        let doc = json!({"groups": [
            {"name": "/Plan Data/Plan Information", "attrs": [
                {"name": "1D Cores", "shape": null, "dtype_hex": crate::I32, "size": 4, "hex": "08000000"}]},
            {"name": "/Plan Data/Plan Parameters", "attrs": [
                {"name": "1D Cores", "shape": null, "dtype_hex": crate::I32, "size": 4,
                 "data": "ras-overlay-000.bin"},
                {"name": "2D Cores (per mesh)", "shape": [2], "dtype_hex": crate::I32, "size": 4,
                 "hex": "0600000002000000"},
                {"name": "1D Maximum Iterations", "shape": null, "dtype_hex": crate::I32, "size": 4,
                 "hex": "14000000"}]}]});
        fs::write(&path, serde_json::to_vec_pretty(&doc)?)?;
        Ok(path)
    }

    #[test]
    fn schema_file_is_untouched_on_the_reference_host() -> R<()> {
        let dir = tempfile::tempdir()?;
        let path = schema(dir.path())?;
        let before = fs::read(&path)?;
        assert!(!rebase_schema_file(&path, 8)?);
        assert_eq!(fs::read(&path)?, before);
        Ok(())
    }

    #[test]
    fn schema_file_rebases_only_plan_parameter_cores() -> R<()> {
        let dir = tempfile::tempdir()?;
        let path = schema(dir.path())?;
        assert!(rebase_schema_file(&path, 4)?);
        let doc: Value = serde_json::from_slice(&fs::read(&path)?)?;
        let info = &doc["groups"][0]["attrs"][0];
        assert_eq!(info["hex"], "08000000");
        let params = doc["groups"][1]["attrs"].as_array().expect("attrs");
        let payload = |attr: &Value| -> R<Vec<u8>> {
            assert!(attr.get("hex").is_none());
            Ok(fs::read(
                dir.path().join(attr["data"].as_str().expect("data")),
            )?)
        };
        assert_eq!(payload(&params[0])?, 4i32.to_le_bytes());
        assert_eq!(payload(&params[1])?, [4, 0, 0, 0, 2, 0, 0, 0]);
        assert_eq!(params[2]["hex"], "14000000");
        // The original overlay file is left for nothing else to read, unchanged.
        assert_eq!(
            fs::read(dir.path().join("ras-overlay-000.bin"))?,
            8i32.to_le_bytes()
        );
        Ok(())
    }

    #[test]
    fn schema_without_plan_parameters_is_left_alone() -> R<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("other.json");
        fs::write(&path, br#"{"datasets": []}"#)?;
        assert!(!rebase_schema_file(&path, 4)?);
        assert_eq!(fs::read(&path)?, br#"{"datasets": []}"#);
        Ok(())
    }
}
