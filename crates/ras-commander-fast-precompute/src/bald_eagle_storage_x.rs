use std::fmt::Write;

const NEWLINE: &str = "\r\n";

fn record(lines: &[&str], name: &str) -> Result<(usize, usize), String> {
    let (index, value) = lines
        .iter()
        .enumerate()
        .find_map(|(i, line)| line.strip_prefix(name).map(|value| (i, value)))
        .ok_or_else(|| format!("missing {name}"))?;
    let count = value
        .trim()
        .parse()
        .map_err(|_| format!("invalid {name}"))?;
    Ok((index, count))
}

fn column_fields<'a>(
    lines: &[&'a str],
    count: usize,
    width: usize,
) -> Result<Vec<&'a str>, String> {
    let mut fields = Vec::with_capacity(count);
    for line in lines {
        if line.is_empty() || !line.is_ascii() || line.len() % width != 0 {
            break;
        }
        for chunk in line.as_bytes().chunks_exact(width) {
            let field = std::str::from_utf8(chunk)
                .map_err(|e| e.to_string())?
                .trim();
            if !field.is_empty() {
                let value = field.parse::<f64>().map_err(|e| e.to_string())?;
                if !value.is_finite() {
                    return Err("non-finite storage-area data".into());
                }
                fields.push(field);
            }
        }
        if fields.len() >= count {
            break;
        }
    }
    if fields.len() != count {
        return Err("authored storage-area data disagrees with its declared count".into());
    }
    Ok(fields)
}

fn append_table(output: &mut String, fields: &[&str], width: usize) {
    for row in fields.chunks(10) {
        for value in row {
            write!(output, "{value:>width$}").expect("format into a string");
        }
        output.push_str(NEWLINE);
    }
}

/// Encode the observed 7.0.1 storage-area execution records.
pub fn encode(geometry: &str) -> Result<String, String> {
    let lines: Vec<_> = geometry.lines().collect();
    let mut output = format!("Section - Storage Area Data{NEWLINE}");
    for (index, line) in lines.iter().enumerate() {
        let Some(raw) = line.strip_prefix("Storage Area=") else {
            continue;
        };
        let name = raw.split(',').next().unwrap_or_default().trim();
        if name.is_empty() || !name.is_ascii() || name.len() > 16 {
            return Err("unsupported storage area name".into());
        }
        let tail = &lines[index + 1..];
        let end = tail
            .iter()
            .position(|line| line.starts_with("Storage Area="))
            .unwrap_or(tail.len());
        let area = &tail[..end];
        let (surface_start, points) = record(area, "Storage Area Surface Line=")?;
        let area_mode = area
            .iter()
            .find_map(|line| line.strip_prefix("Storage Area Is2D="))
            .map(str::trim);
        write!(output, "SA     8{blank:56}{name:<16}{NEWLINE}", blank = "")
            .expect("format into a string");
        match area_mode {
            Some("-1") => {
                write!(
                    output,
                    "{:>8}{:>8}{:>8}{points:>8}{:>8}{NEWLINE}",
                    "", "", 0, "T"
                )
                .expect("format into a string");
            }
            Some("0") => {
                let (volume_start, volume_count) = record(area, "Storage Area Vol Elev=")?;
                let volumes = column_fields(
                    &area[volume_start + 1..],
                    volume_count.checked_mul(2).ok_or("invalid volume count")?,
                    8,
                )?;
                let points_data = column_fields(
                    &area[surface_start + 1..],
                    points.checked_mul(2).ok_or("invalid point count")?,
                    16,
                )?;
                let minimum = volumes
                    .first()
                    .ok_or("storage area needs a volume elevation curve")?;
                write!(
                    output,
                    "{:>8}{minimum:>8}{volume_count:>8}{points:>8}{:>8}{NEWLINE}",
                    0, "F"
                )
                .expect("format into a string");
                append_table(&mut output, &volumes, 8);
                append_table(&mut output, &points_data, 16);
            }
            _ => return Err("unsupported storage area mode".into()),
        }
    }
    Ok(output)
}
