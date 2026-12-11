//! HEC-RAS 7.0.2 positional sidecars for the qualified SI Weise flume.
use crate::{
    R, event_date, invalid, junction_boundary, junction_hdf, parse_dates,
    sidecar::{EtherRelease, Sidecars, synthetic_execution},
    source::ProjectSources,
    stock_1d::BANNER,
    stock_1d_execution::{columns, numeric},
    value,
};
use hdf5_reader::Hdf5File;
use roxmltree::{Document, Node};
use std::{fmt::Write, fs};

const SYNTHETIC_RIVER: &str = "Fake River";
const SYNTHETIC_REACH: &str = "Fake Reach";
const SYNTHETIC_UPSTREAM: &str = "100";
const SYNTHETIC_DOWNSTREAM: &str = "0";
const METRES_PER_FOOT: f64 = 0.3048;
const LBS_PER_CUBIC_FOOT_PER_KG_PER_CUBIC_METRE: f64 = 0.062427960576145;

fn compact(number: f64, digits: usize) -> String {
    let text = format!("{number:.digits$}");
    let text = if digits == 0 {
        &text
    } else {
        text.trim_end_matches('0').trim_end_matches('.')
    };
    numeric(text).to_owned()
}

fn metric_length(raw: &str, digits: usize) -> R<String> {
    let metres: f64 = raw.parse()?;
    if !metres.is_finite() || metres < 0.0 {
        return Err(invalid("invalid Weise metric length").into());
    }
    Ok(compact(metres / METRES_PER_FOOT, digits))
}

fn unit_weight(raw: &str) -> R<String> {
    let weight: f64 = raw.parse()?;
    if !weight.is_finite() || weight <= 0.0 {
        return Err(invalid("invalid Weise sediment unit weight").into());
    }
    Ok(compact(
        weight * LBS_PER_CUBIC_FOOT_PER_KG_PER_CUBIC_METRE,
        2,
    ))
}

fn grain_diameter(raw: &str) -> R<String> {
    // Native converts the authored millimetres in single precision.
    const MILLIMETRES_TO_FEET: f32 = (1.0 / (METRES_PER_FOOT * 1000.0)) as f32;
    let feet = f64::from(raw.parse::<f32>()? * MILLIMETRES_TO_FEET);
    if !feet.is_finite() || feet <= 0.0 {
        return Err(invalid("invalid Weise grain diameter").into());
    }
    let exponent = feet.log10().floor() as i32;
    if feet < 0.1 {
        // Legacy short scientific fields truncate the mantissa to fit eight columns.
        let mantissa = (feet / 10_f64.powi(exponent) * 100.0).floor() / 100.0;
        Ok(format!("{mantissa:.2}E{exponent:+03}"))
    } else {
        Ok(compact(feet, usize::try_from(6 - exponent)?))
    }
}

fn child<'a, 'input>(node: Node<'a, 'input>, name: &str) -> R<Node<'a, 'input>> {
    node.children()
        .find(|n| n.has_tag_name(name))
        .ok_or_else(|| invalid(&format!("missing Weise sediment {name} element")).into())
}

fn attr<'a>(node: Node<'a, '_>, key: &str) -> R<&'a str> {
    node.attribute(key)
        .ok_or_else(|| invalid(&format!("missing Weise sediment {key} attribute")).into())
}

fn child_attr<'a>(node: Node<'a, '_>, name: &str, key: &str) -> R<&'a str> {
    attr(child(node, name)?, key)
}

fn write_job_control(out: &mut String, plan: &str, dss: &str) -> R<()> {
    // The historical unsteady control block uses feet even when the plan HDF is SI.
    let mut legacy_plan = String::new();
    for line in plan.lines() {
        let key = line.split_once('=').map(|(key, _)| key);
        let normalized = match key {
            Some("UNET DZMax Abort") => Some(("UNET DZMax Abort", 2)),
            Some("UNET ZTol") => Some(("UNET ZTol", 4)),
            Some("UNET ZSATol") => Some(("UNET ZSATol", 4)),
            _ => None,
        };
        if let Some((key, digits)) = normalized {
            writeln!(
                legacy_plan,
                "{key}={}",
                metric_length(value(plan, key)?, digits)?
            )?;
        } else {
            writeln!(legacy_plan, "{line}")?;
        }
    }
    junction_boundary::job_control(out, &legacy_plan, dss)
}

