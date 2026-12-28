//! Cell and face interpolation for the qualified Texas DSS7 grids.

use crate::R;
use crate::geometry_source::{cell_count, compound, error, trim_field};
use hdf5_reader::{H5Type, Hdf5File};
use serde_json::{Value, json};
use std::{
    f64::consts::FRAC_PI_2,
    fs::File,
    io::{BufWriter, Write},
    path::Path,
};

const AREAS: &str = "/Geometry/2D Flow Areas";
const SEMIMAJOR_M: f64 = 6_378_137.0;
const FLATTENING: f64 = 1.0 / 298.257222101;
const ES: f64 = 2.0 * FLATTENING - FLATTENING * FLATTENING;
const US_SURVEY_FOOT_M: f64 = 1200.0 / 3937.0;

const SOURCE_WKT_PREFIX: &str = concat!(
    "PROJCS[\"NAD_1983_StatePlane_Texas_South_Central_FIPS_4204_Feet\",",
    "GEOGCS[\"GCS_North_American_1983\",DATUM[\"D_North_American_1983\",",
    "SPHEROID[\"GRS_1980\",6378137.0,298.257222101]],",
    "PRIMEM[\"Greenwich\",0.0],UNIT[\"Degree\",0.0174532925199433]],",
    "PROJECTION[\"Lambert_Conformal_Conic\"],"
);
const GRID_WKT: &str = concat!(
    "GEOGCS[\"NAD83\",DATUM[\"North_American_Datum_1983\",",
    "SPHEROID[\"GRS 1980\",6378137,298.257222101004,AUTHORITY[\"EPSG\",\"7019\"]],",
    "AUTHORITY[\"EPSG\",\"6269\"]],PRIMEM[\"Greenwich\",0],",
    "UNIT[\"degree\",0.0174532925199433,AUTHORITY[\"EPSG\",\"9122\"]],",
    "AXIS[\"Latitude\",NORTH],AXIS[\"Longitude\",EAST],AUTHORITY[\"EPSG\",\"4269\"]]"
);

struct Lambert {
    exponent: f64,
    constant: f64,
    origin_radius: f64,
    central_meridian: f64,
    easting_m: f64,
    northing_m: f64,
    eccentricity: f64,
    legacy_66: bool,
}

fn normalized_wkt_number(value: f64) -> R<f64> {
    if !value.is_finite() {
        return Err(error("nonfinite DSS7 projection parameter").into());
    }
    // Legacy GDAL WKT2 and PROJ pipeline serialization use 15 significant digits.
    Ok(format!("{value:.14e}").parse()?)
}

impl Lambert {
    fn from_wkt(wkt: &str, legacy_66: bool) -> R<Self> {
        let (parameters, feet) = wkt
            .trim()
            .strip_prefix(SOURCE_WKT_PREFIX)
            .and_then(|tail| tail.strip_suffix("]]"))
            .and_then(|tail| tail.rsplit_once(",UNIT[\"Foot_US\","))
            .ok_or_else(|| error("unsupported source WKT for DSS7 weights"))?;
        let feet = normalized_wkt_number(feet.parse()?)?;
        let mut fields = parameters
            .strip_suffix(']')
            .ok_or_else(|| error("incomplete Lambert parameter list"))?
            .split("],");
        let parameter_names = [
            "False_Easting",
            "False_Northing",
            "Central_Meridian",
            "Standard_Parallel_1",
            "Standard_Parallel_2",
            "Latitude_Of_Origin",
        ];
        let mut parameters = [0.0; 6];
        for (name, value) in parameter_names.into_iter().zip(&mut parameters) {
            let item = fields
                .next()
                .and_then(|item| item.strip_prefix("PARAMETER[\""))
                .and_then(|item| item.split_once("\","))
                .filter(|(actual, _)| *actual == name)
                .ok_or_else(|| error(format!("expected Lambert parameter {name}")))?;
            *value = normalized_wkt_number(item.1.parse()?)?;
        }
        let [easting, northing, meridian, first, second, origin] = parameters;
        if fields.next().is_some()
            || feet != normalized_wkt_number(US_SURVEY_FOOT_M)?
            || parameters
                != [
                    1_968_500.0,
                    13_123_333.3333333,
                    -99.0,
                    28.3833333333333,
                    30.2833333333333,
                    27.8333333333333,
                ]
        {
            return Err(error(
                "DSS7 weights require the qualified NAD83 Texas South Central definition",
            )
            .into());
        }

        let eccentricity = ES.sqrt();
        let (first, second, origin) =
            (first.to_radians(), second.to_radians(), origin.to_radians());
        let scale = |latitude: f64| {
            let sine = latitude.sin();
            latitude.cos() / (1.0 - ES * sine * sine).sqrt()
        };
        let isometric_t = |latitude: f64| {
            let esin = eccentricity * latitude.sin();
            let ratio = ((1.0 - esin) / (1.0 + esin)).powf(0.5 * eccentricity);
            (0.5 * (FRAC_PI_2 - latitude)).tan() / ratio
        };
        let m = scale(first);
        let t = isometric_t(first);
        let exponent = (m / scale(second)).ln() / (t / isometric_t(second)).ln();
        let constant = m * t.powf(-exponent) / exponent;
        Ok(Self {
            exponent,
            constant,
            origin_radius: constant * isometric_t(origin).powf(exponent),
            central_meridian: meridian.to_radians(),
            // The projected offsets are serialized a second time in metres.
            easting_m: normalized_wkt_number(easting * feet)?,
            northing_m: normalized_wkt_number(northing * feet)?,
            eccentricity,
            legacy_66,
        })
    }

