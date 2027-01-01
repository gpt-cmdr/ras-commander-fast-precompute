//! Ground, deck and pier outlines of a crossing.

pub(super) type Point = [f32; 2];

/// Low chord elevation where the deck has no opening.
pub(super) const NO_CHORD: f32 = -1000.0;

/// Two points of an outline closer than this in both directions are one.
const NEAR: f32 = 0.01;

pub(super) fn height(line: &[Point], station: f32) -> Option<f32> {
    line.windows(2).find_map(|pair| {
        let [a, b] = [pair[0], pair[1]];
        (a[0] < b[0] && (a[0]..=b[0]).contains(&station)).then(|| {
            let along =
                (f64::from(station) - f64::from(a[0])) / (f64::from(b[0]) - f64::from(a[0]));
            (f64::from(a[1]) + along * (f64::from(b[1]) - f64::from(a[1]))) as f32
        })
    })
}

/// Whether `point` is on `line`, vertical steps included, to a thousandth.
pub(super) fn touches(line: &[Point], point: Point) -> bool {
    let near = |low: f64, high: f64| (low - 1e-3..=high + 1e-3).contains(&f64::from(point[1]));
    line.contains(&point)
        || line.windows(2).any(|pair| {
            let [a, b] = [pair[0], pair[1]];
            if a[0] == b[0] && a[0] == point[0] {
                near(a[1].min(b[1]).into(), a[1].max(b[1]).into())
            } else {
                height(pair, point[0]).is_some_and(|z| near(z.into(), z.into()))
            }
        })
}

/// The elevation just left of `station`, or nothing where the line starts.
fn height_before(line: &[Point], station: f32) -> Option<f32> {
    let end = line
        .windows(2)
        .position(|pair| pair[0][0] < station && station <= pair[1][0])?;
    height(&line[end..end + 2], station)
}

/// The elevation just right of `station`, where the line may step.
fn height_after(line: &[Point], station: f32) -> Option<f32> {
    line.iter()
        .rev()
        .find(|p| p[0] == station)
        .map(|p| p[1])
        .or_else(|| height(line, station))
}

pub(super) fn crossings(a: &[Point], b: &[Point]) -> Vec<Point> {
    let wide = |p: Point| [f64::from(p[0]), f64::from(p[1])];
    let mut found: Vec<Point> = Vec::new();
    for first in a.windows(2) {
        let [p, q] = [wide(first[0]), wide(first[1])];
        for second in b.windows(2) {
            let [u, v] = [wide(second[0]), wide(second[1])];
            if u[0].max(v[0]) < p[0].min(q[0]) || u[0].min(v[0]) > p[0].max(q[0]) {
                continue;
            }
            let [d, e] = [[q[0] - p[0], q[1] - p[1]], [v[0] - u[0], v[1] - u[1]]];
            let across = d[0] * e[1] - d[1] * e[0];
            if across == 0.0 {
                continue;
            }
            let offset = [u[0] - p[0], u[1] - p[1]];
            let t = (offset[0] * e[1] - offset[1] * e[0]) / across;
            let s = (offset[0] * d[1] - offset[1] * d[0]) / across;
            if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&s) {
                found.push([(p[0] + t * d[0]) as f32, (p[1] + t * d[1]) as f32]);
            }
        }
    }
    found.sort_by(|a, b| a[0].total_cmp(&b[0]));
    found.dedup();
    found
}

/// The ground with a raised body on top: a deck, a weir crest or an abutment.
///
/// The body ends in a vertical step where it stands above the ground.
pub(super) fn raised(ground: &[Point], body: &[Point]) -> Vec<Point> {
    let (Some(first), Some(last)) = (ground.first(), ground.last()) else {
        return Vec::new();
    };
    let mut line = crossings(ground, body);
    line.extend(
        ground
            .iter()
            .copied()
            .filter(|p| height(body, p[0]).is_none_or(|top| p[1] >= top)),
    );
    for (i, &point) in body.iter().enumerate() {
        let Some(below) = height(ground, point[0]).filter(|z| *z < point[1]) else {
            continue;
        };
        if i == 0 && point[0] != first[0] {
            line.push([point[0], below]);
        }
        line.push(point);
        if i + 1 == body.len() && point[0] != last[0] {
            line.push([point[0], below]);
        }
    }
    for edge in [first, last] {
        if let Some(top) = height(body, edge[0]).filter(|top| *top > edge[1]) {
            line.push([edge[0], top]);
        }
    }
    // Points above one another follow the outline from the height it arrives at.
    let arrival = |station: f32| {
        [ground, body]
            .iter()
            .filter_map(|part| height_before(part, station))
            .reduce(f32::max)
    };
    let step = |p: &Point| arrival(p[0]).map_or(0.0, |z| (p[1] - z).abs());
    line.sort_by(|a, b| {
        a[0].total_cmp(&b[0])
            .then_with(|| step(a).total_cmp(&step(b)))
    });
    line.dedup();
    line
}