fn plan_columns(out: &mut String, plan: &str, keys: &[&str]) -> R<()> {
    let entries = keys
        .iter()
        .map(|key| value(plan, key).map(numeric))
        .collect::<R<Vec<_>>>()?;
    columns(out, &entries)
}

fn write_grains(out: &mut String, root: Node<'_, '_>) -> R<usize> {
    let groups = child(root, "Grain_Classes")?;
    let parameter = |bound| {
        groups
            .children()
            .find(|n| {
                n.has_tag_name("Grain_Class_Parameter") && n.attribute("Bound") == Some(bound)
            })
            .ok_or_else(|| invalid(&format!("missing Weise {bound} grain class parameter")))
    };
    let [
        labels,
        upper,
        midpoint,
        lower,
        gravity,
        porosity,
        weight,
        cohesive,
        settle,
    ] = [
        "Label",
        "Upper",
        "Midpoint",
        "Lower",
        "SpecificGravity",
        "Porosity",
        "Unit_Weight",
        "Cohesive",
        "SettleDepth",
    ]
    .map(parameter)
    .into_iter()
    .collect::<Result<Vec<_>, _>>()?
    .try_into()
    .map_err(|_| invalid("incomplete Weise grain class fields"))?;
    let count = labels
        .attributes()
        .filter(|field| field.name().starts_with("Label"))
        .count();
    if count != 20 || attr(groups, "Density_Method")? != "0" {
        return Err(invalid("unsupported Weise grain class layout").into());
    }
    for index in 1..=count {
        attr(labels, &format!("Label{index}"))?;
        let key = format!("GC{index}");
        columns(
            out,
            &[
                &grain_diameter(attr(upper, &key)?)?,
                &grain_diameter(attr(midpoint, &key)?)?,
                &grain_diameter(attr(lower, &key)?)?,
                numeric(attr(gravity, &format!("SG{index}"))?),
                numeric(attr(porosity, &format!("Porosity{index}"))?),
                &unit_weight(attr(weight, &format!("UW{index}"))?)?,
                attr(cohesive, &format!("KP{index}"))?,
                numeric(attr(settle, &format!("De{index}"))?),
            ],
        )?;
    }
    Ok(count)
}

