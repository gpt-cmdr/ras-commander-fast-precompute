//! Release-specific boundary and execution records for the pinned 6.6 plans.
//! The 6.6 mesh does not persist the default weir bindings. A connection
//! between two areas follows each area's perimeter, including any bends
//! inside the first and last face.
use crate::{
    R,
    bald_eagle_g01::{self, Release},
    bald_eagle_g01_x::{self, Layout, WeirPoint},
    bald_eagle_sidecar, geometry_source, invalid, junction_hdf,
    sidecar::Sidecars,
    source::ProjectSources,
    source_payload,
};
use hdf5_reader::Hdf5File;
use serde_json::Value;
use std::{collections::BTreeMap, fs, path::Path};

const VERSION: &str = "HEC-RAS 6.6 September 2024";
type Point = [f64; 2];

fn points(raw: &[u8]) -> R<Vec<Point>> {
    let (rows, rest) = raw.as_chunks::<16>();
    if !rest.is_empty() {
        return Err(invalid("unaligned legacy coordinate table").into());
    }
    rows.iter()
        .map(|b| {
            let p = [
                f64::from_le_bytes(b[..8].try_into()?),
                f64::from_le_bytes(b[8..].try_into()?),
            ];
            if p.iter().all(|x| x.is_finite()) {
                Ok(p)
            } else {
                Err(invalid("nonfinite legacy coordinate").into())
            }
        })
        .collect()
}

fn pairs(raw: &[u8]) -> R<Vec<[i32; 2]>> {
    let (rows, rest) = raw.as_chunks::<8>();
    if !rest.is_empty() {
        return Err(invalid("unaligned legacy index table").into());
    }
    rows.iter()
        .map(|b| {
            Ok([
                i32::from_le_bytes(b[..4].try_into()?),
                i32::from_le_bytes(b[4..].try_into()?),
            ])
        })
        .collect()
}

// Distance to a polyline, station of the projection, and total length.
// Use strict comparison so a tie at a shared vertex keeps the first segment.
fn project(line: &[Point], p: Point) -> (f64, f64, f64) {
    let (mut best, mut station, mut length) = (f64::INFINITY, 0., 0.);
    for w in line.windows(2) {
        let ([x, y], [u, v]) = (w[0], w[1]);
        let (dx, dy) = (u - x, v - y);
        let norm = dx * dx + dy * dy;
        if norm == 0. {
            continue;
        }
        let t = (((p[0] - x) * dx + (p[1] - y) * dy) / norm).clamp(0., 1.);
        let d = (x + t * dx - p[0]).powi(2) + (y + t * dy - p[1]).powi(2);
        if d < best {
            best = d;
            station = length + t * norm.sqrt();
        }
        length += norm.sqrt();
    }
    (best, station, length)
}

struct Edge {
    ends: [i32; 2],
    line: Vec<Point>,
}

fn perimeter(file: &Hdf5File, schema: &Value, dir: &Path, area: &str) -> R<Vec<Edge>> {
    let real = i32::try_from(geometry_source::cell_count(file, area)?)?;
    let raw = |n: &str| source_payload(schema, dir, &format!("/Geometry/2D Flow Areas/{area}/{n}"));
    let xy = points(&raw("FacePoints Coordinate")?)?;
    let ends = pairs(&raw("Faces FacePoint Indexes")?)?;
    let cells = pairs(&raw("Faces Cell Indexes")?)?;
    let info = pairs(&raw("Faces Perimeter Info")?)?;
    let bends = points(&raw("Faces Perimeter Values")?)?;
    if ends.len() != cells.len() || ends.len() != info.len() {
        return Err(invalid("legacy mesh face counts differ").into());
    }
    let mut edges = Vec::new();
    for (id, ends) in ends.into_iter().enumerate() {
        if cells[id].iter().all(|&i| (0..real).contains(&i)) {
            continue;
        }
        let [a, b] = ends;
        let [offset, count] = info[id];
        let mut line = vec![
            *xy.get(usize::try_from(a)?)
                .ok_or_else(|| invalid("invalid perimeter start"))?,
        ];
        if count != 0 {
            let offset = usize::try_from(offset)?;
            line.extend_from_slice(
                bends
                    .get(offset..offset + usize::try_from(count)?)
                    .ok_or_else(|| invalid("invalid perimeter bend range"))?,
            );
        }
        line.push(
            *xy.get(usize::try_from(b)?)
                .ok_or_else(|| invalid("invalid perimeter end"))?,
        );
        edges.push(Edge { ends, line });
    }
    Ok(edges)
}

