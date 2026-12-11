//! Legacy execution records and loss coefficient sections for stock ContExp.
use crate::{
    R,
    contexp_plan::{Reach, fields},
    invalid,
    junction_execution::{intersection, polylines, table_attributes},
    source::ProjectSources,
    stock_1d::BANNER,
    stock_1d_execution::{Section, columns, cross_section, fixed_fields, node_header, numeric},
    value,
};
use hdf5_reader::Hdf5File;
use std::{fmt::Write, fs};

pub(crate) const WEIR_HEADER: &str = "IW Dist,WD,Coef,Skew,MaxSub,Min_El,Is_Ogee,SpillHt,DesHd";
pub(crate) const GATE_HEADER: &str =
    "IW Gate Name Wd,H,Inv,GCoef,Exp_T,Exp_O,Exp_H,Type,WCoef,Is_Ogee,SpillHt,DesHd,#Openings";
const PROPERTIES: &str = "Section - XS Manning's/Roughness Data\n";

fn coefficient_pair<'a>(body: &'a str, key: &str) -> R<[&'a str; 2]> {
    let [expansion, contraction] = fields(value(body, key)?)?;
    Ok([numeric(contraction), numeric(expansion)])
}

fn fixed_number(value: f64, digits: usize) -> String {
    let text = format!("{value:.digits$}");
    numeric(text.trim_end_matches('0').trim_end_matches('.')).to_owned()
}

fn profile<'a>(body: &'a str, key: &str) -> R<Vec<[&'a str; 2]>> {
    let count: usize = value(body, key)?.parse()?;
    Ok(fixed_fields(body, key, count * 2, 10, 8)?
        .chunks_exact(2)
        .map(|pair| [pair[0], pair[1]])
        .collect())
}

fn point([station, elevation]: [&str; 2]) -> R<[f64; 2]> {
    Ok([station.parse()?, elevation.parse()?])
}

