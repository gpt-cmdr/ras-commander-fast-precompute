use crate::{
    Encoder, R, bald_eagle_g01::Release, bald_eagle_g09_geometry, bald_eagle_primary_geometry,
    breach, dataset, from_hex, group, invalid, source::ProjectSources, value,
};
use chrono::NaiveDateTime;
use serde_json::Value;
use std::{fs, path::Path};

pub(crate) fn require_profile(source: &ProjectSources, manifest: &Value) -> R<Release> {
    let (plan_hash, flow_hash, compiled_hash) = match source.plan_number.as_str() {
        "03" => (
            "8712e10ae157ac0e3858380aa4232e245d3138c1544df695dbccb37b20106306",
            "117bf048509c17d3a86bfb7532f0ef398d1ecca5a4309a7328db370e436ab2bc",
            "888b00f8043dbe870d27298a6b166db96a4288c320d9b083cd0eafb7fcef46fc",
        ),
        "06" if source.gridded_dss.is_none() => (
            "ed94f25d12b5b7dab59f967e0ef4c146dc9405cb93a05646bfc46b84b8af15b2",
            "a393b4da48e2ca80415052678b688edf0a86267ecdf91848a13e70b1864bf9bc",
            "be8e8a3c86293a1648b5e6f6102d22fe08124fc186663f68ecdc1925abfc9586",
        ),
        "06" => (
            "b3bd08e6655ad8f57d4fe850a49fff4878dc12e1eb55dff1b91bc61c83934597",
            "e98a06ee762681d2414cb34c3e2fd6e9dc999c1baa3eedec3005d9c6ac899f5b",
            "6b2cef84eddddc65bf60da93489aa1bfcc907a5187ab892f0cbc0b078b8ac7d3",
        ),
        _ => return Err(invalid("unsupported Bald Eagle plan").into()),
    };
    let roles = [
        (
            "project",
            "a112974c1216382971d60926aaf5f1d0324a4b3da0fe0309bd58e8d13f61a082",
        ),
        (
            "geometry",
            "8666056c38dfc0edfebdd27dcfd165495d37875c25ea034ec814dbd25eabe3d5",
        ),
        ("plan", plan_hash),
        ("unsteady", flow_hash),
        (
            "projection",
            "2a9f311e4f888ebb17c49fb71d1152dbc9f993378f38eda19f2fb107944a9cc4",
        ),
    ];
    for (role, expected) in roles {
        if manifest["inputs"][role]["sha256"] != expected {
            return Err(invalid(&format!(
                "unsupported Bald Eagle source revision for {role}"
            ))
            .into());
        }
    }
    if source.gridded_dss.is_some()
        && manifest["inputs"]["precipitation_dss"]["sha256"]
            != "ef3af14c1f344dc33fa4b502fad4aaa510b22d5cccde7359827c410e7293f305"
    {
        return Err(invalid("unsupported Bald Eagle precipitation DSS revision").into());
    }
    if manifest["inputs"]["geometry_hdf"]["sha256"] == compiled_hash {
        Ok(Release::V701)
    } else if source.plan_number == "03"
        || (source.plan_number == "06" && source.gridded_dss.is_some())
    {
        Ok(Release::V702)
    } else {
        Err(invalid("unqualified Bald Eagle g09 geometry cache").into())
    }
}

const G09_P06_STOCK_SOURCE: &str =
    "e9d32158d32569b17f460ea465cbd7b8df0c05cfd449cf4bf8ebff4d6c2a944c";

pub(crate) fn require_geometry(
    schema: &Value,
    directory: &Path,
    release: Release,
    sources: &ProjectSources,
    refresh_requested: bool,
) -> R<()> {
    if matches!(release, Release::V701) {
        return Ok(());
    }
    if !refresh_requested {
        let primary = bald_eagle_primary_geometry::expected(sources)?;
        bald_eagle_g09_geometry::verify(schema, directory, &[primary])?;
        return Err(invalid(
            "Bald Eagle 7.0.2 g09 requires the primary geometry route or --geometry-refresh",
        )
        .into());
    }
    use bald_eagle_g09_geometry::LEDGER_SOURCE_FINGERPRINT;
    let expected: &[&str] = match sources.plan_number.as_str() {
        "03" => &[LEDGER_SOURCE_FINGERPRINT],
        "06" => &[G09_P06_STOCK_SOURCE, LEDGER_SOURCE_FINGERPRINT],
        _ => return Err(invalid("unknown Bald Eagle 7.0.2 g09 plan").into()),
    };
    bald_eagle_g09_geometry::verify(schema, directory, expected)?;
    Ok(())
}

fn get_name(path: &Path) -> R<&str> {
    path.file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| invalid("invalid filename encoding").into())
}

pub(crate) fn profile_attrs(encoder: &mut Encoder<'_>, data: &Value) -> R<Vec<Value>> {
    data.as_array()
        .ok_or_else(|| invalid("invalid native profile"))?
        .iter()
        .map(|item| {
            let str_field = |key| item[key].as_str().ok_or_else(|| invalid(key));
            let shape = serde_json::from_value(item["shape"].clone())?;
            encoder.data(
                str_field("name")?,
                shape,
                str_field("dtype_hex")?,
                item["size"]
                    .as_u64()
                    .ok_or_else(|| invalid("invalid native default width"))?
                    as usize,
                &from_hex(str_field("hex")?)?,
            )
        })
        .collect()
}

