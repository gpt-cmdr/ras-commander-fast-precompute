//! Meteorology for the qualified English-unit 6.6 DSS7 precipitation profiles.

use crate::{
    Encoder, F32, I32, R, dataset, dss7_grid, dss7_weights, group, invalid, source::ProjectSources,
};
use serde_json::{Value, json};
use std::fs;

const METEOROLOGY: &str = "/Event Conditions/Meteorology";
const PRECIPITATION: &str = "/Event Conditions/Meteorology/Precipitation";
const RAIN_PAYLOADS: &str = "rain-dss7";
const F64: &str = "030011203f000800000000004000340b0034ff030000";
const S22: &str = "03001300000016000000";
const METEOROLOGY_ATTRIBUTES: &str = concat!(
    "0300160200004a0000005661726961626c650000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000130000002000000047726f75700000002000",
    "000000000000000000000000000000000000000000000000000000000000130000002a000000"
);
fn file_dataset(name: &str, payload: &str, data_type: &str, size: usize, shape: &[usize]) -> Value {
    dataset(
        json!({
            "name": name, "data": format!("{RAIN_PAYLOADS}/{payload}"), "dtype_hex": data_type,
            "size": size, "shape": shape,
        }),
        vec![],
    )
}

fn scalar_f64(encoder: &mut Encoder<'_>, name: &str, value: f64) -> R<Value> {
    encoder.data(name, None, F64, 8, &value.to_le_bytes())
}

// Large interpolation vectors are repeatedly halved to fit a 1 MiB chunk.
// The two-column offset/count table uses a whole number of complete rows.
fn chunk_length(mut count: usize) -> usize {
    while count > 262_144 {
        count = count.div_ceil(2);
    }
    count
}