fn sediment_records(out: &mut String, plan: &str, doc: &Document<'_>) -> R<()> {
    let root = doc.root_element();
    let sorting = child(root, "Sorting")?;
    let routing = child(root, "Routing")?;
    let weight = child(root, "Unit_Weight")?;
    let bst = child(root, "BSTEM_Options")?;
    let options = child(sorting, "Mixing_Options")?;
    if attr(sorting, "Method")? != "Active Layer"
        || child_attr(options, "Exchange_Increment", "Method")? != "Toro-Escobar Ratio"
        || child_attr(root, "Transport", "Function")? != "Wu"
        || child_attr(root, "Calibrate", "Transport")? != "0"
        || child_attr(root, "Cohesive", "Method")? != "Transport Function"
        || child_attr(root, "Fall_Vel", "Method")? != "Soulsby"
        || attr(weight, "UWType")? != "Sand_Silt_Clay"
        || value(plan, "Bed Roughness Predictor")? != "0"
        || value(plan, "Energy Slope Method")? != "1"
        || plan.lines().any(|line| line.starts_with("Dredge Event="))
    {
        return Err(invalid("unsupported Weise sediment methods").into());
    }
    columns(
        out,
        &[
            value(plan, "Sorting and Armoring Iterations")?,
            // Mode IDs in this record are solver ordinals for the guarded methods.
            "1",
            value(plan, "Volume Change Method")?,
            numeric(value(plan, "XS Update Threshold")?),
            numeric(value(plan, "Hydraulics Update Threshold")?),
            "0",
            value(plan, "Sediment Retention Method")?,
        ],
    )?;
    columns(
        out,
        &[
            numeric(child_attr(root, "Specifc_Gravity", "SG")?),
            numeric(child_attr(root, "Shape_Factor", "SF")?),
            "0",
            "0",
            "0",
        ],
    )?;
    columns(
        out,
        &[
            attr(routing, "Method")?,
            numeric(child_attr(routing, "Adaptation", "L_tot")?),
        ],
    )?;
    let bulk = child(weight, "UW")?;
    columns(
        out,
        &[
            &unit_weight(attr(bulk, "Sand")?)?,
            &unit_weight(attr(bulk, "Silt")?)?,
            &unit_weight(attr(bulk, "Clay")?)?,
            "0",
        ],
    )?;
    plan_columns(
        out,
        plan,
        &[
            "Number of US Weighted Cross Sections",
            "Number of DS Weighted Cross Sections",
            "Upstream XS Weight",
            "Main XS Weight",
            "Downstream XS Weight",
        ],
    )?;
    plan_columns(
        out,
        plan,
        &[
            "Number of DS XS's Weighted with US Boundary",
            "Upstream Boundary Weight",
            "Weight of XSs Associated with US Boundary",
        ],
    )?;
    plan_columns(
        out,
        plan,
        &[
            "Number of US XS's Weighted with DS Boundary",
            "Downstream Boundary Weight",
            "Weight of XSs Associated with DS Boundary",
        ],
    )?;
    columns(
        out,
        &[
            value(plan, "Sediment Output Level")?,
            value(plan, "Mass or Volume Output")?,
            value(plan, "Output Increment Type")?,
            value(plan, "Profile and TS Output Increment")?,
            "1",
            value(plan, "XS Output Flag")?,
            value(plan, "XS Output Increment")?,
            value(plan, "Read HDF5 Sediment Hotstart")?,
            "0",
            value(plan, "Write HDF5 File")?,
            value(plan, "Write Binary Output")?,
            value(plan, "Write DSS Sediment File")?,
            "0",
            "0",
        ],
    )?;
    columns(out, &["0"])?;
    let grain_count = write_grains(out, root)?;
    columns(out, &["11", "F"])?; // Wu transport without transport calibration.
    columns(
        out,
        &[
            "2",
            "2",
            "3",
            child_attr(root, "Movable", "Channels")?,
            "70",
            "30",
            "0",
            "0",
            "",
            "0",
        ],
    )?;
    writeln!(out, "{}", child_attr(root, "Fall_Vel", "Method")?)?;
    columns(out, &["F", "1"])?;
    out.push_str(
        "Section - Lateral Structures\n       0\nSection - Sediment Boundary Conditions\n",
    );
    let loads = child(root, "Load_Specification")?
        .children()
        .filter(|node| node.has_tag_name("Node"))
        .count();
    columns(out, &[&loads.to_string()])?;
    out.push_str("       0\nSection - BSTEM Records\n");
    columns(
        out,
        &[
            "0",
            child_attr(root, "BSTEM", "Method")?,
            child_attr(root, "BSTEM_GW", "Method")?,
            attr(bst, "n_Node")?,
            attr(bst, "n_TS")?,
            &grain_count.to_string(),
            attr(bst, "Use_Trans_Fnc")?,
            attr(bst, "Grain_Shear")?,
            attr(bst, "Transport_Function")?,
            attr(bst, "Scour_Sorting")?,
            attr(bst, "BSTEM_Protection")?,
        ],
    )
}

