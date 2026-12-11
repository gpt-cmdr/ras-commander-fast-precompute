//! Source-derived output for the stock 7.0.2 gated inline structure.
use crate::{
    CONDITIONS, Encoder, R, dataset, event_date, geometry_source, group, invalid,
    junction_boundary,
    junction_execution::{intersection, polylines, table_attributes},
    junction_hdf, parse_dates, series_rows,
    source::ProjectSources,
    stock_1d::BANNER,
    stock_1d_execution::{Section, columns, cross_section_with_roughness, node_header, numeric},
    stock_1d_inline_gates, value,
};
use chrono::NaiveDateTime;
use hdf5_reader::Hdf5File;
use serde_json::Value;
use std::{fmt::Write, fs, path::Path};

pub(crate) const PROFILE: &str = "inline-3gates-7.0.2-1d";

pub(crate) fn require_profile(sources: &ProjectSources, manifest: &Value) -> R<()> {
    if sources.plan_number != "01"
        || sources.geometry_number != "01"
        || !sources.english
        || sources.sediment_active
        || sources.projection.is_some()
        || sources.gridded_dss.is_some()
        || sources.project.file_name().and_then(|name| name.to_str()) != Some("Inline_3Gates.prj")
    {
        return Err(invalid("unsupported Inline_3Gates p01 profile").into());
    }
    for (role, hash) in [
        (
            "project",
            "962f6c8ef05aebd03136a68f3e83b469515dc861d5805f0ee81b836f8e455e67",
        ),
        (
            "plan",
            "24a8c8a2b9ee21df5478ee8b15f2a792b9dd97c7b386edad6000ae7a730cac63",
        ),
        (
            "geometry",
            "2f023c7061d8102de168e964b1e69a9b3bbd833e950fba01d817ad180404e556",
        ),
        (
            "unsteady",
            "cfe39af9e6d52dd9cd594609676ce48da2dc073ed3fed880c38149eb10c0819e",
        ),
        (
            "mapper",
            "f66dccc38c94c37c53e2cc41a821a229b3fe8442fc60c4e87051531ecacb4c59",
        ),
    ] {
        if manifest["inputs"][role]["sha256"] != hash {
            return Err(invalid(&format!("unqualified Inline_3Gates p01 {role} revision")).into());
        }
    }
    Ok(())
}

pub(crate) fn require_geometry(schema: &Value, directory: &Path) -> R<()> {
    let fingerprint = geometry_source::schema_fingerprint(schema, directory)?;
    if fingerprint != "d1d8bf6bbd610787972c7bdabee02a266feb39b703341e4a3926857e135fdd50" {
        return Err(invalid(&format!(
            "Inline_3Gates requires qualified 7.0.2 refreshed geometry ({fingerprint})"
        ))
        .into());
    }
    Ok(())
}

fn fields(text: &str) -> Vec<&str> {
    text.split(',').map(str::trim).collect()
}

fn fixed_fields<'a>(text: &'a str, key: &str, count: usize) -> R<Vec<&'a str>> {
    let mut lines = text.lines();
    lines
        .find(|line| {
            line.split_once('=')
                .is_some_and(|(name, _)| name.trim() == key)
        })
        .ok_or_else(|| invalid(key))?;
    let entries = lines
        .take(count.div_ceil(10))
        .flat_map(|line| line.as_bytes().chunks(8))
        .map(|raw| Ok(std::str::from_utf8(raw)?.trim()))
        .collect::<R<Vec<_>>>()?;
    if entries.len() != count {
        return Err(invalid(&format!("incorrect field count for {key}")).into());
    }
    Ok(entries)
}

struct Reach<'a> {
    river: &'a str,
    reach: &'a str,
    sections: Vec<(&'a str, Section<'a>)>,
}

impl<'a> Reach<'a> {
    fn read(geometry: &'a str) -> R<Self> {
        let location = fields(value(geometry, "River Reach")?);
        let &[river, reach] = location.as_slice() else {
            return Err(invalid("expected one inline structure reach").into());
        };
        let mut sections = Vec::new();
        for node in geometry.split("\nType RM Length L Ch R =").skip(1) {
            let (header, body) = node
                .split_once('\n')
                .ok_or_else(|| invalid("missing reach node body"))?;
            let info = fields(header);
            let &[kind @ ("1" | "5"), station, left, channel, right] = info.as_slice() else {
                return Err(invalid("unsupported gated reach node").into());
            };
            sections.push((
                kind,
                Section {
                    station,
                    lengths: [left, channel, right],
                    body,
                },
            ));
        }
        if sections.iter().filter(|(kind, _)| *kind == "5").count() != 1 {
            return Err(invalid("expected one inline structure").into());
        }
        Ok(Self {
            river,
            reach,
            sections,
        })
    }

