//! Effective profile of an inline structure's flat crest laid over its upstream section.
//!
//! The `.x##` inline-structure record lists the upper envelope of the upstream cross
//! section and the weir crest. ContExp (`contexp_execution`) has an ogee crest with a
//! plateau; the Toro Negro Upper dam is a plain two-point crest that stands above the
//! terrain at its left end and below it at its right end:
//!
//! ```text
//! ground   (0, 2985.71) (91.24, 2960.15) ... (908.05, 2960.15) (1014.94, 2985.71)
//! crest    (37.85, 2975.15) (970.78, 2975.15)
//! profile  (0, 2985.71)
//!          (37.85, 2975.107)   ground at the crest start, float32 interpolation
//!          (37.85, 2975.15)    vertical step up to the crest
//!          (970.7787, 2975.15) where ground rises through the crest, float32
//!          (1014.94, 2985.71)
//! ```
//!
//! Derived from the 2026-12-01 full native 7.0.2 run (development reference only).
//! Computed points use float32 arithmetic and the eight-character field rounding of
//! [`series_field`]; the double-precision crossing would print `970.7789`.
//!
//! Layouts with no native witness refuse: crests of other than two points, a crest
//! start at or above the terrain, terrain that returns below the crest within its span,
//! and a crest end that is not above the terrain.
use crate::{R, invalid, stock_1d_execution::series_field};

/// One envelope point as authored or computed text, station then elevation.
pub(crate) type Point = [String; 2];

fn number(text: &str) -> R<f32> {
    let parsed = text.parse::<f32>()?;
    if !parsed.is_finite() {
        return Err(invalid("non-finite inline crest ordinate").into());
    }
    Ok(parsed)
}

fn computed(value: f32) -> R<String> {
    Ok(series_field(value)?.trim().to_owned())
}

