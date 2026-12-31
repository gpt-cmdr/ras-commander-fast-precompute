//! Source paths, input identities and projection references for explicit plan selection.

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    fs::{self, File},
    io::{self, Read},
    path::{Component, Path, PathBuf},
};

pub(crate) const CHIPPEWA_STOCK_MAPPER_HASH: &str =
    "da077538996afb464529de322e9562c5782c8a1df3ba50bc041b74d8dd4ee1fe";
const CHIPPEWA_STOCK_PROJECTION_HASH: &str =
    "24606cff5150dba59976ef6c3398afc857ad165f0ccd2d213632c52ecbe36550";
const CHIPPEWA_EXTERNAL_PROJECTION: &str =
    r"..\Winona_Upload\LifeSim model\Winona Levee SQRA 2019\RAS\AW\MMC_Projection.prj";

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

#[derive(Debug)]
pub struct ProjectSources {
    pub project: PathBuf,
    pub plan: PathBuf,
    pub geometry: PathBuf,
    pub geometry_hdf: PathBuf,
    pub unsteady: PathBuf,
    pub unsteady_hdf: Option<PathBuf>,
    pub sediment: Option<PathBuf>,
    pub mapper: Option<PathBuf>,
    pub projection: Option<PathBuf>,
    projection_reference: Option<&'static str>,
    pub gridded_dss: Option<PathBuf>,
    pub plan_number: String,
    pub geometry_number: String,
    pub english: bool,
    pub sediment_active: bool,
}

fn records<'a>(text: &'a str, key: &'a str) -> impl Iterator<Item = &'a str> {
    text.lines()
        .filter_map(|line| line.split_once('='))
        .filter_map(move |(name, value)| (name.trim() == key).then_some(value.trim()))
        .filter(|value| !value.is_empty())
}

fn single<'a>(text: &'a str, key: &'a str) -> Result<Option<&'a str>> {
    let mut values = records(text, key);
    let first = values.next();
    if values.next().is_some() {
        return Err(invalid(format!("multiple {key} records")).into());
    }
    Ok(first)
}

fn reference(token: &str, role: u8) -> Result<&str> {
    let bytes = token.as_bytes();
    if bytes.len() != 3 || bytes[0] != role || !bytes[1..].iter().all(u8::is_ascii_digit) {
        return Err(invalid(format!("invalid {} reference {token:?}", role as char)).into());
    }
    Ok(&token[1..])
}

fn exact_child(parent: &Path, name: &str) -> Result<Option<PathBuf>> {
    child_with_spelling(parent, name, name)
}

fn child_with_spelling(parent: &Path, name: &str, alternate: &str) -> Result<Option<PathBuf>> {
    let mut match_path = None;
    for entry in fs::read_dir(parent)? {
        let entry = entry?;
        let actual = entry.file_name();
        if let Some(actual) = actual.to_str()
            && actual.eq_ignore_ascii_case(name)
        {
            if (actual != name && actual != alternate) || match_path.is_some() {
                return Err(invalid(format!(
                    "ambiguous or mismatched case: {} / {name}",
                    parent.display()
                ))
                .into());
            }
            if entry.file_type()?.is_symlink() {
                return Err(
                    invalid(format!("symlink dependency: {}", entry.path().display())).into(),
                );
            }
            match_path = Some(entry.path());
        }
    }
    Ok(match_path)
}

fn require_file(path: Option<PathBuf>, label: &str) -> Result<PathBuf> {
    path.filter(|path| path.is_file())
        .ok_or_else(|| invalid(format!("missing file {label}")).into())
}

pub(crate) fn local_reference(root: &Path, raw: &str) -> Result<PathBuf> {
    let portable = raw.replace('\\', "/");
    let mut current = root.to_owned();
    for part in Path::new(&portable).components() {
        match part {
            Component::CurDir => {}
            Component::Normal(name) => {
                let name = name
                    .to_str()
                    .ok_or_else(|| invalid("non-UTF8 dependency"))?;
                if name.contains(':') {
                    return Err(invalid(format!("nonlocal dependency: {raw}")).into());
                }
                current = exact_child(&current, name)?
                    .ok_or_else(|| invalid(format!("missing dependency {raw}")))?;
            }
            _ => return Err(invalid(format!("nonlocal dependency: {raw}")).into()),
        }
    }
    require_file(Some(current), raw)
}

