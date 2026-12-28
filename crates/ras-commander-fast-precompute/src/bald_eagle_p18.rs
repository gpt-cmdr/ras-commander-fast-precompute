//! Source-derived artifacts for the authored Bald Eagle two-area g11 connection.

use crate::{
    CONDITIONS, Encoder, I32, R, bald_eagle_g01::Release, bald_eagle_g01_x, bald_eagle_plan,
    bald_eagle_sidecar, breach, dataset, event_date, external_faces, geometry_source, group,
    invalid, invoke_writer, junction_hdf, parse_dates, read_series, series_rows, sidecar::Sidecars,
    source::ProjectSources, stage_publication, value, weise_plan,
};
use hdf5_reader::Hdf5File;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::{fs, path::Path};

pub(crate) const PROFILE: &str = "bald-eagle-7.0.2-g11-p18";

const STRUCTURES: &str = "/Geometry/Structures";
const REACH: &str = "/Geometry/GeomPreprocess/Reach Connections";
const F64: &str = "030011203f000800000000004000340b0034ff030000";

fn records<'a>(text: &'a str, key: &'a str) -> impl Iterator<Item = &'a str> {
    text.lines()
        .filter_map(|line| line.split_once('='))
        .filter_map(move |(name, data)| (name.trim() == key).then_some(data.trim()))
}

pub(crate) fn connection(geometry: &str) -> R<(&str, [&str; 2], &str)> {
    let mut areas = Vec::new();
    for area in geometry.split("\nStorage Area=").skip(1) {
        if value(area, "Storage Area Is2D")? != "-1" {
            return Err(invalid("p18 component requires two authored 2D areas").into());
        }
        let (name, _) = area
            .split_once(',')
            .ok_or_else(|| invalid("missing 2D area identifier"))?;
        areas.push(name.trim());
    }
    let areas: [&str; 2] = areas
        .try_into()
        .map_err(|_| invalid("p18 component requires exactly two 2D areas"))?;
    let [connection] = geometry
        .split("\nConnection=")
        .skip(1)
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| invalid("expected one authored connection"))?;
    let (name, _) = connection
        .split_once(',')
        .ok_or_else(|| invalid("expected connection name"))?;
    let upstream = value(connection, "Connection Up SA")?;
    let downstream = value(connection, "Connection Dn SA")?;
    if upstream == downstream
        || !areas.contains(&upstream)
        || !areas.contains(&downstream)
        || records(geometry, "River Reach").next().is_some()
        || value(connection, "Conn Routing Type")? != "2"
    {
        return Err(
            invalid("expected a weir/gate connection between the distinct 2D areas").into(),
        );
    }
    Ok((name.trim(), areas, connection))
}

fn table_fields<'a>(text: &'a str, key: &str, width: usize) -> R<Vec<&'a str>> {
    let mut lines = text.lines();
    let count: usize = lines
        .find_map(|line| {
            let (name, item) = line.split_once('=')?;
            (name.trim() == key).then_some(item.trim())
        })
        .ok_or_else(|| invalid(key))?
        .parse()?;
    let fields = count
        .checked_mul(2)
        .filter(|&count| count > 0)
        .ok_or_else(|| invalid("invalid paired geometry record count"))?;
    let mut result = Vec::with_capacity(fields);
    for line in lines {
        if line.contains('=') || line.trim().is_empty() || !line.is_ascii() {
            break;
        }
        for item in line.as_bytes().chunks(width) {
            result.push(std::str::from_utf8(item)?.trim());
        }
        if result.len() >= fields {
            break;
        }
    }
    if result.len() != fields {
        return Err(invalid("paired geometry record count mismatch").into());
    }
    Ok(result)
}

fn matrix(encoder: &mut Encoder<'_>, path: &str, values: &[i32], columns: usize) -> R<Value> {
    let raw = values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect::<Vec<_>>();
    encoder.data(
        path,
        Some(vec![values.len() / columns, columns]),
        I32,
        4,
        &raw,
    )
}