/// The profile of `ground` with the crest `weir` laid over it.
pub(crate) fn envelope(weir: &[[&str; 2]], ground: &[[&str; 2]]) -> R<Vec<Point>> {
    let &[[left_text, level_text], [right_text, end_level_text]] = weir else {
        return Err(invalid("unqualified inline crest: expected exactly two points").into());
    };
    let (left, right) = (number(left_text)?, number(right_text)?);
    let level = number(level_text)?;
    if number(end_level_text)? != level || right <= left || ground.len() < 2 {
        return Err(invalid("unqualified inline crest: expected one flat span").into());
    }
    let points = ground
        .iter()
        .map(|[x, z]| Ok([number(x)?, number(z)?]))
        .collect::<R<Vec<_>>>()?;
    if points.windows(2).any(|pair| pair[0][0] >= pair[1][0]) {
        return Err(invalid("inline crest terrain stations are not ascending").into());
    }
    let (first, last) = (points[0][0], points[points.len() - 1][0]);
    if left <= first || right >= last {
        return Err(invalid("inline crest lies outside the upstream terrain").into());
    }

    let mut profile = Vec::new();
    let mut index = 0;
    while points[index][0] < left {
        profile.push(ground[index].map(str::to_owned));
        index += 1;
    }
    // `index` is the first vertex at or beyond the crest start.
    let [x0, z0] = if index > 0 {
        points[index - 1]
    } else {
        points[0]
    };
    let [x1, z1] = points[index];
    let at_start = if x1 == left {
        z1
    } else {
        z0 + (left - x0) * (z1 - z0) / (x1 - x0)
    };
    // A crest that starts on or below the terrain has no native witness.
    if at_start >= level {
        return Err(invalid("inline crest starts below the upstream terrain").into());
    }
    profile.push([left_text.to_owned(), computed(at_start)?]);
    profile.push([left_text.to_owned(), level_text.to_owned()]);

    let mut above = false;
    let mut previous = if x1 == left { index } else { index - 1 };
    for (position, &[x, z]) in points.iter().enumerate().skip(index) {
        if x == left {
            previous = position;
            continue;
        }
        let [px, pz] = points[previous];
        if z == level && x < right {
            return Err(invalid("unqualified inline crest: terrain touches the crest").into());
        }
        if !above && pz < level && z > level {
            let crossing = px + (level - pz) * (x - px) / (z - pz);
            if crossing >= right {
                return Err(invalid("inline crest end lies below the terrain").into());
            }
            profile.push([computed(crossing)?, level_text.to_owned()]);
        }
        if above && z < level && x <= right {
            return Err(
                invalid("unqualified inline crest: terrain returns below the crest").into(),
            );
        }
        if z >= level {
            profile.push(ground[position].map(str::to_owned));
            if z > level {
                above = true;
            }
        } else if x > right {
            // Terrain below the crest beyond its end is ordinary terrain.
            profile.push(ground[position].map(str::to_owned));
        }
        previous = position;
    }
    if !above {
        return Err(invalid("inline crest never meets the upstream terrain").into());
    }
    Ok(profile)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(points: &[Point]) -> Vec<(&str, &str)> {
        points
            .iter()
            .map(|[x, z]| (x.as_str(), z.as_str()))
            .collect()
    }

    /// Invented terrain: a bowl whose banks rise through a crest at elevation 50.
    fn ground() -> Vec<[&'static str; 2]> {
        vec![
            ["0", "90"],
            ["20", "40"],
            ["30", "30"],
            ["70", "30"],
            ["80", "40"],
            ["90", "60"],
            ["100", "90"],
        ]
    }

    #[test]
    fn steps_up_at_a_low_start_and_crosses_where_terrain_rises() {
        let weir = [["20", "50"], ["90", "50"]];
        let profile = envelope(&weir, &ground()).unwrap();
        assert_eq!(
            text(&profile),
            [
                ("0", "90"),
                ("20", "40"),
                ("20", "50"),
                ("85", "50"),
                ("90", "60"),
                ("100", "90"),
            ]
        );
    }

    #[test]
    fn a_crest_start_inside_the_terrain_is_refused() {
        // Terrain at station 5 is 77.5, above a crest at 50.
        let error = envelope(&[["5", "50"], ["95", "50"]], &ground())
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("starts below the upstream terrain"),
            "{error}"
        );
        // Terrain exactly at the crest start is not witnessed either.
        let error = envelope(&[["20", "40"], ["90", "40"]], &ground())
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("starts below the upstream terrain"),
            "{error}"
        );
    }

    #[test]
    fn refuses_unwitnessed_crest_shapes() {
        let ground = ground();
        for (weir, expected) in [
            (vec![["20", "50"]], "exactly two points"),
            (
                vec![["20", "50"], ["60", "50"], ["90", "50"]],
                "exactly two points",
            ),
            (vec![["20", "50"], ["90", "55"]], "one flat span"),
            (vec![["90", "50"], ["20", "50"]], "one flat span"),
            (
                vec![["0", "50"], ["90", "50"]],
                "outside the upstream terrain",
            ),
            (
                vec![["20", "50"], ["100", "50"]],
                "outside the upstream terrain",
            ),
            // The crest ends before the terrain rises through it.
            (vec![["20", "50"], ["80", "50"]], "below the terrain"),
        ] {
            let error = envelope(&weir, &ground).unwrap_err().to_string();
            assert!(error.contains(expected), "{weir:?}: {error}");
        }
    }

    #[test]
    fn refuses_terrain_that_touches_or_returns_below_the_crest() {
        // A vertex exactly on the crest level inside the span.
        let touching = [
            ["0", "90"],
            ["20", "40"],
            ["60", "50"],
            ["70", "60"],
            ["100", "90"],
        ];
        let error = envelope(&[["20", "50"], ["90", "50"]], &touching)
            .unwrap_err()
            .to_string();
        assert!(error.contains("touches the crest"), "{error}");
        // Terrain that rises through the crest and falls back inside the span.
        let returning = [
            ["0", "90"],
            ["20", "40"],
            ["40", "60"],
            ["60", "40"],
            ["80", "60"],
            ["100", "90"],
        ];
        let error = envelope(&[["20", "50"], ["90", "50"]], &returning)
            .unwrap_err()
            .to_string();
        assert!(error.contains("returns below"), "{error}");
    }

    #[test]
    fn refuses_a_crest_that_never_meets_the_terrain() {
        let flat = [["0", "10"], ["50", "10"], ["100", "10"]];
        let error = envelope(&[["20", "50"], ["90", "50"]], &flat)
            .unwrap_err()
            .to_string();
        assert!(error.contains("never meets"), "{error}");
    }

    #[test]
    fn computed_points_use_float32_and_eight_characters() {
        // The shape and numbers of the Toro Negro Upper upstream section, reduced to the
        // vertices that decide the profile.
        let ground = [
            ["0", "2985.71"],
            ["91.24", "2960.15"],
            ["908.05", "2960.15"],
            ["1014.94", "2985.71"],
        ];
        let weir = [["37.85", "2975.15"], ["970.78", "2975.15"]];
        let profile = envelope(&weir, &ground).unwrap();
        assert_eq!(
            text(&profile),
            [
                ("0", "2985.71"),
                ("37.85", "2975.107"),
                ("37.85", "2975.15"),
                ("970.7787", "2975.15"),
                ("1014.94", "2985.71"),
            ]
        );
    }
}
