//! Plan and boundary records for the two stock 7.0.2 Beaver Creek levee breaches.

use crate::{
    Encoder, R, dataset,
    geometry_source::{compound, schema_fingerprint_with_fill_values, trim_field},
    group, invalid,
    source::ProjectSources,
    stock_1d::{self, StorageRatingProfile},
    stock_1d_execution::{columns, fixed_fields, numeric},
    value,
};
use hdf5_reader::Hdf5File;
use serde_json::Value;
use std::{fs, path::Path};

pub(crate) const PROFILE: &str = "stock-lateral-levee-breach-7.0.2-1d";
const HDF_GROUP: &str = "/Plan Data/Breach Data";

struct Revision {
    inputs: [&'static str; 4],
    cache: &'static str,
    erosion: bool,
}

fn revision(sources: &ProjectSources) -> R<Revision> {
    match sources.project.file_name().and_then(|name| name.to_str()) {
        Some("LeveeBreach.prj") => Ok(Revision {
            inputs: [
                "cc2a34840b60e71f1fd32be83c16939c357f52c3a3121dbe20fbabb224bded8e",
                "b41d7ba59d1c5d4013281a70d87ee1e1d73ab7e63e34d3f8bb30a331e2aa97d9",
                "0a35815770a81d67e1e3858cf6caca9454fe7085d14634ddac94328841d04e9c",
                "a1357b1fae930de9a7ceebc6279292da7b55d7e83fc1064c410ac2c94f3d79ff",
            ],
            cache: "cecd63c44ff3aa5f745d4b0949ccec8b258a11974ad7d9b492883a222f015f99",
            erosion: false,
        }),
        Some("LeveeBreachErosion.prj") => Ok(Revision {
            inputs: [
                "f818d6e99b4c6640b444f22bd44150bc9507a82bcf9703cc4fa5ac4e5ef54eb1",
                "b1473711d8cc92440b59fef685bdf4df03aae834355cbba1ed12f1fd71fefff3",
                "8b1e7cf948f2aa79cd0dee62e96765bff09b09f4ef2171b5eea8939ac1cf95e6",
                "04136da105f52e110eb388573a374e8c6a9f4d8b6d73ff99d2b44052a7253b92",
            ],
            cache: "12b37c4bbfad094e36a82f902791c1b18e05a0e6b2b1502719d3fd994513a455",
            erosion: true,
        }),
        _ => Err(invalid("unsupported stock levee breach project").into()),
    }
}

pub(crate) fn require_profile(sources: &ProjectSources, manifest: &Value) -> R<()> {
    if sources.plan_number != "01"
        || sources.geometry_number != "01"
        || !sources.english
        || sources.sediment_active
        || sources.mapper.is_some()
        || sources.projection.is_some()
        || sources.gridded_dss.is_some()
    {
        return Err(invalid("unsupported Beaver Creek levee breach configuration").into());
    }
    for (role, hash) in ["project", "plan", "geometry", "unsteady"]
        .into_iter()
        .zip(revision(sources)?.inputs)
    {
        if manifest["inputs"][role]["sha256"] != hash {
            return Err(invalid(&format!("unqualified levee breach {role} revision")).into());
        }
    }
    Ok(())
}

pub(crate) fn require_geometry(schema: &Value, dir: &Path, sources: &ProjectSources) -> R<()> {
    if schema_fingerprint_with_fill_values(schema, dir)? != revision(sources)?.cache {
        return Err(invalid("stock levee breach requires its refreshed 7.0.2 geometry").into());
    }
    Ok(())
}

fn split<const N: usize>(text: &str) -> R<[&str; N]> {
    text.split(',')
        .map(str::trim)
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| invalid("invalid authored levee breach field count").into())
}

fn location(plan: &str) -> R<[&str; 3]> {
    let [river, reach, station, "True", ""] = split(value(plan, "Breach Loc")?)? else {
        return Err(invalid("expected an active lateral levee breach").into());
    };
    if [river, reach, station]
        .iter()
        .any(|field| field.is_empty() || field.contains('|'))
    {
        return Err(invalid("invalid lateral levee breach location").into());
    }
    Ok([river, reach, station])
}

fn node(sources: &ProjectSources, location: [&str; 3]) -> R<usize> {
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let records = file.dataset("/Geometry/GeomPreprocess/Node Info/Node Attributes")?;
    let columns = ["River", "Reach", "Station", "Type"]
        .map(|name| compound(&records, name))
        .into_iter()
        .collect::<R<Vec<_>>>()?;
    let expected = [location[0], location[1], location[2], "Lateral Struct"];
    let width = records.raw_element_size()?;
    let raw = records.read_raw_bytes()?;
    if width == 0 || !raw.len().is_multiple_of(width) {
        return Err(invalid("invalid levee breach geometry node records").into());
    }
    let mut matching = None;
    for (index, row) in raw.chunks_exact(width).enumerate() {
        let values = columns
            .iter()
            .map(|&(_, offset, count)| trim_field(&row[offset..offset + count]))
            .collect::<R<Vec<_>>>()?;
        if values == expected && matching.replace(index + 1).is_some() {
            return Err(invalid("levee breach matches multiple lateral nodes").into());
        }
    }
    matching.ok_or_else(|| invalid("levee breach lateral node is missing").into())
}

