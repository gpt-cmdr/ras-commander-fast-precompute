//! Execution records for the river-connected lateral weir and culvert groups.
use crate::{
    R,
    geometry_source::{compound, trim_field},
    invalid,
    source::ProjectSources,
    stock_1d_execution::{Section, columns, node_header, numeric},
    value,
};
use hdf5_reader::{ByteOrder, Datatype, Hdf5File};
use std::{fmt::Write, fs};

const NODES: &str = "/Geometry/GeomPreprocess/Node Info/Node Attributes";
const CONNECTIVITY: &str = "/Geometry/Structures/Default Weir Connectivity";

type Location<'a> = [&'a str; 3];

struct ReachSection<'a> {
    kind: &'a str,
    location: Location<'a>,
    section: Section<'a>,
}

fn fields(text: &str) -> Vec<&str> {
    text.split(',').map(str::trim).collect()
}

fn read_sections(geometry: &str) -> R<Vec<ReachSection<'_>>> {
    let mut sections = Vec::new();
    for reach_section in geometry.split("\nRiver Reach=").skip(1) {
        let (key, reach_body) = reach_section
            .split_once('\n')
            .ok_or_else(|| invalid("missing reach records"))?;
        let key = fields(key);
        let &[river, reach] = key.as_slice() else {
            return Err(invalid("invalid reach identifiers").into());
        };
        for node in reach_body.split("\nType RM Length L Ch R =").skip(1) {
            let (header, body) = node
                .split_once('\n')
                .ok_or_else(|| invalid("missing structure records"))?;
            let fields = fields(header);
            let &[kind, station, left, channel, right] = fields.as_slice() else {
                return Err(invalid("invalid structure node header").into());
            };
            sections.push(ReachSection {
                kind,
                location: [river, reach, station],
                section: Section {
                    station,
                    lengths: [left, channel, right],
                    body,
                },
            });
        }
    }
    Ok(sections)
}

fn fixed_fields<'a>(lines: impl Iterator<Item = &'a str>, count: usize) -> R<Vec<&'a str>> {
    fixed_fields_with_blank_row(lines, count, false)
}

fn fixed_fields_with_blank_row<'a>(
    lines: impl Iterator<Item = &'a str>,
    count: usize,
    allow_blank: bool,
) -> R<Vec<&'a str>> {
    let result = lines
        .take(count.div_ceil(10))
        .flat_map(|line| line.as_bytes().chunks(8))
        .map(|raw| Ok(std::str::from_utf8(raw)?.trim()))
        .collect::<R<Vec<_>>>()?;
    if result.len() != count
        || (!(allow_blank && result.iter().all(|field| field.is_empty()))
            && result
                .iter()
                .any(|field| !field.parse::<f32>().is_ok_and(f32::is_finite)))
    {
        return Err(invalid("invalid legacy structure ordinates").into());
    }
    Ok(result)
}

struct NodeTable {
    bytes: Vec<u8>,
    stride: usize,
    fields: [(usize, usize); 3],
}

impl NodeTable {
    fn read(file: &Hdf5File) -> R<Self> {
        let dataset = file.dataset(NODES)?;
        let bytes = dataset.read_raw_bytes()?;
        let stride = dataset.raw_element_size()?;
        if stride == 0 || !bytes.len().is_multiple_of(stride) {
            return Err(invalid("invalid 3Reach_with_Lat solver nodes").into());
        }
        let mut fields = [(0, 0); 3];
        for (field, name) in fields.iter_mut().zip(["River", "Reach", "Station"]) {
            let (_, start, width) = compound(&dataset, name)?;
            *field = (start, start + width);
        }
        Ok(Self {
            bytes,
            stride,
            fields,
        })
    }

    fn index(&self, location: Location<'_>) -> R<usize> {
        let mut found = None;
        for (i, node) in self.bytes.chunks_exact(self.stride).enumerate() {
            let [river, reach, station] = self
                .fields
                .map(|(start, end)| trim_field(&node[start..end]));
            if [river?, reach?, station?] == location && found.replace(i + 1).is_some() {
                return Err(invalid("ambiguous lateral structure solver node").into());
            }
        }
        found.ok_or_else(|| invalid("missing lateral structure solver node").into())
    }
}

fn lateral_headwater(
    file: &Hdf5File,
    nodes: &NodeTable,
    structure: usize,
    location: Location<'_>,
    expected: usize,
) -> R<Vec<(usize, f32)>> {
    let table = file.dataset(CONNECTIVITY)?;
    let raw = table.read_raw_bytes()?;
    let stride = table.raw_element_size()?;
    let columns = ["SID", "HW/TW", "RS/FP"]
        .map(|name| compound(&table, name))
        .into_iter()
        .collect::<R<Vec<_>>>()?;
    if stride == 0 || !raw.len().is_multiple_of(stride) {
        return Err(invalid("invalid lateral source connectivity").into());
    }
    let Datatype::Compound { fields, .. } = table.dtype() else {
        return Err(invalid("invalid lateral source connectivity type").into());
    };
    let distance_field = fields
        .iter()
        .find(|field| field.name == "Station")
        .filter(|field| {
            matches!(
                field.datatype,
                Datatype::FloatingPoint {
                    size: 4,
                    byte_order: ByteOrder::LittleEndian
                }
            )
        })
        .ok_or_else(|| invalid("missing lateral connectivity distance"))?;
    let offset = usize::try_from(distance_field.byte_offset)?;
    let end = offset
        .checked_add(4)
        .filter(|&end| end <= stride)
        .ok_or_else(|| invalid("invalid lateral connectivity distance bounds"))?;
    let structure = i32::try_from(structure)?;
    let mut entries = Vec::new();
    for row in raw.chunks_exact(stride) {
        let [sid, kind, station]: [_; 3] = std::array::from_fn(|i| {
            let (_, start, width) = columns[i];
            &row[start..start + width]
        });
        if i32::from_le_bytes(sid.try_into()?) == structure && trim_field(kind)? == "HW" {
            let node = nodes.index([location[0], location[1], trim_field(station)?])?;
            let distance = f32::from_le_bytes(row[offset..end].try_into()?);
            entries.push((node, distance));
        }
    }
    if entries.len() != expected
        || entries.windows(2).any(|pair| pair[0].0 >= pair[1].0)
        || entries.iter().any(|(_, distance)| !distance.is_finite())
    {
        return Err(invalid("unexpected lateral headwater node ordering or count").into());
    }
    Ok(entries)
}