fn connection_fields(name: &str, connection: &str) -> R<Value> {
    let upstream = value(connection, "Connection Up SA")?;
    let downstream = value(connection, "Connection Dn SA")?;
    let overflow = match value(connection, "Conn OverFlow Method 2D")? {
        "True" => 1,
        "False" => 0,
        _ => return Err(invalid("invalid 2D overflow flag").into()),
    };
    if value(connection, "Conn Weir Is Ogee")? != "-1" {
        return Err(invalid("p18 component requires an ogee weir").into());
    }
    let mut fields = json!({
        "Type": "Connection",
        "Mode": "Weir/Gate/Culverts",
        "Connection": name,
        "Groupname": format!("{upstream} to {downstream}, {name}"),
        "US Type": "2D",
        "US SA/2D": upstream,
        "DS Type": "2D",
        "DS SA/2D": downstream,
        "Weir Shape": "Ogee",
        "Use 2D for Overflow": overflow,
    });
    for (field, key) in [
        ("Weir Width", "Conn Weir WD"),
        ("Weir Coef", "Conn Weir Coef"),
        ("Weir Design EG Head", "Conn Weir Design EG"),
        ("Weir Design Spillway HT", "Conn Weir Design HT"),
        ("Linear Routing Positive Coef", "Conn Simple Spill Pos Coef"),
        ("Linear Routing Negative Coef", "Conn Simple Spill Neg Coef"),
    ] {
        let value: f32 = value(connection, key)?.parse()?;
        if !value.is_finite() {
            return Err(invalid("nonfinite connection field").into());
        }
        fields[field] = json!(value);
    }
    Ok(fields)
}

fn geometry_arrays(encoder: &mut Encoder<'_>, connection: &str, arrays: &mut Vec<Value>) -> R<()> {
    let centerline = table_fields(connection, "Connection Line", 16)?
        .into_iter()
        .map(str::parse::<f64>)
        .collect::<Result<Vec<_>, _>>()?;
    let profile = table_fields(connection, "Conn Weir SE", 8)?
        .into_iter()
        .map(str::parse::<f32>)
        .collect::<Result<Vec<_>, _>>()?;
    if centerline.len() < 4
        || profile.len() < 4
        || centerline.iter().any(|n| !n.is_finite())
        || profile.iter().any(|n| !n.is_finite())
        || profile
            .as_chunks::<2>()
            .0
            .windows(2)
            .any(|p| p[0][0] > p[1][0])
    {
        return Err(
            invalid("invalid authored weir centerline or station/elevation profile").into(),
        );
    }
    let coordinate_bytes = centerline
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect::<Vec<_>>();
    let points = centerline.len() / 2;
    let count = i32::try_from(points)?;
    let element = |suffix: &str| format!("{STRUCTURES}/{suffix}");
    let data = matrix(encoder, &element("Centerline Info"), &[0, count, 0, 1], 4)?;
    arrays.push(dataset(
        data,
        vec![
            encoder.string(
                "Column",
                &[
                    "Point Starting Index",
                    "Point Count",
                    "Part Starting Index",
                    "Part Count",
                ],
                true,
            )?,
            encoder.string("Feature Type", &["Polyline"], false)?,
            encoder.string("Row", &["Feature"], false)?,
        ],
    ));
    let data = matrix(encoder, &element("Centerline Parts"), &[0, count], 2)?;
    arrays.push(dataset(
        data,
        vec![
            encoder.string("Column", &["Point Starting Index", "Point Count"], true)?,
            encoder.string("Row", &["Part"], false)?,
        ],
    ));
    let data = encoder.data(
        &element("Centerline Points"),
        Some(vec![points, 2]),
        F64,
        8,
        &coordinate_bytes,
    )?;
    arrays.push(dataset(
        data,
        vec![
            encoder.string("Column", &["X", "Y"], true)?,
            encoder.string("Row", &["Points"], false)?,
        ],
    ));
    arrays.push(dataset(
        encoder.f32s(
            &element("Profile Data"),
            &profile,
            Some(vec![profile.len() / 2, 2]),
        )?,
        vec![],
    ));
    Ok(())
}