fn mapper_projection(
    mapper: &Path,
    root: &Path,
    stock_chippewa_p02: bool,
) -> Result<(Option<PathBuf>, Option<&'static str>)> {
    let xml = fs::read_to_string(mapper)?;
    let doc = roxmltree::Document::parse(&xml)?;
    let filename = doc
        .descendants()
        .find(|node| node.has_tag_name("RASProjectionFilename"))
        .and_then(|node| node.attribute("Filename"))
        .filter(|filename| !filename.trim().is_empty());
    if stock_chippewa_p02
        && filename == Some(CHIPPEWA_EXTERNAL_PROJECTION)
        && assessment(mapper)?["sha256"] == CHIPPEWA_STOCK_MAPPER_HASH
    {
        // The published example omits the external Mapper file. The included
        // Profile Lines CRS agrees with the terrain and roughness GeoTIFFs.
        // Record this CRS as provenance without adding a Projection HDF attr.
        let projection = local_reference(root, "Features/Profile Lines.prj")?;
        if assessment(&projection)?["sha256"] != CHIPPEWA_STOCK_PROJECTION_HASH {
            return Err(invalid("unexpected Chippewa stock projection evidence").into());
        }
        return Ok((Some(projection), Some(CHIPPEWA_EXTERNAL_PROJECTION)));
    }
    Ok((
        filename
            .map(|name| local_reference(root, name))
            .transpose()?,
        None,
    ))
}

pub fn resolve(project: &Path, requested: &str) -> Result<ProjectSources> {
    resolve_records(project, requested, &|_, text| Ok(text))
}

/// [`resolve`] on the part of each text file that `records_of` keeps, given the file's role.
pub(crate) fn resolve_records(
    project: &Path,
    requested: &str,
    records_of: &dyn Fn(&'static str, String) -> Result<String>,
) -> Result<ProjectSources> {
    let plan_id = if requested.len() == 2 {
        format!("p{requested}")
    } else {
        requested.to_owned()
    };
    let plan_number = reference(&plan_id, b'p')?.to_owned();
    let root = project
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let file_name = project
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| invalid("missing project filename"))?;
    let base = file_name
        .strip_suffix(".prj")
        .ok_or_else(|| invalid("expected a .prj file"))?;
    let project = require_file(exact_child(root, file_name)?, file_name)?;
    let prj = records_of("project", read_ras_text(&project)?)?;
    let is_english = prj.lines().any(|line| line.trim() == "English Units");
    let is_si = prj.lines().any(|line| line.trim() == "SI Units");
    if is_english == is_si {
        return Err(invalid("project requires one hydraulic unit system").into());
    }
    if !records(&prj, "Plan File").any(|id| id == plan_id) {
        return Err(invalid(format!("{plan_id} is not declared by the project")).into());
    }
    let optional = |extension: &str| exact_child(root, &format!("{base}.{extension}"));
    let required = |extension: &str| require_file(optional(extension)?, extension);
    let plan = required(&plan_id)?;
    let plan_text = records_of("plan", read_ras_text(&plan)?)?;
    let geometry_id =
        single(&plan_text, "Geom File")?.ok_or_else(|| invalid("missing Geom File"))?;
    let unsteady_id =
        single(&plan_text, "Flow File")?.ok_or_else(|| invalid("missing Flow File"))?;
    let geometry_number = reference(geometry_id, b'g')?.to_owned();
    reference(unsteady_id, b'u')?;
    let geometry = required(geometry_id)?;
    let geometry_hdf = required(&format!("{geometry_id}.hdf"))?;
    let unsteady = if base == "Inline_3Gates" && plan_id == "p01" && unsteady_id == "u01" {
        // The stock project ships this flow file with a lowercase g in its basename.
        require_file(
            child_with_spelling(root, "Inline_3Gates.u01", "Inline_3gates.u01")?,
            unsteady_id,
        )?
    } else {
        required(unsteady_id)?
    };
    let unsteady_hdf = optional(&format!("{unsteady_id}.hdf"))?;
    let sediment_active = single(&plan_text, "Run Sediment")?.is_some_and(|value| value != "0");
    let sediment = single(&plan_text, "Sediment File")?
        .map(|id| {
            reference(id, b's')?;
            required(id)
        })
        .transpose()?;
    if sediment_active && sediment.is_none() {
        return Err(invalid("active sediment requires a Sediment File").into());
    }
    let mapper = optional("rasmap")?;
    let (projection, projection_reference) = if let Some(mapper) = &mapper {
        mapper_projection(
            mapper,
            root,
            base == "Chippewa_2D" && plan_id == "p02" && is_english && sediment_active,
        )?
    } else {
        (optional("projection.prj")?, None)
    };

    let flow = records_of("flow", read_ras_text(&unsteady)?)?;
    let precipitation_mode = single(&flow, "Precipitation Mode")?;
    let is_gridded = precipitation_mode == Some("Enable")
        && records(&flow, "Met BC").any(|v| v == "Precipitation|Mode=Gridded");
    let gridded_dss = if is_gridded
        && records(&flow, "Met BC").any(|v| v == "Precipitation|Gridded Source=DSS")
    {
        let mut paths = records(&flow, "Met BC")
            .filter_map(|v| v.strip_prefix("Precipitation|Gridded DSS Filename="));
        let raw = paths
            .next()
            .filter(|name| !name.trim().is_empty())
            .ok_or_else(|| invalid("missing Gridded DSS Filename"))?;
        if paths.next().is_some() {
            return Err(invalid("multiple Gridded DSS Filename records").into());
        }
        Some(local_reference(root, raw.trim())?)
    } else {
        None
    };
    Ok(ProjectSources {
        project,
        plan,
        geometry,
        geometry_hdf,
        unsteady,
        unsteady_hdf,
        sediment,
        mapper,
        projection,
        projection_reference,
        gridded_dss,
        plan_number,
        geometry_number,
        english: is_english,
        sediment_active,
    })
}