// Orient one perimeter ring deterministically. An interior projection
// includes the entire terminal face. An exact vertex stops at that vertex.
fn binding(edges: &[Edge], crest: &[Point]) -> R<Vec<WeirPoint>> {
    if edges.len() < 3 || crest.len() < 2 {
        return Err(invalid("legacy connection requires a perimeter and a centerline").into());
    }
    let mut by_point = BTreeMap::<i32, Vec<usize>>::new();
    for (i, e) in edges.iter().enumerate() {
        for id in e.ends {
            by_point.entry(id).or_default().push(i);
        }
    }
    if by_point.values().any(|v| v.len() != 2) {
        return Err(invalid("branched legacy mesh perimeter").into());
    }
    let mut ring = Vec::with_capacity(edges.len());
    let (mut face, mut start) = (0, edges[0].ends[0]);
    loop {
        let e = &edges[face];
        let mut segment = e.line.clone();
        if e.ends[1] == start {
            segment.reverse();
        }
        ring.push((start, segment));
        start = e.ends[usize::from(e.ends[0] == start)];
        if start == ring[0].0 {
            break;
        }
        let links = &by_point[&start];
        face = links[usize::from(links[0] == face)];
        if ring.len() >= edges.len() {
            return Err(invalid("invalid legacy perimeter walk").into());
        }
    }
    let n = ring.len();
    if n != edges.len() {
        return Err(invalid("multiple legacy perimeter rings").into());
    }
    let nearest = |p: Point| -> R<(usize, usize)> {
        let (i, (d, s, len)) = ring
            .iter()
            .enumerate()
            .map(|(i, (_, line))| (i, project(line, p)))
            .min_by(|(_, a), (_, b)| a.0.total_cmp(&b.0))
            .ok_or_else(|| invalid("empty legacy perimeter"))?;
        if !d.is_finite() || len == 0. {
            return Err(invalid("degenerate legacy perimeter").into());
        }
        Ok((
            (i + usize::from(s == len)) % n,
            (i + usize::from(s > 0.)) % n,
        ))
    };
    let last = crest[crest.len() - 1];
    let (a, b) = nearest(crest[0])?;
    let (c, d) = nearest(last)?;
    let forward = (d + n - a) % n;
    let reverse = (b + n - c) % n;
    if forward == reverse || forward.min(reverse) == 0 {
        return Err(invalid("ambiguous legacy perimeter route").into());
    }
    let (first, len, step) = if forward < reverse {
        (a, forward, 1)
    } else {
        (b, reverse, n - 1)
    };
    let total = project(crest, last).2;
    let mut result = Vec::new();
    for k in 0..=len {
        let index = (first + k * step) % n;
        let (id, line) = &ring[index];
        let station = if k == 0 || k == len {
            let to_next = (k == 0) == (step == 1);
            let edge = &ring[if to_next { index } else { (index + n - 1) % n }].1;
            let (_, along, length) = project(edge, if k == 0 { crest[0] } else { last });
            let end_gap = if to_next { along } else { length - along };
            if k == 0 { -end_gap } else { total + end_gap }
        } else {
            project(crest, line[0]).1
        };
        // The legacy station is first stored as a Single, then rounded
        // to hundredths with midpoint ties to even.
        let station = ((f64::from(station as f32) * 100.).round_ties_even() / 100.) as f32;
        if !station.is_finite()
            || result
                .last()
                .is_some_and(|p: &WeirPoint| p.station >= station)
        {
            return Err(invalid("non-increasing legacy weir station").into());
        }
        result.push(WeirPoint { id: *id, station });
    }
    Ok(result)
}

