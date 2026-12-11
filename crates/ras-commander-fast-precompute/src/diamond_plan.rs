//! Stock Diamond River p01 event and boundary encoding.

use crate::{
    Encoder, R,
    bald_eagle_1d::{self, boundaries, boundary::time_rows, fields, records, series},
    event_date, invalid, junction_boundary, junction_hdf, parse_dates,
    source::{ProjectSources, read_ras_text},
    stock_1d::BANNER,
    stock_1d_execution::{columns, numeric},
    value,
};
use hdf5_reader::Hdf5File;
use serde_json::Value;
use std::fmt::Write;

pub(crate) const PROFILE: &str = "diamond-7.0.2-1d-p01";
const NODES: &str = "/Geometry/GeomPreprocess/Node Info/Node Attributes";

pub(crate) fn require_geometry(schema: &Value, directory: &std::path::Path) -> R<()> {
    if crate::geometry_source::schema_fingerprint_with_fill_values(schema, directory)?
        != "b8c037d6b2517c48f59a8ddca72e10e9af6397bba3e83828e6d7f281e4537953"
    {
        return Err(
            invalid("Diamond requires its qualified refreshed 7.0.2 geometry cache").into(),
        );
    }
    Ok(())
}

pub(crate) fn require_profile(sources: &ProjectSources, manifest: &Value) -> R<()> {
    if sources.plan_number != "01"
        || sources.geometry_number != "01"
        || !sources.english
        || sources.sediment_active
        || sources.gridded_dss.is_some()
    {
        return Err(invalid("unsupported stock Diamond plan").into());
    }
    for (role, digest) in [
        (
            "project",
            "027aeba2e9f091f6112044c4ad4389092bc22732317349d19a2deac166e352a1",
        ),
        (
            "plan",
            "d25ca98a2538f9301e20e9e1129eb3a947022e442596065e10a0caf9189f7b19",
        ),
        (
            "geometry",
            "77c7a2195b438c8331f7e7ce21cf6d6957a760ee493977634da6acd8c8d8133d",
        ),
        (
            "unsteady",
            "5010620e336ebdf60c3cdeaffa275ed38273ad972cc81c735712e278db654ce9",
        ),
    ] {
        if manifest["inputs"][role]["sha256"] != digest {
            return Err(invalid(&format!("unqualified Diamond {role} revision")).into());
        }
    }
    Ok(())
}

fn storage_initials<'a>(flow: &'a str, geometry: &'a str) -> R<Vec<(&'a str, &'a str)>> {
    let authored = records(flow, "Initial Storage Elev")
        .map(fields::<2>)
        .collect::<R<Vec<_>>>()?;
    let ordered = records(geometry, "Storage Area")
        .map(|entry| {
            let [name, _, _] = fields(entry)?;
            authored
                .iter()
                .find_map(|[area, elevation]| (*area == name).then_some((name, *elevation)))
                .ok_or_else(|| invalid("missing Diamond storage elevation").into())
        })
        .collect::<R<Vec<_>>>()?;
    if ordered.len() != 4 || authored.len() != 4 {
        return Err(invalid("unexpected Diamond storage input count").into());
    }
    Ok(ordered)
}

pub(crate) fn append(enc: &mut Encoder<'_>, schema: &mut Value, sources: &ProjectSources) -> R<()> {
    let plan = read_ras_text(&sources.plan)?;
    let flow = read_ras_text(&sources.unsteady)?;
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let (start, end) = parse_dates(&plan)?;
    junction_hdf::append_plan_with_output_interval(enc, schema, sources, "Mapping Interval")?;
    let coriolis = schema["groups"]
        .as_array_mut()
        .and_then(|groups| {
            groups
                .iter_mut()
                .find(|g| g["name"] == "/Plan Data/Plan Parameters")
        })
        .and_then(|plan_params| plan_params["attrs"].as_array_mut())
        .and_then(|attrs| attrs.iter_mut().find(|a| a["name"] == "2D Coriolis"))
        .ok_or_else(|| invalid("missing Diamond Coriolis parameter"))?;
    let coriolis_value = match value(&plan, "UNET D2 Coriolis")? {
        "-1" => "True",
        "0" => "False",
        _ => return Err(invalid("invalid Diamond Coriolis flag").into()),
    };
    *coriolis = enc.string("2D Coriolis", &[coriolis_value], false)?;
    let initial = records(&flow, "Initial Storage Elev")
        .map(|entry| fields::<2>(entry).map(|[name, elevation]| (name, elevation)))
        .collect::<R<Vec<_>>>()?;
    bald_eagle_1d::append_river_event(enc, schema, &file, &flow, &initial, None, start, end)
}