    fn node(&self, location: &str) -> R<usize> {
        let entries = fields(location);
        match entries.as_slice() {
            [river, reach, station, tail @ ..]
                if *river == self.river
                    && *reach == self.reach
                    && tail.iter().all(|item| item.is_empty()) =>
            {
                self.sections
                    .iter()
                    .position(|(kind, node)| *kind == "1" && node.station == *station)
                    .map(|index| index + 1)
                    .ok_or_else(|| invalid("missing cross-section node").into())
            }
            _ => Err(invalid("invalid inline boundary location").into()),
        }
    }

    fn label(&self, node: usize) -> String {
        format!(
            "River: {}  Reach: {}  RS: {}",
            self.river,
            self.reach,
            self.sections[node - 1].1.station
        )
    }
}

struct Event<'a> {
    start: NaiveDateTime,
    end: NaiveDateTime,
    upstream: usize,
    downstream: usize,
    initial_flow: &'a str,
    inflow: Vec<&'a str>,
    rating: Vec<&'a str>,
}

impl<'a> Event<'a> {
    fn read(plan: &str, flow: &'a str, reach: &Reach<'_>) -> R<Self> {
        let (start, end) = parse_dates(plan)?;
        let hours = (end - start).num_hours();
        if hours < 0
            || (end - start).num_seconds() != hours * 3600
            || value(flow, "Use Restart")? != "0"
        {
            return Err(invalid("expected an hourly computed inline structure event").into());
        }
        let count = usize::try_from(hours)? + 1;
        let mut upstream = None;
        let mut downstream = None;
        for block in flow.split("\nBoundary Location=").skip(1) {
            let (location, body) = block
                .split_once('\n')
                .ok_or_else(|| invalid("missing boundary settings"))?;
            let role = if body.starts_with("Gate Name=") {
                continue;
            } else if value(body, "Flow Hydrograph").is_ok() {
                (&mut upstream, "Flow Hydrograph", 1)
            } else if value(body, "Rating Curve").is_ok() {
                (&mut downstream, "Rating Curve", 2)
            } else {
                continue;
            };
            let (target, key, width) = role;
            if value(body, "Interval")? != "1HOUR"
                || value(body, "Use DSS")? != "False"
                || value(body, "Use Fixed Start Time")? != "False"
                || value(body, "Is Critical Boundary")? != "False"
            {
                return Err(invalid("unsupported external inline structure boundary").into());
            }
            let ordinates = fixed_fields(body, key, value(body, key)?.parse::<usize>()? * width)?;
            if target.replace((reach.node(location)?, ordinates)).is_some() {
                return Err(invalid("duplicate inline structure external boundary").into());
            }
        }
        let (upstream, mut inflow) =
            upstream.ok_or_else(|| invalid("missing upstream hydrograph"))?;
        let (downstream, rating) =
            downstream.ok_or_else(|| invalid("missing downstream rating"))?;
        let initial = value(flow, "Initial Flow Loc")?;
        let (location, initial_flow) = initial
            .rsplit_once(',')
            .ok_or_else(|| invalid("invalid initial flow"))?;
        if reach.node(location)? != upstream || inflow.len() < count {
            return Err(
                invalid("invalid initial flow location or incomplete upstream hydrograph").into(),
            );
        }
        inflow.truncate(count);
        Ok(Self {
            start,
            end,
            upstream,
            downstream,
            initial_flow: initial_flow.trim(),
            inflow,
            rating,
        })
    }
}