/// A 6.6 boundary carries the full solver-side DSS path and a zero count
/// in the gate summary. The actual inline ordinates are kept verbatim.
fn boundary(bytes: Vec<u8>, project_filename: &str) -> R<Vec<u8>> {
    let project = project_filename
        .strip_suffix(".prj")
        .ok_or_else(|| invalid("legacy project path must end with .prj"))?;
    if project.is_empty() || !project.is_ascii() || project.contains(['\0', '\r', '\n']) {
        return Err(invalid("invalid 6.6 project path").into());
    }
    let text = String::from_utf8(bytes)?;
    let mut rows = text.lines().map(str::to_owned).collect::<Vec<_>>();
    let path = rows
        .iter()
        .position(|s| s == "Computational Time Window")
        .and_then(|i| i.checked_sub(1))
        .ok_or_else(|| invalid("missing legacy project DSS record"))?;
    if !rows[path].ends_with(".dss") {
        return Err(invalid("invalid legacy project DSS record").into());
    }
    rows[0] = VERSION.into();
    rows[path] = format!("{project}.dss");
    let gates = rows
        .iter()
        .position(|s| s == "Number of Gate Groups and Internal Boundaries with Gates")
        .and_then(|i| rows.get_mut(i + 1))
        .ok_or_else(|| invalid("missing legacy gate summary"))?;
    if gates.len() != 32 || !gates.is_ascii() {
        return Err(invalid("invalid gate summary width").into());
    }
    gates.replace_range(8..16, "       0");
    Ok((rows.join("\r\n") + "\r\n").into_bytes())
}

/// The legacy layout shares the 7.0.1 placeholder-reach scaffold. The
/// trailing eight-byte gate momentum flag appeared after 6.6.
fn execution(bytes: Vec<u8>, gated: bool) -> R<Vec<u8>> {
    let text = String::from_utf8(bytes)?;
    let mut rows = text.lines().map(str::to_owned).collect::<Vec<_>>();
    if gated {
        let gate = rows
            .iter()
            .position(|s| s == "Section - Gate Data")
            .and_then(|i| rows.get_mut(i + 1))
            .ok_or_else(|| invalid("missing legacy gate data"))?;
        if !gate.is_ascii() || gate.len() != 80 || !gate.ends_with("       F") {
            return Err(invalid("unsupported 6.6 gate flags").into());
        }
        gate.truncate(72);
    }
    *rows
        .first_mut()
        .ok_or_else(|| invalid("empty legacy execution sidecar"))? = VERSION.into();
    // The 6.6 pre-solve execution deck uses LF, the boundary file CRLF.
    Ok((rows.join("\n") + "\n").into_bytes())
}

// A weir within one mesh follows the face chain nearest the centerline.
// Use full polylines, including bends, for segment lengths. Intermediate
// fractions and endpoint offsets are stored as binary32 before interpolation.
struct Interior {
    xy: Vec<Point>,
    ends: Vec<[i32; 2]>,
    arcs: Vec<[i32; 2]>,
    bends: Vec<Point>,
    ranges: Vec<[i32; 2]>,
    incident: Vec<[i32; 2]>,
}

impl Interior {
    fn read(schema: &Value, dir: &Path, area: &str) -> R<Self> {
        let raw =
            |n: &str| source_payload(schema, dir, &format!("/Geometry/2D Flow Areas/{area}/{n}"));
        let xy = points(&raw("FacePoints Coordinate")?)?;
        let ends = pairs(&raw("Faces FacePoint Indexes")?)?;
        let arcs = pairs(&raw("Faces Perimeter Info")?)?;
        let bends = points(&raw("Faces Perimeter Values")?)?;
        let ranges = pairs(&raw("FacePoints Face and Orientation Info")?)?;
        let incident = pairs(&raw("FacePoints Face and Orientation Values")?)?;
        if xy.is_empty() || xy.len() != ranges.len() || arcs.len() != ends.len() {
            return Err(invalid("invalid legacy face chain").into());
        }
        Ok(Self {
            xy,
            ends,
            arcs,
            bends,
            ranges,
            incident,
        })
    }

