//! Profiles for the g08 inline dam and the adjacent skew-free bridge.

use crate::{
    R, invalid,
    stock_1d_execution::{columns, fixed_fields, numeric},
    value,
};

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Point {
    pub(crate) station: f32,
    pub(crate) elevation: f32,
}

pub(crate) fn number(number: f32) -> String {
    if number == 0. {
        return "0".to_owned();
    }
    let decimals = (6 - number.abs().log10().floor() as i32).max(0) as usize;
    let text = format!("{number:.decimals$}");
    if text.contains('.') {
        numeric(text.trim_end_matches('0').trim_end_matches('.')).to_owned()
    } else {
        text
    }
}

pub(crate) fn profile(out: &mut String, points: &[Point]) -> R<()> {
    columns(out, &[&points.len().to_string()])?;
    let values = points
        .iter()
        .flat_map(|point| [number(point.station), number(point.elevation)])
        .collect::<Vec<_>>();
    for row in values.chunks(10) {
        columns(out, &row.iter().map(String::as_str).collect::<Vec<_>>())?;
    }
    Ok(())
}

pub(crate) fn points(fields: &[&str]) -> R<Vec<Point>> {
    fields
        .chunks_exact(2)
        .map(|row| {
            Ok(Point {
                station: row[0].parse()?,
                elevation: row[1].parse()?,
            })
        })
        .collect()
}

pub(crate) fn terrain(body: &str) -> R<Vec<Point>> {
    let count: usize = value(body, "#Sta/Elev")?.parse()?;
    points(&fixed_fields(body, "#Sta/Elev", count * 2, 10, 8)?)
}

pub(crate) fn ordinate(a: Point, b: Point, station: f32) -> f32 {
    a.elevation + (b.elevation - a.elevation) * (station - a.station) / (b.station - a.station)
}

pub(crate) fn height(line: &[Point], station: f32) -> Option<f32> {
    line.windows(2).find_map(|pair| {
        let [a, b] = [pair[0], pair[1]];
        (a.station < b.station && (a.station..=b.station).contains(&station))
            .then(|| ordinate(a, b, station))
    })
}

pub(crate) fn crossing(
    a: Point,
    b: Point,
    c: Point,
    d: Point,
    terrain_elevation: bool,
) -> Option<Point> {
    let left = a.station.max(c.station);
    let right = b.station.min(d.station);
    if left >= right {
        return None;
    }
    let e1 = ordinate(a, b, left) - ordinate(c, d, left);
    let e2 = ordinate(a, b, right) - ordinate(c, d, right);
    if !((e1 < 0. && e2 > 0.) || (e1 > 0. && e2 < 0.)) {
        return None;
    }
    let station = left + (right - left) * e1 / (e1 - e2);
    let elevation = if terrain_elevation {
        ordinate(c, d, station)
    } else {
        ordinate(a, b, station)
    };
    Some(Point { station, elevation })
}

fn overlay(
    terrain: &[Point],
    barrier: &[Point],
    restrict: bool,
    terrain_elevation: bool,
) -> Vec<Point> {
    let mut output = Vec::new();
    for barrier_pair in barrier.windows(2) {
        for terrain_pair in terrain.windows(2) {
            if let Some(point) = crossing(
                barrier_pair[0],
                barrier_pair[1],
                terrain_pair[0],
                terrain_pair[1],
                terrain_elevation,
            ) {
                output.push(point);
            }
        }
    }
    output.extend(
        terrain
            .iter()
            .copied()
            .filter(|p| match height(barrier, p.station) {
                Some(z) => p.elevation >= z,
                None => !restrict,
            }),
    );
    for &point in barrier {
        if height(terrain, point.station).is_some_and(|terrain| point.elevation > terrain)
            && !output.contains(&point)
        {
            output.push(point);
        }
    }
    output.sort_by(|a, b| a.station.total_cmp(&b.station));
    output
}

pub(crate) fn through_crest(terrain: &[Point], crest: &[Point]) -> R<Vec<Point>> {
    if terrain.len() < 2 || crest.len() < 2 {
        return Err(invalid("empty p15 crest or terrain profile").into());
    }
    let mut output = overlay(terrain, crest, false, false);
    for at in [terrain[0], terrain[terrain.len() - 1]] {
        if let Some(elevation) = height(crest, at.station).filter(|z| *z > at.elevation) {
            output.push(Point {
                station: at.station,
                elevation,
            });
        }
    }
    output.sort_by(|a, b| a.station.total_cmp(&b.station));
    Ok(output)
}