pub(crate) fn boundary(sources: &ProjectSources) -> R<Vec<u8>> {
    let project = read_ras_text(&sources.project)?;
    let plan = read_ras_text(&sources.plan)?;
    let flow = read_ras_text(&sources.unsteady)?;
    let geometry = read_ras_text(&sources.geometry)?;
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let table = file.dataset(NODES)?;
    let raw = table.read_raw_bytes()?;
    let nodes = bald_eagle_1d::boundary::node_records(&table, &raw)?;
    let bc = boundaries(&flow)?;
    let ([river, reach, station], body) = bc
        .inflow
        .ok_or_else(|| invalid("missing Diamond upstream hydrograph"))?;
    let (_, slope) = bc.outlet;
    let (start, end) = parse_dates(&plan)?;
    let initials = records(&flow, "Initial Flow Loc")
        .map(|entry| {
            let [river, reach, station, flow] = fields(entry)?;
            let id = junction_hdf::node_index(&table, [river, reach, station])?;
            Ok([numeric(flow).to_owned(), id.to_string()])
        })
        .collect::<R<Vec<_>>>()?;
    let n = initials.len();
    let header = format!("       1{n:>8}       0       0\n       0       0\n       F\n");
    let mut out = format!(
        "{BANNER}\n{header}       1\nInitial Conditions Flow Information\n{n:>8}        Initial Profile\n"
    );
    for pairs in initials.chunks(5) {
        let values = pairs
            .iter()
            .flatten()
            .map(String::as_str)
            .collect::<Vec<_>>();
        columns(&mut out, &values)?;
    }
    out.push_str(
        "Flow and Seasonal Roughness Flag (plan)\n       F       F\n       2       0       0\n",
    );
    columns(&mut out, &["3", "0", numeric(slope)])?;
    for (_, elevation) in storage_initials(&flow, &geometry)? {
        columns(&mut out, &[numeric(elevation)])?;
    }
    let short = value(&plan, "Short Identifier")?;
    writeln!(
        out,
        "{header}Project Title, Plan Title and Plan ShortID\n{}\n{}\n{short:<64}",
        value(&project, "Proj Title")?,
        value(&plan, "Plan Title")?,
    )?;
    junction_boundary::job_control(&mut out, &plan, "Diamond.dss")?;
    writeln!(
        out,
        concat!(
            "Computational Time Window\n  Start Date/Time       = {}\n  End Date/Time         = {}\n",
            "Initial Conditions (use restart file?)\n       F\nLog File Information\n",
            "       T-3.4E+38 3.4E+38\nComputation Level Output\n",
            "       F-3.4E+38 3.4E+38       F       F       F       F       F       F       F       F       F{:>8}",
        ),
        event_date(start),
        event_date(end),
        value(&plan, "Mapping Interval")?,
    )?;
    out.push_str("Mixed Flow - Acceleration term reduction based on Froude number\n");
    columns(
        &mut out,
        &[
            "F",
            value(&plan, "UNET Froude Power")?,
            value(&plan, "UNET Froude Limit")?,
            "1",
        ],
    )?;
    writeln!(
        out,
        concat!(
            "Number of Gate Groups and Internal Boundaries with Gates\n       0       0       0       0\n",
            "Breach Data\n       0\nHydrograph Data\n       1\n",
            "       F       F       T       F       F               F\n",
            "Upstream Flow Hydrograph - River: {}  Reach: {}  RS: {}",
        ),
        river, reach, station,
    )?;
    let (step, values) = series(body, "Flow Hydrograph", None, start, end)?;
    time_rows(&mut out, &values, step, (end - start).num_seconds())?;
    writeln!(
        out,
        " 3.4E+38\n       F       F       F       T       F\nDownstream Normal Depth\n{:>8}",
        numeric(slope),
    )?;
    out.push_str(concat!(
        "Internal Observed Stage/Flow Boundaries\n       0\nGround Water Interflows\n       0\n",
        "Old River Diversions\n       F\nLateral Inflows, Ungaged Lateral Inflows, Outlet TS, and Observed DSS\n",
        "       0       0       0       0\nStage and Flow Boundary and Ungaged Areas\n       0       0\n",
        "Time Slicing Parameters\n       F\nHYDROGRAPH LOCATIONS\n",
    ));
    let outputs = nodes
        .iter()
        .enumerate()
        .filter_map(|(idx, row)| (row[3] == "Cross Section").then(|| (idx + 1).to_string()))
        .collect::<Vec<_>>();
    writeln!(out, " {} ", outputs.len())?;
    for row in outputs.chunks(10) {
        columns(
            &mut out,
            &row.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    out.push_str("Rules (number of rule sets, number of lookbacks, number of tables)\n       0       0       0\nExtra Commands\n       0\n");
    Ok(out.replace('\n', "\r\n").into_bytes())
}