    fn walk(&self, crest: &[Point], profile: &[[u8; 8]]) -> R<Vec<WeirPoint>> {
        if crest.len() < 2 || profile.len() < 2 {
            return Err(invalid("insufficient legacy weir vertices").into());
        }
        let Self {
            xy,
            ends,
            arcs,
            bends,
            ranges,
            incident,
        } = self;
        let nearest = |p: Point| -> R<usize> {
            xy.iter()
                .enumerate()
                .map(|(i, q)| (i, (p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2)))
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|v| v.0)
                .ok_or_else(|| invalid("missing nearest point").into())
        };
        let mut current = nearest(crest[0])?;
        let end = nearest(crest[crest.len() - 1])?;
        let mut chain = vec![(current, 0.)];
        let mut distance = 0.;
        let mut position = project(crest, xy[current]).1;
        while current != end {
            let [offset, count] = ranges[current];
            let offset = usize::try_from(offset)?;
            let neighbors = incident
                .get(offset..offset + usize::try_from(count)?)
                .ok_or_else(|| invalid("bad incident face range"))?;
            let mut best = None;
            for &[i, _] in neighbors {
                let i = usize::try_from(i)?;
                let [a, b] = *ends.get(i).ok_or_else(|| invalid("unknown legacy face"))?;
                let next = usize::try_from(if usize::try_from(a)? == current { b } else { a })?;
                let (d, s, _) = project(
                    crest,
                    *xy.get(next)
                        .ok_or_else(|| invalid("unknown legacy endpoint"))?,
                );
                if s > position && best.is_none_or(|(err, _, _, _)| d < err) {
                    best = Some((d, s, next, i))
                }
            }
            let (_, s, next, face) =
                best.ok_or_else(|| invalid("incomplete same-area legacy face walk"))?;
            let [offset, count] = arcs[face];
            let mut path = vec![xy[current]];
            if count != 0 {
                let offset = usize::try_from(offset)?;
                let inner = bends
                    .get(offset..offset + usize::try_from(count)?)
                    .ok_or_else(|| invalid("invalid legacy face bends"))?;
                if usize::try_from(ends[face][0])? == current {
                    path.extend_from_slice(inner)
                } else {
                    path.extend(inner.iter().rev())
                }
            }
            path.push(xy[next]);
            position = s;
            distance += project(&path, xy[current]).2;
            chain.push((next, distance));
            current = next;
        }
        if chain.len() < 2 || !distance.is_finite() || distance <= 0. {
            return Err(invalid("degenerate legacy face walk").into());
        }
        let offset = |i: usize, j: usize, p: Point| {
            let (a, b) = (xy[chain[i].0], xy[chain[j].0]);
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / dx.hypot(dy)) as f32
        };
        let first = profile
            .first()
            .ok_or_else(|| invalid("missing legacy crest profile"))?;
        let last = profile
            .last()
            .ok_or_else(|| invalid("missing legacy crest profile"))?;
        let start = f32::from_le_bytes(first[..4].try_into()?) - offset(0, 1, crest[0]);
        let n = chain.len();
        let stop = f32::from_le_bytes(last[..4].try_into()?)
            + offset(n - 1, n - 2, crest[crest.len() - 1]);
        let span = stop - start;
        if !span.is_finite() || span <= 0. {
            return Err(invalid("invalid legacy crest span").into());
        }
        chain
            .into_iter()
            .map(|(id, along)| {
                Ok(WeirPoint {
                    id: i32::try_from(id)?,
                    station: span.mul_add((along / distance) as f32, start),
                })
            })
            .collect()
    }
}