pub(crate) fn opening(terrain: &[Point], banks: [&[Point]; 2], roof: &[Point; 2]) -> R<Vec<Point>> {
    let [left, right] = [roof[0].station, roof[1].station];
    let mut result = overlay(
        &overlay(terrain, banks[0], false, true),
        banks[1],
        false,
        true,
    );
    for bank in banks {
        for edge in [bank[0], bank[bank.len() - 1]] {
            if edge.station > left
                && edge.station < right
                && let Some(elevation) =
                    height(terrain, edge.station).filter(|z| *z < edge.elevation)
            {
                result.push(Point {
                    station: edge.station,
                    elevation,
                });
            }
        }
    }
    result.retain(|p| p.station > left && p.station < right);
    for station in [left, right] {
        result.push(Point {
            station,
            elevation: bed(terrain, banks, station)?,
        });
    }
    result.sort_by(|a, b| {
        a.station
            .total_cmp(&b.station)
            .then(a.elevation.total_cmp(&b.elevation))
    });
    Ok(result)
}

fn bed(terrain: &[Point], banks: [&[Point]; 2], station: f32) -> R<f32> {
    let ground =
        height(terrain, station).ok_or_else(|| invalid("p15 abutment lies outside terrain"))?;
    Ok(banks
        .iter()
        .filter_map(|bank| height(bank, station))
        .fold(ground, f32::max))
}

pub(crate) struct Pier<'a> {
    pub(crate) center: [&'a str; 2],
    pub(crate) widths: [&'a str; 4],
    pub(crate) heights: [&'a str; 4],
}

pub(crate) fn piers(body: &str) -> R<Vec<Pier<'_>>> {
    let mut lines = body.lines();
    let mut piers = Vec::new();
    while let Some(line) = lines.next() {
        let Some(record) = line.strip_prefix("Pier Skew, UpSta & Num, DnSta & Num=") else {
            continue;
        };
        let values = super::parts(record);
        let &["", up, "4", down, "4", "0", "0", "0", "", ""] = values.as_slice() else {
            return Err(invalid("expected a p15 unskewed stepped pier").into());
        };
        let mut next = || -> R<[&str; 4]> { super::fixed_row(lines.next(), 8) };
        let (widths, heights) = (next()?, next()?);
        if next()? != widths
            || next()? != heights
            || widths[0] != widths[1]
            || widths[2] != widths[3]
            || heights[1] != heights[2]
        {
            return Err(invalid("p15 pier faces must have the same stepped profile").into());
        }
        piers.push(Pier {
            center: [up, down],
            widths,
            heights,
        });
    }
    Ok(piers)
}

pub(crate) fn opening_with_piers(
    plain: &[Point],
    roof: &[Point; 2],
    piers: &[Pier<'_>],
    side: usize,
) -> R<(Vec<Point>, Vec<String>)> {
    let mut result = plain.to_vec();
    let mut centers = Vec::new();
    for pier in piers {
        let center: f32 = pier.center[side].parse()?;
        let wide = pier.widths[0].parse::<f32>()? / 2.;
        let upper = pier.widths[2].parse::<f32>()? / 2.;
        let step: f32 = pier.heights[1].parse()?;
        let top: f32 = pier.heights[3].parse()?;
        let [a, b, c, d] = [center - wide, center - upper, center + upper, center + wide];
        // Pier clipping uses the finished bridge opening. At a vertical
        // abutment step the pier meets the higher of the two ordinates.
        let pier_bed = |station| -> R<f32> {
            plain
                .iter()
                .filter(|point| point.station == station)
                .map(|point| point.elevation)
                .max_by(f32::total_cmp)
                .or_else(|| height(plain, station))
                .ok_or_else(|| invalid("p15 pier lies outside the bridge opening").into())
        };
        let [lower, upper] = [pier_bed(a)?, pier_bed(d)?];
        let roof_height = |station| -> R<f32> {
            Ok(height(roof, station)
                .ok_or_else(|| invalid("stepped pier lies outside p15 low chord"))?
                .min(top))
        };
        if lower > step || upper > step || roof_height(b)? < step || roof_height(c)? < step {
            return Err(invalid("unexpected p15 stepped pier heights").into());
        }
        centers.extend([number(b), number(c)]);
        result.retain(|point| point.station < a || point.station > d);
        result.extend([
            Point {
                station: a,
                elevation: lower,
            },
            Point {
                station: a,
                elevation: step,
            },
            Point {
                station: b,
                elevation: step,
            },
            Point {
                station: b,
                elevation: roof_height(b)?,
            },
            Point {
                station: c,
                elevation: roof_height(c)?,
            },
            Point {
                station: c,
                elevation: step,
            },
            Point {
                station: d,
                elevation: step,
            },
            Point {
                station: d,
                elevation: upper,
            },
        ]);
    }
    result.sort_by(|a, b| a.station.total_cmp(&b.station));
    Ok((result, centers))
}