pub(crate) fn headwater_bindings(
    file: &Hdf5File,
    structure: usize,
    location: Location<'_>,
    expected: usize,
) -> R<Vec<(usize, f32)>> {
    let nodes = NodeTable::read(file)?;
    lateral_headwater(file, &nodes, structure, location, expected)
}

pub(crate) fn lateral(sources: &ProjectSources) -> R<Vec<u8>> {
    let geometry = fs::read_to_string(&sources.geometry)?;
    let sections = read_sections(&geometry)?;
    let mut laterals = sections
        .iter()
        .filter(|section| section.kind != "1")
        .enumerate()
        .filter(|(_, section)| section.kind == "6");
    let (structure, lateral) = laterals
        .next()
        .ok_or_else(|| invalid("missing river-connected lateral weir"))?;
    if laterals.next().is_some() {
        return Err(invalid("expected one river-connected lateral weir").into());
    }
    let body = lateral.section.body;
    let end = fields(value(body, "Lateral Weir End")?);
    let &[river, reach, station, ""] = end.as_slice() else {
        return Err(invalid("expected a cross-section lateral outlet").into());
    };
    if fields(value(body, "Lateral Weir Connection Pos and Dist")?) != ["2", ""]
        || value(body, "Lateral Weir Pos")? != "0"
        || value(body, "Lateral Weir Type")? != "0"
        || value(body, "Lateral Weir TW Multiple XS")? != "0"
        || value(body, "Lateral Weir Flap Gates")? != "0"
        || value(body, "Lateral Weir WSCriteria")? != "-1"
    {
        return Err(invalid("unsupported river-connected lateral weir parameters").into());
    }
    let outlet = [river, reach, station];
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let nodes = NodeTable::read(&file)?;
    let tail = sections
        .iter()
        .find(|section| section.kind == "1" && section.location == outlet)
        .ok_or_else(|| invalid("missing river-connected lateral weir tailwater section"))?;
    // The stock lateral connection has no authored tailwater distance. The
    // single-section bank connection uses the midpoint of the selected reach segment.
    let distance = tail.section.lengths[1].parse::<f32>()? / 2.0;
    let tail_node = nodes.index(outlet)?.to_string();
    let binding = lateral_headwater(&file, &nodes, structure, lateral.location, 2)?;
    let headwater = binding
        .iter()
        .flat_map(|(node, distance)| [node.to_string(), distance.to_string()])
        .collect::<Vec<_>>();

    let mut crest = body
        .lines()
        .skip_while(|line| !line.starts_with("Lateral Weir SE="));
    let count = value(body, "Lateral Weir SE")?.parse::<usize>()?;
    let profile = fixed_fields(crest.by_ref().skip(1), count * 2)?;
    let coefficient = value(body, "Lateral Weir Coef")?;
    let width = value(body, "Lateral Weir WD")?;
    let mut out = String::new();
    node_header(&mut out, 6, lateral.location[1], &lateral.section, None)?;
    columns(
        &mut out,
        &["F", coefficient, ".98", "F", "", "", "F", "F", "T", "F"],
    )?;
    columns(
        &mut out,
        &[
            "3",
            &count.to_string(),
            "T",
            "2",
            value(body, "Lateral Weir Distance")?,
            "F",
            "0",
            "F",
            ".02",
            "F",
            "F",
            "F",
            "F",
            "",
            "",
            width,
            "",
            "F",
            "F",
            "0",
        ],
    )?;
    columns(
        &mut out,
        &[
            "F",
            "0",
            "T",
            &tail_node,
            "F",
            "F",
            "F",
            &distance.to_string(),
            "3",
            "T",
            &binding.len().to_string(),
            "0",
            "F",
        ],
    )?;
    columns(
        &mut out,
        &headwater.iter().map(String::as_str).collect::<Vec<_>>(),
    )?;
    for row in profile.chunks(10) {
        columns(&mut out, row)?;
    }
    out.push_str(" 3.4E+38\nSection - Gate Data\n");
    Ok(out.replace('\n', "\r\n").into_bytes())
}

fn render_barrels(
    out: &mut String,
    group: usize,
    input: &[&str],
    barrel_stations: &[&str],
    bottom_n: &str,
) -> R<()> {
    let &[
        shape @ ("1" | "2"),
        rise,
        width,
        length,
        top_n,
        entrance,
        exit,
        chart,
        scale,
        up_invert,
        down_invert,
        count,
        name,
        "0",
        offset,
    ] = input
    else {
        return Err(invalid("invalid 3Reach_with_Lat culvert group").into());
    };
    if !name.is_ascii() || name.len() > 16 || count.parse::<usize>()? * 2 != barrel_stations.len() {
        return Err(invalid("invalid 3Reach_with_Lat barrel layout").into());
    }
    writeln!(
        out,
        "{group:>8}{count:>8}{name:<16}       F       0       0       F{:>8}",
        numeric(top_n)
    )?;
    columns(out, &[chart, scale, "20", "0"])?;
    let span = if shape == "1" { rise } else { width };
    columns(
        out,
        &[
            numeric(bottom_n),
            numeric(entrance),
            exit,
            rise,
            span,
            length,
            up_invert,
            down_invert,
            ".01",
            ".001",
            offset,
            "F",
        ],
    )?;
    for row in barrel_stations.chunks(10) {
        columns(out, row)?;
    }
    Ok(())
}

