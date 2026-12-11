//! Authored event handoff for the stock Hager lateral-weir examples on HEC-RAS 7.0.2.

use crate::{
    CONDITIONS, Encoder, R, event_date, geometry_source, group, invalid, junction_boundary,
    junction_hdf, parse_dates, read_series,
    source::ProjectSources,
    stock_1d::{BANNER, coordinates, decimal},
    stock_1d_execution::{columns, numeric},
    value,
};
use hdf5_reader::Hdf5File;
use serde_json::Value;
use std::{fmt::Write, fs, path::Path};

pub(crate) const PROFILE: &str = "hager-lateral-weir-7.0.2-1d";
const NODES: &str = "/Geometry/GeomPreprocess/Node Info/Node Attributes";

struct Revision {
    plan: &'static str,
    geometry: &'static str,
    geometry_cache: &'static str,
}

fn revision(sources: &ProjectSources) -> R<Revision> {
    match (
        sources.plan_number.as_str(),
        sources.geometry_number.as_str(),
    ) {
        ("06", "02") => Ok(Revision {
            plan: "a37bfd6744e2076ca56b6f6874b1d75bdbb5a363a89a7d94676695deeae2ca37",
            geometry: "c675f6a601d487b41ba8a16a29c6fa152aad7d7a4685f5ae226b666a8ca11716",
            geometry_cache: "edbf7113421b7d2518f0e81f29bcc2c9d625f1ea83cd3b7970a029e146965c0e",
        }),
        ("07", "04") => Ok(Revision {
            plan: "6660845c42d3775569e06381f184411944b67976872e70da9b1d65d265af5104",
            geometry: "a0a200618fc5219e02de757014b0afc3ddc2203c7a88724840672fd856586e7d",
            geometry_cache: "b41140fffe2a7559918544bdb7da60bd187521f8c38354df97aef5803984ba5e",
        }),
        ("08", "05") => Ok(Revision {
            plan: "04e654dbdfb2599c677adaf2d74689e0dbaaf293505ad57604a81b61a10dcb95",
            geometry: "3f5282b8c405a99ea8924edd120b5403b8fd0f78cf5900f8dcc39a804cdb4594",
            geometry_cache: "c1e38591485f15d9b8dcdbfec512c2cbf37210e4fa7411add1888b8d6448532d",
        }),
        _ => Err(invalid("unsupported Hager plan and geometry pair").into()),
    }
}

pub(crate) fn require_profile(sources: &ProjectSources, manifest: &Value) -> R<()> {
    if !sources.english
        || sources.sediment_active
        || sources.mapper.is_some()
        || sources.projection.is_some()
        || sources.unsteady_hdf.is_some()
        || sources.gridded_dss.is_some()
        || sources.project.file_name().and_then(|name| name.to_str()) != Some("HagerLatWeir.prj")
    {
        return Err(invalid("unsupported Hager lateral-weir profile").into());
    }
    let revision = revision(sources)?;
    for (role, hash) in [
        (
            "project",
            "b83b0e03fe98056891887fb12cabf6d58d1ab9687c803eea3e0827a7a59bcda2",
        ),
        ("plan", revision.plan),
        ("geometry", revision.geometry),
        (
            "unsteady",
            "4734c06528ea10a52ba1877d72f902d4c3525d46a3674af1f3a895adeb293dd3",
        ),
    ] {
        if manifest["inputs"][role]["sha256"] != hash {
            return Err(invalid(&format!(
                "unqualified Hager p{} {role} revision",
                sources.plan_number,
            ))
            .into());
        }
    }
    Ok(())
}

pub(crate) fn require_geometry(
    schema: &Value,
    directory: &Path,
    sources: &ProjectSources,
) -> R<()> {
    let digest = geometry_source::schema_fingerprint_with_fill_values(schema, directory)?;
    if digest != revision(sources)?.geometry_cache {
        return Err(invalid(&format!(
            "Hager p{} requires qualified 7.0.2 refreshed g{}.hdf geometry",
            sources.plan_number, sources.geometry_number,
        ))
        .into());
    }
    Ok(())
}