fn boundary(
    project: &str,
    plan: &str,
    flow: &str,
    stem: &str,
    short: &str,
    doc: &Document<'_>,
) -> R<Vec<u8>> {
    let (start, end) = parse_dates(plan)?;
    if end <= start
        || value(flow, "Use Restart")? != "0"
        || flow
            .lines()
            .any(|line| line.starts_with("Initial Storage Elev="))
        || value(plan, "UNET Froude Reduction")? != "False"
    {
        return Err(invalid("unsupported Weise start or initial conditions").into());
    }
    let boundaries = flow
        .lines()
        .filter(|line| line.starts_with("Boundary Location="))
        .count();
    if boundaries != 2
        || !value(plan, "Extra Computation Commands")
            .unwrap_or_default()
            .is_empty()
    {
        return Err(invalid("unsupported Weise hydraulic boundary or extra command layout").into());
    }
    let count = (boundaries + 1).to_string();
    let counts = "       1       1       0       0\n       0       0\n       F\n";
    let mut out = format!("{BANNER}\n{counts}");
    out.push_str(concat!(
        "       1\nInitial Conditions Flow Information\n       1        Initial Profile\n",
        " 3.1E+38       2\nFlow and Seasonal Roughness Flag (plan)\n       F       F\n",
        "       2       0       0\n       3       0    .001\n 3.1E+38\n",
    ));
    writeln!(
        out,
        "{counts}Project Title, Plan Title and Plan ShortID\n{}\n{}\n{short:<64}",
        value(project, "Proj Title")?,
        value(plan, "Plan Title")?
    )?;
    write_job_control(&mut out, plan, &format!("{stem}.dss"))?;
    writeln!(
        out,
        "Computational Time Window\n  Start Date/Time       = {}\n  End Date/Time         = {}",
        event_date(start),
        event_date(end)
    )?;
    out.push_str(concat!(
        "Initial Conditions (use restart file?)\n       F\n",
        "Log File Information\n       T-3.4E+38 3.4E+38\n",
        "Computation Level Output\n",
        "       F-3.4E+38 3.4E+38       F       F       F       F       F       F       F       F       F",
    ));
    columns(&mut out, &[value(plan, "Mapping Interval")?])?;
    out.push_str("Mixed Flow - Acceleration term reduction based on Froude number\n");
    columns(
        &mut out,
        &[
            "F",
            numeric(value(plan, "UNET Froude Power")?),
            numeric(value(plan, "UNET Froude Limit")?),
            "1",
        ],
    )?;
    out.push_str(concat!(
        "Number of Gate Groups and Internal Boundaries with Gates\n       0       0       0       0\n",
        "Breach Data\n       0\nHydrograph Data\n",
    ));
    columns(&mut out, &[&count])?;
    out.push_str("       F       F       T       F       F               F\n");
    // The synthetic reach carries only a placeholder hydrograph. Real 2D
    // discharge and stage series are stored in the prepared HDF.
    writeln!(
        out,
        "Upstream Flow Hydrograph - River: {SYNTHETIC_RIVER}  Reach: {SYNTHETIC_REACH}  RS: {SYNTHETIC_UPSTREAM}"
    )?;
    columns(&mut out, &["2"])?;
    columns(
        &mut out,
        &["0", SYNTHETIC_UPSTREAM, "8760", SYNTHETIC_UPSTREAM],
    )?;
    out.push_str(concat!(
        " 3.4E+38\n       F       F       F       T       F\nDownstream Normal Depth\n    .001\n",
        "Internal Observed Stage/Flow Boundaries\n       0\nGround Water Interflows\n       0\n",
        "Old River Diversions\n       F\n",
        "Lateral Inflows, Ungaged Lateral Inflows, Outlet TS, and Observed DSS\n       0       0       0       0\n",
        "Stage and Flow Boundary and Ungaged Areas\n       0       0\n",
        "Time Slicing Parameters\n       F\nHYDROGRAPH LOCATIONS\n 0 \n",
        "Rules (number of rule sets, number of lookbacks, number of tables)\n       0       0       0\n",
        "Extra Commands\n       0\n",
    ));
    sediment_records(&mut out, plan, doc)?;
    Ok(out.replace('\n', "\r\n").into_bytes())
}

fn hydraulic_table(cache: &Hdf5File) -> R<String> {
    let prop = |key| cache.dataset(&format!("/Geometry/GeomPreprocess/XSEC Properties/{key}"));
    let start = prop("ZSTRT")?.read_array::<f32>()?;
    let step = prop("ZINC")?.read_array::<f32>()?;
    let info = cache
        .dataset("/Geometry/Cross Sections/Property Tables/XSEC Info")?
        .read_array::<i32>()?;
    if start.shape() != [2]
        || step.shape() != [2]
        || info.shape() != [2, 3]
        || start[[0]] != start[[1]]
        || step[[0]] != step[[1]]
        || info[[0, 1]] != info[[1, 1]]
        || info[[0, 1]] < 2
    {
        return Err(invalid("unexpected Weise synthetic hydraulic table layout").into());
    }
    let mut out = String::new();
    columns(
        &mut out,
        &[
            &metric_length(&start[[0]].to_string(), 2)?,
            &metric_length(&step[[0]].to_string(), 2)?,
            &(info[[0, 1]] - 1).to_string(),
        ],
    )?;
    Ok(out.trim_end_matches('\n').to_owned())
}