pub(crate) fn culvert_groups(sources: &ProjectSources) -> R<Vec<u8>> {
    let geometry = fs::read_to_string(&sources.geometry)?;
    let sections = read_sections(&geometry)?;
    let mut culverts = sections.iter().filter(|section| section.kind == "2");
    let culvert = culverts
        .next()
        .ok_or_else(|| invalid("missing 3Reach_with_Lat culvert crossing"))?;
    if culverts.next().is_some() {
        return Err(invalid("expected one 3Reach_with_Lat culvert crossing").into());
    }
    culvert_group_records(culvert.section.body, 2, false)
}

fn culvert_group_records(body: &str, expected: usize, use_shape: bool) -> R<Vec<u8>> {
    let mut groups = body.lines().peekable();
    let mut count = 0;
    let mut out = String::new();
    while let Some(line) = groups.next() {
        let Some((kind @ ("Culvert" | "Multiple Barrel Culv"), record)) = line.split_once('=')
        else {
            continue;
        };
        count += 1;
        let input = fields(record);
        let (render_fields, stations) = match (kind, input.as_slice()) {
            (
                "Culvert",
                &[
                    shape,
                    rise,
                    width,
                    length,
                    top_n,
                    entrance,
                    exit,
                    chart,
                    scale,
                    _,
                    up_station,
                    _,
                    down_station,
                    name,
                    flap,
                    offset,
                ],
            ) => (
                vec![
                    shape, rise, width, length, top_n, entrance, exit, chart, scale, input[9],
                    input[11], "1", name, flap, offset,
                ],
                vec![up_station, down_station],
            ),
            ("Multiple Barrel Culv", &[_, _, _, _, _, _, _, _, _, _, _, barrels, _, _, _]) => {
                let rows = barrels.parse::<usize>()? * 2;
                (input, fixed_fields(groups.by_ref(), rows)?)
            }
            _ => return Err(invalid("invalid authored 3Reach_with_Lat barrel group").into()),
        };
        // The newer geometry repeats the coordinates for the single barrel
        // and names each barrel before the Manning roughness record.
        let repeated_stations =
            kind == "Culvert" && groups.peek().is_some_and(|line| !line.contains('='));
        if repeated_stations && fixed_fields(groups.by_ref(), 2)? != stations {
            return Err(invalid("inconsistent authored culvert barrel stations").into());
        }
        let mut descriptors = 0;
        while let Some(record) = groups
            .peek()
            .and_then(|line| line.strip_prefix("BC Culvert Barrel="))
        {
            let description = fields(record);
            let &[ordinal, _, "0"] = description.as_slice() else {
                return Err(invalid("unsupported authored culvert barrel descriptor").into());
            };
            descriptors += 1;
            if ordinal.parse::<usize>()? != descriptors {
                return Err(invalid("out-of-order authored culvert barrel descriptor").into());
            }
            groups.next();
        }
        if (repeated_stations || descriptors != 0) && descriptors * 2 != stations.len() {
            return Err(invalid("incomplete authored culvert barrel descriptors").into());
        }
        let bottom = groups
            .next()
            .and_then(|line| line.strip_prefix("Culvert Bottom n="))
            .ok_or_else(|| invalid("missing authored culvert bottom roughness"))?;
        let first_field = if use_shape {
            render_fields[0].parse()?
        } else {
            count
        };
        render_barrels(&mut out, first_field, &render_fields, &stations, bottom)?;
    }
    if count != expected {
        return Err(invalid("unexpected number of authored culvert groups").into());
    }
    Ok(out.replace('\n', "\r\n").into_bytes())
}

#[derive(Clone, Copy, PartialEq)]
struct Point {
    station: f32,
    elevation: f32,
}

pub(crate) fn legacy_number(value: f32) -> String {
    if value == 0.0 {
        return "0".to_owned();
    }
    let decimals = (6 - value.abs().log10().floor() as i32).max(0) as usize;
    let value = format!("{value:.decimals$}");
    if value.contains('.') {
        numeric(value.trim_end_matches('0').trim_end_matches('.')).to_owned()
    } else {
        value
    }
}

fn profile(out: &mut String, points: &[Point]) -> R<()> {
    columns(out, &[&points.len().to_string()])?;
    let texts = points
        .iter()
        .flat_map(|point| [legacy_number(point.station), legacy_number(point.elevation)])
        .collect::<Vec<_>>();
    for row in texts.chunks(10) {
        columns(out, &row.iter().map(String::as_str).collect::<Vec<_>>())?;
    }
    Ok(())
}

fn terrain(body: &str) -> R<Vec<Point>> {
    terrain_with_bank_walls(body, false)
}

fn terrain_with_bank_walls(body: &str, allow_bank_walls: bool) -> R<Vec<Point>> {
    let stations: usize = value(body, "#Sta/Elev")?.parse()?;
    let lines = body
        .lines()
        .skip_while(|line| !line.starts_with("#Sta/Elev="))
        .skip(1);
    let fields = fixed_fields(lines, stations * 2)?;
    let points = fields
        .chunks_exact(2)
        .map(|pair| {
            Ok(Point {
                station: pair[0].parse()?,
                elevation: pair[1].parse()?,
            })
        })
        .collect::<R<Vec<_>>>()?;
    if points.len() < 2
        || points.windows(2).any(|pair| {
            pair[0].station > pair[1].station
                || (!allow_bank_walls && pair[0].station == pair[1].station)
        })
    {
        return Err(invalid("expected ordered structure approach terrain").into());
    }
    Ok(points)
}

