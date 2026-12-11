//! Lateral storage weir and culvert records for the stock Orleans plan.

use crate::{
    R,
    bald_eagle_p15::execution::structure_header,
    geometry_source::{compound, trim_field},
    invalid,
    stock_1d_execution::{Section, columns, culvert, fixed_fields, numeric},
    three_reaches_execution::{headwater_bindings, legacy_number},
    value,
};
use hdf5_reader::{Dataset, Hdf5File};

fn row_field<'a>(dataset: &Dataset, row: &'a [u8], name: &str) -> R<&'a [u8]> {
    let (_, start, width) = compound(dataset, name)?;
    row.get(start..start + width)
        .ok_or_else(|| invalid("Orleans lateral field is outside its cache record").into())
}

fn cache_row(raw: &[u8], stride: usize, row: usize) -> R<&[u8]> {
    if stride == 0 || !raw.len().is_multiple_of(stride) {
        return Err(invalid("invalid Orleans lateral cache dimensions").into());
    }
    raw.chunks_exact(stride)
        .nth(row)
        .ok_or_else(|| invalid("missing Orleans lateral cache record").into())
}

fn verify_location(
    cache: &Hdf5File,
    location: [&str; 3],
    structure_index: usize,
    storage_index: usize,
    destination: &str,
) -> R<()> {
    let attributes = cache.dataset("/Geometry/Structures/Attributes")?;
    let raw = attributes.read_raw_bytes()?;
    let row = cache_row(&raw, attributes.raw_element_size()?, structure_index)?;
    for (name, expected) in [
        ("Type", "Lateral"),
        ("River", location[0]),
        ("Reach", location[1]),
        ("RS", location[2]),
        ("DS SA/2D", destination),
    ] {
        if trim_field(row_field(&attributes, row, name)?)? != expected {
            return Err(invalid("Orleans lateral identity differs from the geometry cache").into());
        }
    }

    let areas = cache.dataset("/Geometry/Storage Areas/Attributes")?;
    let raw = areas.read_raw_bytes()?;
    let index = storage_index
        .checked_sub(1)
        .ok_or_else(|| invalid("Orleans lateral receiving storage index must be positive"))?;
    let row = cache_row(&raw, areas.raw_element_size()?, index)?;
    if trim_field(row_field(&areas, row, "Name")?)? != destination {
        return Err(
            invalid("Orleans lateral receiving storage index differs from the cache").into(),
        );
    }
    Ok(())
}

fn headwater_count(cache: &Hdf5File, structure: usize) -> R<usize> {
    let connectivity = cache.dataset("/Geometry/Structures/Default Weir Connectivity")?;
    let raw = connectivity.read_raw_bytes()?;
    let stride = connectivity.raw_element_size()?;
    if stride == 0 || !raw.len().is_multiple_of(stride) {
        return Err(invalid("invalid Orleans weir connectivity cache dimensions").into());
    }
    let structure = i32::try_from(structure)?;
    let mut count = 0;
    for row in raw.chunks_exact(stride) {
        let id = i32::from_le_bytes(row_field(&connectivity, row, "SID")?.try_into()?);
        if id == structure {
            if trim_field(row_field(&connectivity, row, "HW/TW")?)? != "HW" {
                return Err(invalid("unexpected Orleans storage lateral tailwater binding").into());
            }
            count += 1;
        }
    }
    if count == 0 {
        return Err(invalid("missing Orleans lateral headwater bindings").into());
    }
    Ok(count)
}

pub(crate) fn write(
    out: &mut String,
    cache: &Hdf5File,
    river: &str,
    reach: &str,
    section: &Section<'_>,
    structure_index: usize,
    storage_index: usize,
) -> R<()> {
    let body = section.body;
    let destination = value(body, "Lateral Weir End")?
        .split(',')
        .map(str::trim)
        .collect::<Vec<_>>();
    let &["", "", "", storage] = destination.as_slice() else {
        return Err(invalid("expected an Orleans lateral storage outlet").into());
    };
    let bank = match value(body, "Lateral Weir Pos")? {
        "0" => "2",
        "3" => "4",
        _ => return Err(invalid("unexpected Orleans lateral bank").into()),
    };
    if value(body, "Lateral Weir Type")? != "0"
        || value(body, "Lateral Weir Flap Gates")? != "0"
        || value(body, "Lateral Weir TW Multiple XS")? != "0"
        || value(body, "Lateral Weir Connection Pos and Dist")?
            .split(',')
            .map(str::trim)
            .ne(["0", ""])
        || value(body, "LW Div RC")?
            .split(',')
            .map(str::trim)
            .ne(["0", "False", ""])
    {
        return Err(invalid("unexpected Orleans lateral solver controls").into());
    }
    let location = [river, reach, section.station];
    verify_location(cache, location, structure_index, storage_index, storage)?;
    let geometry_count: usize = value(body, "Lateral Weir SE")?.parse()?;
    let crest = fixed_fields(body, "Lateral Weir SE", geometry_count * 2, 10, 8)?;
    let count = headwater_count(cache, structure_index)?;
    let bindings = headwater_bindings(cache, structure_index, location, count)?;
    let coefficient = numeric(value(body, "Lateral Weir Coef")?);
    let culvert_group = value(body, "LW Culv").is_ok();
    structure_header(out, 6, reach, section)?;
    columns(
        out,
        &["F", coefficient, ".98", "F", "", "", "F", "F", "T", "F"],
    )?;
    columns(
        out,
        &[
            coefficient,
            &geometry_count.to_string(),
            "T",
            bank,
            numeric(value(body, "Lateral Weir Distance")?),
            "F",
            "0",
            "F",
            ".02",
            if culvert_group { "T" } else { "F" },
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
            &storage_index.to_string(),
            "F",
            "0",
            "F",
            "F",
            "F",
            "0",
            "0",
            "T",
            &bindings.len().to_string(),
            "0",
            "F",
        ],
    )?;
    let positions = bindings
        .into_iter()
        .flat_map(|(node, distance)| [node.to_string(), legacy_number(distance)])
        .collect::<Vec<_>>();
    for row in positions.chunks(10) {
        columns(out, &row.iter().map(String::as_str).collect::<Vec<_>>())?;
    }
    for row in crest.chunks(10) {
        columns(out, row)?;
    }
    out.push_str(" 3.4E+38\nSection - Gate Data\n");
    if culvert_group {
        // The laterals use the rectangular group record also used inline.
        // Their enclosing Gate Data record supplies the section header.
        let mut record = String::new();
        culvert(&mut record, body, "LW Culv", "LW Culv Bottom n", "2", true)?;
        let body = record
            .strip_prefix("Inline Structure Culverts\n")
            .ok_or_else(|| invalid("missing rectangular Orleans culvert group"))?;
        out.push_str(body);
    }
    Ok(())
}