    fn inverse(&self, [x, y]: [f64; 2]) -> R<[f64; 2]> {
        let inverse_axis = 1.0 / SEMIMAJOR_M;
        let x = (x * US_SURVEY_FOOT_M - self.easting_m) * inverse_axis;
        let y = self.origin_radius - (y * US_SURVEY_FOOT_M - self.northing_m) * inverse_axis;
        // The 6.6 projection uses a fused northing square and sum.
        // Rounding the products independently can change the last bit of
        // a bilinear weight, especially near raster-cell centers.
        let radius = if self.legacy_66 {
            y.mul_add(y, x * x).sqrt()
        } else {
            x.hypot(y)
        };
        let t = (radius / self.constant).powf(1.0 / self.exponent);
        let mut latitude = FRAC_PI_2 - 2.0 * t.atan();
        for _ in 0..15 {
            let esin = self.eccentricity * latitude.sin();
            let ratio = ((1.0 - esin) / (1.0 + esin)).powf(0.5 * self.eccentricity);
            let change = FRAC_PI_2 - 2.0 * (t * ratio).atan() - latitude;
            latitude += change;
            if change.abs() <= 1.0e-10 {
                // The Texas cone is in the positive northing half-plane.
                // Preserve the legacy rounding of the quotient before atan.
                let angle = if self.legacy_66 && y > 0.0 {
                    (x / y).atan()
                } else {
                    x.atan2(y)
                };
                let longitude = angle / self.exponent + self.central_meridian;
                return Ok([longitude.to_degrees(), latitude.to_degrees()]);
            }
        }
        Err(error("DSS7 inverse Lambert latitude did not converge").into())
    }
}

struct Raster {
    columns: usize,
    rows: usize,
    left: f64,
    top: f64,
    spacing: f64,
}

impl Raster {
    fn from_layout(layout: &Value) -> R<Self> {
        if layout["projection"].as_str() != Some(GRID_WKT) {
            return Err(error("unsupported DSS7 raster projection for weights").into());
        }
        let dimension = |name: &str| -> R<usize> {
            let value = layout[name]
                .as_u64()
                .ok_or_else(|| error(format!("missing DSS7 grid dimension {name}")))?;
            Ok(usize::try_from(value)?)
        };
        let coordinate = |name: &str| -> R<f64> {
            layout[name]
                .as_f64()
                .filter(|value| value.is_finite())
                .ok_or_else(|| error(format!("invalid DSS7 grid coordinate {name}")).into())
        };
        let columns = dimension("cols")?;
        let rows = dimension("rows")?;
        let spacing = coordinate("spacing")?;
        if columns < 2
            || rows < 2
            || columns
                .checked_mul(rows)
                .is_none_or(|size| size > i32::MAX as usize)
            || spacing <= 0.0
        {
            return Err(error("invalid DSS7 raster dimensions or cell spacing").into());
        }
        Ok(Self {
            columns,
            rows,
            left: coordinate("left")?,
            top: coordinate("top")?,
            spacing,
        })
    }