fn elevation(a: Point, b: Point, station: f32) -> f32 {
    a.elevation + (b.elevation - a.elevation) * (station - a.station) / (b.station - a.station)
}

fn crossing(a: Point, b: Point, elevation: f32) -> Point {
    Point {
        station: a.station
            + (b.station - a.station) * (elevation - a.elevation) / (b.elevation - a.elevation),
        elevation,
    }
}

fn contains_height(a: Point, b: Point, target: f32) -> bool {
    target > a.elevation.min(b.elevation) && target < a.elevation.max(b.elevation)
}

struct Deck {
    top: Vec<Point>,
    underside: Vec<Point>,
}

fn decks(body: &str) -> R<[Deck; 2]> {
    decks_for(body, false)
}

fn decks_for(body: &str, allow_empty_underside: bool) -> R<[Deck; 2]> {
    let mut lines = body
        .lines()
        .skip_while(|line| !line.starts_with("Deck Dist Width WeirC"))
        .skip(1);
    let settings = fields(
        lines
            .next()
            .ok_or_else(|| invalid("missing 3Reach deck definition"))?,
    );
    let [_, _, _, "0", up, down, ..] = settings.as_slice() else {
        return Err(invalid("expected unskewed 3Reach deck faces").into());
    };
    let mut face = |count: usize| -> R<Deck> {
        let numbers = |fields: Vec<&str>| {
            fields
                .into_iter()
                .map(|value| Ok(value.parse::<f32>()?))
                .collect::<R<Vec<_>>>()
        };
        let stations = numbers(fixed_fields(lines.by_ref(), count)?)?;
        let top = numbers(fixed_fields(lines.by_ref(), count)?)?;
        let underside = fixed_fields_with_blank_row(lines.by_ref(), count, allow_empty_underside)?;
        let underside = if allow_empty_underside && underside.iter().all(|value| value.is_empty()) {
            Vec::new()
        } else {
            numbers(underside)?
        };
        let points = |elevations: Vec<f32>| {
            stations
                .iter()
                .copied()
                .zip(elevations)
                .map(|(station, elevation)| Point { station, elevation })
                .collect()
        };
        if count < 2 || stations.windows(2).any(|pair| pair[0] > pair[1]) {
            return Err(invalid("invalid 3Reach authored deck stations").into());
        }
        Ok(Deck {
            top: points(top),
            underside: points(underside),
        })
    };
    Ok([face(up.parse()?)?, face(down.parse()?)?])
}

/// Combine the stock horizontal deck top and adjacent ground without modifying
/// the original cross section. Coincident stations at vertical chord changes
/// contribute one point to the upper profile.
fn approach(ground: &[Point], deck: &Deck) -> R<Vec<Point>> {
    let crest = deck.top[0].elevation;
    if deck.top.iter().any(|point| point.elevation != crest) {
        return Err(invalid("expected horizontal 3Reach deck crest").into());
    }
    let left = deck.top[0].station;
    let right = deck.top[deck.top.len() - 1].station;
    let mut points = ground
        .iter()
        .copied()
        .filter(|point| point.station < left || point.station > right || point.elevation >= crest)
        .collect::<Vec<_>>();
    for pair in ground.windows(2) {
        let [a, b] = [pair[0], pair[1]];
        if contains_height(a, b, crest) {
            let point = crossing(a, b, crest);
            if (left..=right).contains(&point.station) {
                points.push(point);
            }
        }
        if a.station < b.station {
            points.extend(deck.top.iter().copied().filter(|p| {
                p.station >= a.station
                    && p.station <= b.station
                    && elevation(a, b, p.station) < crest
            }));
        }
    }
    points.sort_by(|a, b| a.station.total_cmp(&b.station));
    points.dedup();
    Ok(points)
}

fn structural_faces(geometry: &str) -> R<Vec<(ReachSection<'_>, [Vec<Point>; 2], [Deck; 2])>> {
    let sections = read_sections(geometry)?;
    let mut structures = Vec::new();
    for nodes in sections.windows(3) {
        let [up, structure, down] = nodes else {
            unreachable!()
        };
        if !matches!(structure.kind, "2" | "3") {
            continue;
        }
        let same_reach = |side: &ReachSection<'_>| side.location[..2] == structure.location[..2];
        if up.kind != "1" || down.kind != "1" || !same_reach(up) || !same_reach(down) {
            return Err(invalid("missing 3Reach structure approach sections").into());
        }
        structures.push((
            ReachSection {
                kind: structure.kind,
                location: structure.location,
                section: Section {
                    station: structure.section.station,
                    lengths: structure.section.lengths,
                    body: structure.section.body,
                },
            },
            [terrain(up.section.body)?, terrain(down.section.body)?],
            decks(structure.section.body)?,
        ));
    }
    if structures.len() != 3 {
        return Err(invalid("expected two bridges and one culvert").into());
    }
    Ok(structures)
}

/// Emit the point lists for the upstream and downstream synthetic approach
/// profiles of both stock bridges and the culvert.
pub(crate) fn approach_profiles(sources: &ProjectSources) -> R<Vec<(String, [Vec<u8>; 2])>> {
    let geometry = fs::read_to_string(&sources.geometry)?;
    structural_faces(&geometry)?
        .into_iter()
        .map(|(structure, terrain, decks)| {
            let emit = |ground, face| -> R<Vec<u8>> {
                let mut out = String::new();
                profile(&mut out, &approach(ground, face)?)?;
                Ok(out.replace('\n', "\r\n").into_bytes())
            };
            Ok((
                structure.location[2].to_owned(),
                [emit(&terrain[0], &decks[0])?, emit(&terrain[1], &decks[1])?],
            ))
        })
        .collect()
}