fn crest_profile(out: &mut String, weir: &[[&str; 2]], ground: &[[&str; 2]]) -> R<()> {
    let [prefix @ .., plateau, end] = weir else {
        return Err(invalid("missing ContExp spillway profile").into());
    };
    let [left, level] = point(*plateau)?;
    let [right, end_height] = point(*end)?;
    if end_height != level || right <= left || ground.len() < 2 {
        return Err(invalid("unsupported ContExp spillway crest").into());
    }
    let mut points = prefix
        .iter()
        .chain(std::iter::once(plateau))
        .map(|pair| pair.map(str::to_owned))
        .collect::<Vec<_>>();
    // Overlay the horizontal dam crest on the approach terrain. The authored
    // spillway opening precedes this plateau, and terrain extends beyond it.
    let mut end_added = false;
    for pair in ground.windows(2) {
        let [first, z1] = point(pair[0])?;
        let [next, z2] = point(pair[1])?;
        if next <= left {
            continue;
        }
        if first < right && z1.min(z2) < level && z1.max(z2) > level {
            let crossing = first + (level - z1) * (next - first) / (z2 - z1);
            if left < crossing && crossing < right {
                points.push([fixed_number(crossing, 3), plateau[1].to_owned()]);
            }
        }
        if !end_added && first < right && next > right {
            let ground_at_end = z1 + (z2 - z1) * (right - first) / (next - first);
            if ground_at_end < level {
                points.push(end.map(str::to_owned));
            }
            end_added = true;
        }
        if z2 >= level || next >= right {
            points.push(pair[1].map(str::to_owned));
        }
    }
    if !end_added {
        return Err(invalid("ContExp approach terrain does not extend past the crest").into());
    }
    out.push_str("       1       F\n");
    columns(out, &[&points.len().to_string()])?;
    for row in points.chunks(5) {
        columns(
            out,
            &row.iter().flatten().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    Ok(())
}

fn write_dam(
    out: &mut String,
    section: &Section<'_>,
    upstream: &Section<'_>,
    reach: &str,
    upstream_output: &str,
) -> R<usize> {
    let body = section.body;
    let mut lines = body.lines().skip_while(|line| *line != WEIR_HEADER).skip(1);
    let [
        distance,
        width,
        coefficient,
        "0",
        max_submergence,
        min_elevation,
        "0",
        spill_height,
        design_head,
        _,
        _,
        "",
    ] = fields(
        lines
            .next()
            .ok_or_else(|| invalid("missing ContExp inline weir settings"))?,
    )?
    else {
        return Err(invalid("unsupported ContExp inline weir record").into());
    };
    if lines.next() != Some(GATE_HEADER)
        || value(body, "IW Pilot Flow")? != "0"
        || min_elevation.is_empty()
        || spill_height.is_empty()
        || design_head.is_empty()
    {
        return Err(invalid("expected ContExp ogee design fields and one gate group").into());
    }
    let [
        name,
        gate_width,
        height,
        invert,
        sluice,
        trunnion,
        opening_exponent,
        head_exponent,
        "0",
        weir_coefficient,
        "0",
        "",
        "",
        opening_count,
        "0",
        orifice,
        "0",
        _,
        "",
        "0",
        "0",
        "0",
        "0",
    ] = fields(
        lines
            .next()
            .ok_or_else(|| invalid("missing ContExp gate geometry"))?,
    )?
    else {
        return Err(invalid("unsupported ContExp sluice gate options").into());
    };
    let count: usize = opening_count.parse()?;
    let centerline = lines
        .next()
        .filter(|line| line.is_ascii() && line.len() == count * 8)
        .ok_or_else(|| invalid("invalid ContExp gate opening centerlines"))?;
    let centerline = centerline
        .as_bytes()
        .chunks_exact(8)
        .map(|item| Ok(std::str::from_utf8(item)?.trim()))
        .collect::<R<Vec<_>>>()?;
    if count == 0 || !name.is_ascii() || name.len() > 16 {
        return Err(invalid("invalid ContExp gate group").into());
    }

    let rest =
        upstream.lengths[1].parse::<f64>()? - distance.parse::<f64>()? - width.parse::<f64>()?;
    node_header(out, 5, reach, section, None)?;
    columns(
        out,
        &[
            "F",
            numeric(coefficient),
            numeric(max_submergence),
            "T",
            numeric(min_elevation),
            numeric(design_head),
            "F",
            "F",
            "T",
            "F",
        ],
    )?;
    columns(
        out,
        &[
            "T",
            "1",
            numeric(distance),
            numeric(width),
            &fixed_number(rest, 2),
            "F",
            "0",
            "F",
            "F",
            "F",
            "F",
            "F",
        ],
    )?;
    out.push_str("Section - Gate Data\n");
    write!(out, "{name:<16}")?;
    columns(
        out,
        &[
            numeric(height),
            numeric(gate_width),
            numeric(invert),
            numeric(orifice),
            "F",
            opening_count,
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
            numeric(trunnion),
            numeric(opening_exponent),
            numeric(head_exponent),
            numeric(weir_coefficient),
            "",
            "F",
            "F",
            "F",
        ],
    )?;
    columns(out, &["F", "F", "F", "1", ""])?;
    out.push_str("Section - Gate Opening Data\n");
    columns(out, &[opening_count, numeric(height)])?;
    out.push_str("Section - Gate Centerline Data\n");
    columns(out, &[opening_count])?;
    for row in centerline.chunks(10) {
        columns(out, row)?;
    }
    let weir = profile(body, "#Inline Weir SE")?;
    let ground = profile(upstream.body, "#Sta/Elev")?;
    crest_profile(out, &weir, &ground)?;
    let offset = upstream_output
        .find(PROPERTIES)
        .ok_or_else(|| invalid("missing ContExp upstream section properties"))?;
    out.push_str(&upstream_output[offset..]);
    // The legacy allocation reserves all terrain and authored crest points
    // before their overlay is clipped to the effective profile.
    Ok(weir.len() + ground.len())
}

fn write_unsteady_section_losses(output: &mut String, coefficients: [&str; 2]) -> R<()> {
    // The base XS writer leaves the unsteady pair blank in the bank-flags line.
    let end = output
        .find("\n       0       0       F\n")
        .ok_or_else(|| invalid("missing ContExp cross-section bank flags"))?;
    let start = end
        .checked_sub(16)
        .ok_or_else(|| invalid("invalid ContExp coefficient field position"))?;
    if output.get(start..end) != Some("                ") {
        return Err(invalid("invalid ContExp cross-section coefficient fields").into());
    }
    let mut fields = String::new();
    columns(&mut fields, &coefficients)?;
    output.replace_range(start..end, fields.trim_end_matches('\n'));
    Ok(())
}

pub(crate) fn compile(sources: &ProjectSources) -> R<Vec<u8>> {
    let geometry = fs::read_to_string(&sources.geometry)?;
    let plan = fs::read_to_string(&sources.plan)?;
    let reach = Reach::read(&geometry)?;
    let keys = reach
        .nodes
        .iter()
        .enumerate()
        .filter(|(index, _)| *index + 1 != reach.dam)
        .map(|(_, section)| [reach.river, reach.name, section.station])
        .collect::<Vec<_>>();
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let tables = table_attributes(&file, &keys)?;
    let centerline = polylines(&file, "/Geometry/River Centerlines", 1)?;
    let cutlines = polylines(&file, "/Geometry/Cross Sections", keys.len())?;

    let mut steady = Vec::new();
    let mut previous = None;
    let mut unsteady = Vec::new();
    let mut minor = Vec::new();
    let mut out_nodes = String::new();
    let mut previous_section = String::new();
    let mut previous_roughness = 0;
    let (mut xs, mut roughness, mut elevations) = (0, 0, 0);
    for (index, section) in reach.nodes.iter().enumerate() {
        let node = index + 1;
        if node == reach.dam {
            elevations += write_dam(
                &mut out_nodes,
                section,
                &reach.nodes[index - 1],
                reach.name,
                &previous_section,
            )?;
            roughness += previous_roughness;
            continue;
        }
        let coefficients = coefficient_pair(section.body, "Exp/Cntr")?;
        if previous != Some(coefficients) {
            steady.push([
                coefficients[0].to_owned(),
                coefficients[1].to_owned(),
                node.to_string(),
            ]);
            previous = Some(coefficients);
        }
        let unsteady_coefficients = value(section.body, "Exp/Cntr(USF)")
            .is_ok()
            .then(|| coefficient_pair(section.body, "Exp/Cntr(USF)"))
            .transpose()?;
        let local = value(section.body, "Minor Loss Coefficient").unwrap_or_default();
        minor.push(numeric(local));
        let xy = intersection(&cutlines[xs], &centerline[0])?;
        previous_section.clear();
        let (nr, nz) = cross_section(&mut previous_section, reach.name, section, xy, tables[xs])?;
        if let Some(coefficients) = unsteady_coefficients {
            unsteady.extend(coefficients);
            write_unsteady_section_losses(&mut previous_section, coefficients)?;
        }
        roughness += nr;
        elevations += nz;
        previous_roughness = nr;
        xs += 1;
        out_nodes.push_str(&previous_section);
    }
    if !unsteady.is_empty() && unsteady.len() != 2 * xs {
        return Err(invalid("incomplete ContExp unsteady coefficient group").into());
    }
    let unsteady_active = !unsteady.is_empty();
    let minor_active = minor.iter().any(|field| !field.is_empty());
    let enabled = |active| if active { "T" } else { "F" };
    let short = value(&plan, "Short Identifier")?;
    let count = reach.nodes.len();
    let mut out = format!("{BANNER}\nSection - Arrays Sizes\n{short:<64}\n");
    let steady_count = steady.len().to_string();
    columns(
        &mut out,
        &[
            "1",
            &steady_count,
            "0",
            &roughness.to_string(),
            &elevations.to_string(),
            "F",
        ],
    )?;
    columns(
        &mut out,
        &[
            &count.to_string(),
            &(count + 2).to_string(),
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
            &steady_count,
            "0",
            "F",
            "T",
            "F",
            "0",
            &count.to_string(),
            value(&plan, "Split Flow NTrial")?,
            enabled(unsteady_active),
            enabled(minor_active),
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
    for row in steady.chunks(3) {
        columns(
            &mut out,
            &row.iter().flatten().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    let xs = xs.to_string();
    for (active, heading, values) in [
        (
            unsteady_active,
            "Section - Expansion and Contraction Coefficients (Unsteady)",
            &unsteady,
        ),
        (
            minor_active,
            "Section - Minor Loss Coefficients (Geometry)",
            &minor,
        ),
    ] {
        if active {
            writeln!(out, "{heading}")?;
            columns(&mut out, &[&xs])?;
            for row in values.chunks(10) {
                columns(&mut out, row)?;
            }
        }
    }
    out.push_str(concat!(
        "Section - Job Control\n       1       1       1       F       F       1\n",
        "Section - Junction Information\nSection - Reach Boundaries\n",
    ));
    writeln!(
        out,
        "       T       T       1{count:>8}{:8}{:<16}       F       F",
        "", reach.river
    )?;
    out.push_str(concat!(
        "Section - Encroachment Data\nSection - Observed Water Surface Data\n",
        "Section - Roughness Change Factors\nSection - Breach Data\n",
        "Section - Storage Area Data\nSection - Storage Area Connection Data\n",
        "Section - Pump Station Data\nSection - River Reach Data\n",
    ));
    out.push_str(&out_nodes);
    Ok(out.replace('\n', "\r\n").into_bytes())
}
