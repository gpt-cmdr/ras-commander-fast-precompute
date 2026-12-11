//! HEC-RAS 7.0.2 execution and boundary sidecars for stock SedRuleLat p05.

use crate::{
    R, invalid,
    junction_execution::{intersection, polylines, table_attributes},
    parse_dates,
    pumps_plan::{Location, Nodes, fields, records},
    pumps_rules, read_series, series_rows,
    sidecar::Sidecars,
    source::{ProjectSources, read_ras_text},
    stock_1d::{BANNER, StorageRatingProfile, boundary_for, decimal},
    stock_1d_execution::{
        Section, columns, cross_section, fixed_fields, node_header, numeric, storage_areas,
    },
    three_reaches_execution::headwater_bindings,
    three_reaches_x_sections::normalize_manning,
    value,
};
use hdf5_reader::Hdf5File;
use roxmltree::{Document, Node};
use std::fmt::Write;

const RULES_FOOTER: &str = "Rules (number of rule sets, number of lookbacks, number of tables)\r\n       0       0       0\r\nExtra Commands\r\n       0\r\n";

fn rule_gate(flow: &str) -> R<(Location<'_>, &str, [&str; 5])> {
    let mut boundaries = flow
        .split("\nBoundary Location=")
        .skip(1)
        .filter_map(|block| block.split_once('\n'));
    let (position, body) = boundaries
        .find(|(_, block)| records(block, "Rule Gate Data").next().is_some())
        .ok_or_else(|| invalid("missing lateral sediment rule gate"))?;
    let values = fields(value(body, "Rule Gate Data")?);
    let [gate, a, b, initial, d, e] = values.as_slice() else {
        return Err(invalid("invalid lateral sediment gate controls").into());
    };
    Ok((Location::parse(position)?, gate, [a, b, initial, d, e]))
}