fn opening(ground: &[Point], underside: &[Point]) -> R<Vec<Point>> {
    let mut points = Vec::new();
    for chord in underside.windows(2) {
        let [left, right] = [chord[0], chord[1]];
        if left.station == right.station {
            continue; // A jump in the low chord bounds an opening horizontally.
        }
        if left.elevation != right.elevation {
            return Err(invalid("expected horizontal 3Reach low-chord segments").into());
        }
        for terrain in ground.windows(2) {
            let [a, b] = [terrain[0], terrain[1]];
            let low = a.station.max(left.station);
            let high = b.station.min(right.station);
            if low >= high {
                continue;
            }
            let p = Point {
                station: low,
                elevation: elevation(a, b, low),
            };
            let q = Point {
                station: high,
                elevation: elevation(a, b, high),
            };
            let roof = left.elevation;
            if p.elevation <= roof {
                points.push(p);
            }
            if contains_height(p, q, roof) {
                points.push(crossing(p, q, roof));
            }
            if q.elevation <= roof {
                points.push(q);
            }
        }
    }
    points.dedup();
    if points.len() < 2
        || points
            .windows(2)
            .any(|pair| pair[0].station >= pair[1].station)
    {
        return Err(invalid("expected one 3Reach bridge opening per face").into());
    }
    Ok(points)
}

struct Pier {
    left: f32,
    right: f32,
    top: f32,
    bottom: f32,
}

fn pier_faces(body: &str) -> R<[Vec<Pier>; 2]> {
    let mut lines = body.lines();
    let mut faces = [Vec::new(), Vec::new()];
    while let Some(line) = lines.next() {
        let Some(record) = line.strip_prefix("Pier Skew, UpSta & Num, DnSta & Num=") else {
            continue;
        };
        let fields = fields(record);
        let &["", up, "2", down, "2", "0", "0", "0", "", ""] = fields.as_slice() else {
            return Err(invalid("expected unskewed rectangular 3Reach piers").into());
        };
        for (face, center) in faces.iter_mut().zip([up, down]) {
            let center: f32 = center.parse()?;
            let dimensions = fixed_fields(lines.by_ref(), 2)?;
            if dimensions[0] != dimensions[1] {
                return Err(invalid("expected fixed 3Reach pier width").into());
            }
            let heights = fixed_fields(lines.by_ref(), 2)?;
            let half_width = dimensions[0].parse::<f32>()? / 2.0;
            face.push(Pier {
                left: center - half_width,
                right: center + half_width,
                bottom: heights[0].parse()?,
                top: heights[1].parse()?,
            });
        }
    }
    Ok(faces)
}

fn height_at(points: &[Point], station: f32) -> R<f32> {
    if let Some(point) = points.iter().find(|point| point.station == station) {
        return Ok(point.elevation);
    }
    points
        .windows(2)
        .find(|pair| pair[0].station < station && station < pair[1].station)
        .map(|pair| elevation(pair[0], pair[1], station))
        .ok_or_else(|| invalid("pier station lies outside 3Reach profile").into())
}

fn include_piers(
    ground: &[Point],
    opening: &[Point],
    deck: &[Point],
    piers: &[Pier],
) -> R<Vec<Point>> {
    let mut points = opening.to_vec();
    for pier in piers {
        let roof = deck
            .windows(2)
            .find(|pair| pair[0].station < pier.left && pair[1].station > pier.right)
            .map(|pair| pair[0].elevation)
            .ok_or_else(|| invalid("expected 3Reach pier wholly inside one deck segment"))?;
        let left = height_at(ground, pier.left)?;
        let right = height_at(ground, pier.right)?;
        let top = roof.min(pier.top);
        if pier.bottom > left.min(right) || top < left.max(right) {
            return Err(invalid("expected 3Reach pier between ground and bridge roof").into());
        }
        points.retain(|point| !(pier.left..=pier.right).contains(&point.station));
        // A stable sort preserves the upward and downward traversal of each pier.
        points.extend([
            Point {
                station: pier.left,
                elevation: left,
            },
            Point {
                station: pier.left,
                elevation: top,
            },
            Point {
                station: pier.right,
                elevation: top,
            },
            Point {
                station: pier.right,
                elevation: right,
            },
        ]);
    }
    points.sort_by(|a, b| a.station.total_cmp(&b.station));
    Ok(points)
}

fn opening_lid(opening: &[Point], underside: &[Point]) -> R<Vec<Point>> {
    let first = opening[0];
    let last = opening[opening.len() - 1];
    let roof = underside
        .windows(2)
        .find(|pair| pair[0].station <= first.station && pair[1].station >= last.station)
        .filter(|pair| pair[0].elevation == pair[1].elevation)
        .ok_or_else(|| invalid("expected flat lid over a stock 3Reach bridge opening"))?[0]
        .elevation;
    let mut lid = vec![
        first,
        Point {
            station: first.station,
            elevation: roof,
        },
        Point {
            station: last.station,
            elevation: roof,
        },
        last,
    ];
    lid.dedup();
    Ok(lid)
}

pub(crate) struct BridgeProfiles {
    pub(crate) opening: Vec<u8>,
    pub(crate) with_piers: Vec<u8>,
    pub(crate) lid: Vec<u8>,
}

fn bridge_profile(ground: &[Point], underside: &[Point], piers: &[Pier]) -> R<BridgeProfiles> {
    let plain = opening(ground, underside)?;
    let with_piers = include_piers(ground, &plain, underside, piers)?;
    let encode = |points: &[Point]| -> R<Vec<u8>> {
        let mut out = String::new();
        profile(&mut out, points)?;
        Ok(out.replace('\n', "\r\n").into_bytes())
    };
    Ok(BridgeProfiles {
        opening: encode(&plain)?,
        with_piers: encode(&with_piers)?,
        lid: encode(&opening_lid(&plain, underside)?)?,
    })
}

