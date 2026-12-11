//! Source-built stepped-pier bridge for the two legacy Bald Eagle profiles.

use crate::{
    R,
    bald_eagle_1d_execution::{approach_profile, fields},
    bald_eagle_p15::execution::{
        fixed_row, profiles, structure_header, structure_record, synthetic,
    },
    invalid,
    stock_1d_execution::{Section, columns, numeric},
    value,
};

pub(super) fn bridge(
    out: &mut String,
    reach: &str,
    section: &Section<'_>,
    approach: [&Section<'_>; 2],
    props: [&str; 2],
    plan: &str,
) -> R<()> {
    let body = section.body;
    let mut lines = structure_record(body, "Deck Dist Width WeirC")?;
    let row = fields(
        lines
            .next()
            .ok_or_else(|| invalid("missing legacy stepped deck controls"))?,
    );
    let &[
        distance,
        width,
        coefficient,
        "0",
        "6",
        "6",
        "",
        "",
        submergence,
        "0",
        "2",
        "2",
        "",
        "",
    ] = row.as_slice()
    else {
        return Err(invalid("unsupported legacy stepped deck controls").into());
    };
    let mut next_face = || -> R<(_, _)> {
        let station: [&str; 6] = fixed_row(lines.next(), 8)?;
        let top: [&str; 6] = fixed_row(lines.next(), 8)?;
        let roof: [&str; 6] = fixed_row(lines.next(), 8)?;
        let crest = profiles::points(
            &station
                .into_iter()
                .zip(top)
                .flat_map(|(x, y)| [x, y])
                .collect::<Vec<_>>(),
        )?;
        if station[1] != station[2] || station[3] != station[4] {
            return Err(invalid("expected one legacy low chord between two deck walls").into());
        }
        let lid = profiles::points(&[station[2], roof[2], station[3], roof[3]])?;
        Ok((crest, [lid[0], lid[1]]))
    };
    let faces = [next_face()?, next_face()?];
    let grounds = [
        profiles::terrain(approach[0].body)?,
        profiles::terrain(approach[1].body)?,
    ];
    let mut banks = [Vec::new(), Vec::new()];
    for (index, line) in body.lines().enumerate() {
        if !line.starts_with("Abutment Skew #Up #Dn=") {
            continue;
        }
        let mut rows = body.lines().skip(index + 1);
        for side in &mut banks {
            let station: [&str; 2] = fixed_row(rows.next(), 8)?;
            let height: [&str; 2] = fixed_row(rows.next(), 8)?;
            side.push(profiles::points(&[
                station[0], height[0], station[1], height[1],
            ])?);
        }
    }
    let controls = fields(value(body, "BR Coef")?);
    let &[
        "-1",
        "0",
        "0",
        "",
        "0",
        "",
        "",
        pressure,
        "-1",
        "",
        method,
        "",
    ] = controls.as_slice()
    else {
        return Err(invalid("unsupported legacy stepped bridge control").into());
    };
    let piers = profiles::piers(body)?;
    if piers.len() != 4 {
        return Err(invalid("expected four legacy stepped piers").into());
    }
    structure_header(out, 3, reach, section)?;
    let top = value(body, "BC HTab MaxFlow").unwrap_or("");
    columns(
        out,
        &[
            "50",
            "50",
            "20",
            value(body, "BC HTab HWMax")?,
            "",
            "0",
            top,
        ],
    )?;
    columns(
        out,
        &["T", "F", "F", if top.is_empty() { "F" } else { "T" }],
    )?;
    for ((crest, _), (ground, property)) in faces.iter().zip(grounds.iter().zip(props)) {
        let mut profile = approach_profile(ground, crest)?;
        profile.dedup();
        synthetic(out, &profile, property)?;
    }
    columns(
        out,
        &[
            "F",
            coefficient,
            numeric(submergence),
            "F",
            "",
            "",
            "F",
            "F",
            "T",
            "F",
        ],
    )?;
    let high = faces
        .iter()
        .flat_map(|face| face.1.iter())
        .map(|p| p.elevation)
        .fold(f32::NEG_INFINITY, f32::max);
    columns(
        out,
        &[
            "T",
            method,
            &profiles::number(high),
            numeric(pressure),
            "",
            "T",
            numeric(value(plan, "Std Step Tol")?),
            numeric(value(plan, "Flow Tol Ratio")?),
            value(plan, "Num of Std Step Trials")?,
        ],
    )?;
    columns(out, &["T", "F", "F", "T", "F", "1", "F"])?;
    let downstream =
        approach[0].lengths[1].parse::<f32>()? - distance.parse::<f32>()? - width.parse::<f32>()?;
    columns(
        out,
        &[
            &profiles::number(downstream),
            width,
            distance,
            "F",
            "F",
            "T",
        ],
    )?;
    columns(out, &["", "", "F", "F"])?;
    for i in 0..2 {
        let [left, right] = banks[i].as_slice() else {
            return Err(invalid("expected two legacy stepped bridge abutments per face").into());
        };
        let roof = &faces[i].1;
        let opening = profiles::opening(&grounds[i], [left, right], roof)?;
        synthetic(out, &opening, props[i])?;
        columns(out, &["0"])?;
        let (profile, centers) = profiles::opening_with_piers(&opening, roof, &piers, i)?;
        profiles::profile(out, &profile)?;
        columns(out, &[&piers.len().to_string()])?;
        for row in centers.chunks(10) {
            columns(out, &row.iter().map(String::as_str).collect::<Vec<_>>())?;
        }
        profiles::profile(
            out,
            &[opening[0], roof[0], roof[1], opening[opening.len() - 1]],
        )?;
    }
    columns(out, &[&piers.len().to_string()])?;
    for pier in piers {
        let parts = pier
            .widths
            .into_iter()
            .zip(pier.heights)
            .flat_map(|(width, height)| [width, height])
            .collect::<Vec<_>>();
        for center in pier.center {
            columns(out, &["4", center])?;
            columns(out, &parts)?;
        }
    }
    columns(out, &["F"])
}

pub(super) fn levee_properties(
    body: &str,
    approach: [&Section<'_>; 2],
    props: [&str; 2],
) -> R<[String; 2]> {
    let mut settings = structure_record(body, "Deck Dist Width WeirC")?;
    let deck = fields(
        settings
            .next()
            .ok_or_else(|| invalid("missing legacy deck"))?,
    );
    let mut rendered = Vec::with_capacity(2);
    let counts = deck
        .get(4..6)
        .ok_or_else(|| invalid("missing legacy deck face counts"))?;
    for (&count, (land, properties)) in counts.iter().zip(approach.into_iter().zip(props)) {
        let count: usize = count.parse()?;
        let mut ordinates = || -> R<Vec<&str>> {
            let raw = settings
                .by_ref()
                .take(count.div_ceil(10))
                .flat_map(|row| row.as_bytes().chunks(8))
                .map(|field| Ok(std::str::from_utf8(field)?.trim()))
                .collect::<R<Vec<_>>>()?;
            if raw.len() != count {
                return Err(invalid("invalid legacy bridge crest record").into());
            }
            Ok(raw)
        };
        let station = ordinates()?;
        let elevation = ordinates()?;
        ordinates()?; // Low chord is used by the bridge opening writer.
        let Some(record) = land
            .body
            .lines()
            .find_map(|line| line.strip_prefix("Levee="))
        else {
            rendered.push(properties.to_owned());
            continue;
        };
        let fields = fields(record);
        let &[
            left_flag,
            left,
            left_height,
            right_flag,
            right,
            right_height,
            _,
            _,
        ] = fields.as_slice()
        else {
            return Err(invalid("invalid legacy bridge levee locations").into());
        };
        let crest = station
            .into_iter()
            .zip(elevation)
            .map(|(station, elevation)| Ok((station.parse::<f64>()?, elevation.parse::<f64>()?)))
            .collect::<R<Vec<_>>>()?;
        let lines = properties.split_inclusive('\n').collect::<Vec<_>>();
        let roughness: usize = lines[1][..8].trim().parse()?;
        let offset: usize = lines
            .iter()
            .take(2 + (roughness * 2).div_ceil(10))
            .map(|line| line.len())
            .sum();
        let mut updated = properties.to_owned();
        for (position, flag, station, height) in [
            (8, left_flag, left, left_height),
            (24, right_flag, right, right_height),
        ] {
            if flag != "-1" || !height.is_empty() {
                continue;
            }
            let at = offset + position;
            let slot = at..at + 8;
            let original: f64 = properties
                .get(slot.clone())
                .ok_or_else(|| invalid("missing legacy levee elevation"))?
                .trim()
                .parse()?;
            let station: f64 = station.parse()?;
            // An omitted levee elevation is raised to the authored bridge
            // crest using the input text's precision before formatting.
            let crest_height = crest.windows(2).find_map(|pair| {
                let [(a, za), (b, zb)] = [pair[0], pair[1]];
                (a < b && (a..=b).contains(&station))
                    .then(|| za + (station - a) * (zb - za) / (b - a))
            });
            if let Some(top) = crest_height.filter(|&top| top > original && top.is_finite()) {
                let decimals = (6 - top.abs().log10().floor() as i32).max(0) as usize;
                let text = format!("{top:.decimals$}");
                let text = if text.contains('.') {
                    numeric(text.trim_end_matches('0').trim_end_matches('.'))
                } else {
                    &text
                };
                if text.len() > 8 {
                    return Err(invalid("legacy bridge crest exceeds the levee field").into());
                }
                updated.replace_range(slot, &format!("{text:>8}"));
            }
        }
        rendered.push(updated);
    }
    rendered
        .try_into()
        .map_err(|_| invalid("missing legacy bridge approach properties").into())
}