fn reach_connections(
    encoder: &mut Encoder<'_>,
    areas: [&str; 2],
    arrays: &mut Vec<Value>,
) -> R<Value> {
    // The pinned 7.0.1 two-area, one-weir layout uses one synthetic reach
    // with cross sections 1 and 2. Its solver rows also include both areas.
    let start = arrays.len();
    let synthetic_sections = 2;
    let total_rows = synthetic_sections + i32::try_from(areas.len())?;
    for (key, data) in [
        ("ICSD", synthetic_sections),
        ("ICSU", 1),
        ("IDSTYP", 0),
        ("IUSTYP", 0),
        ("NNDCON", 0),
        ("NNUCON", 0),
    ] {
        arrays.push(encoder.i32s(&format!("{REACH}/{key}"), &[data], true)?);
    }
    for key in ["IRDCON", "IRUCON", "NDCON", "NUCON"] {
        arrays.push(matrix(encoder, &format!("{REACH}/{key}"), &[0; 5], 5)?);
    }
    for key in ["QSIGND", "QSIGNU"] {
        arrays.push(encoder.f32s(&format!("{REACH}/{key}"), &[0.0; 5], Some(vec![1, 5]))?);
    }
    for item in &mut arrays[start..] {
        item["attrs"] = json!([]);
    }
    Ok(group(
        REACH,
        vec![
            encoder.i32s("NRCH", &[1], false)?,
            encoder.i32s("NROW", &[total_rows], false)?,
        ],
    ))
}

pub(crate) fn boundary_arrays(
    encoder: &mut Encoder<'_>,
    plan: &str,
    flow: &str,
    areas: [&str; 2],
    arrays: &mut Vec<Value>,
    compiled: Option<&Hdf5File>,
) -> R<()> {
    let (start, end) = parse_dates(plan)?;
    let mut bindings = BTreeMap::new();
    if let Some(file) = compiled {
        for area in areas {
            bindings.insert(area, external_faces::read_clipped(file, area)?);
        }
    }
    let mut names = std::collections::BTreeSet::new();
    let mut flow_count = 0;
    let mut gate_count = 0;
    for boundary in flow.split("\nBoundary Location=").skip(1) {
        let (location, settings) = boundary
            .split_once('\n')
            .ok_or_else(|| invalid("missing boundary settings"))?;
        let parts: Vec<_> = location.split(',').map(str::trim).collect();
        if let ["", "", "", "", name, "", "", ""] = parts.as_slice()
            && !name.is_empty()
            && settings.starts_with("Gate Name=")
        {
            gate_count += 1;
            continue;
        }
        let ["", "", "", "", "", area, "", name] = parts.as_slice() else {
            return Err(invalid("unexpected boundary location in p18 component").into());
        };
        let area_index = areas
            .iter()
            .position(|candidate| candidate == area)
            .ok_or_else(|| invalid("boundary names an unknown 2D area"))?;
        if name.is_empty() || !names.insert((*area, *name)) {
            return Err(invalid("empty or duplicate 2D boundary name").into());
        }
        let node = if let Some(file) = compiled {
            geometry_source::area_node(file, area)?
        } else {
            i32::try_from(area_index + 1)?
        };
        let mut attrs = vec![
            encoder.string("2D Flow Area", &[area], false)?,
            encoder.string("BC Line", &[name], false)?,
            encoder.string("Check TW Stage", &["False"], false)?,
            encoder.i32s("Node Index", &[node], false)?,
        ];
        if compiled.is_some() {
            let bind = bindings
                .get_mut(area)
                .and_then(|items| items.remove(*name))
                .ok_or_else(|| invalid("missing g11 external face binding"))?;
            attrs.extend([
                encoder.i32s("Face Indexes", &bind.faces, true)?,
                encoder.i32s("Face Point Indexes", &bind.points, true)?,
                encoder.f32s(
                    "Face Fraction",
                    &bind.fractions,
                    Some(vec![bind.fractions.len()]),
                )?,
            ]);
        }
        let has_flow = records(settings, "Flow Hydrograph").next().is_some();
        let (kind, rows, shape) = if has_flow {
            flow_count += 1;
            if value(settings, "Interval")? != "1HOUR"
                || value(settings, "Use DSS")? != "False"
                || value(settings, "Use Fixed Start Time")? != "False"
                || value(settings, "Is Critical Boundary")? != "False"
            {
                return Err(invalid("unsupported p18 hydrograph settings").into());
            }
            let slope: f32 = value(settings, "Flow Hydrograph Slope")?.parse()?;
            let series = read_series(settings, "Flow Hydrograph")?;
            if !slope.is_finite() || slope <= 0.0 || series.iter().any(|n| !n.is_finite()) {
                return Err(invalid("invalid hydrograph slope or discharge").into());
            }
            let rows = series_rows(&series, 60, (end - start).num_seconds())?;
            let count = rows.len() / 2;
            attrs.extend([
                encoder.string("Data Type", &["INST-VAL"], false)?,
                encoder.string("Start Date", &[&event_date(start)], false)?,
                encoder.string("End Date", &[&event_date(end)], false)?,
                encoder.string("Interval", &["Days"], false)?,
                encoder.f32s("EG Slope For Distributing Flow", &[slope], None)?,
            ]);
            ("Flow Hydrographs", rows, vec![count, 2])
        } else {
            let slope: f32 = value(settings, "Friction Slope")?.parse()?;
            if !slope.is_finite() || slope <= 0.0 {
                return Err(invalid("invalid normal-depth friction slope").into());
            }
            ("Normal Depths", vec![slope], vec![1])
        };
        let path = format!("{CONDITIONS}/{kind}/2D: {area} BCLine: {name}");
        arrays.push(dataset(encoder.f32s(&path, &rows, Some(shape))?, attrs));
    }
    if names.len() != 3
        || flow_count != 1
        || gate_count != 1
        || bindings.values().any(|b| !b.is_empty())
    {
        return Err(invalid("expected two normal depths, one 2D inflow, and one gate").into());
    }
    Ok(())
}