fn execution(
    sources: &ProjectSources,
    project: &str,
    plan: &str,
    geometry: &str,
    short: &str,
) -> R<Vec<u8>> {
    let (area, _) = value(geometry, "Storage Area")?
        .split_once(',')
        .ok_or_else(|| invalid("missing Weise flow area"))?;
    let area = area.trim();
    let count: usize = value(geometry, "Storage Area Surface Line")?.parse()?;
    let (expansion, contraction) = value(project, "Default Exp/Contr")?
        .split_once(',')
        .ok_or_else(|| invalid("missing Weise loss coefficients"))?;
    let cache = Hdf5File::open(&sources.geometry_hdf)?;
    let nodes = cache.dataset("/Geometry/GeomPreprocess/Node Info/Node Attributes")?;
    if !area.is_ascii()
        || area.len() > 16
        || value(geometry, "Storage Area Is2D")? != "-1"
        || cache
            .dataset(&format!("/Geometry/2D Flow Areas/{area}/Perimeter"))?
            .shape()
            != [u64::try_from(count)?, 2]
        || nodes.shape() != [3]
        || crate::geometry_source::area_node(&cache, area)? != 1
        || junction_hdf::node_index(
            &nodes,
            [SYNTHETIC_RIVER, SYNTHETIC_REACH, SYNTHETIC_UPSTREAM],
        )? != 2
        || junction_hdf::node_index(
            &nodes,
            [SYNTHETIC_RIVER, SYNTHETIC_REACH, SYNTHETIC_DOWNSTREAM],
        )? != 3
    {
        return Err(invalid("unexpected Weise synthetic reach or 2D area layout").into());
    }
    let area_record = format!("SA     8{:56}{area:<16}", "");
    let area_controls = format!("       0       0       0{count:>8}       T");
    let scaffold = String::from_utf8(
        synthetic_execution(
            short,
            [&area_record, &area_controls],
            EtherRelease::V702,
            (expansion, contraction),
            "       1       1       1       F       F       1",
        )
        .map_err(|error| invalid(&error))?,
    )?;
    let mut controls = String::new();
    columns(
        &mut controls,
        &[
            value(plan, "K Sum by GR")?,
            numeric(value(plan, "Std Step Tol")?),
            "F",
            &metric_length(value(plan, "Critical Tol")?, 4)?,
            value(plan, "Num of Std Step Trials")?,
            &metric_length(value(plan, "Max Error Tol")?, 4)?,
            &metric_length(value(plan, "Std Step Tol")?, 4)?,
            "T",
            value(geometry, "Composite Channel Slope")?,
            "T",
            "F",
        ],
    )?;
    let table = hydraulic_table(&cache)?;
    let mut output = String::new();
    let mut replaced = [0; 3];
    for record in scaffold.lines() {
        let record = match record {
            "       0       0       F       F       0       0       0       F       0       0       F" =>
            {
                replaced[0] += 1;
                "       0       0       F       T       0       0       0       F       0       0       F"
            }
            "       0     .01       F     .01      20      .3     .01       T       5       T       F" =>
            {
                replaced[1] += 1;
                controls.trim_end_matches('\n')
            }
            "      .5     .47      20" => {
                replaced[2] += 1;
                &table
            }
            _ => record,
        };
        writeln!(output, "{record}\r")?;
    }
    if replaced != [1, 1, 2] {
        return Err(invalid("changed Weise synthetic scaffold record positions").into());
    }
    Ok(output.into_bytes())
}

pub(crate) fn compile(sources: &ProjectSources) -> R<Sidecars> {
    let project = fs::read_to_string(&sources.project)?;
    let plan = fs::read_to_string(&sources.plan)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let flow = fs::read_to_string(&sources.unsteady)?;
    let sediment = fs::read_to_string(
        sources
            .sediment
            .as_ref()
            .ok_or_else(|| invalid("missing Weise sediment input"))?,
    )?;
    let doc = Document::parse(&sediment)?;
    let short = value(&plan, "Short Identifier")?;
    let stem = sources
        .project
        .file_stem()
        .and_then(|name| name.to_str())
        .ok_or_else(|| invalid("invalid Weise project filename"))?;
    if sources.english || !sources.sediment_active || short.len() > 64 || !short.is_ascii() {
        return Err(invalid("unsupported Weise solver settings").into());
    }
    Ok(Sidecars {
        boundary: boundary(&project, &plan, &flow, stem, short, &doc)?,
        execution: execution(sources, &project, &plan, &geometry, short)?,
    })
}