pub(crate) fn append(enc: &mut Encoder<'_>, schema: &mut Value, sources: &ProjectSources) -> R<()> {
    let plan = fs::read_to_string(&sources.plan)?;
    let flow = fs::read_to_string(&sources.unsteady)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let reach = Reach::read(&geometry)?;
    let event = Event::read(&plan, &flow, &reach)?;
    junction_hdf::append_plan(enc, schema, sources)?;
    // HEC-RAS records the flow extension with the project stem casing.
    let stem = sources
        .project
        .file_stem()
        .and_then(|part| part.to_str())
        .ok_or_else(|| invalid("invalid project name"))?;
    let filename = format!("{stem}.{}", value(&plan, "Flow File")?);
    let plan_info = schema["groups"]
        .as_array_mut()
        .and_then(|groups| {
            groups
                .iter_mut()
                .find(|group| group["name"] == "/Plan Data/Plan Information")
        })
        .ok_or_else(|| invalid("missing plan information"))?;
    let attr = plan_info["attrs"]
        .as_array_mut()
        .and_then(|attrs| {
            attrs
                .iter_mut()
                .find(|attr| attr["name"] == "Flow Filename")
        })
        .ok_or_else(|| invalid("missing plan flow filename"))?;
    *attr = enc.string("Flow Filename", &[&filename], false)?;
    let groups = schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing HDF groups"))?;
    groups.extend([
        group(&format!("{CONDITIONS}/Flow Hydrographs"), vec![]),
        group(&format!("{CONDITIONS}/Rating Curves"), vec![]),
    ]);
    let datasets = schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing HDF datasets"))?;
    let inflow = event
        .inflow
        .iter()
        .map(|field| Ok(field.parse::<f32>()?))
        .collect::<R<Vec<_>>>()?;
    let inflow = series_rows(&inflow, 60, (event.end - event.start).num_seconds())?;
    let rating = event
        .rating
        .iter()
        .map(|field| Ok(field.parse::<f32>()?))
        .collect::<R<Vec<_>>>()?;
    for (category, node, values) in [
        ("Flow Hydrographs", event.upstream, inflow),
        ("Rating Curves", event.downstream, rating),
    ] {
        let group_path = format!("{CONDITIONS}/{category}");

        let mut attrs = vec![
            enc.i32s("Node Index", &[i32::try_from(node)?], false)?,
            enc.string("River", &[reach.river], false)?,
            enc.string("Reach", &[reach.reach], false)?,
            enc.string("RS", &[reach.sections[node - 1].1.station], false)?,
        ];
        if node == event.upstream {
            attrs.extend([
                enc.string("Data Type", &["INST-VAL"], false)?,
                enc.string("Interval", &["Days"], false)?,
                enc.string("Start Date", &[&event_date(event.start)], false)?,
                enc.string("End Date", &[&event_date(event.end)], false)?,
            ]);
        }
        let label = reach.label(node);
        datasets.push(dataset(
            enc.f32s(
                &format!("{group_path}/{label}"),
                &values,
                Some(vec![values.len() / 2, 2]),
            )?,
            attrs,
        ));
    }
    Ok(())
}
fn write_fields(out: &mut String, values: &[&str]) -> R<()> {
    for row in values.chunks(10) {
        columns(out, row)?;
    }
    Ok(())
}

const NO_INTERNAL_OBSERVATIONS: &str = "Internal Observed Stage/Flow Boundaries\n       0\n";

pub(crate) fn boundary(sources: &ProjectSources) -> R<Vec<u8>> {
    boundary_for(sources, NO_INTERNAL_OBSERVATIONS)
}