pub(super) fn build(sources: &ProjectSources, writer: &Path, destination: &Path) -> R<()> {
    if sources.project.file_name().and_then(|name| name.to_str()) != Some("BaldEagleDamBrk.prj")
        || sources.plan_number != "18"
        || sources.geometry_number != "11"
        || sources.unsteady.extension().and_then(|ext| ext.to_str()) != Some("u10")
        || !sources.english
        || sources.sediment_active
    {
        return Err(
            invalid("p18 partial comparison profile requires Bald Eagle p18/g11/u10").into(),
        );
    }
    let source_manifest = sources.manifest()?;
    for (role, expected) in [
        (
            "project",
            "a112974c1216382971d60926aaf5f1d0324a4b3da0fe0309bd58e8d13f61a082",
        ),
        (
            "plan",
            "cfa4bb801bf957dd1b0ad81b03bf5714e8a92608c75e38eadf285b429675a833",
        ),
        (
            "geometry",
            "d6d651480734d7cf609b7509f1e760b12200d86a9053a08441e73f0e90c740c4",
        ),
        (
            "geometry_hdf",
            "811e002bc0e81f5a75d61da67002ca764e396e8a3d6bf55a857a2e9e07e86b9b",
        ),
        (
            "unsteady",
            "42ecb6d314cfc0929d22b54fdffa0c73b51a97c9127ab9dff7bdab868a69d41a",
        ),
        (
            "projection",
            "2a9f311e4f888ebb17c49fb71d1152dbc9f993378f38eda19f2fb107944a9cc4",
        ),
    ] {
        if source_manifest["inputs"][role]["sha256"] != expected {
            return Err(invalid(&format!(
                "unsupported Bald Eagle p18 source revision for {role}"
            ))
            .into());
        }
    }
    let geometry = fs::read_to_string(&sources.geometry)?;
    let plan = fs::read_to_string(&sources.plan)?;
    let flow = fs::read_to_string(&sources.unsteady)?;
    if value(&flow, "Use Restart")? != "0" {
        return Err(invalid("p18 component requires no restart").into());
    }
    let (connection_name, areas, connection_text) = connection(&geometry)?;
    let (start, end) = parse_dates(&plan)?;
    let duration = (end - start).num_seconds();
    if duration <= 0 || duration % 3600 != 0 {
        return Err(invalid("p18 component requires a positive whole-hour window").into());
    }
    let connection_node = u32::try_from(areas.len() + 1)?;
    let gate = breach::encode_boundary_gate_section(
        &flow,
        u32::try_from(duration / 3600)?,
        &[(connection_name, connection_node)],
    )?;

    let (_lock, stage) = stage_publication(destination)?;
    let schema_path = stage.path().join("schema.json");
    let output_dir = stage.path().join("component");
    fs::create_dir(&output_dir)?;
    let artifact = output_dir.join("p18-component.h5");
    let mut encoder = Encoder {
        dir: stage.path(),
        next: 0,
    };
    let mut datasets = Vec::new();
    geometry_arrays(&mut encoder, connection_text, &mut datasets)?;
    let reach = reach_connections(&mut encoder, areas, &mut datasets)?;
    boundary_arrays(&mut encoder, &plan, &flow, areas, &mut datasets, None)?;
    let schema = json!({
        "groups": [
            group("/Geometry", vec![]),
            group("/Geometry/GeomPreprocess", vec![]),
            group(STRUCTURES, vec![]),
            reach,
            group("/Event Conditions", vec![]),
            group("/Event Conditions/Unsteady", vec![]),
            group(CONDITIONS, vec![]),
            group(&format!("{CONDITIONS}/Normal Depths"), vec![]),
            group(&format!("{CONDITIONS}/Flow Hydrographs"), vec![]),
        ],
        "datasets": datasets,
    });
    fs::write(&schema_path, serde_json::to_vec_pretty(&schema)?)?;
    invoke_writer(writer, &[&schema_path, &artifact])?;
    if source_manifest != sources.manifest()? {
        return Err(invalid("Bald Eagle p18 sources changed during compilation").into());
    }
    fs::write(output_dir.join("gate-section.b18"), gate)?;
    fs::write(
        output_dir.join("connection-fields.json"),
        serde_json::to_vec_pretty(&connection_fields(connection_name, connection_text)?)?,
    )?;
    fs::write(
        output_dir.join("source.json"),
        serde_json::to_vec_pretty(&source_manifest)?,
    )?;
    fs::rename(output_dir, destination)?;
    Ok(())
}