pub(crate) fn bridge_profiles(sources: &ProjectSources) -> R<Vec<(String, [BridgeProfiles; 2])>> {
    let geometry = fs::read_to_string(&sources.geometry)?;
    structural_faces(&geometry)?
        .into_iter()
        .filter(|(structure, _, _)| structure.kind == "3")
        .map(|(structure, terrain, faces)| {
            let piers = pier_faces(structure.section.body)?;
            let emit = |index: usize| {
                bridge_profile(&terrain[index], &faces[index].underside, &piers[index])
            };
            Ok((structure.location[2].to_owned(), [emit(0)?, emit(1)?]))
        })
        .collect()
}

fn append_records(out: &mut String, records: &[u8]) -> R<()> {
    out.push_str(&std::str::from_utf8(records)?.replace("\r\n", "\n"));
    Ok(())
}

fn paired_section(out: &mut String, points: &[u8], tail: &[u8]) -> R<()> {
    out.push_str("       1       F\n");
    append_records(out, points)?;
    append_records(out, tail)
}

struct CrossingSettings<'a> {
    distance: &'a str,
    width: &'a str,
    coefficient: &'a str,
    submergence: &'a str,
    design_head: &'a str,
    tailwater_max: &'a str,
}

impl<'a> CrossingSettings<'a> {
    fn read(body: &'a str, standalone: bool, diamond: bool) -> R<Self> {
        let row = body
            .lines()
            .skip_while(|line| !line.starts_with("Deck Dist Width WeirC"))
            .nth(1)
            .ok_or_else(|| invalid("missing 3Reach crossing deck settings"))?;
        let fields = fields(row);
        let &[
            distance,
            width,
            coefficient,
            "0",
            _,
            _,
            "",
            "",
            submergence,
            "0",
            upstream_wall,
            downstream_wall,
            _,
            design_head,
        ] = fields.as_slice()
        else {
            return Err(invalid("unsupported 3Reach crossing deck settings").into());
        };
        if !matches!((upstream_wall, downstream_wall), ("0", "0"))
            && !(standalone && (upstream_wall, downstream_wall) == ("2", "2"))
            && !(diamond && (upstream_wall, downstream_wall) == ("1", "1"))
        {
            return Err(invalid("unsupported 3Reach crossing deck walls").into());
        }
        if !design_head.is_empty() && !design_head.parse::<f32>().is_ok_and(f32::is_finite) {
            return Err(invalid("invalid 3Reach design head").into());
        }
        let tailwater_max = body
            .lines()
            .find_map(|line| line.strip_prefix("BC HTab TWMax="))
            .unwrap_or("")
            .trim();
        Ok(Self {
            distance,
            width,
            coefficient,
            submergence,
            design_head,
            tailwater_max,
        })
    }

    fn table(&self, out: &mut String, body: &str, max_flow: &str) -> R<()> {
        if value(body, "BC Use User HTab Curves")? != "0"
            || value(body, "BC User HTab FreeFlow(D)")? != "0"
        {
            return Err(invalid("expected automatic 3Reach crossing ratings").into());
        }
        // Default HEC-RAS automatic free-flow points, submerged curves, and
        // points per submerged curve for these crossings.
        columns(
            out,
            &[
                "50",
                "50",
                "20",
                value(body, "BC HTab HWMax")?,
                self.tailwater_max,
                "0",
                max_flow,
            ],
        )?;
        columns(
            out,
            &[
                "T",
                flag(!self.tailwater_max.is_empty()),
                "F",
                flag(!max_flow.is_empty()),
            ],
        )
    }

    fn weir(&self, out: &mut String) -> R<()> {
        columns(
            out,
            &[
                "F",
                self.coefficient,
                numeric(self.submergence),
                "F",
                "",
                self.design_head,
                "F",
                "F",
                "T",
                "F",
            ],
        )
    }
}

fn flag(enabled: bool) -> &'static str {
    if enabled { "T" } else { "F" }
}

fn bridge_control(
    out: &mut String,
    settings: &CrossingSettings<'_>,
    structure: &ReachSection<'_>,
    plan: &str,
    standalone: bool,
    diamond: bool,
) -> R<()> {
    let body = structure.section.body;
    let coefficients = fields(value(body, "BR Coef")?);
    let &[
        standard,
        use_momentum,
        use_yarnell,
        yarnell,
        "0",
        "",
        pressure_coefficient,
        pressure,
        "0",
        momentum,
        method @ ("0" | "1"),
        "",
    ] = coefficients.as_slice()
    else {
        return Err(invalid("unsupported 3Reach bridge method coefficients").into());
    };
    let use_methods = (use_momentum, use_yarnell);
    let standard_methods =
        matches!(use_methods, ("1", "1") | ("0", "0")) && pressure_coefficient.is_empty();
    let standalone_methods =
        standalone && use_methods == ("-1", "-1") && !pressure_coefficient.is_empty();
    let legacy_standalone = standalone
        && standard == "-1"
        && use_methods == ("0", "0")
        && (diamond || !pressure_coefficient.is_empty());
    if !(standard == "1" && (standard_methods || standalone_methods) || legacy_standalone) {
        return Err(invalid("unsupported 3Reach bridge methods").into());
    }
    let decks = decks(body)?;
    let highest_cord = decks
        .iter()
        .flat_map(|face| &face.underside)
        .map(|p| p.elevation)
        .max_by(f32::total_cmp)
        .ok_or_else(|| invalid("missing 3Reach low cord elevations"))?;
    columns(
        out,
        &[
            "T",
            method,
            &legacy_number(highest_cord),
            numeric(pressure),
            numeric(pressure_coefficient),
            flag(!standalone || diamond),
            numeric(value(plan, "Std Step Tol")?),
            numeric(value(plan, "Flow Tol Ratio")?),
            value(plan, "Num of Std Step Trials")?,
        ],
    )?;
    columns(
        out,
        &[
            "T",
            flag(use_momentum != "0"),
            "F",
            "F",
            flag(use_yarnell != "0"),
            if standalone_methods || diamond {
                "1"
            } else {
                "0"
            },
            "F",
        ],
    )?;
    columns(
        out,
        &[
            settings.distance,
            settings.width,
            settings.distance,
            "T",
            flag(!legacy_standalone),
            flag(standalone),
        ],
    )?;
    columns(out, &[yarnell, momentum, "F", "F"])
}

