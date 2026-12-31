//! Inventory of the compiled geometry exported by the HDF writer.
//!
//! The exported tables are copied into the plan HDF unchanged, so every group, attribute and
//! dataset must be one this route knows, with its native type and shape. Nothing extra is
//! carried over and nothing the solver needs may be missing.

use super::{Release, refuse};
use crate::{F32, I32, R, from_hex};
use hdf5_reader::{Datatype, Hdf5File, StringSize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

/// Fixed-width string datatypes. Native cross-section tables pad their `Units` with spaces.
const NUL_ENDED: &str = "0300130000";
const SPACE_PADDED: &str = "0300130200";
const F64: &str = "030011203f000800000000004000340b0034ff030000";
pub(super) const REGIONS: &str = "/Geometry/Land Cover (Manning's n)";
pub(super) const LINES: &str = "/Geometry/Boundary Condition Lines";
pub(super) const BREAKLINES: &str = "/Geometry/2D Flow Area Break Lines";
pub(super) const AREAS: &str = "/Geometry/2D Flow Areas";
pub(super) const NODES: &str = "/Geometry/GeomPreprocess/Node Info/Node Attributes";

/// SHA-256 of nothing: the hash HEC-RAS stores for an empty override table.
const EMPTY_HASH: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

/// The solver tables of the synthetic one-reach network that accompanies a 2D-only model.
/// They do not depend on the model: two different 7.0.2 models hold the same bytes.
const SYNTHETIC_REACH_702: &str =
    "1da432473e6eecd51fc608b6edb6764839016db784eb79f86997d1c6686084a3";
const SYNTHETIC_REACH_66: &str = "762173680cb286b728b6de9ac35f1f3f171cbe5a19df2def754bca44e3dd6d78";

/// Datasets below the area group: name, type, shape. `N` all cells, `C` real cells, `F` faces,
/// `P` face points, `V` perimeter vertices, `*` any size.
const AREA_TABLES: &[(&str, &str, &str)] = &[
    ("Cells Center Coordinate", "f8", "N,2"),
    ("Cells Center Manning's n", "f4", "N"),
    ("Cells Face and Orientation Info", "i4", "N,2"),
    ("Cells Face and Orientation Values", "i4", "*,2"),
    ("Cells FacePoint Indexes", "i4", "N,*"),
    ("Cells Minimum Elevation", "f4", "N"),
    ("Cells Surface Area", "f4", "N"),
    ("Cells Volume Elevation Info", "i4", "N,2"),
    ("Cells Volume Elevation Values", "f4", "*,2"),
    ("FacePoints Cell Index Values", "i4", "*"),
    ("FacePoints Cell Info", "i4", "P,2"),
    ("FacePoints Coordinate", "f8", "P,2"),
    ("FacePoints Face and Orientation Info", "i4", "P,2"),
    ("FacePoints Face and Orientation Values", "i4", "*,2"),
    ("FacePoints Is Perimeter", "i4", "P"),
    ("Faces Area Elevation Info", "i4", "F,2"),
    ("Faces Area Elevation Values", "f4", "*,4"),
    ("Faces Cell Indexes", "i4", "F,2"),
    ("Faces FacePoint Indexes", "i4", "F,2"),
    ("Faces Low Elevation Centroid", "f4", "F"),
    ("Faces Minimum Elevation", "f4", "F"),
    ("Faces NormalUnitVector and Length", "f4", "F,3"),
    ("Faces Perimeter Info", "i4", "F,2"),
    ("Faces Perimeter Values", "f8", "*,2"),
    ("Perimeter", "f8", "V,2"),
];

const AREA_TABLES_702: &[(&str, &str, &str)] = &[
    ("FacePoints Elevation", "f4", "P"),
    ("Faces Profile Info", "i4", "F,2"),
    ("Faces Profile Values", "f4", "*,2"),
];

const INFILTRATION: &[(&str, &str, &str)] = &[
    ("Abstraction Ratio", "f4", "C"),
    ("Cell Center Classifications", "i4", "C"),
    ("Curve Number", "f4", "C"),
    ("Face Center Classifications", "i4", "F"),
    ("Minimum Infiltration Rate", "f4", "C"),
    ("Properties", "Name:S,Value:f4", "1"),
];

/// Columns where native files write NaN for a blank. Other checks compare each of them with the
/// geometry text or require the blank. No names stands for every column, because the calibration
/// table names a column after its region.
const BLANK: &[(&str, &[&str])] = &[
    (
        "/Geometry/2D Flow Areas/Attributes",
        &["Spacing dx", "Spacing dy", "Shift dx", "Shift dy"],
    ),
    (
        "/Geometry/2D Flow Area Break Lines/Attributes",
        &["Cell Spacing Near", "Cell Spacing Far"],
    ),
    (
        "/Geometry/Boundary Condition Lines/Internal Faces",
        &["Station Start", "Station End"],
    ),
    ("/Geometry/Land Cover (Manning's n)/Calibration Table", &[]),
];

const FACE_ROW: &str = "BC Line ID:i4,Face Index:i4,FP Start Index:i4,FP End Index:i4,\
                        Station Start:f4,Station End:f4";

const SHARED_TABLES: &[(&str, &str, &str)] = &[
    (
        "/Geometry/2D Flow Areas/Attributes",
        "Name:S,Locked:u1,Mann:f4,Multiple Face Mann n:u1,Composite LC:u1,Cell Vol Tol:f4,\
         Cell Min Area Fraction:f4,Face Profile Tol:f4,Face Area Tol:f4,Face Conv Ratio:f4,\
         Laminar Depth:f4,Min Face Length Ratio:f4,Spacing dx:f4,Spacing dy:f4,Shift dx:f4,\
         Shift dy:f4,Cell Count:i4",
        "1",
    ),
    ("/Geometry/2D Flow Areas/Cell Info", "i4", "1,2"),
    ("/Geometry/2D Flow Areas/Cell Points", "f8", "C,2"),
    ("/Geometry/2D Flow Areas/Polygon Info", "i4", "1,4"),
    ("/Geometry/2D Flow Areas/Polygon Parts", "i4", "1,2"),
    ("/Geometry/2D Flow Areas/Polygon Points", "f8", "V,2"),
    (
        "/Geometry/Boundary Condition Lines/Attributes",
        "Name:S,SA-2D:S,Type:S,Length:f4",
        "*",
    ),
    (
        "/Geometry/Boundary Condition Lines/External Faces",
        FACE_ROW,
        "*",
    ),
    (
        "/Geometry/Boundary Condition Lines/Polyline Info",
        "i4",
        "*,4",
    ),
    (
        "/Geometry/Boundary Condition Lines/Polyline Parts",
        "i4",
        "*,2",
    ),
    (
        "/Geometry/Boundary Condition Lines/Polyline Points",
        "f8",
        "*,2",
    ),
    (
        NODES,
        "River:S,Reach:S,Station:S,Name:S,Type:S,Snet Type:i4",
        "3",
    ),
];

const INTERNAL_TABLES: &[(&str, &str, &str)] = &[
    (
        "/Geometry/Boundary Condition Lines/Internal Cells",
        "BC Line ID:i4,Cell Index:i4,Station Start:f4,Station End:f4",
        "*",
    ),
    (
        "/Geometry/Boundary Condition Lines/Internal Faces",
        FACE_ROW,
        "*",
    ),
];

const BREAKLINE_TABLES: &[(&str, &str, &str)] = &[
    (
        "/Geometry/2D Flow Area Break Lines/Attributes",
        "Name:S,Cell Spacing Near:f4,Cell Spacing Far:f4,Near Repeats:i4,Protection Radius:u1",
        "*",
    ),
    (
        "/Geometry/2D Flow Area Break Lines/Polyline Info",
        "i4",
        "*,4",
    ),
    (
        "/Geometry/2D Flow Area Break Lines/Polyline Parts",
        "i4",
        "*,2",
    ),
    (
        "/Geometry/2D Flow Area Break Lines/Polyline Points",
        "f8",
        "*,2",
    ),
];

const REGION_TABLES: &[(&str, &str, &str)] = &[
    ("Attributes", "Name:S,2D Area Name:S", "1"),
    (
        "Calibration Table",
        "Land Cover Name:S,Base Manning's n Value:f4,*:f4",
        "*",
    ),
    ("External Faces", "Region ID:i4,Face Index:i4", "*"),
    ("Internal Cells", "Region ID:i4,Cell Index:i4", "*"),
    ("Internal Faces", "Region ID:i4,Face Index:i4", "*"),
    ("Polygon Info", "i4", "1,4"),
    ("Polygon Parts", "i4", "1,2"),
    ("Polygon Points", "f8", "*,2"),
];

const DATASET_ATTRIBUTES: &[&str] = &[
    "Can Plot",
    "Column",
    "Column 1",
    "Column 2",
    "Column 3",
    "Column=",
    "Feature Type",
    "Flow Distribution Stations",
    "Fraction Shear",
    "Fraction Velocity",
    "Row",
    "Units",
    "Variables",
];

/// Units of the tables that carry them, for US Customary geometry. Paths without a leading slash
/// are below the area group. No other table has a `Units` attribute.
const UNITS: &[(&str, &[&str])] = &[
    ("Cells Volume Elevation Values", &["ft", "ft^3"]),
    (
        "Faces Area Elevation Values",
        &["ft", "ft^2", "ft", "s/m^(1/3)"],
    ),
    ("Faces Profile Values", &["ft", "ft"]),
    (
        "/Geometry/Cross Sections/Flow Distribution/Flow Normalized Shear Factor",
        &["lbf*s^2/ft^8"],
    ),
    (
        "/Geometry/Cross Sections/Flow Distribution/Flow Normalized Velocity Factor",
        &["1/ft^2"],
    ),
];

/// Dataset headers pad the datatype message to eight bytes. Attributes do not.
fn is(dtype: &str, wanted: &str) -> bool {
    dtype
        .strip_prefix(wanted)
        .is_some_and(|padding| padding.bytes().all(|b| b == b'0'))
}

#[derive(Debug)]
struct Object {
    dtype: String,
    size: usize,
    shape: Vec<usize>,
    data: PathBuf,
    /// The `Units` attribute of a dataset.
    units: Option<Vec<String>>,
}

impl Object {
    fn read(value: &Value, dir: &Path) -> R<Self> {
        Ok(Self {
            dtype: value["dtype_hex"].as_str().unwrap_or_default().to_owned(),
            size: value["size"].as_u64().unwrap_or_default() as usize,
            shape: serde_json::from_value::<Option<Vec<usize>>>(value["shape"].clone())?
                .unwrap_or_default(),
            data: dir.join(value["data"].as_str().unwrap_or_default()),
            units: None,
        })
    }

    fn text(&self) -> R<Vec<String>> {
        self.strings(&[NUL_ENDED])
    }

    /// Fixed-width strings with one of these datatype prefixes.
    fn strings(&self, kinds: &[&str]) -> R<Vec<String>> {
        let raw = fs::read(&self.data)?;
        if !kinds.iter().any(|kind| self.dtype.starts_with(kind)) || self.size == 0 {
            return refuse("the compiled geometry holds a non-string label attribute");
        }
        raw.chunks_exact(self.size)
            .map(|item| {
                Ok(std::str::from_utf8(item)?
                    .trim_matches([' ', '\0'])
                    .to_owned())
            })
            .collect()
    }
}

/// One fixed-width table, decoded by field name.
pub(super) struct Table {
    path: String,
    size: usize,
    fields: Vec<(String, String, usize, usize)>,
    raw: Vec<u8>,
}

impl Table {
    pub(super) fn len(&self) -> usize {
        self.raw.len() / self.size
    }

    fn cell(&self, row: usize, name: &str) -> R<(&str, &[u8])> {
        let Some((_, kind, at, width)) = self.fields.iter().find(|field| field.0 == name) else {
            return refuse(format!(
                "compiled geometry table {} has no {name}",
                self.path
            ));
        };
        let start = row * self.size + at;
        Ok((kind, &self.raw[start..start + width]))
    }

    pub(super) fn text(&self, row: usize, name: &str) -> R<&str> {
        let (_, bytes) = self.cell(row, name)?;
        Ok(std::str::from_utf8(bytes)?.trim_matches([' ', '\0']))
    }

    pub(super) fn number(&self, row: usize, name: &str) -> R<f64> {
        let (kind, bytes) = self.cell(row, name)?;
        Ok(match kind {
            "u1" => f64::from(bytes[0]),
            "i4" => f64::from(i32::from_le_bytes(bytes.try_into()?)),
            _ => f64::from(f32::from_le_bytes(bytes.try_into()?)),
        })
    }

    pub(super) fn index(&self, row: usize, name: &str) -> R<i32> {
        let (_, bytes) = self.cell(row, name)?;
        Ok(i32::from_le_bytes(bytes.try_into()?))
    }

    pub(super) fn field_name(&self, at: usize) -> &str {
        &self.fields[at].0
    }
}

pub(super) struct Compiled {
    file: Hdf5File,
    pub(super) release: Release,
    pub(super) area: String,
    groups: BTreeMap<String, BTreeMap<String, Object>>,
    datasets: BTreeMap<String, Object>,
    /// True when the file carries the fast-preprocess marker. The marker grants nothing.
    pub(super) produced: bool,
}

fn kind(datatype: &Datatype) -> String {
    use hdf5_reader::ByteOrder::LittleEndian;
    match datatype {
        Datatype::FixedPoint {
            size: 4,
            signed: true,
            byte_order: LittleEndian,
        } => "i4".into(),
        Datatype::FixedPoint {
            size: 1,
            signed: false,
            ..
        } => "u1".into(),
        Datatype::FloatingPoint {
            size: 4,
            byte_order: LittleEndian,
        } => "f4".into(),
        Datatype::FloatingPoint {
            size: 8,
            byte_order: LittleEndian,
        } => "f8".into(),
        Datatype::String {
            size: StringSize::Fixed(_),
            ..
        } => "S".into(),
        other => format!("{other:?}"),
    }
}

impl Compiled {
    pub(super) fn read(schema: &Value, dir: &Path, hdf: &Path, area: &str) -> R<Self> {
        let file = Hdf5File::open(hdf)?;
        let mut groups = BTreeMap::new();
        for group in schema["groups"].as_array().into_iter().flatten() {
            let mut attrs = BTreeMap::new();
            for attr in group["attrs"].as_array().into_iter().flatten() {
                attrs.insert(
                    attr["name"].as_str().unwrap_or_default().to_owned(),
                    Object::read(attr, dir)?,
                );
            }
            groups.insert(group["name"].as_str().unwrap_or_default().to_owned(), attrs);
        }
        let mut datasets = BTreeMap::new();
        for item in schema["datasets"].as_array().into_iter().flatten() {
            let name = item["name"].as_str().unwrap_or_default().to_owned();
            let mut object = Object::read(item, dir)?;
            for attr in item["attrs"].as_array().into_iter().flatten() {
                let label = attr["name"].as_str().unwrap_or_default();
                if !DATASET_ATTRIBUTES.contains(&label) {
                    return refuse(format!(
                        "the compiled geometry has the unknown attribute {name} @{label}"
                    ));
                }
                if label == "Units" {
                    object.units =
                        Some(Object::read(attr, dir)?.strings(&[NUL_ENDED, SPACE_PADDED])?);
                }
            }
            datasets.insert(name, object);
        }
        let mut compiled = Self {
            file,
            release: Release::V702,
            area: area.to_owned(),
            groups,
            datasets,
            produced: false,
        };
        compiled.release = release(&compiled)?;
        compiled.produced =
            compiled.groups["/"].contains_key(crate::geometry_source::FAST_PREPROCESS_PRODUCER);
        if compiled.produced
            && compiled.label("/", crate::geometry_source::FAST_PREPROCESS_PRODUCER)?
                != "ras-preprocess build-hdf"
        {
            return refuse("the compiled geometry has an unknown preprocessing marker");
        }
        compiled.links(schema)?;
        Ok(compiled)
    }

    fn links(&self, schema: &Value) -> R<()> {
        let expected = serde_json::json!([[
            "/Geometry/GeomPreprocess/Property Tables",
            "/Geometry/Cross Sections/Property Tables"
        ]]);
        if schema["hard_links"] == expected {
            Ok(())
        } else {
            refuse("the compiled geometry does not share its property tables as native does")
        }
    }

    pub(super) fn has(&self, name: &str) -> bool {
        self.datasets.contains_key(name)
    }

    pub(super) fn path(&self, table: &str) -> String {
        format!("{AREAS}/{}/{table}", self.area)
    }

    pub(super) fn label(&self, group: &str, attr: &str) -> R<String> {
        let found = self.groups.get(group).and_then(|attrs| attrs.get(attr));
        match found.map(Object::text).transpose()?.as_deref() {
            Some([text]) => Ok(text.clone()),
            _ => refuse(format!("the compiled geometry has no {group} @{attr}")),
        }
    }

    pub(super) fn numbers(&self, group: &str, attr: &str) -> R<Vec<f64>> {
        let Some(object) = self.groups.get(group).and_then(|attrs| attrs.get(attr)) else {
            return refuse(format!("the compiled geometry has no {group} @{attr}"));
        };
        let raw = fs::read(&object.data)?;
        match object.dtype.as_str() {
            dtype if is(dtype, F32) => Ok(raw
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f64::from(f32::from_le_bytes(*b)))
                .collect()),
            dtype if is(dtype, F64) => Ok(raw
                .as_chunks::<8>()
                .0
                .iter()
                .map(|b| f64::from_le_bytes(*b))
                .collect()),
            dtype if is(dtype, I32) => Ok(raw
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f64::from(i32::from_le_bytes(*b)))
                .collect()),
            _ if object.size == 1 => Ok(raw.iter().map(|b| f64::from(*b)).collect()),
            _ => refuse(format!(
                "compiled attribute {group} @{attr} has an unknown type"
            )),
        }
    }

    fn object(&self, name: &str) -> R<&Object> {
        match self.datasets.get(name) {
            Some(object) => Ok(object),
            None => refuse(format!("the compiled geometry has no {name}")),
        }
    }

    fn payload(&self, name: &str, dtype: &str) -> R<Vec<u8>> {
        let object = self.object(name)?;
        if !is(&object.dtype, dtype) {
            return refuse(format!("compiled dataset {name} has an unexpected type"));
        }
        Ok(fs::read(&object.data)?)
    }

    pub(super) fn i32s(&self, name: &str) -> R<Vec<i32>> {
        let raw = self.payload(name, I32)?;
        Ok(raw
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| i32::from_le_bytes(*b))
            .collect())
    }

    pub(super) fn f32s(&self, name: &str) -> R<Vec<f32>> {
        let raw = self.payload(name, F32)?;
        Ok(raw
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect())
    }

    pub(super) fn points(&self, name: &str) -> R<Vec<[f64; 2]>> {
        let raw = self.payload(name, F64)?;
        Ok(raw
            .as_chunks::<16>()
            .0
            .iter()
            .map(|b| {
                let mut at = [0; 8];
                at.copy_from_slice(&b[..8]);
                let x = f64::from_le_bytes(at);
                at.copy_from_slice(&b[8..]);
                [x, f64::from_le_bytes(at)]
            })
            .collect())
    }

    pub(super) fn rows(&self, name: &str) -> usize {
        self.datasets
            .get(name)
            .and_then(|object| object.shape.first().copied())
            .unwrap_or_default()
    }

    pub(super) fn table(&self, name: &str) -> R<Table> {
        let object = self.object(name)?;
        let dataset = self.file.dataset(name)?;
        let Datatype::Compound { fields, .. } = dataset.dtype() else {
            return refuse(format!("compiled dataset {name} is not a table"));
        };
        let fields = fields
            .iter()
            .map(|field| {
                let kind = kind(&field.datatype);
                let width = match &field.datatype {
                    Datatype::String {
                        size: StringSize::Fixed(size),
                        ..
                    } => *size as usize,
                    _ if kind == "u1" => 1,
                    _ => 4,
                };
                (field.name.clone(), kind, field.byte_offset as usize, width)
            })
            .collect::<Vec<_>>();
        let raw = fs::read(&object.data)?;
        if object.size == 0
            || !raw.len().is_multiple_of(object.size)
            || fields.iter().any(|f| f.2 + f.3 > object.size)
        {
            return refuse(format!("compiled table {name} has a malformed layout"));
        }
        Ok(Table {
            path: name.to_owned(),
            size: object.size,
            fields,
            raw,
        })
    }

    fn signature(&self, name: &str) -> R<String> {
        let dataset = self.file.dataset(name)?;
        Ok(match dataset.dtype() {
            Datatype::Compound { fields, .. } => fields
                .iter()
                .map(|field| format!("{}:{}", field.name, kind(&field.datatype)))
                .collect::<Vec<_>>()
                .join(","),
            datatype => kind(datatype),
        })
    }

    /// Check the complete inventory against the features the geometry text declares.
    pub(super) fn inventory(&self, text: &super::geometry_text::Geometry) -> R<()> {
        let root = format!("{AREAS}/{}", self.area);
        let count = |name: &str| self.rows(&format!("{root}/{name}"));
        let sizes = [
            ('N', count("Cells Center Coordinate")),
            ('C', text.area.points.len()),
            ('F', count("Faces Cell Indexes")),
            ('P', count("FacePoints Coordinate")),
            ('V', text.area.perimeter.len()),
        ];
        let mut expected: BTreeSet<String> = BTreeSet::new();
        let mut require = |name: String, kind: &str, shape: &str| -> R<()> {
            let object = self.object(&name)?;
            let dims: Vec<&str> = shape.split(',').collect();
            let fits = dims.len() == object.shape.len()
                && dims.iter().zip(&object.shape).all(|(dim, size)| {
                    *dim == "*"
                        || dim.parse() == Ok(*size)
                        || sizes
                            .iter()
                            .any(|(tag, n)| dim.starts_with(*tag) && n == size)
                });
            if !fits {
                return refuse(format!(
                    "compiled dataset {name} has shape {:?}, expected {shape}",
                    object.shape
                ));
            }
            let found = self.signature(&name)?;
            let same = found == kind
                || (found.split(',').count() == kind.split(',').count()
                    && found.split(',').zip(kind.split(',')).all(|(a, b)| {
                        // `*` stands for the column named after the calibration region.
                        a == b || (b == "*:f4" && a.ends_with(":f4"))
                    }));
            if !same {
                return refuse(format!(
                    "compiled dataset {name} has fields {found}, expected {kind}"
                ));
            }
            expected.insert(name);
            Ok(())
        };
        for (name, kind, shape) in SHARED_TABLES {
            require((*name).to_owned(), kind, shape)?;
        }
        for (name, kind, shape) in AREA_TABLES {
            require(format!("{root}/{name}"), kind, shape)?;
        }
        if self.release == Release::V702 {
            for (name, kind, shape) in AREA_TABLES_702 {
                require(format!("{root}/{name}"), kind, shape)?;
            }
        }
        let infiltration = format!("{root}/Infiltration");
        let held = self.groups.contains_key(&infiltration);
        // Both groups name the layer. The override hash is present without one.
        let named = ["/Geometry", root.as_str()].iter().any(|group| {
            self.groups.get(*group).is_some_and(|attrs| {
                attrs
                    .keys()
                    .any(|attr| attr.starts_with("Infiltration ") && !attr.ends_with(" Hash"))
            })
        });
        if held != named {
            return refuse(if named {
                format!(
                    "the compiled geometry names an infiltration layer but has no {infiltration}"
                )
            } else {
                format!("the compiled geometry has {infiltration} but names no infiltration layer")
            });
        }
        if held {
            for (name, kind, shape) in INFILTRATION {
                require(format!("{infiltration}/{name}"), kind, shape)?;
            }
        }
        if !text.breaklines.is_empty() {
            for (name, kind, shape) in BREAKLINE_TABLES {
                require((*name).to_owned(), kind, shape)?;
            }
        }
        if text.regions.is_some() {
            for (name, kind, shape) in REGION_TABLES {
                require(format!("{REGIONS}/{name}"), kind, shape)?;
            }
        }
        // Both internal tables come together, and only with an internal line (checked later).
        if INTERNAL_TABLES.iter().any(|(name, ..)| self.has(name)) {
            for (name, kind, shape) in INTERNAL_TABLES {
                require((*name).to_owned(), kind, shape)?;
            }
        }
        for name in self.datasets.keys() {
            if !expected.contains(name) && !synthetic(name) {
                return refuse(format!(
                    "the compiled geometry has the unknown dataset {name}"
                ));
            }
        }
        self.units(&root)?;
        self.finite(&root, text.area.points.len())?;
        self.group_inventory(text, &root)
    }

    /// The numbers were computed in the units the project declares.
    fn units(&self, root: &str) -> R<()> {
        for (name, object) in &self.datasets {
            let area_table = name.strip_prefix(root).and_then(|n| n.strip_prefix('/'));
            let wanted = UNITS
                .iter()
                .find(|(table, _)| *table == name || Some(*table) == area_table)
                .map(|(_, units)| *units);
            let same = match (&object.units, wanted) {
                (Some(found), Some(wanted)) => found == wanted,
                (found, wanted) => found.is_none() && wanted.is_none(),
            };
            if !same {
                return refuse(format!(
                    "compiled dataset {name} has Units {:?}, expected {:?} in US Customary units",
                    object.units.as_deref().unwrap_or_default(),
                    wanted.unwrap_or_default()
                ));
            }
        }
        Ok(())
    }

    /// No table holds an infinity, and none a NaN except for the minimum elevation of ghost cells
    /// and in the [`BLANK`] columns.
    /// Comparisons with NaN are false, so later checks must not meet one.
    fn finite(&self, root: &str, cells: usize) -> R<()> {
        let bottoms = format!("{root}/Cells Minimum Elevation");
        for (name, object) in &self.datasets {
            // The synthetic reach is compared by content.
            if synthetic(name) {
                continue;
            }
            let columns = object.shape.iter().skip(1).product::<usize>().max(1);
            let ghost = |at: usize| *name == bottoms && at / columns >= cells;
            let bad = match self.signature(name)?.as_str() {
                "f4" => (self.f32s(name)?.iter().enumerate())
                    .position(|(at, v)| v.is_infinite() || (v.is_nan() && !ghost(at))),
                "f8" => (self.points(name)?.iter().flatten()).position(|v| !v.is_finite()),
                fields if fields.contains(':') => {
                    self.finite_fields(name)?;
                    None
                }
                _ => None,
            };
            if let Some(row) = bad.map(|at| at / columns) {
                return refuse(format!(
                    "compiled table {name} holds a nonfinite value in row {row}"
                ));
            }
        }
        Ok(())
    }

    fn finite_fields(&self, name: &str) -> R<()> {
        let table = self.table(name)?;
        let blank = BLANK.iter().find(|(path, _)| *path == name);
        for (field, ..) in table.fields.iter().filter(|field| field.1 == "f4") {
            let may_be_blank =
                blank.is_some_and(|(_, names)| names.is_empty() || names.contains(&&**field));
            for row in 0..table.len() {
                let value = table.number(row, field)?;
                if value.is_infinite() || (value.is_nan() && !may_be_blank) {
                    return refuse(format!(
                        "compiled table {name} holds a nonfinite {field} in row {row}"
                    ));
                }
            }
        }
        Ok(())
    }

    /// The 1D tables HEC-RAS adds to every 2D-only model, by content.
    pub(super) fn synthetic_reach(&self) -> R<()> {
        let mut hash = Sha256::new();
        for (name, object) in &self.datasets {
            if !synthetic(name) || name == NODES {
                continue;
            }
            hash.update(name.as_bytes());
            hash.update(format!(
                "{}{}{:?}",
                self.signature(name)?,
                object.size,
                object.shape
            ));
            hash.update(fs::read(&object.data)?);
        }
        let found = format!("{:x}", hash.finalize());
        let wanted = match self.release {
            Release::V702 => SYNTHETIC_REACH_702,
            Release::V66 => SYNTHETIC_REACH_66,
        };
        if found == wanted {
            return Ok(());
        }
        refuse(format!(
            "the compiled synthetic-reach tables are not the 2D-only tables of {} ({found})",
            self.release.banner()
        ))
    }

    fn group_inventory(&self, text: &super::geometry_text::Geometry, root: &str) -> R<()> {
        const LAYERS: [&str; 3] = ["Infiltration", "Land Cover", "Terrain"];
        const STAMPS: [&str; 4] = ["Filename", "Layername", "File Date", "Date Last Modified"];
        let layer = |attr: &str| {
            LAYERS.iter().any(|layer| {
                attr.strip_prefix(layer)
                    .and_then(|rest| rest.strip_prefix(' '))
                    .is_some_and(|rest| STAMPS.contains(&rest))
            })
        };
        let infiltration = format!("{root}/Infiltration");
        let mut wanted: BTreeMap<&str, &[&str]> = BTreeMap::from([
            ("/", &["File Type", "File Version", "Units System"][..]),
            (
                "/Geometry",
                &[
                    "Complete Geometry",
                    "Extents",
                    "Geometry Time",
                    "SI Units",
                    "Title",
                    "Version",
                ],
            ),
            (AREAS, &[]),
            (
                root,
                &[
                    "Cell Average Size",
                    "Cell Maximum Index",
                    "Cell Maximum Size",
                    "Cell Minimum Area Fraction",
                    "Cell Minimum Size",
                    "Cell Volume Tolerance",
                    "Composite LC",
                    "Connection Profile Hash",
                    "Data Date",
                    "Extents",
                    "Face Area Conveyance Ratio",
                    "Face Area Elevation Tolerance",
                    "Face Profile Tolerance",
                    "Infiltration Override Table Hash",
                    "Laminar Depth",
                    "Manning's n",
                    "Min Face Length Ratio",
                    "Multiple Face Mann n",
                    "Property Tables LC Hash",
                    "Property Tables Last Computed",
                    "Version",
                ],
            ),
            (LINES, &[]),
            ("/Geometry/Cross Sections", &[]),
            ("/Geometry/Cross Sections/Flow Distribution", &[]),
            ("/Geometry/Cross Sections/Property Tables", &[]),
            ("/Geometry/GeomPreprocess", &[]),
            ("/Geometry/GeomPreprocess/IBC_CON", &["MSP", "NIBC"]),
            ("/Geometry/GeomPreprocess/NODE2ICS", &["NUM"]),
            ("/Geometry/GeomPreprocess/Node Info", &[]),
            (
                "/Geometry/GeomPreprocess/Reach Connections",
                &["NRCH", "NROW"],
            ),
            ("/Geometry/GeomPreprocess/Skyline", &["NROW"]),
            ("/Geometry/GeomPreprocess/Storage Areas", &[]),
            ("/Geometry/GeomPreprocess/XSEC Properties", &["ICS"]),
            (
                "/Geometry/Structures",
                &[
                    "Bridge/Culvert Count",
                    "Connection Count",
                    "Has Bridge Opening (2D)",
                    "Inline Structure Count",
                    "Lateral Structure Count",
                ],
            ),
            ("/Geometry/Structures/Property Tables", &["NRCF"]),
        ]);
        if !text.breaklines.is_empty() {
            wanted.insert(BREAKLINES, &[]);
        }
        if text.regions.is_some() {
            wanted.insert(REGIONS, &[]);
        }
        if self.groups.contains_key(&infiltration) {
            wanted.insert(&infiltration, &[]);
        }
        for (group, attrs) in &self.groups {
            let Some(required) = wanted.get(group.as_str()) else {
                return refuse(format!(
                    "the compiled geometry has the unknown group {group}"
                ));
            };
            for attr in attrs.keys() {
                let known = required.contains(&attr.as_str())
                    || match group.as_str() {
                        "/" => {
                            attr == "Projection"
                                || attr == crate::geometry_source::FAST_PREPROCESS_PRODUCER
                        }
                        "/Geometry" => layer(attr),
                        name if name == root => {
                            layer(attr)
                                || (attr == "Percent Impervious Override Table Hash"
                                    && self.release == Release::V702)
                        }
                        name => name == infiltration && layer(attr),
                    };
                if !known {
                    return refuse(format!(
                        "the compiled geometry has the unknown attribute {group} @{attr}"
                    ));
                }
            }
            if let Some(attr) = required.iter().find(|attr| !attrs.contains_key(**attr)) {
                return refuse(format!("the compiled geometry has no {group} @{attr}"));
            }
        }
        if let Some(group) = wanted
            .keys()
            .find(|group| !self.groups.contains_key(**group))
        {
            return refuse(format!("the compiled geometry has no group {group}"));
        }

        for (group, attr, value) in [
            ("/", "Units System", "US Customary"),
            ("/", "File Type", "HEC-RAS Results"),
            ("/Geometry", "Complete Geometry", "True"),
            ("/Geometry", "SI Units", "False"),
            ("/Geometry", "Title", &text.title),
            (root, "Version", "1.0"),
        ] {
            let found = self.label(group, attr)?;
            if found != value {
                return refuse(format!(
                    "compiled attribute {group} @{attr} is {found:?}, expected {value:?}"
                ));
            }
        }
        for (group, attr, value) in [
            ("/Geometry/GeomPreprocess/IBC_CON", "MSP", 0.0),
            ("/Geometry/GeomPreprocess/IBC_CON", "NIBC", 0.0),
            ("/Geometry/GeomPreprocess/NODE2ICS", "NUM", 3.0),
            ("/Geometry/GeomPreprocess/Reach Connections", "NRCH", 1.0),
            ("/Geometry/GeomPreprocess/Reach Connections", "NROW", 4.0),
            ("/Geometry/GeomPreprocess/Skyline", "NROW", 4.0),
            ("/Geometry/GeomPreprocess/XSEC Properties", "ICS", 2.0),
            ("/Geometry/Structures", "Bridge/Culvert Count", 0.0),
            ("/Geometry/Structures", "Connection Count", 0.0),
            ("/Geometry/Structures", "Has Bridge Opening (2D)", 0.0),
            ("/Geometry/Structures", "Inline Structure Count", 0.0),
            ("/Geometry/Structures", "Lateral Structure Count", 0.0),
            ("/Geometry/Structures/Property Tables", "NRCF", 0.0),
        ] {
            if self.numbers(group, attr)? != [value] {
                return refuse(format!(
                    "compiled attribute {group} @{attr} is not {value}, the 2D-only value"
                ));
            }
        }
        // Override tables have no record in the geometry text, so they must be empty.
        let hashes = [
            "Connection Profile Hash",
            "Infiltration Override Table Hash",
            "Percent Impervious Override Table Hash",
        ];
        for attr in &hashes[..if self.release == Release::V702 { 3 } else { 2 }] {
            let bytes: Vec<f64> = from_hex(EMPTY_HASH)?.into_iter().map(f64::from).collect();
            if self.numbers(root, attr)? != bytes {
                return refuse(format!(
                    "compiled attribute {root} @{attr} records an override table"
                ));
            }
        }
        Ok(())
    }
}

/// Tables of the one-reach network HEC-RAS adds to every 2D-only model.
fn synthetic(name: &str) -> bool {
    name.starts_with("/Geometry/Cross Sections/") || name.starts_with("/Geometry/GeomPreprocess/")
}

fn release(compiled: &Compiled) -> R<Release> {
    if !compiled.groups.contains_key("/") {
        return refuse("the compiled geometry has no root attributes");
    }
    let banner = compiled.label("/", "File Version")?;
    let version = compiled.label("/Geometry", "Version")?;
    for release in [Release::V702, Release::V66] {
        if banner == release.banner() {
            if version == release.geometry_version() {
                return Ok(release);
            }
            return refuse(format!(
                "compiled geometry version {version:?} does not belong to {banner}"
            ));
        }
    }
    refuse(format!(
        "the compiled geometry is from {banner:?}; expected {} or {}",
        Release::V702.banner(),
        Release::V66.banner()
    ))
}