pub(crate) fn append(enc: &mut Encoder<'_>, schema: &mut Value, sources: &ProjectSources) -> R<()> {
    stock_1d::append_for(enc, schema, sources, StorageRatingProfile::LateralLevee)?;
    let plan = fs::read_to_string(&sources.plan)?;
    let [river, reach, station] = location(&plan)?;
    let [_, top_width, _, left_slope, right_slope, _, _, _, _, _] =
        split(value(&plan, "Breach Geom")?)?;
    let name = format!("Lateral Structure|{river}|{reach}|{station}");
    let records = [
        enc.string(&format!("{HDF_GROUP}/Names"), &[&name], true)?,
        enc.f32s(
            &format!("{HDF_GROUP}/Bottom Widths"),
            &[top_width.parse()?],
            Some(vec![1]),
        )?,
        enc.f32s(
            &format!("{HDF_GROUP}/Side Slopes"),
            &[left_slope.parse()?, right_slope.parse()?],
            Some(vec![1, 2]),
        )?,
    ];
    schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing HDF groups"))?
        .push(group(HDF_GROUP, vec![]));
    schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing HDF datasets"))?
        .extend(records.into_iter().map(|item| dataset(item, vec![])));
    Ok(())
}

fn table(out: &mut String, plan: &str, key: &str) -> R<()> {
    let count: usize = value(plan, key)?.parse()?;
    let values = fixed_fields(plan, key, count * 2, 10, 8)?;
    columns(out, &[&count.to_string()])?;
    for row in values.chunks(10) {
        columns(out, row)?;
    }
    Ok(())
}

pub(crate) fn boundary(sources: &ProjectSources) -> R<Vec<u8>> {
    let erosion = revision(sources)?.erosion;
    let plan = fs::read_to_string(&sources.plan)?;
    let [
        center,
        width,
        bottom,
        left,
        right,
        "False",
        coefficient,
        pipe_elev,
        duration,
        weir,
    ] = split(value(&plan, "Breach Geom")?)?
    else {
        return Err(invalid("unexpected levee breach geometry").into());
    };
    let [
        stage_mode,
        stage,
        _,
        _,
        overtop_mode,
        overtop_stage,
        overtop_duration,
    ] = split(value(&plan, "Breach Start")?)?;
    let method = value(&plan, "Breach Method")?;
    if (method, stage_mode, overtop_mode)
        != if erosion {
            ("1", "True", "False")
        } else {
            ("0", "False", "True")
        }
    {
        return Err(invalid("unexpected levee breach method and trigger combination").into());
    }
    let mass_wasting = value(&plan, "Mass Wasting Options")?;
    let node = node(sources, location(&plan)?)?.to_string();
    let mut header = vec![
        &*node,
        center,
        numeric(coefficient),
        "T",
        "F",
        "",
        "",
        "",
        weir,
        method,
        "T",
        "T",
    ];
    if erosion {
        header.extend([
            numeric(value(&plan, "Starting Notch Depth")?),
            mass_wasting,
            numeric(value(&plan, "Mass Wasting Width")?),
            numeric(value(&plan, "Mass Wasting Duration")?),
        ]);
    } else {
        header.extend(["", mass_wasting]);
    }
    let mut records = String::new();
    columns(&mut records, &["1"])?;
    columns(&mut records, &header)?;
    if erosion {
        columns(
            &mut records,
            &[numeric(value(
                &plan,
                "Mass Wasting Final Bottom Elevation",
            )?)],
        )?;
    }
    columns(
        &mut records,
        &[
            width,
            bottom,
            "",
            left,
            right,
            "F",
            "F",
            value(&plan, "Breach User Defined Growth Ratio")?,
        ],
    )?;
    columns(
        &mut records,
        &[
            stage,
            "0.",
            duration,
            pipe_elev,
            "T",
            if erosion { "F" } else { "T" },
            "F",
            overtop_stage,
            overtop_duration,
            if erosion { "T" } else { "F" },
            "F",
        ],
    )?;
    if erosion {
        table(
            &mut records,
            &plan,
            "Simplified Physical Breach Downcutting",
        )?;
        table(&mut records, &plan, "Simplified Physical Breach Widening")?;
    } else {
        table(&mut records, &plan, "Breach Progression")?;
    }
    stock_1d::boundary_with_breaches(
        sources,
        StorageRatingProfile::LateralLevee,
        "       0       0       0       0\n",
        &records,
    )
}