pub(crate) fn boundary_for(
    sources: &ProjectSources,
    internal_observed_section: &str,
) -> R<Vec<u8>> {
    let project = fs::read_to_string(&sources.project)?;
    let plan = fs::read_to_string(&sources.plan)?;
    let flow = fs::read_to_string(&sources.unsteady)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let reach = Reach::read(&geometry)?;
    let event = Event::read(&plan, &flow, &reach)?;
    let gates = stock_1d_inline_gates::compile(&geometry, &flow, event.inflow.len() - 1)?;
    let short = value(&plan, "Short Identifier")?;
    if short.len() > 64 || !short.is_ascii() || value(&plan, "DSS File")? != "dss" {
        return Err(invalid("invalid inline structure plan identifiers").into());
    }
    let stem = sources
        .project
        .file_stem()
        .and_then(|item| item.to_str())
        .ok_or_else(|| invalid("missing inline structure project filename"))?;
    let counts = "       1       1       1       0\n       0       0\n       F\n";
    let mut out = format!(
        "{BANNER}\n{counts}       1\nInitial Conditions Flow Information\n       1        Initial Profile\n"
    );
    columns(&mut out, &[event.initial_flow, &event.upstream.to_string()])?;
    out.push_str("Flow and Seasonal Roughness Flag (plan)\n       F       F\n       2       0       0\n       4\n");
    let rating_count = (event.rating.len() / 2).to_string();
    columns(&mut out, &[&rating_count])?;
    for offset in [1, 0] {
        write_fields(
            &mut out,
            &event
                .rating
                .iter()
                .skip(offset)
                .step_by(2)
                .copied()
                .collect::<Vec<_>>(),
        )?;
    }
    writeln!(
        out,
        "{counts}Project Title, Plan Title and Plan ShortID\n{}\n{}\n{short:<64}",
        value(&project, "Proj Title")?,
        value(&plan, "Plan Title")?
    )?;
    junction_boundary::job_control(&mut out, &plan, &format!("{stem}.dss"))?;
    writeln!(
        out,
        "Computational Time Window\n  Start Date/Time       = {}\n  End Date/Time         = {}",
        event_date(event.start),
        event_date(event.end)
    )?;
    out.push_str(concat!(
        "Initial Conditions (use restart file?)\n       F\n",
        "Log File Information\n       T-3.4E+38 3.4E+38\n",
        "Computation Level Output\n",
        "       F-3.4E+38 3.4E+38       F       F       F       F       F       F       F       F       F"
    ));
    columns(&mut out, &[value(&plan, "Output Interval")?])?;
    writeln!(
        out,
        "Mixed Flow - Acceleration term reduction based on Froude number"
    )?;
    columns(
        &mut out,
        &[
            if value(&plan, "UNET Froude Reduction")? == "False" {
                "F"
            } else {
                "T"
            },
            value(&plan, "UNET Froude Power")?,
            value(&plan, "UNET Froude Limit")?,
            "1",
        ],
    )?;
    out.push_str(&gates.boundary.replace("\r\n", "\n"));
    out.push_str("Breach Data\n       0\nHydrograph Data\n       1\n       F       F       T       F       F               F\n");
    writeln!(
        out,
        "Upstream Flow Hydrograph - {}",
        reach.label(event.upstream)
    )?;
    columns(&mut out, &[&event.inflow.len().to_string()])?;
    for (row, entries) in event.inflow.chunks(5).enumerate() {
        let hours = (row * 5..row * 5 + entries.len())
            .map(|hour| hour.to_string())
            .collect::<Vec<_>>();
        let fields = hours
            .iter()
            .zip(entries)
            .flat_map(|(hour, value)| [hour.as_str(), numeric(value)])
            .collect::<Vec<_>>();
        columns(&mut out, &fields)?;
    }
    out.push_str(" 3.4E+38\n       F       F       F       F       T\nDownstream Rating Curve\n");
    columns(&mut out, &[&rating_count])?;
    write_fields(&mut out, &event.rating)?;
    out.push_str(&internal_observed_section.replace("\r\n", "\n"));
    out.push_str(concat!(
        "Ground Water Interflows\n       0\nOld River Diversions\n       F\n",
        "Lateral Inflows, Ungaged Lateral Inflows, Outlet TS, and Observed DSS\n       0       0       0       0\n",
        "Stage and Flow Boundary and Ungaged Areas\n       0       0\n",
        "Time Slicing Parameters\n       F\nHYDROGRAPH LOCATIONS\n",
    ));
    let requests = plan
        .lines()
        .filter_map(|line| line.strip_prefix("Stage Flow Hydrograph="))
        .map(|item| Ok(reach.node(item)?.to_string()))
        .collect::<R<Vec<_>>>()?;
    writeln!(out, " {} ", requests.len())?;
    write_fields(
        &mut out,
        &requests.iter().map(String::as_str).collect::<Vec<_>>(),
    )?;
    out.push_str("Rules (number of rule sets, number of lookbacks, number of tables)\n       0       0       0\nExtra Commands\n       0\n");
    Ok(out.replace('\n', "\r\n").into_bytes())
}

/// The effective inline profile uses the upper envelope of the approach ground
/// and the authored weir crest, including their crossings.
pub(crate) fn clipped_profile(upstream: &str, structure: &str) -> R<Vec<String>> {
    clipped_profile_with(upstream, structure, |station, _, _| format!("{station:.4}"))
}