pub(crate) fn append(
    encoder: &mut Encoder<'_>,
    schema: &mut Value,
    sources: &ProjectSources,
) -> R<()> {
    if !sources.english
        || sources.sediment_active
        || sources.plan_number != "01"
        || sources.geometry_number != "01"
    {
        return Err(invalid(
            "6.6 precipitation requires a qualified English-unit p01/g01 hydraulic profile",
        )
        .into());
    }
    let payloads = encoder.dir.join(RAIN_PAYLOADS);
    fs::create_dir(&payloads)?;
    let (selection, event) = dss7_grid::write_event(sources, &payloads, true)?;
    let grid = &event["grid"];
    let dimension = |value: &Value| -> R<usize> {
        Ok(usize::try_from(
            value
                .as_u64()
                .ok_or_else(|| invalid("missing grid dimension"))?,
        )?)
    };
    let coordinate = |key: &str| -> R<f64> {
        grid[key]
            .as_f64()
            .filter(|v| v.is_finite())
            .ok_or_else(|| invalid("missing grid coordinate").into())
    };
    let width = dimension(&grid["cols"])?;
    let height = dimension(&grid["rows"])?;
    let row_count = dimension(&event["intervals"])?;
    let projection = grid["projection"]
        .as_str()
        .ok_or_else(|| invalid("missing precipitation projection"))?;
    let ratio = selection
        .ratio
        .ok_or_else(|| invalid("expected explicit precipitation ratio"))?;
    let weights_path = payloads.join("weights");
    fs::create_dir(&weights_path)?;
    let weights = dss7_weights::export_legacy66(&sources.geometry_hdf, grid, &weights_path)?;
    fs::write(
        payloads.join("values-fill.bin"),
        0xffc0_0000u32.to_le_bytes(),
    )?;
    let attrs = vec![
        encoder.string("DSS Filename", &[&selection.authored_filename], false)?,
        encoder.string("DSS Pathname", &[&selection.representative_pathname], false)?,
        encoder.string("Data Type", &["per-cum"], false)?,
        encoder.data(
            "Interpolation Method",
            None,
            "03001300000001000000",
            1,
            &[0],
        )?,
        encoder.string("Mode", &["Gridded"], false)?,
        encoder.string("Projection", &[projection], false)?,
        scalar_f64(encoder, "Raster Cellsize", coordinate("spacing")?)?,
        encoder.i32s("Raster Cols", &[i32::try_from(width)?], false)?,
        scalar_f64(encoder, "Raster Left", coordinate("left")?)?,
        encoder.i32s("Raster Rows", &[i32::try_from(height)?], false)?,
        scalar_f64(encoder, "Raster Top", coordinate("top")?)?,
        encoder.f32s("Ratio", &[ratio], None)?,
        encoder.string("Source", &["DSS"], false)?,
        encoder.string("Units", &["in"], false)?,
    ];

    let area = weights["area"]
        .as_str()
        .ok_or_else(|| invalid("missing grid area"))?;
    let area_group = format!("{PRECIPITATION}/2D Flow Areas/{area}");

    let groups = schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing HDF groups"))?;
    if groups.iter().any(|item| {
        item["name"]
            .as_str()
            .is_some_and(|name| name.starts_with(METEOROLOGY))
    }) {
        return Err(invalid("meteorology groups already exist in the HDF schema").into());
    }
    groups.extend([
        group(METEOROLOGY, vec![]),
        group(PRECIPITATION, attrs),
        group(&format!("{PRECIPITATION}/2D Flow Areas"), vec![]),
        group(&area_group, vec![]),
    ]);
    let arrays = schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing HDF datasets"))?;

    let mut met = [0u8; 74];
    met[..13].copy_from_slice(b"Precipitation");
    met[32..].copy_from_slice(PRECIPITATION.trim_start_matches('/').as_bytes());
    let mut metadata = dataset(
        encoder.data(
            &format!("{METEOROLOGY}/Attributes"),
            Some(vec![1]),
            METEOROLOGY_ATTRIBUTES,
            74,
            &met,
        )?,
        vec![],
    );
    metadata["max_shape"] = json!([u64::MAX]);
    arrays.push(metadata);

    arrays.push(file_dataset(
        &format!("{PRECIPITATION}/Timestamp"),
        "timestamps.s22",
        S22,
        22,
        &[row_count],
    ));
    let cols = width
        .checked_mul(height)
        .ok_or_else(|| invalid("precipitation grid overflow"))?;
    let mut grid_values = file_dataset(
        &format!("{PRECIPITATION}/Values"),
        "values.f32le",
        F32,
        4,
        &[row_count, cols],
    );
    grid_values["chunks"] = json!([10, cols]);
    grid_values["max_shape"] = json!([u64::MAX, u64::MAX]);
    grid_values["fill"] = json!(format!("{RAIN_PAYLOADS}/values-fill.bin"));
    arrays.push(grid_values);

    for (kind, stem) in [("Cell", "cell"), ("Face", "face")] {
        let count = dimension(&weights[stem]["count"])?;
        let packed = count
            .checked_mul(4)
            .ok_or_else(|| invalid("grid point count overflow"))?;
        for (name, data_type, shape, chunks) in [
            ("Indexes", I32, vec![packed], vec![chunk_length(packed)]),
            ("Info", I32, vec![count, 2], vec![count.min(131_072), 2]),
            ("Weights", F32, vec![packed], vec![chunk_length(packed)]),
        ] {
            let payload = weights[stem][name]["path"]
                .as_str()
                .ok_or_else(|| invalid("missing interpolation payload path"))?;
            let mut item = file_dataset(
                &format!("{area_group}/{kind} {name}"),
                &format!("weights/{payload}"),
                data_type,
                4,
                &shape,
            );
            item["chunks"] = json!(chunks);
            arrays.push(item);
        }
    }
    Ok(())
}

#[test]
fn legacy_66_interpolation_chunks_fit_one_mib() {
    assert_eq!(chunk_length(262_144), 262_144);
    assert_eq!(chunk_length(262_145), 131_073);
    assert_eq!(chunk_length(1_048_579), 131_073);
}