fn lateral(
    out: &mut String,
    file: &Hdf5File,
    nodes: &Nodes,
    section: &Section<'_>,
    flow: &str,
) -> R<()> {
    let (location, rule_name, controls) = rule_gate(flow)?;
    if section.station != location.station {
        return Err(invalid("lateral rule fails to bind to the authored weir").into());
    }
    let body = section.body;
    let end = fields(value(body, "Lateral Weir End")?);
    let ["", "", "", area] = end.as_slice() else {
        return Err(invalid("lateral sediment gate requires storage outlet").into());
    };
    if value(body, "Lateral Weir Pos")? != "3" || value(body, "Lateral Weir Flap Gates")? != "0" {
        return Err(invalid("unsupported lateral sediment weir settings").into());
    }
    let target = nodes.named(area, "Storage Area")?;
    let crest_count: usize = value(body, "Lateral Weir SE")?.parse()?;
    let table = file.dataset("/Geometry/Structures/Default Weir Connectivity")?;
    let count = usize::try_from(
        *table
            .shape()
            .first()
            .ok_or_else(|| invalid("missing lateral connectivity layout"))?,
    )?;
    let bindings = headwater_bindings(
        file,
        0,
        [location.river, location.reach, location.station],
        count,
    )?;
    let mut lines = body.lines();
    if !lines.any(|line| line.starts_with("LW Gate Name Wd,")) {
        return Err(invalid("missing lateral sediment gate geometry").into());
    }
    let gate = fields(
        lines
            .next()
            .ok_or_else(|| invalid("missing lateral gate geometry record"))?,
    );
    let [
        name,
        width,
        height,
        invert,
        sluice,
        transition,
        opening,
        head,
        "0",
        weir,
        "0",
        "",
        "",
        openings,
        "0",
        orifice,
        "0",
        _,
        _,
        "0",
        "0",
        "0",
        "0",
    ] = gate.as_slice()
    else {
        return Err(invalid("unsupported lateral sediment gate geometry").into());
    };
    if *name != rule_name {
        return Err(invalid("mismatched authored lateral gate names").into());
    }
    let opening_count = openings.parse::<usize>()?;
    let mut positions = Vec::new();
    for line in lines.take(opening_count.div_ceil(10)) {
        for field in line.as_bytes().chunks(8) {
            positions.push(std::str::from_utf8(field)?.trim());
        }
    }
    if positions.len() != opening_count {
        return Err(invalid("incorrect lateral gate centerline count").into());
    }
    node_header(out, 6, location.reach, section, None)?;
    columns(
        out,
        &[
            "F",
            numeric(value(body, "Lateral Weir Coef")?),
            ".98",
            "F",
            "",
            "",
            "F",
            "F",
            "T",
            "F",
        ],
    )?;
    columns(
        out,
        &[
            "2",
            &crest_count.to_string(),
            "T",
            "4",
            numeric(value(body, "Lateral Weir Distance")?),
            "T",
            "1",
            "F",
            ".02",
            "F",
            "F",
            "F",
            "F",
            "",
            "",
            numeric(value(body, "Lateral Weir WD")?),
            "",
            "F",
            "F",
            "0",
        ],
    )?;
    columns(
        out,
        &[
            "T",
            &target.to_string(),
            "F",
            "0",
            "F",
            "F",
            "F",
            "0",
            "0",
            "T",
            &count.to_string(),
            "0",
            "F",
        ],
    )?;
    let values = bindings
        .into_iter()
        .flat_map(|(node, distance)| [node.to_string(), distance.to_string()])
        .collect::<Vec<_>>();
    for row in values.chunks(10) {
        columns(out, &row.iter().map(String::as_str).collect::<Vec<_>>())?;
    }
    for row in fixed_fields(body, "Lateral Weir SE", crest_count * 2, 10, 8)?.chunks(10) {
        columns(out, row)?;
    }
    out.push_str(" 3.4E+38\nSection - Gate Data\n");
    write!(out, "{name:<16}")?;
    columns(
        out,
        &[
            numeric(height),
            numeric(width),
            numeric(invert),
            numeric(orifice),
            "F",
            openings,
            "F",
            "F",
        ],
    )?;
    out.push_str("Section - Hydraulic Gate Computation Data\n");
    columns(
        out,
        &[
            "0",
            numeric(sluice),
            numeric(transition),
            numeric(opening),
            numeric(head),
            numeric(weir),
            "",
            "F",
            "F",
            "F",
        ],
    )?;
    columns(out, &["F", "F", "F", "1", ""])?;
    out.push_str("Section - Gate Opening Data\n");
    columns(out, &[openings, numeric(controls[2])])?;
    out.push_str("Section - Gate Centerline Data\n");
    columns(out, &[openings])?;
    for row in positions.chunks(10) {
        columns(out, row)?;
    }
    Ok(())
}

fn storage_outline(body: &str) -> R<String> {
    const KEY: &str = "Storage Area Surface Line";
    let count: usize = value(body, KEY)?.parse()?;
    if count < 3 {
        return Err(invalid("missing sediment storage outline").into());
    }
    let fields = fixed_fields(body, KEY, count * 3, 3, 16)?;
    let mut records = fields.chunks_exact(3).collect::<Vec<_>>();
    if records[0][..2] != records[count - 1][..2] {
        records.push(records[0]);
    }
    let xy = records
        .iter()
        .map(|point| Ok([point[0].parse::<f64>()?, point[1].parse::<f64>()?]))
        .collect::<R<Vec<_>>>()?;
    let signed_area = xy
        .windows(2)
        .map(|edge| edge[0][0] * edge[1][1] - edge[1][0] * edge[0][1])
        .sum::<f64>();
    if !signed_area.is_finite() || signed_area == 0.0 {
        return Err(invalid("degenerate sediment storage outline").into());
    }
    // The shared execution writer reverses the record order. Supply a
    // counterclockwise source ring so the serialized outline is clockwise.
    if signed_area < 0.0 {
        records.reverse();
    }
    let (prefix, old) = body
        .split_once("Storage Area Surface Line=")
        .ok_or_else(|| invalid("missing sediment storage outline header"))?;
    let mut out = format!("{prefix}{KEY}= {} \n", records.len());
    for row in records {
        writeln!(out, "{:>16}{:>16}{:>16}", row[0], row[1], row[2])?;
    }
    for line in old.split_inclusive('\n').skip(count + 1) {
        out.push_str(line);
    }
    Ok(out)
}