/// The space between the ground and the low chord.
pub(super) struct Gap {
    pub(super) bed: Vec<Point>,
    pub(super) roof: Vec<Point>,
    /// Stations between which the ground stands above the chord. Both lines run straight there.
    pub(super) closed: Vec<[f32; 2]>,
}

/// The bed and the roof of an opening between two stations.
pub(super) fn opening(floor: &[Point], chord: &[Point], range: Option<[f32; 2]>) -> Option<Gap> {
    let within = |station: f32| range.is_none_or(|[a, b]| (a..=b).contains(&station));
    let mut contacts = crossings(floor, chord);
    // A chord that ends above the ground closes with a vertical wall.
    for end in [chord.first(), chord.last()].into_iter().flatten() {
        if let Some(z) = height(floor, end[0]).filter(|z| *z < end[1]) {
            contacts.push([end[0], z]);
        }
    }
    contacts.retain(|p| within(p[0]));
    contacts.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let (left, right) = (*contacts.first()?, *contacts.last()?);
    if left[0] >= right[0] {
        return None;
    }
    let inside = |p: &Point| left[0] <= p[0] && p[0] <= right[0];
    // The lines do not meet between two contacts, so any vertex of either shows which is higher.
    let shut = |[a, b]: [Point; 2]| {
        let between = |p: &&Point| a[0] < p[0] && p[0] < b[0];
        let above = |p: &Point| height(chord, p[0]).is_some_and(|z| p[1] > z);
        let below = |p: &Point| height(floor, p[0]).is_some_and(|z| p[1] < z);
        floor.iter().filter(between).any(above) || chord.iter().filter(between).any(below)
    };
    let shut: Vec<[Point; 2]> = contacts
        .windows(2)
        .map(|pair| [pair[0], pair[1]])
        .filter(|pair| shut(*pair))
        .collect();
    let open = |p: &Point| shut.iter().all(|[a, b]| p[0] < a[0] || b[0] < p[0]);
    let mut bed = vec![left];
    bed.extend(
        floor
            .iter()
            .copied()
            .filter(|p| left[0] < p[0] && p[0] < right[0] && open(p)),
    );
    bed.extend(shut.iter().flatten());
    bed.push(right);
    bed.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut roof = vec![left];
    roof.extend(
        chord
            .iter()
            .copied()
            .filter(|p| inside(p) && open(p) && height(&bed, p[0]).is_some_and(|z| p[1] >= z)),
    );
    roof.extend(shut.iter().flatten());
    roof.push(right);
    roof.sort_by(|a, b| a[0].total_cmp(&b[0]));
    bed.dedup();
    roof.dedup();
    Some(Gap {
        bed,
        roof,
        closed: shut.iter().map(|[a, b]| [a[0], b[0]]).collect(),
    })
}

/// A pier face: its center and (width, elevation) rows from the foot up.
pub(super) struct Pier {
    pub(super) center: f32,
    pub(super) shape: Vec<Point>,
}

impl Pier {
    /// The rows below the first one that is wider than the row under it.
    fn shaft(&self) -> &[Point] {
        let end = self.shape.windows(2).position(|p| p[1][0] > p[0][0]);
        &self.shape[..end.map_or(self.shape.len(), |at| at + 1)]
    }

    pub(super) fn is_capped(&self) -> bool {
        self.shaft().len() < self.shape.len()
    }
}

/// One side of a pier between the bed and the roof.
fn side(pier: &Pier, sign: f32, bed: &[Point], roof: &[Point]) -> Option<Vec<Point>> {
    let mut edge: Vec<Point> = pier
        .shaft()
        .iter()
        .map(|[width, z]| [pier.center + sign * width / 2.0, *z])
        .collect();
    let foot = *edge.first()?;
    // A pier that starts above the bed reaches down to it.
    let ground = if sign < 0.0 {
        height(bed, foot[0])
    } else {
        height_after(bed, foot[0])
    };
    let below = ground.filter(|z| *z < foot[1]).map(|z| [foot[0], z]);
    let low = if let Some(point) = below {
        edge.insert(0, point);
        point
    } else if edge.windows(2).all(|p| p[0][0] == p[1][0]) {
        [foot[0], ground?]
    } else {
        // The foot is the outer end of either side.
        let met = crossings(&edge, bed);
        *if sign < 0.0 { met.first() } else { met.last() }?
    };
    let high = if edge.windows(2).all(|p| p[0][0] == p[1][0]) {
        let top = edge.last()?;
        [top[0], height(roof, top[0])?.min(top[1])]
    } else {
        crossings(&edge, roof)
            .last()
            .copied()
            .or(edge.last().copied())?
    };
    let mut line = vec![low];
    line.extend(edge.into_iter().filter(|p| low[1] < p[1] && p[1] < high[1]));
    line.push(high);
    Some(line)
}