    fn interpolate(&self, [x, y]: [f64; 2]) -> R<([i32; 4], [f32; 4])> {
        let column = ((x - self.left) / self.spacing - 0.5).floor();
        let row = ((self.top - y) / self.spacing - 0.5).floor();
        if !(0.0..=(self.columns - 2) as f64).contains(&column)
            || !(0.0..=(self.rows - 2) as f64).contains(&row)
        {
            return Err(error("DSS7 interpolation point lies outside the raster interior").into());
        }
        let base = i32::try_from(row as usize * self.columns + column as usize)?;
        let columns = i32::try_from(self.columns)?;

        // Calculating each center independently retains its f64 rounding and
        // the effective Jacobian for this angular raster.
        let left = self.left + (column + 0.5) * self.spacing;
        let right = self.left + (column + 1.5) * self.spacing;
        let top = self.top - (row + 0.5) * self.spacing;
        let bottom = self.top - (row + 1.5) * self.spacing;
        let mut u = 0.0;
        let mut v = 0.0;
        for _ in 0..=1000 {
            let [tl, tr, br, bl] = shape_coefficients(u, v);
            let estimated_x = 0.25 * (tl * left + tr * right + br * right + bl * left);
            let estimated_y = 0.25 * (tl * top + tr * top + br * bottom + bl * bottom);
            let dx_du = (1.0 - v) * 0.25 * (right - left) + (1.0 + v) * 0.25 * (right - left);
            let dy_dv = (1.0 - u) * 0.25 * (bottom - top) + (1.0 + u) * 0.25 * (bottom - top);
            let determinant = dx_du * dy_dv;
            let du = (x - estimated_x) * dy_dv / determinant;
            let dv = dx_du * (y - estimated_y) / determinant;
            u += du;
            v += dv;
            if du.abs() < 1.0e-6 && dv.abs() < 1.0e-6 {
                let [tl, tr, br, _] = shape_coefficients(u, v).map(|value| 0.25 * value);
                let bl = 1.0 - tl - tr - br;
                return Ok((
                    [base, base + 1, base + columns, base + columns + 1],
                    [tl as f32, tr as f32, bl as f32, br as f32],
                ));
            }
        }
        Err(error("DSS7 raster interpolation did not converge").into())
    }
}

fn shape_coefficients(u: f64, v: f64) -> [f64; 4] {
    let uv = u * v;
    [
        1.0 - u - v + uv,
        1.0 + u - v - uv,
        1.0 + u + v + uv,
        1.0 - u + v - uv,
    ]
}

fn mesh_pairs<T: H5Type + Copy>(file: &Hdf5File, area: &str, name: &str) -> R<Vec<[T; 2]>> {
    let data = file.dataset(&format!("{AREAS}/{area}/{name}"))?;
    if !matches!(data.shape(), [_, 2]) {
        return Err(error(format!("invalid DSS7 mesh dataset shape for {name}")).into());
    }
    let values = data.read_array::<T>()?;
    let flat = values
        .as_slice()
        .ok_or_else(|| error(format!("noncontiguous DSS7 mesh dataset {name}")))?;
    Ok(flat.as_chunks::<2>().0.to_vec())
}

fn face_midpoint(points: &[[f64; 2]], [start, end]: [i32; 2]) -> R<[f64; 2]> {
    let locate = |index| -> R<[f64; 2]> {
        points
            .get(usize::try_from(index)?)
            .copied()
            .ok_or_else(|| error("DSS7 face references a missing geometry point").into())
    };
    let [x0, y0] = locate(start)?;
    let [x1, y1] = locate(end)?;
    Ok([(x0 + x1) * 0.5, (y0 + y1) * 0.5])
}

struct Weights {
    info: Vec<[i32; 2]>,
    indexes: Vec<[i32; 4]>,
    weights: Vec<[f32; 4]>,
}