fn bridge_face_control(
    out: &mut String,
    profile: &BridgeProfiles,
    tail: &[u8],
    piers: &[Pier],
) -> R<()> {
    paired_section(out, &profile.opening, tail)?;
    columns(out, &["0"])?;
    append_records(out, &profile.with_piers)?;
    columns(out, &[&piers.len().to_string()])?;
    let stations = piers
        .iter()
        .flat_map(|pier| [legacy_number(pier.left), legacy_number(pier.right)])
        .collect::<Vec<_>>();
    for row in stations.chunks(10) {
        columns(out, &row.iter().map(String::as_str).collect::<Vec<_>>())?;
    }
    append_records(out, &profile.lid)
}

fn raw_piers(out: &mut String, piers: &[Vec<Pier>; 2]) -> R<()> {
    if piers[0].len() != piers[1].len() {
        return Err(invalid("mismatched 3Reach bridge pier faces").into());
    }
    columns(out, &[&piers[0].len().to_string()])?;
    for (up, down) in piers[0].iter().zip(&piers[1]) {
        for pier in [up, down] {
            let center = legacy_number((pier.left + pier.right) / 2.0);
            let width = legacy_number(pier.right - pier.left);
            columns(out, &["2", &center])?;
            columns(
                out,
                &[
                    &width,
                    &legacy_number(pier.bottom),
                    &width,
                    &legacy_number(pier.top),
                ],
            )?;
        }
    }
    Ok(())
}

fn culvert_control(
    out: &mut String,
    settings: &CrossingSettings<'_>,
    body: &str,
    adjacent: [&ReachSection<'_>; 2],
    groups: &[u8],
    explicit_culvert_alignment: bool,
) -> R<()> {
    let count = body
        .lines()
        .filter(|line| line.starts_with("Culvert=") || line.starts_with("Multiple Barrel Culv="))
        .count();
    let min_elevation = |section: &ReachSection<'_>| -> R<String> {
        let ground = terrain_with_bank_walls(section.section.body, explicit_culvert_alignment)?;
        let min = ground
            .iter()
            .map(|p| p.elevation)
            .min_by(f32::total_cmp)
            .ok_or_else(|| invalid("missing 3Reach culvert ground"))?;
        Ok(legacy_number(min))
    };
    let derived;
    let alignment = if explicit_culvert_alignment {
        let raw = fields(value(body, "Multiple Barrel Culv")?);
        let &[_, _, _, length, _, _, _, _, _, _, _, _, _, _, upstream] = raw.as_slice() else {
            return Err(invalid("invalid explicit culvert dimensions").into());
        };
        if count != 1 {
            return Err(invalid("expected a single culvert alignment").into());
        }
        let length: f32 = length.parse()?;
        let upstream: f32 = upstream.parse()?;
        let bounding_length: f32 = adjacent[0].section.lengths[1].parse()?;
        let downstream = bounding_length - length - upstream;
        if [length, upstream, downstream]
            .iter()
            .any(|x| !x.is_finite())
            || length <= 0.0
            || upstream < 0.0
            || downstream < 0.0
        {
            return Err(invalid("invalid culvert length between approach sections").into());
        }
        derived = [upstream, length, downstream].map(legacy_number);
        derived.each_ref().map(String::as_str)
    } else {
        [settings.distance, settings.width, settings.distance]
    };
    columns(
        out,
        &[
            &count.to_string(),
            alignment[0],
            alignment[1],
            alignment[2],
            "F",
            "F",
            "F",
            &min_elevation(adjacent[0])?,
            &min_elevation(adjacent[1])?,
        ],
    )?;
    append_records(out, groups)
}

/// Emit complete bridge and culvert node records in source order, including the
/// repeated cross-section tails supplied by the enclosing execution writer.
pub(crate) fn crossing_nodes(
    sources: &ProjectSources,
    mut section_tail: impl FnMut([&str; 3]) -> R<Vec<u8>>,
) -> R<Vec<(String, Vec<u8>)>> {
    let geometry = fs::read_to_string(&sources.geometry)?;
    let plan = fs::read_to_string(&sources.plan)?;
    let sections = read_sections(&geometry)?;
    let approach_profiles = approach_profiles(sources)?;
    let bridge_profiles = bridge_profiles(sources)?;
    let culvert_groups = culvert_groups(sources)?;
    let mut records = Vec::new();
    for window in sections.windows(3) {
        let [up, structure, down] = window else {
            unreachable!()
        };
        let kind = match structure.kind {
            "2" => 2,
            "3" => 3,
            _ => continue,
        };
        let station = structure.location[2];
        let (_, approaches) = approach_profiles
            .iter()
            .find(|(key, _)| key == station)
            .ok_or_else(|| invalid("missing compiled 3Reach approach profile"))?;
        let upstream_tail = section_tail(up.location)?;
        let downstream_tail = section_tail(down.location)?;
        let settings = CrossingSettings::read(structure.section.body, false, false)?;
        let mut out = String::new();
        node_header(
            &mut out,
            kind,
            structure.location[1],
            &structure.section,
            None,
        )?;
        settings.table(&mut out, structure.section.body, "")?;
        paired_section(&mut out, &approaches[0], &upstream_tail)?;
        paired_section(&mut out, &approaches[1], &downstream_tail)?;
        settings.weir(&mut out)?;
        if kind == 3 {
            let (_, faces) = bridge_profiles
                .iter()
                .find(|(key, _)| key == station)
                .ok_or_else(|| invalid("missing compiled 3Reach bridge profiles"))?;
            let piers = pier_faces(structure.section.body)?;
            bridge_control(&mut out, &settings, structure, &plan, false, false)?;
            bridge_face_control(&mut out, &faces[0], &upstream_tail, &piers[0])?;
            bridge_face_control(&mut out, &faces[1], &downstream_tail, &piers[1])?;
            raw_piers(&mut out, &piers)?;
        } else {
            culvert_control(
                &mut out,
                &settings,
                structure.section.body,
                [up, down],
                &culvert_groups,
                false,
            )?;
        }
        columns(&mut out, &["F"])?;
        records.push((station.to_owned(), out.replace('\n', "\r\n").into_bytes()));
    }
    Ok(records)
}