pub fn assessment(path: &Path) -> Result<Value> {
    let mut file = File::open(path)?;
    let bytes = file.metadata()?.len();
    let mut sha = Sha256::new();
    let mut buffer = vec![0; 1024 * 1024];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        sha.update(&buffer[..count]);
    }
    Ok(json!({"path": path, "bytes": bytes, "sha256": format!("{:x}", sha.finalize())}))
}

/// Decode authored HEC-RAS text while leaving its raw bytes available for hashes.
pub(crate) fn read_ras_text(path: &Path) -> io::Result<String> {
    decode_ras_text(fs::read(path)?)
        .map_err(|detail| invalid(format!("{detail} in {}", path.display())))
}

/// [`read_ras_text`] for bytes already read.
pub(crate) fn decode_ras_text(bytes: Vec<u8>) -> std::result::Result<String, String> {
    const WINDOWS_1252: [char; 32] = [
        '\u{20ac}', '\0', '\u{201a}', '\u{0192}', '\u{201e}', '\u{2026}', '\u{2020}', '\u{2021}',
        '\u{02c6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\0', '\u{017d}', '\0', '\0',
        '\u{2018}', '\u{2019}', '\u{201c}', '\u{201d}', '\u{2022}', '\u{2013}', '\u{2014}',
        '\u{02dc}', '\u{2122}', '\u{0161}', '\u{203a}', '\u{0153}', '\0', '\u{017e}', '\u{0178}',
    ];
    let bytes = match String::from_utf8(bytes) {
        Ok(text) => return Ok(text),
        Err(error) => error.into_bytes(),
    };
    if bytes.contains(&0) {
        return Err("NUL byte in legacy HEC-RAS text".into());
    }
    let mut text = String::with_capacity(bytes.len());
    for byte in bytes {
        let character = match byte {
            0x80..=0x9f => WINDOWS_1252[usize::from(byte - 0x80)],
            _ => char::from(byte),
        };
        if character == '\0' {
            return Err(format!("undefined Windows-1252 byte {byte:#04x}"));
        }
        text.push(character);
    }
    Ok(text)
}