impl Weights {
    fn compile(
        points: impl ExactSizeIterator<Item = R<[f64; 2]>>,
        projection: &Lambert,
        raster: &Raster,
    ) -> R<Self> {
        let len = points.len();
        if len == 0 || len > i32::MAX as usize / 4 {
            return Err(error("invalid DSS7 interpolation point count").into());
        }
        let mut data = Self {
            info: Vec::with_capacity(len),
            indexes: Vec::with_capacity(len),
            weights: Vec::with_capacity(len),
        };
        for (row, point) in points.enumerate() {
            let (indexes, weights) = raster.interpolate(projection.inverse(point?)?)?;
            data.info.push([i32::try_from(row * 4)?, 4]);
            data.indexes.push(indexes);
            data.weights.push(weights);
        }
        Ok(data)
    }

    fn export(&self, output: &Path, label: &str) -> R<Value> {
        let name = |suffix| format!("{label}-{suffix}.bin");
        let mut info = BufWriter::new(File::create(output.join(name("info")))?);
        let mut indexes = BufWriter::new(File::create(output.join(name("indexes")))?);
        let mut weights = BufWriter::new(File::create(output.join(name("weights")))?);
        for value in self.info.iter().flatten().copied() {
            info.write_all(&value.to_le_bytes())?;
        }
        for value in self.indexes.iter().flatten().copied() {
            indexes.write_all(&value.to_le_bytes())?;
        }
        for value in self.weights.iter().flatten().copied() {
            weights.write_all(&value.to_le_bytes())?;
        }
        info.flush()?;
        indexes.flush()?;
        weights.flush()?;
        let count = self.info.len();
        Ok(json!({
            "count": count,
            "Info": {"path": name("info"), "dtype": "<i4", "shape": [count, 2]},
            "Indexes": {"path": name("indexes"), "dtype": "<i4", "shape": [count * 4]},
            "Weights": {"path": name("weights"), "dtype": "<f4", "shape": [count * 4]}
        }))
    }
}

fn compile(geometry: &Path, layout: &Value, legacy_66: bool) -> R<(String, Weights, Weights)> {
    let raster = Raster::from_layout(layout)?;
    let file = Hdf5File::open(geometry)?;
    let projection = file.root_group()?.attribute("Projection")?;
    let projection = Lambert::from_wkt(trim_field(&projection.raw_data)?, legacy_66)?;

    let attrs = file.dataset(&format!("{AREAS}/Attributes"))?;
    if !matches!(attrs.shape(), [1]) {
        return Err(error("DSS7 interpolation requires exactly one authored 2D flow area").into());
    }
    let (width, offset, name_len) = compound(&attrs, "Name")?;
    let raw = attrs.read_raw_bytes()?;
    if raw.len() != width {
        return Err(error("invalid DSS7 flow area attributes").into());
    }
    let area = trim_field(&raw[offset..offset + name_len])?;
    if area.is_empty() || area.contains('/') {
        return Err(error("invalid DSS7 flow area name").into());
    }

    let centers = mesh_pairs::<f64>(&file, area, "Cells Center Coordinate")?;
    let physical = cell_count(&file, area)?;
    let physical_centers = centers
        .get(..physical)
        .ok_or_else(|| error("DSS7 physical cell count exceeds geometry centers"))?;
    let cells = Weights::compile(
        physical_centers.iter().copied().map(Ok),
        &projection,
        &raster,
    )?;
    let points = mesh_pairs::<f64>(&file, area, "FacePoints Coordinate")?;
    let faces = mesh_pairs::<i32>(&file, area, "Faces FacePoint Indexes")?;
    let faces = Weights::compile(
        faces.into_iter().map(|face| face_midpoint(&points, face)),
        &projection,
        &raster,
    )?;
    Ok((area.to_owned(), cells, faces))
}

/// Write the source-derived arrays into a caller-owned prepublication directory.
pub(crate) fn export(geometry: &Path, grid: &Value, destination: &Path) -> R<Value> {
    export_for_release(geometry, grid, destination, false)
}

pub(crate) fn export_legacy66(geometry: &Path, grid: &Value, destination: &Path) -> R<Value> {
    export_for_release(geometry, grid, destination, true)
}

fn export_for_release(
    geometry: &Path,
    grid: &Value,
    destination: &Path,
    legacy_66: bool,
) -> R<Value> {
    let (area, cells, faces) = compile(geometry, grid, legacy_66)?;
    Ok(json!({
        "area": area,
        "cell": cells.export(destination, "cell")?,
        "face": faces.export(destination, "face")?
    }))
}