pub(crate) fn clipped_profile_with(
    upstream: &str,
    structure: &str,
    format_intersection: impl Fn(f64, f64, &[[f64; 2]]) -> String,
) -> R<Vec<String>> {
    let terrain = fixed_fields(
        upstream,
        "#Sta/Elev",
        value(upstream, "#Sta/Elev")?.parse::<usize>()? * 2,
    )?;
    let crest = fixed_fields(
        structure,
        "#Inline Weir SE",
        value(structure, "#Inline Weir SE")?.parse::<usize>()? * 2,
    )?;
    let points = |fields: &[&str]| {
        fields
            .chunks_exact(2)
            .map(|pair| Ok([pair[0].parse::<f64>()?, pair[1].parse::<f64>()?]))
            .collect::<R<Vec<_>>>()
    };
    let terrain_points = points(&terrain)?;
    let crest_points = points(&crest)?;
    let mut profile = Vec::new();
    let mut intersections = 0;
    for (x, line, other) in [
        (&terrain_points, &terrain, &crest_points),
        (&crest_points, &crest, &terrain_points),
    ] {
        for (index, &[station, height]) in x.iter().enumerate() {
            if other
                .windows(2)
                .find(|line| line[0][0] <= station && station <= line[1][0])
                .is_some_and(|line| {
                    height
                        >= line[0][1]
                            + (station - line[0][0]) / (line[1][0] - line[0][0])
                                * (line[1][1] - line[0][1])
                })
            {
                profile.push((
                    station,
                    line[2 * index].to_owned(),
                    line[2 * index + 1].to_owned(),
                ));
            }
        }
    }
    for land in terrain_points.windows(2) {
        for weir in crest_points.windows(2) {
            if land[1][0] < weir[0][0] || weir[1][0] < land[0][0] {
                continue;
            }
            let slope = |line: &[[f64; 2]]| (line[1][1] - line[0][1]) / (line[1][0] - line[0][0]);
            let (land_slope, weir_slope) = (slope(land), slope(weir));
            if (land_slope - weir_slope).abs() < f64::EPSILON {
                continue;
            }
            let station = (weir[0][1] - land[0][1] + land_slope * land[0][0]
                - weir_slope * weir[0][0])
                / (land_slope - weir_slope);
            if (land[0][0]..=land[1][0]).contains(&station)
                && (weir[0][0]..=weir[1][0]).contains(&station)
            {
                let height = weir[0][1] + (station - weir[0][0]) * weir_slope;
                profile.push((
                    station,
                    format_intersection(station, height, land),
                    format!("{height}"),
                ));
                intersections += 1;
            }
        }
    }
    if intersections != 2 {
        return Err(invalid("expected two inline weir and ground intersections").into());
    }
    profile.sort_by(|left, right| left.0.total_cmp(&right.0));
    Ok(profile
        .into_iter()
        .flat_map(|(_, station, height)| [station, height])
        .collect())
}