impl ProjectSources {
    pub fn manifest(&self) -> Result<Value> {
        let roles = [
            ("project", Some(&self.project)),
            ("plan", Some(&self.plan)),
            ("geometry", Some(&self.geometry)),
            ("geometry_hdf", Some(&self.geometry_hdf)),
            ("unsteady", Some(&self.unsteady)),
            ("unsteady_hdf", self.unsteady_hdf.as_ref()),
            ("sediment", self.sediment.as_ref()),
            ("mapper", self.mapper.as_ref()),
            ("projection", self.projection.as_ref()),
            ("precipitation_dss", self.gridded_dss.as_ref()),
        ];
        let inputs = roles
            .into_iter()
            .filter_map(|(role, path)| path.map(|path| (role, path)))
            .map(|(role, path)| Ok((role.to_owned(), assessment(path)?)))
            .collect::<Result<serde_json::Map<_, _>>>()?;
        let wkt = self
            .projection
            .as_ref()
            .map(fs::read_to_string)
            .transpose()?;
        let mut manifest = json!({
            "version": 1,
            "plan_number": self.plan_number,
            "geometry_number": self.geometry_number,
            "hydraulic_units": if self.english { "US Customary" } else { "SI" },
            "projection_wkt": wkt,
            "vertical_datum": null,
            "sediment_active": self.sediment_active,
            "inputs": inputs,
        });
        if let Some(reference) = self.projection_reference {
            manifest["projection_provenance"] = json!({
                "mapper_reference": reference,
                "basis": "Included Features/Profile Lines.prj, corroborated by the stock terrain and roughness GeoTIFFs"
            });
        }
        Ok(manifest)
    }

    pub fn solver_names(&self) -> Result<[OsString; 3]> {
        let base = self
            .project
            .file_stem()
            .and_then(|name| name.to_str())
            .ok_or_else(|| invalid("invalid project name"))?;
        Ok([
            format!("{base}.p{}.tmp.hdf", self.plan_number).into(),
            format!("{base}.b{}", self.plan_number).into(),
            format!("{base}.x{}", self.geometry_number).into(),
        ])
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn decodes_legacy_project_text_without_rewriting_the_source() {
        let directory = tempfile::tempdir().unwrap();
        let project = directory.path().join("Legacy.prj");
        let authored = b"Proj Title=Fixed\xa0Bed\r\nEnglish Units\r\n";
        std::fs::write(&project, authored).unwrap();
        assert_eq!(
            super::read_ras_text(&project).unwrap(),
            "Proj Title=Fixed\u{a0}Bed\r\nEnglish Units\r\n",
        );
        assert_eq!(std::fs::read(&project).unwrap(), authored);
        std::fs::write(&project, b"Proj Title=Existing\0\r\n").unwrap();
        assert_eq!(
            super::read_ras_text(&project).unwrap(),
            "Proj Title=Existing\0\r\n",
        );
        std::fs::write(&project, b"Proj Title=\x81").unwrap();
        assert!(super::read_ras_text(&project).is_err());
    }

    use super::*;

    #[test]
    fn ignores_dormant_grid_file_but_does_not_allow_escaping_reference() {
        let work = tempfile::tempdir().unwrap();
        let root = work.path();
        let project = root.join("Test.prj");
        fs::write(
            &project,
            "Proj Title=Fixture\nEnglish Units\nPlan File=p02\n",
        )
        .unwrap();
        fs::write(root.join("Test.p02"), "Geom File=g09\nFlow File=u03\n").unwrap();
        fs::write(root.join("Test.g09"), "").unwrap();
        fs::write(root.join("Test.g09.hdf"), "").unwrap();
        let flow = root.join("Test.u03");
        let metadata = "Met BC=Precipitation|Mode=Gridded\nMet BC=Precipitation|Gridded Source=DSS\nMet BC=Precipitation|Gridded DSS Filename=../sample.dss\n";
        fs::write(&flow, format!("Precipitation Mode=Disable\n{metadata}")).unwrap();
        let sources = resolve(&project, "02").unwrap();
        assert!(sources.gridded_dss.is_none());
        assert_eq!(sources.solver_names().unwrap()[2], "Test.x09");
        fs::write(&flow, format!("Precipitation Mode=Enable\n{metadata}")).unwrap();
        assert!(
            resolve(&project, "02")
                .unwrap_err()
                .to_string()
                .contains("nonlocal dependency")
        );
    }
}