pub(crate) fn regional_bindings(
    schema: &Value,
    dir: &Path,
    area: &str,
    sizes: &[usize],
) -> R<Vec<[Vec<WeirPoint>; 2]>> {
    let mesh = Interior::read(schema, dir, area)?;
    let coords = points(&source_payload(
        schema,
        dir,
        "/Geometry/Structures/Centerline Points",
    )?)?;
    let info = pairs(&source_payload(
        schema,
        dir,
        "/Geometry/Structures/Centerline Info",
    )?)?;
    let (rows, extra) = info.as_chunks::<2>();
    let data = source_payload(schema, dir, "/Geometry/Structures/Profile Data")?;
    let (mut profiles, partial) = data.as_chunks::<8>();
    if !extra.is_empty()
        || rows.len() != sizes.len()
        || !partial.is_empty()
        || profiles.len() != sizes.iter().sum::<usize>()
    {
        return Err(invalid("inconsistent 6.6 structure inventory").into());
    }
    let mut paths = Vec::with_capacity(sizes.len());
    for (&[[offset, count], [_, parts]], &size) in rows.iter().zip(sizes) {
        if parts != 1 {
            return Err(invalid("unsupported multipart 6.6 weir").into());
        }
        let offset = usize::try_from(offset)?;
        let crest = coords
            .get(offset..offset + usize::try_from(count)?)
            .ok_or_else(|| invalid("invalid 6.6 centerline range"))?;
        let (profile, remaining) = profiles.split_at(size);
        let path = mesh.walk(crest, profile)?;
        paths.push([path.clone(), path]);
        profiles = remaining;
    }
    Ok(paths)
}

fn station(value: f32) -> R<String> {
    if (-0.1..0.).contains(&value) && value != 0. {
        let raw = format!("{:.10}", -value);
        let digits = raw.trim_start_matches('0');
        return Ok(format!("-{}", &digits[..7]));
    }
    bald_eagle_g01_x::station_text(value)
}

fn g09_execution(plan: &str, geometry: &str, schema: &Value, dir: &Path) -> R<Vec<u8>> {
    use crate::bald_eagle_g01_x::{columns, write_connectivity_as};
    use crate::bald_eagle_sidecar::{extend_lines, line};
    let center = points(&source_payload(
        schema,
        dir,
        "/Geometry/Structures/Centerline Points",
    )?)?;
    let profile = source_payload(schema, dir, "/Geometry/Structures/Profile Data")?;
    let path =
        Interior::read(schema, dir, "BaldEagleCr")?.walk(&center, profile.as_chunks::<8>().0)?;
    let first = path[0].station;
    let last = path[path.len() - 1].station;
    let cells = bald_eagle_g01_x::adjacent_cells(schema, dir)?;
    let block = geometry
        .split_once("\nConnection=")
        .ok_or_else(|| invalid("missing legacy connection"))?
        .1;
    let (record, openings) =
        bald_eagle_g01_x::gate_row(block)?.ok_or_else(|| invalid("missing legacy gate"))?;
    let short =
        crate::value(plan, "Short Identifier").or_else(|_| crate::value(plan, "Short ID"))?;
    let mut out = String::new();
    line(&mut out, VERSION);
    line(&mut out, "Section - Arrays Sizes");
    line(&mut out, &format!("{short:<64}"));
    // Reuse the one-connection scaffold only. Generate geometry records
    // from the admitted mesh and source crest instead of 7.x bindings.
    extend_lines(&mut out, &bald_eagle_sidecar::EXECUTION_LAYOUT[..31]);
    let count = path.len().to_string();
    columns(
        &mut out,
        &[
            "T", "1", "F", "0", "F", "F", "F", "0", "0", "F", &count, &count, "T",
        ],
    )?;
    for side in 0..=1 {
        write_connectivity_as(&mut out, &path, side, Some(&cells), station)?;
    }
    let (_, rows) = block
        .split_once("\nConn Weir SE=")
        .ok_or_else(|| invalid("missing legacy weir profile"))?;
    let (size, rows) = rows
        .split_once('\n')
        .ok_or_else(|| invalid("missing legacy weir rows"))?;
    if size.trim() != "6" || first >= 0. {
        return Err(invalid("unqualified legacy g09 weir extents").into());
    }
    let source = bald_eagle_g01_x::fixed_values(rows, 12)?;
    if source[0] != "0"
        || last <= source[8].parse::<f32>()?
        || last > source[10].parse::<f32>()?
        || source[9] != source[11]
    {
        return Err(invalid("unqualified legacy g09 terminal crest").into());
    }
    let (start, stop) = (station(first)?, station(last)?);
    let mut crest = vec![start.as_str(), source[1]];
    crest.extend_from_slice(&source[..10]);
    crest.extend([stop.as_str(), source[11]]);
    for row in crest.chunks(10) {
        columns(&mut out, row)?
    }
    extend_lines(&mut out, &[" 3.4E+38", "Section - Gate Data"]);
    bald_eagle_g01_x::write_gate(&mut out, record, openings)?;
    bald_eagle_sidecar::append_synthetic_execution_tail(&mut out);
    Ok(out.into_bytes())
}