fn execution(plan: &str, flow: &str, geometry: &str, file: &Hdf5File, nodes: &Nodes) -> R<Vec<u8>> {
    let (reach, storage) = geometry
        .split_once("\nStorage Area=")
        .ok_or_else(|| invalid("missing sediment storage area"))?;
    if storage.contains("\nStorage Area=") {
        return Err(invalid("expected one sediment storage area").into());
    }
    let (storage_head, storage_body) = storage
        .split_once('\n')
        .ok_or_else(|| invalid("missing sediment storage polygon"))?;
    let storage_name = fields(storage_head);
    let area = storage_name
        .first()
        .ok_or_else(|| invalid("missing sediment storage name"))?;
    let id = fields(value(reach, "River Reach")?);
    let [river, reach_name] = id.as_slice() else {
        return Err(invalid("expected one sediment river reach").into());
    };
    let mut sections = Vec::new();
    for raw in reach.split("\nType RM Length L Ch R =").skip(1) {
        let (header, body) = raw
            .split_once('\n')
            .ok_or_else(|| invalid("invalid authored sediment reach node"))?;
        let data = fields(header);
        let [kind @ ("1" | "6"), station, left, channel, right] = data.as_slice() else {
            return Err(invalid("unsupported sediment reach node").into());
        };
        sections.push((
            *kind,
            Section {
                station,
                lengths: [left, channel, right],
                body,
            },
        ));
    }
    if sections.iter().filter(|(kind, _)| *kind == "6").count() != 1 {
        return Err(invalid("expected one lateral structure in the sediment reach").into());
    }
    let keys = sections
        .iter()
        .filter(|(kind, _)| *kind == "1")
        .map(|(_, section)| [*river, *reach_name, section.station])
        .collect::<Vec<_>>();
    let properties = table_attributes(file, &keys)?;
    let center = polylines(file, "/Geometry/River Centerlines", 1)?;
    let cutlines = polylines(file, "/Geometry/Cross Sections", keys.len())?;
    let first = 2; // One storage solver node precedes the river reach.
    let last = first + sections.len() - 1;
    let mut coefficient_rows = Vec::new();
    let mut previous = None;
    let mut roughness = 0;
    let mut elevations = 0;
    let mut index = 0;
    let mut records = String::new();
    for (i, (kind, section)) in sections.iter().enumerate() {
        if *kind == "6" {
            lateral(&mut records, file, nodes, section, flow)?;
            continue;
        }
        let parts = fields(value(section.body, "Exp/Cntr")?);
        let [exp, cntr] = parts.as_slice() else {
            return Err(invalid("invalid sediment expansion and contraction coefficients").into());
        };
        let pair = [*cntr, *exp];
        if previous != Some(pair) {
            coefficient_rows.extend([
                numeric(cntr).to_owned(),
                numeric(exp).to_owned(),
                (first + i).to_string(),
            ]);
            previous = Some(pair);
        }
        let normalized = normalize_manning(section.body)?;
        let source = Section {
            body: &normalized,
            ..*section
        };
        let (n, z) = cross_section(
            &mut records,
            reach_name,
            &source,
            intersection(&cutlines[index], &center[0])?,
            properties[index],
        )?;
        index += 1;
        roughness += n;
        elevations += z;
    }
    let mut out = String::new();
    writeln!(
        out,
        "{BANNER}\nSection - Arrays Sizes\n{:<64}",
        value(plan, "Short Identifier")?
    )?;
    // The legacy single-reach lateral layout reserves three entries for the
    // storage and gate settings independently of the cross-section count.
    columns(
        &mut out,
        &[
            "1",
            "3",
            "0",
            &roughness.to_string(),
            &elevations.to_string(),
            "F",
        ],
    )?;
    columns(
        &mut out,
        &[
            &last.to_string(),
            &(last + 1).to_string(),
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
        &["0", "0", "0", "F", "T", "1", "0", "0", "1", "0", "0", "0"],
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
            "3",
            "0",
            "F",
            "T",
            "F",
            "0",
            &last.to_string(),
            value(plan, "Split Flow NTrial")?,
            "F",
            "F",
            "F",
            "0",
        ],
    )?;
    columns(
        &mut out,
        &[
            value(plan, "K Sum by GR")?,
            numeric(value(plan, "Std Step Tol")?),
            "F",
            numeric(value(plan, "Critical Tol")?),
            value(plan, "Num of Std Step Trials")?,
            numeric(value(plan, "Max Error Tol")?),
            ".01",
            "T",
            value(geometry, "Composite Channel Slope")?,
            "T",
            "F",
        ],
    )?;
    out.push_str("Section - Expansion and Contraction Coefficients\n");
    for row in coefficient_rows.chunks(9) {
        columns(
            &mut out,
            &row.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    out.push_str("Section - Job Control\n       1       1       1       F       F       1\nSection - Junction Information\nSection - Reach Boundaries\n");
    writeln!(
        out,
        "       T       T{first:>8}{last:>8}{:8}{river:<16}       F       F",
        ""
    )?;
    out.push_str("Section - Encroachment Data\nSection - Observed Water Surface Data\nSection - Roughness Change Factors\nSection - Breach Data\n");
    let storage_shape = storage_outline(storage_body)?;
    storage_areas(&mut out, &[(area, &storage_shape)])?;
    out.push_str("Section - Storage Area Connection Data\nSection - Pump Station Data\nSection - River Reach Data\n");
    out.push_str(&records);
    Ok(out.replace('\n', "\r\n").into_bytes())
}

fn child<'a, 'input>(parent: Node<'a, 'input>, key: &str) -> R<Node<'a, 'input>> {
    parent
        .children()
        .find(|node| node.has_tag_name(key))
        .ok_or_else(|| invalid(&format!("missing SedRuleLat sediment {key}")).into())
}

fn attr<'a>(node: Node<'a, '_>, key: &str) -> R<&'a str> {
    node.attribute(key)
        .ok_or_else(|| invalid(&format!("missing SedRuleLat sediment {key} attribute")).into())
}

fn child_attr<'a>(parent: Node<'a, '_>, key: &str, field: &str) -> R<&'a str> {
    attr(child(parent, key)?, field)
}

// A three-significant-digit scientific mantissa is truncated in the native
// eight-column grain fields. Decimal quantities use seven significant digits.
fn diameter(raw: &str) -> R<String> {
    const MILLIMETRES_TO_FEET: f32 = (1.0f64 / 304.8) as f32;
    let feet = f64::from(raw.parse::<f32>()? * MILLIMETRES_TO_FEET);
    if !feet.is_finite() || feet <= 0.0 {
        return Err(invalid("invalid sediment grain diameter").into());
    }
    let exponent = feet.log10().floor() as i32;
    if feet < 0.1 {
        let mantissa = (feet / 10_f64.powi(exponent) * 100.0).floor() / 100.0;
        Ok(format!("{mantissa:.2}E{exponent:+03}"))
    } else {
        let digits = usize::try_from(6 - exponent)?;
        let text = format!("{feet:.digits$}");
        Ok(numeric(text.trim_end_matches('0').trim_end_matches('.')).to_owned())
    }
}

fn grain_rows(out: &mut String, root: Node<'_, '_>) -> R<usize> {
    let group = child(root, "Grain_Classes")?;
    let parameter = |bound| {
        group
            .children()
            .find(|node| {
                node.has_tag_name("Grain_Class_Parameter") && node.attribute("Bound") == Some(bound)
            })
            .ok_or_else(|| invalid(&format!("missing sediment grain {bound}")))
    };
    let labels = parameter("Label")?;
    let count = labels
        .attributes()
        .filter(|field| field.name().starts_with("Label"))
        .count();
    if count != 20 || attr(group, "Density_Method")? != "0" {
        return Err(invalid("unsupported sediment grain class layout").into());
    }
    let [
        upper,
        midpoint,
        lower,
        gravity,
        porosity,
        weight,
        cohesive,
        settle,
    ] = [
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
    .map_err(|_| invalid("missing sediment grain class parameters"))?;
    for i in 1..=count {
        let gc = format!("GC{i}");
        columns(
            out,
            &[
                &diameter(attr(upper, &gc)?)?,
                &diameter(attr(midpoint, &gc)?)?,
                &diameter(attr(lower, &gc)?)?,
                numeric(attr(gravity, &format!("SG{i}"))?),
                numeric(attr(porosity, &format!("Porosity{i}"))?),
                attr(weight, &format!("UW{i}"))?,
                attr(cohesive, &format!("KP{i}"))?,
                numeric(attr(settle, &format!("De{i}"))?),
            ],
        )?;
    }
    Ok(count)
}

fn plan_fields(out: &mut String, plan: &str, keys: &[&str]) -> R<()> {
    let numbers = keys
        .iter()
        .map(|field| Ok(numeric(value(plan, field)?)))
        .collect::<R<Vec<_>>>()?;
    columns(out, &numbers)
}

fn bed_rows(out: &mut String, root: Node<'_, '_>, nodes: &Nodes, grain_count: usize) -> R<()> {
    let gradations = child(root, "Bed_Gradation")?;
    let beds = child(root, "Moveable_Bed_Data")?;
    for river in beds.children().filter(|n| n.has_tag_name("River")) {
        for reach in river.children().filter(|n| n.has_tag_name("Reach")) {
            for xs in reach.children().filter(|n| n.has_tag_name("RS")) {
                let place = Location {
                    river: attr(river, "Name")?,
                    reach: attr(reach, "Name")?,
                    station: attr(xs, "Name")?.trim(),
                };
                // Older XML retains a movable-bed row at the station replaced
                // by the lateral structure. Native emits movable bed rows only
                // for sections that can carry sediment.
                if nodes.lookup(place, "Lateral Struct").is_ok() {
                    continue;
                }
                let id = nodes.lookup(place, "Cross Section")?.to_string();
                let bed = attr(xs, "Bed_Gradation")?;
                let sample = gradations
                    .children()
                    .find(|n| n.has_tag_name("Sample") && n.attribute("Name") == Some(bed))
                    .ok_or_else(|| invalid("missing sediment initial bed gradation"))?;
                if attr(sample, "Format")? != "Cumulative" || attr(sample, "Cohesive")? != "Global"
                {
                    return Err(invalid("unsupported sediment bed gradation").into());
                }
                let values = child(sample, "Gradation")?;
                let mut row = vec![
                    id.as_str(),
                    attr(xs, "Limit_Type")?,
                    attr(xs, "Max_Erod_Depth")?,
                    "",
                    child_attr(xs, "Left", "Station1")?,
                    child_attr(xs, "Right", "Station1")?,
                    "",
                    "F",
                    "",
                    "",
                    "",
                    "",
                    "0",
                    "0",
                ];
                for i in 1..=grain_count {
                    row.push(values.attribute(format!("GC{i}").as_str()).unwrap_or(""));
                }
                columns(out, &row)?;
            }
        }
    }
    Ok(())
}

fn sediment_boundary_records(
    out: &mut String,
    root: Node<'_, '_>,
    nodes: &Nodes,
    count: usize,
) -> R<()> {
    let methods = child(root, "LW_Methods")?;
    let location = methods
        .descendants()
        .filter(|n| n.has_tag_name("RS"))
        .collect::<Vec<_>>();
    out.push_str("Section - Lateral Structures\n");
    columns(out, &[&location.len().to_string()])?;
    for rs in location {
        let reach = rs
            .parent()
            .ok_or_else(|| invalid("missing lateral sediment reach"))?;
        let river = reach
            .parent()
            .ok_or_else(|| invalid("missing lateral sediment river"))?;
        let node = nodes.lookup(
            Location {
                river: attr(river, "Name")?,
                reach: attr(reach, "Name")?,
                station: attr(rs, "Name")?.trim(),
            },
            "Lateral Struct",
        )?;
        let method = attr(rs, "LW_Method")?.parse::<u32>()?;
        columns(out, &[&node.to_string(), &(method + 1).to_string()])?;
    }
    out.push_str("Section - Sediment Boundary Conditions\n");
    let loads = child(root, "Load_Specification")?
        .children()
        .filter(|n| n.has_tag_name("Node"))
        .collect::<Vec<_>>();
    columns(out, &[&loads.len().to_string()])?;
    for load in loads {
        if child_attr(load, "Load_Type", "Type")? != "Rating Curve"
            || child_attr(load, "Diversion", "Flag")? != "0"
        {
            return Err(invalid("unsupported sediment source rating curve").into());
        }
        let place = Location {
            river: attr(load, "River")?,
            reach: attr(load, "Reach")?,
            station: attr(load, "RS")?,
        };
        let node = nodes.lookup(place, "Cross Section")?;
        columns(out, &[&node.to_string(), "RC"])?;
        let rating = child(load, "Rating_Curve")?;
        let ordinates = rating
            .children()
            .filter(|n| n.has_tag_name("RC_Record"))
            .collect::<Vec<_>>();
        columns(
            out,
            &[&ordinates.len().to_string(), attr(rating, "LoadOrConc")?],
        )?;
        for point in ordinates {
            let grain = child(point, "Gradations")?;
            let fractions = (1..=count)
                .map(|i| {
                    grain
                        .attribute(format!("GC{i}").as_str())
                        .map(|number| Ok(decimal(number.parse::<f32>()? / 100.0)))
                        .transpose()
                })
                .collect::<R<Vec<_>>>()?;
            let mut row = vec![attr(point, "Flow")?, attr(point, "Load")?];
            row.extend(fractions.iter().map(|v| v.as_deref().unwrap_or("")));
            columns(out, &row)?;
        }
    }
    out.push_str("       0\nSection - BSTEM Records\n");
    let bst = child(root, "BSTEM_Options")?;
    if child(root, "BSTEM_Parameters")?
        .children()
        .any(|n| n.is_element())
    {
        return Err(invalid("unsupported supplied bank material parameters").into());
    }
    columns(
        out,
        &[
            "0",
            child_attr(root, "BSTEM", "Method")?,
            child_attr(root, "BSTEM_GW", "Method")?,
            attr(bst, "n_Node")?,
            attr(bst, "n_TS")?,
            &count.to_string(),
            attr(bst, "Use_Trans_Fnc")?,
            attr(bst, "Grain_Shear")?,
            attr(bst, "Transport_Function")?,
            attr(bst, "Scour_Sorting")?,
            attr(bst, "BSTEM_Protection")?,
        ],
    )
}

fn sediment(out: &mut String, plan: &str, xml: &str, nodes: &Nodes) -> R<()> {
    let document = Document::parse(xml)?;
    let root = document.root_element();
    if !root.has_tag_name("Data")
        || child_attr(root, "FileInfo", "Version")? != "HEC-RAS 6.0.0 Beta Aug 2020"
        || child_attr(root, "Transport", "Function")? != "Laursen (Copeland)"
        || child_attr(root, "Sorting", "Method")? != "Thomas (Ex5)"
        || child_attr(root, "Fall_Vel", "Method")? != "Report 12"
        || child_attr(root, "Calibrate", "Transport")? != "0"
    {
        return Err(invalid("unsupported SedRuleLat sediment methods or XML version").into());
    }
    columns(
        out,
        &[
            value(plan, "Sorting and Armoring Iterations")?,
            "0",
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
            child_attr(root, "Bed_Change", "Global_Method")?,
            child_attr(root, "Deposit_Method", "DM")?,
            child_attr(root, "CEM", "Widening")?,
        ],
    )?;
    let routing = child(root, "Routing")?;
    columns(
        out,
        &[
            attr(routing, "Method")?,
            numeric(child_attr(routing, "Adaptation", "L_tot")?),
        ],
    )?;
    let weight = child(child(root, "Unit_Weight")?, "UW")?;
    columns(
        out,
        &[
            attr(weight, "Sand")?,
            attr(weight, "Silt")?,
            attr(weight, "Clay")?,
            "0",
        ],
    )?;
    plan_fields(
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
    plan_fields(
        out,
        plan,
        &[
            "Number of DS XS's Weighted with US Boundary",
            "Upstream Boundary Weight",
            "Weight of XSs Associated with US Boundary",
        ],
    )?;
    plan_fields(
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
    let count = grain_rows(out, root)?;
    columns(out, &["3", "F"])?; // Laursen-Copeland without transport calibration.
    columns(
        out,
        &[
            "1",
            "1",
            "0",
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
    columns(out, &["F", "0", "1"])?;
    bed_rows(out, root, nodes, count)?;
    sediment_boundary_records(out, root, nodes, count)
}

fn discharge(value: f32) -> R<String> {
    // The legacy eight-character hydrograph field uses seven significant digits.
    if value <= 0.0 || !value.is_finite() {
        return Err(invalid("unsupported SedRuleLat discharge ordinate").into());
    }
    let value = f64::from(value);
    let places = (6.0 - value.log10().floor()) as i32;
    let scale = 10_f64.powi(places);
    let rounded = (value * scale).round() / scale;
    let digits = usize::try_from(places.max(0))?;
    let text = format!("{rounded:.digits$}");
    Ok(if digits == 0 {
        text
    } else {
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    })
}

fn hydraulic_records(text: &[u8], plan: &str, flow: &str, nodes: &Nodes) -> R<String> {
    let text = std::str::from_utf8(text)?
        .strip_suffix(RULES_FOOTER)
        .ok_or_else(|| invalid("missing base hydraulic rule footer"))?;
    let mut lines = text.lines().map(str::to_owned).collect::<Vec<_>>();
    let output = lines
        .iter()
        .position(|line| line == "Computation Level Output")
        .ok_or_else(|| invalid("missing sediment computational output interval"))?
        + 1;
    let row = lines
        .get_mut(output)
        .filter(|line| line.len() == 104 && line.is_ascii())
        .ok_or_else(|| invalid("invalid sediment computational output record"))?;
    row.replace_range(96.., &format!("{:>8}", value(plan, "Mapping Interval")?));
    let boundaries = flow
        .split("\nBoundary Location=")
        .skip(1)
        .filter_map(|body| body.split_once('\n'))
        .collect::<Vec<_>>();
    let [(up, first), _, (down, _)] = boundaries.as_slice() else {
        return Err(
            invalid("expected upstream, gated lateral, and downstream sediment records").into(),
        );
    };
    let (start, end) = parse_dates(plan)?;
    let series = read_series(first, "Flow Hydrograph")?;
    let multiplier: f32 = value(first, "Flow Hydrograph QMult")?.parse()?;
    let weighted = series
        .into_iter()
        .map(|q| q * multiplier)
        .collect::<Vec<_>>();
    let rows = series_rows(&weighted, 60, (end - start).num_seconds())?;
    let first_row = lines
        .iter()
        .position(|line| line.starts_with("Upstream Flow Hydrograph - "))
        .ok_or_else(|| invalid("missing sediment upstream hydrograph section"))?
        + 2;
    let row_count = rows.len().div_ceil(10);
    if lines
        .get(first_row + row_count)
        .is_none_or(|line| line != " 3.4E+38")
    {
        return Err(invalid("unexpected sediment upstream hydrograph layout").into());
    }
    for (line, values) in rows.chunks(10).enumerate() {
        let mut fields = Vec::new();
        for (index, pair) in values.chunks_exact(2).enumerate() {
            fields.extend([(5 * line + index).to_string(), discharge(pair[1])?]);
        }
        let mut rendered = String::new();
        columns(
            &mut rendered,
            &fields.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
        rendered.pop();
        lines[first_row + line] = rendered;
    }
    let requests = lines
        .iter()
        .position(|line| line == "HYDROGRAPH LOCATIONS")
        .ok_or_else(|| invalid("missing sediment hydrograph output locations"))?
        + 1;
    let n: usize = lines[requests].trim().parse()?;
    let mut indices = lines[requests + 1..]
        .iter()
        .flat_map(|line| line.split_whitespace())
        .map(str::parse::<usize>)
        .collect::<Result<Vec<_>, _>>()?;
    if indices.len() != n {
        return Err(invalid("invalid sediment hydrograph output location count").into());
    }
    indices.extend([
        nodes.lookup(Location::parse(up)?, "Cross Section")?,
        nodes.lookup(Location::parse(down)?, "Cross Section")?,
    ]);
    indices.sort_unstable();
    indices.dedup();
    lines.truncate(requests);
    let mut out = lines.join("\n");
    writeln!(out, "\n {} ", indices.len())?;
    for chunk in indices.chunks(10) {
        let fields = chunk.iter().map(usize::to_string).collect::<Vec<_>>();
        columns(
            &mut out,
            &fields.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    Ok(out)
}

pub(crate) fn compile(sources: &ProjectSources) -> R<Sidecars> {
    if !sources.english
        || !sources.sediment_active
        || sources.plan_number != "05"
        || sources.geometry_number != "03"
    {
        return Err(invalid("unsupported SedRuleLat handoff profile").into());
    }
    let plan = read_ras_text(&sources.plan)?;
    let flow = read_ras_text(&sources.unsteady)?;
    let geometry = read_ras_text(&sources.geometry)?;
    let xml = read_ras_text(
        sources
            .sediment
            .as_deref()
            .ok_or_else(|| invalid("missing authored SedRuleLat sediment file"))?,
    )?;
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let nodes = Nodes::read(&file)?;
    let (position, name, controls) = rule_gate(&flow)?;
    let node = nodes.lookup(position, "Lateral Struct")?;
    let mut gate = String::new();
    columns(&mut gate, &["1", "0", "1", "0"])?;
    writeln!(
        gate,
        "Rule Based Controlled Gate Data for:{:<16}{:<16}{:<8}",
        position.river, position.reach, position.station
    )?;
    columns(&mut gate, &[&node.to_string(), "1", "F", "F", "T"])?;
    writeln!(gate, "Gate:{name:<12}")?;
    columns(&mut gate, &controls.map(numeric))?;
    let hydraulic = boundary_for(sources, StorageRatingProfile::SedimentRules, &gate)?;
    let mut boundary = hydraulic_records(&hydraulic, &plan, &flow, &nodes)?;
    pumps_rules::append(&mut boundary, &flow, &geometry, &nodes)?;
    boundary.push_str("Extra Commands\n       0\n");
    sediment(&mut boundary, &plan, &xml, &nodes)?;
    let boundary = boundary.replace('\n', "\r\n").into_bytes();
    Ok(Sidecars {
        boundary,
        execution: execution(&plan, &flow, &geometry, &file, &nodes)?,
    })
}