fn boundary_locations(flow: &str) -> R<[([&str; 3], &str); 2]> {
    flow.split("\nBoundary Location=")
        .skip(1)
        .map(|record| {
            let (location, settings) = record
                .split_once('\n')
                .ok_or_else(|| invalid("missing Hager boundary settings"))?;
            let fields: Vec<_> = location.split(',').map(str::trim).collect();
            let &[river, reach, station, internal, "", ""] = fields.as_slice() else {
                return Err(invalid("invalid Hager boundary location").into());
            };
            if [river, reach, station]
                .iter()
                .any(|field| field.is_empty() || field.contains('\0'))
                || !internal.trim_matches('\0').is_empty()
            {
                return Err(
                    invalid("Hager boundaries must be at named external cross sections").into(),
                );
            }
            Ok(([river, reach, station], settings))
        })
        .collect::<R<Vec<_>>>()?
        .try_into()
        .map_err(|_| invalid("expected Hager upstream and downstream boundaries").into())
}

pub(crate) fn append(enc: &mut Encoder<'_>, schema: &mut Value, sources: &ProjectSources) -> R<()> {
    let plan = fs::read_to_string(&sources.plan)?;
    let flow = fs::read_to_string(&sources.unsteady)?;
    boundary_locations(&flow)?;
    let (start, end) = parse_dates(&plan)?;
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    junction_hdf::append_plan_with_output_interval(enc, schema, sources, "Instantaneous Interval")?;
    schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing Hager HDF groups"))?
        .extend(
            ["Flow Hydrographs", "Normal Depths"]
                .map(|kind| group(&format!("{CONDITIONS}/{kind}"), vec![])),
        );
    junction_hdf::append_boundaries_with_counts(
        enc,
        schema,
        &file.dataset(NODES)?,
        &flow,
        start,
        end,
        (1, 1),
    )?;
    // The stock sharp-crest geometry authors explicit endpoint cut lines.
    if sources.geometry_number == "04" {
        let sections = file.dataset("/Geometry/Cross Sections/Attributes")?;
        let &[count] = sections.shape() else {
            return Err(invalid("unexpected Hager cross-section attribute shape").into());
        };
        let last = usize::try_from(count)?
            .checked_sub(1)
            .ok_or_else(|| invalid("missing Hager endpoint cross section"))?;
        let datasets = schema["datasets"]
            .as_array_mut()
            .ok_or_else(|| invalid("missing Hager HDF datasets"))?;
        for (boundary, index) in datasets.iter_mut().rev().take(2).zip([last, 0]) {
            boundary["attrs"]
                .as_array_mut()
                .ok_or_else(|| invalid("missing Hager boundary attributes"))?
                .push(coordinates(enc, &file, index)?);
        }
    }
    Ok(())
}