pub fn append(
    encoder: &mut Encoder<'_>,
    schema: &mut Value,
    sources: &ProjectSources,
    start: NaiveDateTime,
    end: NaiveDateTime,
) -> R<()> {
    append_plan(encoder, schema, sources, start, end, true)
}

pub(crate) fn append_plan(
    encoder: &mut Encoder<'_>,
    schema: &mut Value,
    sources: &ProjectSources,
    start: NaiveDateTime,
    end: NaiveDateTime,
    with_breach: bool,
) -> R<()> {
    let project = fs::read_to_string(&sources.project)?;
    let plan = fs::read_to_string(&sources.plan)?;
    let geom = fs::read_to_string(&sources.geometry)?;
    let flow = fs::read_to_string(&sources.unsteady)?;
    let uses_storage = matches!(sources.geometry_number.as_str(), "01" | "12" | "13");
    let mut profile: Value =
        serde_json::from_str(if uses_storage || sources.plan_number == "03" {
            include_str!("bald_eagle_p03_profile.json")
        } else {
            include_str!("bald_eagle_p06_profile.json")
        })?;
    let title = value(&plan, "Plan Title")?;
    let start = start.format("%d%b%Y %H:%M:%S").to_string();
    let end = end.format("%d%b%Y %H:%M:%S").to_string();
    let window = format!("{start} to {end}");
    let plan_info = [
        (
            "Project Filename",
            sources
                .project
                .to_str()
                .ok_or_else(|| invalid("invalid project path"))?,
        ),
        ("Project Title", value(&project, "Proj Title")?),
        ("Plan Filename", get_name(&sources.plan)?),
        ("Plan Name", title),
        ("Plan Title", title),
        ("Plan ShortID", value(&plan, "Short Identifier")?),
        ("Geometry Filename", get_name(&sources.geometry)?),
        ("Geometry Title", value(&geom, "Geom Title")?),
        ("Flow Filename", get_name(&sources.unsteady)?),
        ("Flow Title", value(&flow, "Flow Title")?),
        (
            "Computation Time Step Base",
            value(&plan, "Computation Interval")?,
        ),
        ("Base Output Interval", value(&plan, "Mapping Interval")?),
        ("Simulation Start Time", start.as_str()),
        ("Simulation End Time", end.as_str()),
        ("Time Window", window.as_str()),
    ];
    let mut info = plan_info
        .into_iter()
        .map(|(key, v)| encoder.string(key, &[v], false))
        .collect::<R<Vec<_>>>()?;
    info.extend(profile_attrs(encoder, &profile["courant"])?);
    let parameters = if uses_storage {
        let defaults = profile["parameters"]
            .as_array_mut()
            .ok_or_else(|| invalid("missing Bald Eagle plan defaults"))?;
        let derived = crate::bald_eagle_g01::plan_parameters(encoder, &plan)?;
        defaults.retain(|item| !derived.iter().any(|attr| attr["name"] == item["name"]));
        let mut attrs = profile_attrs(encoder, &profile["parameters"])?;
        attrs.extend(derived);
        attrs
    } else {
        profile_attrs(encoder, &profile["parameters"])?
    };
    let events = vec![
        encoder.string("Completed Successfully", &["True"], false)?,
        encoder.string("Date Processed", &["1/1/2000 12:00:00 AM"], false)?,
    ];
    let groups = schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing groups"))?;
    groups.extend([
        group("/Plan Data", vec![]),
        group("/Plan Data/Plan Information", info),
        group("/Plan Data/Plan Parameters", parameters),
        group("/Event Conditions", events),
    ]);
    if with_breach {
        groups.insert(groups.len() - 1, group("/Plan Data/Breach Data", vec![]));
        append_breaches(encoder, schema, &plan, &geom)?;
    }
    if !uses_storage {
        schema["datasets"]
            .as_array_mut()
            .ok_or_else(|| invalid("missing datasets"))?
            .push(dataset(
                encoder.data(
                    "/Plan Data/Plan Information/Debug Commands",
                    Some(vec![3]),
                    "03001300000001000000",
                    1,
                    &[0; 3],
                )?,
                vec![],
            ));
    }
    Ok(())
}

pub(crate) fn append_breaches(
    encoder: &mut Encoder<'_>,
    schema: &mut Value,
    plan: &str,
    geometry: &str,
) -> R<()> {
    let parsed = breach::parse_breaches(plan, geometry).map_err(|e| invalid(&e))?;
    let widths: Vec<_> = parsed
        .iter()
        .filter(|b| b.enabled)
        .map(|b| b.geometry.bottom_width)
        .collect();
    let slopes: Vec<_> = parsed
        .iter()
        .filter(|b| b.enabled)
        .flat_map(|b| [b.geometry.left_slope, b.geometry.right_slope])
        .collect();
    let names: Vec<_> = parsed
        .iter()
        .filter(|b| b.enabled)
        .map(breach::Breach::metadata_name)
        .collect();
    let names: Vec<_> = names.iter().map(String::as_str).collect();
    let items = [
        encoder.f32s(
            "/Plan Data/Breach Data/Bottom Widths",
            &widths,
            Some(vec![widths.len()]),
        )?,
        encoder.string("/Plan Data/Breach Data/Names", &names, true)?,
        encoder.f32s(
            "/Plan Data/Breach Data/Side Slopes",
            &slopes,
            Some(vec![widths.len(), 2]),
        )?,
    ];
    let datasets = schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing datasets"))?;
    datasets.extend(items.into_iter().map(|item| dataset(item, vec![])));
    Ok(())
}