pub(crate) fn single_crossing(
    sources: &ProjectSources,
    allow_bank_walls: bool,
    section_tail: impl FnMut(Location<'_>) -> R<Vec<u8>>,
) -> R<String> {
    let geometry = fs::read_to_string(&sources.geometry)?;
    let plan = fs::read_to_string(&sources.plan)?;
    let sections = read_sections(&geometry)?;
    let mut crossings = sections
        .windows(3)
        .filter(|window| matches!(window[1].kind, "2" | "3"));
    let Some([up, structure, down]) = crossings.next() else {
        return Err(invalid("missing single Beaver Creek crossing").into());
    };
    if crossings.next().is_some() || up.kind != "1" || down.kind != "1" {
        return Err(invalid("expected one crossing between two cross sections").into());
    }
    render_crossing(
        [up, structure, down],
        &plan,
        allow_bank_walls,
        false,
        section_tail,
    )
}

pub(crate) fn crossing_for(
    geometry: &str,
    plan: &str,
    location: Location<'_>,
    section_tail: impl FnMut(Location<'_>) -> R<Vec<u8>>,
) -> R<String> {
    let sections = read_sections(geometry)?;
    let window = sections
        .windows(3)
        .find(|window| window[1].location == location);
    let Some([up, structure, down]) = window else {
        return Err(invalid("missing Diamond crossing").into());
    };
    if !matches!(structure.kind, "2" | "3")
        || up.kind != "1"
        || down.kind != "1"
        || up.location[..2] != location[..2]
        || down.location[..2] != location[..2]
    {
        return Err(invalid("expected Diamond crossing between two cross sections").into());
    }
    render_crossing([up, structure, down], plan, false, true, section_tail)
}

fn render_crossing(
    [up, structure, down]: [&ReachSection<'_>; 3],
    plan: &str,
    allow_bank_walls: bool,
    diamond: bool,
    mut section_tail: impl FnMut(Location<'_>) -> R<Vec<u8>>,
) -> R<String> {
    let body = structure.section.body;
    let bridge = structure.kind == "3";
    let mut settings = CrossingSettings::read(body, true, diamond)?;
    let faces = decks_for(body, !bridge)?;
    let ground = [
        terrain_with_bank_walls(up.section.body, allow_bank_walls)?,
        terrain_with_bank_walls(down.section.body, allow_bank_walls)?,
    ];
    let tails = [section_tail(up.location)?, section_tail(down.location)?];
    let mut out = String::new();
    node_header(
        &mut out,
        if bridge { 3 } else { 2 },
        structure.location[1],
        &structure.section,
        None,
    )?;
    settings.table(&mut out, body, value(body, "BC HTab MaxFlow").unwrap_or(""))?;
    for side in 0..2 {
        out.push_str("       1       F\n");
        profile(&mut out, &approach(&ground[side], &faces[side])?)?;
        append_records(&mut out, &tails[side])?;
    }
    settings.weir(&mut out)?;
    if bridge {
        if diamond {
            let span: f32 = up.section.lengths[1].parse()?;
            let offset: f32 = settings.distance.parse()?;
            let width: f32 = settings.width.parse()?;
            if span != width + offset * 2.0 {
                return Err(invalid("Diamond bridge does not fit the approach sections").into());
            }
        }
        bridge_control(&mut out, &settings, structure, plan, true, diamond)?;
        let piers = pier_faces(body)?;
        for side in 0..2 {
            let face = bridge_profile(&ground[side], &faces[side].underside, &piers[side])?;
            bridge_face_control(&mut out, &face, &tails[side], &piers[side])?;
        }
        raw_piers(&mut out, &piers)?;
    } else {
        if diamond {
            let culvert = fields(value(body, "Culvert")?);
            let &[_, _, _, length, _, _, _, _, _, _, _, _, _, _, _, upstream] = culvert.as_slice()
            else {
                return Err(invalid("invalid Diamond culvert alignment").into());
            };
            let span: f32 = up.section.lengths[1].parse()?;
            if span != length.parse::<f32>()? + 2.0 * upstream.parse::<f32>()? {
                return Err(invalid("Diamond culvert does not fit the approach sections").into());
            }
            settings.distance = upstream;
            settings.width = length;
        }
        let groups = culvert_group_records(body, 1, true)?;
        culvert_control(
            &mut out,
            &settings,
            body,
            [up, down],
            &groups,
            allow_bank_walls,
        )?;
    }
    columns(&mut out, &["F"])?;
    Ok(out)
}