pub(crate) fn boundary(sources: &ProjectSources) -> R<Vec<u8>> {
    let project = fs::read_to_string(&sources.project)?;
    let plan = fs::read_to_string(&sources.plan)?;
    let flow = fs::read_to_string(&sources.unsteady)?;
    let [([river, reach, station], inlet), (outlet, downstream)] = boundary_locations(&flow)?;
    let (start, end) = parse_dates(&plan)?;
    let inflow = read_series(inlet, "Flow Hydrograph")?;
    let slope = numeric(value(downstream, "Friction Slope")?);
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let nodes = file.dataset(NODES)?;
    let first = junction_hdf::node_index(&nodes, [river, reach, station])?;
    let last = junction_hdf::node_index(&nodes, outlet)?;
    let short = value(&plan, "Short Identifier")?;
    let stem = sources
        .project
        .file_stem()
        .and_then(|name| name.to_str())
        .ok_or_else(|| invalid("missing Hager project filename"))?;

    let counts = "       1       1       0       0\n       0       0\n       F\n";
    let mut out = format!(
        "{BANNER}\n{counts}       1\nInitial Conditions Flow Information\n       1        Initial Profile\n"
    );
    // The native file uses the automatic-flow sentinel when the author supplied no initial flow.
    columns(&mut out, &["3.1E+38", &first.to_string()])?;
    out.push_str(
        "Flow and Seasonal Roughness Flag (plan)\n       F       F\n       2       0       0\n",
    );
    columns(&mut out, &["3", "0", slope])?;
    writeln!(
        out,
        "{counts}Project Title, Plan Title and Plan ShortID\n{}\n{}\n{short:<64}",
        value(&project, "Proj Title")?,
        value(&plan, "Plan Title")?,
    )?;
    // These records are absent from the stock 4.00 plan text and default to false.
    let mut job_plan = plan.clone();
    for (field, default) in [
        ("Write IC File at Sim End", "0"),
        ("Echo Parameters", "False"),
    ] {
        if value(&plan, field).is_err() {
            writeln!(job_plan, "\n{field}={default}")?;
        }
    }
    junction_boundary::job_control(&mut out, &job_plan, &format!("{stem}.dss"))?;
    writeln!(
        out,
        "Computational Time Window\n  Start Date/Time       = {}\n  End Date/Time         = {}",
        event_date(start),
        event_date(end),
    )?;
    out.push_str(concat!(
        "Initial Conditions (use restart file?)\n       F\n",
        "Log File Information\n       T-3.4E+38 3.4E+38\n",
        "Computation Level Output\n",
        "       F-3.4E+38 3.4E+38       F       F       F       F       F       F       F       F       F",
    ));
    columns(&mut out, &[value(&plan, "Instantaneous Interval")?])?;
    out.push_str("Mixed Flow - Acceleration term reduction based on Froude number\n");
    columns(
        &mut out,
        &[
            "F",
            value(&plan, "UNET Froude Power")?,
            numeric(value(&plan, "UNET Froude Limit")?),
            "1",
        ],
    )?;
    out.push_str(concat!(
        "Number of Gate Groups and Internal Boundaries with Gates\n       0       0       0       0\n",
        "Breach Data\n       0\nHydrograph Data\n       1\n",
        "       F       F       T       F       F               F\n",
    ));
    writeln!(
        out,
        "Upstream Flow Hydrograph - River: {river}  Reach: {reach}  RS: {station}"
    )?;
    columns(&mut out, &[&inflow.len().to_string()])?;
    for (index, row) in inflow.chunks(5).enumerate() {
        let fields: Vec<_> = row
            .iter()
            .enumerate()
            .flat_map(|(item, flow)| [(index * 5 + item).to_string(), decimal(*flow)])
            .collect();
        columns(
            &mut out,
            &fields.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    out.push_str(" 3.4E+38\n       F       F       F       T       F\nDownstream Normal Depth\n");
    columns(&mut out, &[slope])?;
    out.push_str(concat!(
        "Internal Observed Stage/Flow Boundaries\n       0\n",
        "Ground Water Interflows\n       0\nOld River Diversions\n       F\n",
        "Lateral Inflows, Ungaged Lateral Inflows, Outlet TS, and Observed DSS\n       0       0       0       0\n",
        "Stage and Flow Boundary and Ungaged Areas\n       0       0\n",
        "Time Slicing Parameters\n       F\nHYDROGRAPH LOCATIONS\n 2 \n",
    ));
    columns(&mut out, &[&first.to_string(), &last.to_string()])?;
    out.push_str(concat!(
        "Rules (number of rule sets, number of lookbacks, number of tables)\n       0       0       0\n",
        "Extra Commands\n       0\n",
    ));
    Ok(out.replace('\n', "\r\n").into_bytes())
}