pub(crate) fn require_profile(sources: &ProjectSources, manifest: &Value) -> R<()> {
    if sources.geometry_number != "11"
        || !sources.english
        || sources.sediment_active
        || sources.gridded_dss.is_some()
    {
        return Err(invalid("requires the Bald Eagle g11 7.0.2 two-mesh profile").into());
    }
    for (role, hash) in [
        (
            "project",
            "a112974c1216382971d60926aaf5f1d0324a4b3da0fe0309bd58e8d13f61a082",
        ),
        (
            "plan",
            "cfa4bb801bf957dd1b0ad81b03bf5714e8a92608c75e38eadf285b429675a833",
        ),
        (
            "geometry",
            "d6d651480734d7cf609b7509f1e760b12200d86a9053a08441e73f0e90c740c4",
        ),
        (
            "unsteady",
            "42ecb6d314cfc0929d22b54fdffa0c73b51a97c9127ab9dff7bdab868a69d41a",
        ),
        (
            "projection",
            "2a9f311e4f888ebb17c49fb71d1152dbc9f993378f38eda19f2fb107944a9cc4",
        ),
    ] {
        if !crate::project_revision::role_matches(sources, manifest, role, hash) {
            return Err(invalid(&format!("unqualified Bald Eagle p18 {role} revision")).into());
        }
    }
    Ok(())
}