/// The roof with the caps of the piers below it. A cap is one block from the top of the shaft
/// to the roof.
pub(super) fn with_caps<'a>(
    roof: &[Point],
    piers: impl Iterator<Item = &'a Pier>,
) -> Option<Vec<Point>> {
    let mut line = roof.to_vec();
    for pier in piers {
        let shaft = pier.shaft();
        let [narrow, foot] = *shaft.last()?;
        let [[wide, start], [end, top]] = pier.shape[shaft.len()..] else {
            return None;
        };
        let (a, b) = (pier.center - wide / 2.0, pier.center + wide / 2.0);
        let (left, right) = (height(roof, a)?, height(roof, b)?);
        if start != foot || wide != end || top < left.max(right) || foot >= left.min(right) {
            return None;
        }
        line.retain(|p| p[0] < a || b < p[0]);
        line.extend([
            [a, left],
            [a, foot],
            [pier.center - narrow / 2.0, foot],
            [pier.center + narrow / 2.0, foot],
            [b, foot],
            [b, right],
        ]);
    }
    line.sort_by(|a, b| a[0].total_cmp(&b[0]));
    Some(line)
}

/// The bed with the piers raised to the roof, and the two top stations of each pier.
pub(super) fn with_piers(
    bed: &[Point],
    roof: &[Point],
    piers: &[Pier],
) -> Option<(Vec<Point>, Vec<f32>)> {
    let mut line = bed.to_vec();
    let mut tops = Vec::new();
    for pier in piers {
        let left = side(pier, -1.0, bed, roof)?;
        let right = side(pier, 1.0, bed, roof)?;
        let (low, high) = ((*left.first()?)[0], (*right.first()?)[0]);
        let (a, b) = (*left.last()?, *right.last()?);
        let top = pier.shaft().last()?[1];
        tops.extend([a[0], b[0]]);
        line.retain(|p| p[0] < low || p[0] > high);
        line.extend(left);
        line.extend(
            roof.iter()
                .copied()
                .filter(|p| a[0] < p[0] && p[0] < b[0] && p[1] <= top),
        );
        line.extend(right.into_iter().rev());
    }
    line.sort_by(|a, b| a[0].total_cmp(&b[0]));
    // Points this close together are one point to native. It keeps them a hundredth apart.
    line.dedup_by(|next, last| next[0] - last[0] < NEAR && (next[1] - last[1]).abs() < NEAR);
    Some((line, tops))
}

#[cfg(test)]
mod tests {
    use super::*;

    const GROUND: [Point; 4] = [[0.0, 20.0], [10.0, 0.0], [30.0, 0.0], [40.0, 20.0]];

    #[test]
    fn a_deck_stands_on_the_ground_with_vertical_ends() {
        let line = raised(&GROUND, &[[12.0, 5.0], [28.0, 5.0]]);
        assert_eq!(
            line,
            [
                [0.0, 20.0],
                [10.0, 0.0],
                [12.0, 0.0],
                [12.0, 5.0],
                [28.0, 5.0],
                [28.0, 0.0],
                [30.0, 0.0],
                [40.0, 20.0]
            ]
        );
    }

    #[test]
    fn an_opening_runs_between_the_chord_contacts() {
        let chord = [[0.0, 10.0], [40.0, 10.0]];
        let Gap { bed, roof, closed } =
            opening(&GROUND, &chord, None).expect("the chord spans the channel");
        assert_eq!(bed, [[5.0, 10.0], [10.0, 0.0], [30.0, 0.0], [35.0, 10.0]]);
        assert_eq!(roof, [[5.0, 10.0], [35.0, 10.0]]);
        assert!(closed.is_empty());
        assert!(opening(&GROUND, &[[0.0, -5.0], [40.0, -5.0]], None).is_none());
    }

