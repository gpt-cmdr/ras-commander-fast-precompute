//! Plan selection, input snapshots and bundle naming.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// A project file and a two-digit plan number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanRef {
    pub project: PathBuf,
    pub project_dir: PathBuf,
    pub number: String,
}

impl PlanRef {
    /// Accept `Project.p01` (with `Project.prj` beside it) or `Project.prj 01`.
    pub fn resolve(positional: &[OsString]) -> Result<Self, String> {
        let (project, number) = match positional {
            [plan] => {
                let plan = PathBuf::from(plan);
                let number = plan
                    .extension()
                    .and_then(|e| e.to_str())
                    .and_then(plan_number_from_extension)
                    .ok_or_else(|| {
                        format!("{} is not a plan file (.p01 to .p99)", plan.display())
                    })?;
                (plan.with_extension("prj"), number)
            }
            [project, number] => {
                let number = number
                    .to_str()
                    .and_then(normalize_number)
                    .ok_or_else(|| format!("invalid plan number {}", number.to_string_lossy()))?;
                (PathBuf::from(project), number)
            }
            _ => return Err("expected <PLAN> or <PROJECT.prj> <PLAN_NUMBER>".into()),
        };
        if !project.is_file() {
            return Err(format!("project file {} not found", project.display()));
        }
        let project = fs::canonicalize(&project)
            .map(strip_verbatim)
            .map_err(|e| format!("{}: {e}", project.display()))?;
        let project_dir = project
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| "project file has no parent directory".to_string())?;
        Ok(PlanRef {
            project,
            project_dir,
            number,
        })
    }
}

fn plan_number_from_extension(ext: &str) -> Option<String> {
    let digits = ext.strip_prefix('p').or_else(|| ext.strip_prefix('P'))?;
    (digits.len() == 2 && digits.bytes().all(|b| b.is_ascii_digit()) && digits != "00")
        .then(|| digits.to_string())
}

fn normalize_number(text: &str) -> Option<String> {
    let text = text.trim();
    let text = text.strip_prefix('p').unwrap_or(text);
    let n: u32 = text.parse().ok()?;
    (1..=99).contains(&n).then(|| format!("{n:02}"))
}

/// `\\?\C:\x` from `canonicalize` on Windows confuses later relative-path logic and external
/// tools; use the plain form when it round-trips.
fn strip_verbatim(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC\\") => PathBuf::from(rest),
        _ => path,
    }
}

/// `Name.b01` -> `Some("01")` for kind `b`.
pub fn sidecar_suffix(name: &str, kind: char) -> Option<&str> {
    let (_, ext) = name.rsplit_once('.')?;
    let mut chars = ext.chars();
    let first = chars.next()?;
    let digits = chars.as_str();
    (first.eq_ignore_ascii_case(&kind)
        && digits.len() == 2
        && digits.bytes().all(|b| b.is_ascii_digit()))
    .then_some(digits)
}

/// Whether `path` (which need not exist) lies inside `dir`.
pub fn is_inside(path: &Path, dir: &Path) -> bool {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|c| c.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    let parent = absolute.parent().unwrap_or(&absolute);
    let parent = fs::canonicalize(parent)
        .map(strip_verbatim)
        .unwrap_or_else(|_| parent.to_path_buf());
    let dir = fs::canonicalize(dir)
        .map(strip_verbatim)
        .unwrap_or_else(|_| dir.to_path_buf());
    parent.starts_with(&dir)
}

/// Size and modification time of every file below a project directory, to prove the build
/// left its inputs untouched.
#[derive(Debug, PartialEq, Eq)]
pub struct Snapshot(BTreeMap<PathBuf, (u64, Option<SystemTime>)>);

impl Snapshot {
    pub fn take(dir: &Path) -> io::Result<Self> {
        let mut map = BTreeMap::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(d) = stack.pop() {
            for entry in fs::read_dir(&d)? {
                let entry = entry?;
                let meta = entry.metadata()?;
                if meta.is_dir() {
                    stack.push(entry.path());
                } else {
                    map.insert(entry.path(), (meta.len(), meta.modified().ok()));
                }
            }
        }
        Ok(Snapshot(map))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_numbers() {
        assert_eq!(plan_number_from_extension("p01").as_deref(), Some("01"));
        assert_eq!(plan_number_from_extension("P12").as_deref(), Some("12"));
        assert_eq!(plan_number_from_extension("p00"), None);
        assert_eq!(plan_number_from_extension("g01"), None);
        assert_eq!(normalize_number("1").as_deref(), Some("01"));
        assert_eq!(normalize_number("p07").as_deref(), Some("07"));
        assert_eq!(normalize_number("100"), None);
    }

    #[test]
    fn sidecars() {
        assert_eq!(sidecar_suffix("Muncie.b03", 'b'), Some("03"));
        assert_eq!(sidecar_suffix("Muncie.x04", 'x'), Some("04"));
        assert_eq!(sidecar_suffix("Muncie.p03.tmp.hdf", 'b'), None);
        assert_eq!(sidecar_suffix("Muncie.bco03", 'b'), None);
    }

    #[test]
    fn resolve_plan_file() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("A.prj"), "Proj Title=A\n").unwrap();
        let r = PlanRef::resolve(&[dir.path().join("A.p03").into_os_string()]).unwrap();
        assert_eq!(r.number, "03");
        assert!(r.project.ends_with("A.prj"));
        assert!(PlanRef::resolve(&[dir.path().join("B.p03").into_os_string()]).is_err());
    }
}