fn chippewa(
    project: &str,
    plan: &str,
    geometry: &str,
    unsteady: &str,
    project_filename: &str,
) -> R<Sidecars> {
    use crate::bald_eagle_sidecar::{BOUNDARY_PREFIX, BOUNDARY_SUFFIX, extend_lines, line};
    use crate::{
        sidecar::{EtherRelease, synthetic_execution},
        value,
    };
    let area = value(geometry, "Storage Area")?
        .split(',')
        .next()
        .unwrap_or_default()
        .trim();
    let perimeter = value(geometry, "Storage Area Surface Line")?.parse::<usize>()?;
    let id = value(plan, "Short Identifier")?;
    let (initial_area, initial) = value(unsteady, "Initial Storage Elev")?
        .split_once(',')
        .ok_or_else(|| invalid("missing initial area stage"))?;
    if area != "Perimeter 1"
        || initial_area.trim() != area
        || !id.is_ascii()
        || id.len() > 64
        || value(plan, "UNET Froude Reduction")? != "False"
        || value(plan, "Extra Computation Commands")? != "SOFT_LINK"
    {
        return Err(invalid("unqualified 6.6 single-area sidecar settings").into());
    }
    let stage = initial.trim().parse::<f32>()?;
    let (start, end) = crate::parse_dates(plan)?;
    let date = |time| bald_eagle_sidecar::ras_date(time).map_err(|e| invalid(&e));
    let mut out = String::new();
    line(&mut out, VERSION);
    extend_lines(&mut out, &BOUNDARY_PREFIX[..6]);
    line(&mut out, " 3.1E+38       2");
    extend_lines(&mut out, &BOUNDARY_PREFIX[7..11]);
    line(&mut out, &format!("{stage:>8}"));
    extend_lines(&mut out, &BOUNDARY_PREFIX[12..]);
    line(&mut out, value(project, "Proj Title")?);
    line(&mut out, value(plan, "Plan Title")?);
    line(&mut out, &format!("{id:<64}"));
    bald_eagle_sidecar::job_control(&mut out, plan, None, true).map_err(|e| invalid(&e))?;
    let interval = value(plan, "Mapping Interval")?;
    let power = value(plan, "UNET Froude Power")?;
    let limit = bald_eagle_g01_x::station_text(value(plan, "UNET Froude Limit")?.parse()?)?;
    extend_lines(
        &mut out,
        &[
            "Chippewa_2D.dss",
            "Computational Time Window",
            &format!("  Start Date/Time       = {}", date(start)?),
            &format!("  End Date/Time         = {}", date(end)?),
            "Initial Conditions (use restart file?)",
            "       F",
            "Log File Information",
            "       T-3.4E+38 3.4E+38",
            "Computation Level Output",
            &format!(
                "       F-3.4E+38 3.4E+38       F       F       F       F       F       F       F       F       F{interval:>8}"
            ),
            "Mixed Flow - Acceleration term reduction based on Froude number",
            &format!("       F{power:>8}{limit:>8}       1"),
            "Number of Gate Groups and Internal Boundaries with Gates",
            "       0       0       0       0",
            "Breach Data",
            "       0",
            "Hydrograph Data",
            "       3",
        ],
    );
    extend_lines(&mut out, &BOUNDARY_SUFFIX[2..BOUNDARY_SUFFIX.len() - 1]);
    extend_lines(
        &mut out,
        &["       1", value(plan, "Extra Computation Commands")?],
    );
    let x = synthetic_execution(
        id,
        [
            &format!("SA     8{:56}{area:<16}", ""),
            &format!("       0       0       0{perimeter:>8}       T"),
        ],
        EtherRelease::V701,
        ("0", "0"),
        "       1       3       3       F       F       1",
    )
    .map_err(|e| invalid(&e))?;
    Ok(Sidecars {
        boundary: boundary(out.into_bytes(), project_filename)?,
        execution: execution(x, false)?,
    })
}