    #[test]
    fn ground_above_the_chord_closes_part_of_the_opening() {
        let ground = [
            [0.0, 20.0],
            [10.0, 0.0],
            [20.0, 12.0],
            [30.0, 0.0],
            [40.0, 20.0],
        ];
        let chord = [[0.0, 6.0], [20.0, 6.0], [40.0, 6.0]];
        let gap = opening(&ground, &chord, None).expect("two parts are open");
        assert_eq!(gap.closed, [[15.0, 25.0]]);
        assert_eq!(
            gap.bed,
            [
                [7.0, 6.0],
                [10.0, 0.0],
                [15.0, 6.0],
                [25.0, 6.0],
                [30.0, 0.0],
                [33.0, 6.0]
            ]
        );
        assert_eq!(
            gap.roof,
            [[7.0, 6.0], [15.0, 6.0], [25.0, 6.0], [33.0, 6.0]]
        );
    }

    #[test]
    fn a_chord_below_straight_ground_closes_part_of_the_opening() {
        let chord = [[0.0, 10.0], [10.0, -10.0], [20.0, 10.0], [40.0, 10.0]];
        // A vertex on the straight ground changes nothing.
        for ground in [
            &[[0.0, 0.0], [40.0, 0.0]][..],
            &[[0.0, 0.0], [10.0, 0.0], [40.0, 0.0]],
        ] {
            let gap = opening(ground, &chord, None).expect("two parts are open");
            assert_eq!(gap.closed, [[5.0, 15.0]]);
            assert!(gap.roof.iter().all(|p| p[1] >= 0.0));
        }
    }

    #[test]
    fn a_blank_chord_leaves_a_steep_wall() {
        let chord = [
            [14.0, NO_CHORD],
            [15.0, 10.0],
            [25.0, 10.0],
            [26.0, NO_CHORD],
        ];
        let Gap { bed, roof, .. } = opening(&GROUND, &chord, None).expect("one opening");
        assert!((bed[0][0] - 14.990_1).abs() < 1e-3 && bed[0][1] == 0.0);
        assert_eq!(roof[1], [15.0, 10.0]);
    }

    #[test]
    fn a_pier_cap_hangs_below_the_roof_and_not_in_the_bed() {
        let bed = [[5.0, 10.0], [10.0, 0.0], [30.0, 0.0], [35.0, 10.0]];
        let roof = [[5.0, 10.0], [20.0, 10.0], [35.0, 10.0]];
        let mut pier = Pier {
            center: 20.0,
            shape: vec![[2.0, -5.0], [2.0, 8.0], [6.0, 8.0], [6.0, 12.0]],
        };
        assert!(pier.is_capped());
        assert_eq!(
            with_caps(&roof, [&pier].into_iter()).expect("a block up to the roof"),
            [
                [5.0, 10.0],
                [17.0, 10.0],
                [17.0, 8.0],
                [19.0, 8.0],
                [21.0, 8.0],
                [23.0, 8.0],
                [23.0, 10.0],
                [35.0, 10.0]
            ]
        );
        pier.shape[3] = [6.0, 9.0];
        assert!(with_caps(&roof, [&pier].into_iter()).is_none());
        pier.shape[3] = [6.0, 12.0];
        let (line, tops) = with_piers(&bed, &roof, &[pier]).expect("the shaft stands on the bed");
        assert_eq!(tops, [19.0, 21.0]);
        assert_eq!(
            line[2..6],
            [[19.0, 0.0], [19.0, 8.0], [21.0, 8.0], [21.0, 0.0]]
        );
    }

    #[test]
    fn points_nearer_than_a_hundredth_are_one() {
        let bed = [
            [5.0, 10.0],
            [5.004, 9.998],
            [10.0, 0.0],
            [10.012, 0.0],
            [35.0, 10.0],
        ];
        let (line, _) = with_piers(&bed, &[[5.0, 10.0], [35.0, 10.0]], &[]).expect("no piers");
        assert_eq!(
            line,
            [[5.0, 10.0], [10.0, 0.0], [10.012, 0.0], [35.0, 10.0]]
        );
    }

    #[test]
    fn a_pier_cuts_the_bed_at_its_faces() {
        let bed = [[5.0, 10.0], [10.0, 0.0], [30.0, 0.0], [35.0, 10.0]];
        let roof = [[5.0, 10.0], [20.0, 10.0], [35.0, 10.0]];
        let pier = Pier {
            center: 20.0,
            shape: vec![[2.0, -5.0], [2.0, 50.0]],
        };
        let (line, tops) = with_piers(&bed, &roof, &[pier]).expect("the pier stands on the bed");
        assert_eq!(tops, [19.0, 21.0]);
        assert_eq!(
            line[2..7],
            [
                [19.0, 0.0],
                [19.0, 10.0],
                [20.0, 10.0],
                [21.0, 10.0],
                [21.0, 0.0]
            ]
        );
    }
}