pub(crate) fn execution(sources: &ProjectSources) -> R<Vec<u8>> {
    let plan = fs::read_to_string(&sources.plan)?;
    let flow = fs::read_to_string(&sources.unsteady)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let reach = Reach::read(&geometry)?;
    let event = Event::read(&plan, &flow, &reach)?;
    let gates = stock_1d_inline_gates::compile(&geometry, &flow, event.inflow.len() - 1)?;
    let keys = reach
        .sections
        .iter()
        .filter(|(kind, _)| *kind == "1")
        .map(|(_, section)| [reach.river, reach.reach, section.station])
        .collect::<Vec<_>>();
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let tables = table_attributes(&file, &keys)?;
    let centerline = polylines(&file, "/Geometry/River Centerlines", 1)?;
    let cutlines = polylines(&file, "/Geometry/Cross Sections", keys.len())?;
    let mut body = String::new();
    let mut coefficients = Vec::new();
    let mut previous_coefficients = "";
    let mut previous_xs = String::new();
    let mut xs_index = 0;
    let mut roughness = 0;
    let mut elevations = 0;
    for (index, (kind, section)) in reach.sections.iter().enumerate() {
        if *kind == "5" {
            node_header(&mut body, 5, reach.reach, section, None)?;
            let params = section
                .body
                .lines()
                .skip_while(|line| !line.starts_with("IW Dist,WD,Coef,"))
                .nth(1)
                .map(fields)
                .ok_or_else(|| invalid("missing inline weir parameters"))?;
            let &[
                distance,
                width,
                coefficient,
                "0",
                submergence,
                "",
                "-1",
                _,
                design_head,
                _,
                _,
                "",
            ] = params.as_slice()
            else {
                return Err(invalid("unsupported inline ogee geometry").into());
            };
            columns(
                &mut body,
                &[
                    "T",
                    numeric(coefficient),
                    numeric(submergence),
                    "F",
                    "",
                    "3",
                    "F",
                    "F",
                    "F",
                    "F",
                ],
            )?;
            columns(
                &mut body,
                &[
                    "T",
                    design_head,
                    distance,
                    width,
                    distance,
                    "F",
                    value(section.body, "IW Pilot Flow")?,
                    "F",
                    "F",
                    "F",
                    "F",
                    "F",
                ],
            )?;
            body.push_str(&gates.execution.replace("\r\n", "\n"));
            let profile = clipped_profile(reach.sections[index - 1].1.body, section.body)?;
            body.push_str("       1       F\n");
            columns(&mut body, &[&(profile.len() / 2).to_string()])?;
            write_fields(
                &mut body,
                &profile.iter().map(String::as_str).collect::<Vec<_>>(),
            )?;
            let (_, tail) = previous_xs
                .split_once("Section - XS Manning's/Roughness Data\n")
                .ok_or_else(|| invalid("missing inline approach section roughness"))?;
            body.push_str("Section - XS Manning's/Roughness Data\n");
            body.push_str(tail);
            continue;
        }
        let current = value(section.body, "Exp/Cntr")?;
        if current != previous_coefficients {
            let pair = fields(current);
            let &[expansion, contraction] = pair.as_slice() else {
                return Err(invalid("invalid inline cross-section coefficients").into());
            };
            coefficients.extend([
                numeric(contraction).to_owned(),
                numeric(expansion).to_owned(),
                (index + 1).to_string(),
            ]);
            previous_coefficients = current;
        }
        previous_xs.clear();
        let (n, z) = cross_section_with_roughness(
            &mut previous_xs,
            reach.reach,
            section,
            intersection(&cutlines[xs_index], &centerline[0])?,
            tables[xs_index],
            true,
        )?;
        body.push_str(&previous_xs);
        roughness += n;
        elevations += z;
        xs_index += 1;
    }
    let last = reach.sections.len();
    let last_field = last.to_string();
    let short = value(&plan, "Short Identifier")?;
    let mut out = format!("{BANNER}\nSection - Arrays Sizes\n{short:<64}\n");
    // Native arrays reserve extra ordinates for the qualified single-weir layout.
    columns(
        &mut out,
        &[
            "1",
            "1",
            "0",
            &(roughness + 3).to_string(),
            &(elevations + 23).to_string(),
            "F",
        ],
    )?;
    columns(
        &mut out,
        &[
            &last_field,
            &(last + 2).to_string(),
            "0",
            "0",
            "0",
            "0",
            "1",
            "0",
        ],
    )?;
    columns(
        &mut out,
        &["0", "1", "0", "F", "T", "0", "0", "0", "0", "0", "0", "0"],
    )?;
    columns(
        &mut out,
        &["0", "0", "F", "F", "0", "0", "0", "F", "0", "0", "F"],
    )?;
    columns(&mut out, &["0"])?;
    columns(
        &mut out,
        &[
            "1",
            "1",
            "0",
            "F",
            "T",
            "F",
            "0",
            &last_field,
            value(&plan, "Split Flow NTrial")?,
            "F",
            "F",
            "F",
            "0",
        ],
    )?;
    columns(
        &mut out,
        &[
            value(&plan, "K Sum by GR")?,
            numeric(value(&plan, "Std Step Tol")?),
            "F",
            numeric(value(&plan, "Critical Tol")?),
            value(&plan, "Num of Std Step Trials")?,
            numeric(value(&plan, "Max Error Tol")?),
            ".01",
            "T",
            value(&geometry, "Composite Channel Slope").unwrap_or("5"),
            "T",
            "F",
        ],
    )?;
    out.push_str("Section - Expansion and Contraction Coefficients\n");
    columns(
        &mut out,
        &coefficients.iter().map(String::as_str).collect::<Vec<_>>(),
    )?;
    out.push_str("Section - Job Control\n       1       1       1       F       F       1\nSection - Junction Information\nSection - Reach Boundaries\n");
    writeln!(
        out,
        "       T       T       1{last:>8}{:8}{:<16}       F       F",
        "", reach.river
    )?;
    out.push_str(concat!(
        "Section - Encroachment Data\nSection - Observed Water Surface Data\nSection - Roughness Change Factors\nSection - Breach Data\n",
        "Section - Storage Area Data\nSection - Storage Area Connection Data\nSection - Pump Station Data\nSection - River Reach Data\n",
    ));
    out.push_str(&body);
    Ok(out.replace('\n', "\r\n").into_bytes())
}