pub(crate) fn compile(
    sources: &ProjectSources,
    schema: &Value,
    dir: &Path,
    project_filename: &str,
) -> R<Sidecars> {
    if sources.plan_number == "01" {
        let name = sources
            .project
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| invalid("missing legacy project filename"))?;
        let raw = match name {
            "MIDG02.prj" => crate::davis_sidecars::texas_66(sources, "Perimeter 1", 36, false)?,
            "UPGU3.prj" => crate::davis_sidecars::texas_66(sources, "UPGU3_2DArea", 3, true)?,
            _ => {
                let profile = crate::same_area::legacy_profile(&sources.project)?;
                Sidecars {
                    boundary: crate::davis_sidecars::wa2_boundary(sources, &profile)?,
                    execution: crate::wa2_execution::compile_66(sources, &profile, schema, dir)?,
                }
            }
        };
        return Ok(Sidecars {
            boundary: boundary(raw.boundary, project_filename)?,
            execution: execution(raw.execution, false)?,
        });
    }
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let plan = fs::read_to_string(&sources.plan)?;
    let project = fs::read_to_string(&sources.project)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let unsteady = fs::read_to_string(&sources.unsteady)?;
    if sources.plan_number == "02" && sources.geometry_number == "01" {
        return chippewa(&project, &plan, &geometry, &unsteady, project_filename);
    }
    let ids = geometry_source::connection_ids(&file)?;
    let bindings: Vec<_> = ids.iter().map(|(name, id)| (name.as_str(), *id)).collect();
    let raw = match (
        sources.plan_number.as_str(),
        sources.geometry_number.as_str(),
    ) {
        ("06", "09") => {
            let boundary = bald_eagle_sidecar::compile_g09_boundary(
                VERSION,
                "BaldEagleDamBrk",
                &project,
                &plan,
                &geometry,
                &unsteady,
                &bindings,
            )
            .map_err(|e| invalid(&e))?;
            Sidecars {
                boundary,
                execution: g09_execution(&plan, &geometry, schema, dir)?,
            }
        }
        ("19", "12") | ("18", "11") => {
            let center = points(&source_payload(
                schema,
                dir,
                "/Geometry/Structures/Centerline Points",
            )?)?;
            let side = |name: &str| -> R<Vec<WeirPoint>> {
                binding(&perimeter(&file, schema, dir, name)?, &center)
            };
            let (layout, head, b) = if sources.geometry_number == "12" {
                (
                    Layout::G12,
                    vec![],
                    bald_eagle_g01::boundary_sidecar(sources, VERSION)?,
                )
            } else {
                let nodes = file.dataset("/Geometry/GeomPreprocess/Node Info/Node Attributes")?;
                let initial =
                    junction_hdf::node_index(&nodes, ["Fake River", "Fake Reach", "100"])?;
                let boundary = bald_eagle_sidecar::compile_g11_boundary(
                    VERSION,
                    &project,
                    &plan,
                    &geometry,
                    &unsteady,
                    &bindings,
                    u32::try_from(initial)?,
                )
                .map_err(|e| invalid(&e))?;
                (Layout::G11, side("Upper 2D Area")?, boundary)
            };
            let execution = bald_eagle_g01_x::compile_bound(
                &plan,
                &geometry,
                Release::V701,
                layout,
                vec![[head, side("BaldEagleCr")?]],
                &Default::default(),
            )?;
            Sidecars {
                boundary: b,
                execution,
            }
        }
        _ => return Err(invalid("unsupported legacy sidecar profile").into()),
    };
    Ok(Sidecars {
        boundary: boundary(raw.boundary, project_filename)?,
        execution: execution(raw.execution, true)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_gate_count_and_dss_path() {
        let source=b"release\r\nbase.dss\r\nComputational Time Window\r\nNumber of Gate Groups and Internal Boundaries with Gates\r\n       1      73       1       0\r\n      73\r\n";
        let value =
            String::from_utf8(boundary(source.to_vec(), r"C:\study\base.prj").unwrap()).unwrap();
        assert!(value.starts_with("HEC-RAS 6.6 September 2024\r\nC:\\study\\base.dss\r\n"));
        assert!(value.ends_with("       1       0       1       0\r\n      73\r\n"));
        assert!(boundary(source.to_vec(), "bad\npath.prj").is_err());
    }
    #[test]
    fn execution_omits_late_gate_flag_and_uses_pre_solve_line_endings() -> R<()> {
        let input = format!("old\r\nSection - Gate Data\r\n{:72}       F\r\n", "Gate 1");
        let deck = String::from_utf8(execution(input.into_bytes(), true)?)?;
        assert!(!deck.contains('\r'));
        assert_eq!(deck.lines().last().unwrap().len(), 72);
        assert!(execution(b"no gate".to_vec(), true).is_err());
        Ok(())
    }
    #[test]
    fn negative_gate_station_uses_fixed_eight_columns() -> R<()> {
        assert_eq!(station(-0.084_123_54)?, "-.084123");
        assert_eq!(station(0.)?, "0");
        assert!(station(f32::NAN).is_err());
        Ok(())
    }
    #[test]
    fn directed_perimeter_includes_vertex_and_partial_face() -> R<()> {
        let vertices = [[0., 0.], [10., 0.], [20., 0.], [20., 10.], [0., 10.]];
        let edges: Vec<_> = (0usize..5)
            .map(|i| Edge {
                ends: [i as i32, ((i + 1) % 5) as i32],
                line: vec![vertices[i], vertices[(i + 1) % 5]],
            })
            .collect();
        let line = [[18., -1.], [0., -1.]];
        let points = binding(&edges, &line)?;
        assert_eq!(
            points.iter().map(|p| (p.id, p.station)).collect::<Vec<_>>(),
            [(2, -2.), (1, 8.), (0, 18.)]
        );
        assert!(binding(&edges[..4], &line).is_err());
        Ok(())
    }
    #[test]
    fn same_area_walk_uses_reversed_bends_and_rejects_missing_faces() -> R<()> {
        let mut mesh = Interior {
            xy: vec![[0., 0.], [6., 0.], [16., 0.]],
            ends: vec![[1, 0], [1, 2]],
            arcs: vec![[0, 2], [-1, 0]],
            bends: vec![[6., 2.], [0., 2.]],
            ranges: vec![[0, 1], [1, 2], [3, 1]],
            incident: vec![[0, -1], [0, 1], [1, 1], [1, -1]],
        };
        let crest = [[0., 0.], [16., 0.]];
        let mut profile = [[0; 8]; 2];
        profile[1][..4].copy_from_slice(&16f32.to_le_bytes());
        let path = mesh.walk(&crest, &profile)?;
        assert_eq!(
            path.iter().map(|p| (p.id, p.station)).collect::<Vec<_>>(),
            [(0, 0.), (1, 8.), (2, 16.)]
        );
        mesh.ranges[1][1] = 1;
        assert!(mesh.walk(&crest, &profile).is_err());
        Ok(())
    }
}