pub(crate) fn compile(
    enc: &mut Encoder<'_>,
    schema: &mut Value,
    sources: &ProjectSources,
    verified_primary: bool,
) -> R<Sidecars> {
    if !verified_primary
        && geometry_source::schema_fingerprint_with_fill_values(schema, enc.dir)?
            != "681e046a8f097524f772b01f463f859193d553363e02ffc012a8c6e3afdb3e26"
        && !crate::provenance_pin::admits(crate::provenance_pin::BALD_EAGLE_P18, schema, enc.dir)?
    {
        return Err(invalid("Bald Eagle p18 requires qualified refreshed g11 geometry").into());
    }
    let project = fs::read_to_string(&sources.project)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let plan = fs::read_to_string(&sources.plan)?;
    let flow = fs::read_to_string(&sources.unsteady)?;
    let (_, areas, _) = connection(&geometry)?;
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let connections = geometry_source::connection_ids(&file)?;
    let ids = connections
        .iter()
        .map(|(name, id)| (name.as_str(), *id))
        .collect::<Vec<_>>();
    let nodes = file.dataset("/Geometry/GeomPreprocess/Node Info/Node Attributes")?;
    let initial = junction_hdf::node_index(&nodes, ["Fake River", "Fake Reach", "100"])?;
    let release = Release::V702;
    let boundary = bald_eagle_sidecar::compile_g11_boundary(
        release.banner(),
        &project,
        &plan,
        &geometry,
        &flow,
        &ids,
        u32::try_from(initial)?,
    )
    .map_err(|err| invalid(&err))?;
    let execution = bald_eagle_g01_x::compile(
        schema,
        enc.dir,
        &plan,
        &geometry,
        release,
        bald_eagle_g01_x::Layout::G11,
    )?;
    junction_hdf::append_plan_with_output_interval(enc, schema, sources, "Mapping Interval")?;
    weise_plan::append_2d_parameters(enc, &plan, schema, &areas)?;
    schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing g11 groups"))?
        .extend([
            group("/Plan Data/Breach Data", vec![]),
            group(&format!("{CONDITIONS}/Normal Depths"), vec![]),
            group(&format!("{CONDITIONS}/Flow Hydrographs"), vec![]),
        ]);
    bald_eagle_plan::append_breaches(enc, schema, &plan, &geometry)?;
    let datasets = schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing g11 datasets"))?;
    boundary_arrays(enc, &plan, &flow, areas, datasets, Some(&file))?;
    Ok(Sidecars {
        boundary,
        execution,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_packed_connection_coordinates_and_station_elevation_pairs() {
        let text = format!(
            "Connection Line=2\n{:>16}{:>16}{:>16}{:>16}\nConn Weir SE= 2\n{:>8}{:>8}{:>8}{:>8}\n",
            "2002373.58796174", "323670.259359791", 2002597.66, 323437.29, 0, 683, 2250, 683
        );
        assert_eq!(
            table_fields(&text, "Connection Line", 16).unwrap(),
            [
                "2002373.58796174",
                "323670.259359791",
                "2002597.66",
                "323437.29"
            ]
        );
        assert_eq!(
            table_fields(&text, "Conn Weir SE", 8).unwrap(),
            ["0", "683", "2250", "683"]
        );
        assert!(table_fields(&text.replace("Line=2", "Line=3"), "Connection Line", 16).is_err());
    }

    #[test]
    fn rejects_connections_with_an_unknown_or_repeated_endpoint() {
        let text = "Geom Title=Fixture\nStorage Area=BaldEagleCr,1,2\nStorage Area Is2D=-1\n\
                   Storage Area=Upper 2D Area,3,4\nStorage Area Is2D=-1\n\
                   Connection=Dam,3,4\nConnection Up SA=Upper 2D Area\n\
                   Connection Dn SA=BaldEagleCr\nConn Routing Type=2";
        let (name, areas, _) = connection(text).unwrap();
        assert_eq!(name, "Dam");
        assert_eq!(areas, ["BaldEagleCr", "Upper 2D Area"]);
        assert!(connection(&text.replace("Dn SA=BaldEagleCr", "Dn SA=Missing")).is_err());
        assert!(connection(&text.replace("Dn SA=BaldEagleCr", "Dn SA=Upper 2D Area")).is_err());
    }
}
