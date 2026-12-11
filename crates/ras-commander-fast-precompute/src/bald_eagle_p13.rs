//! Coupled 1D reach and three 2D areas in the stock 7.0.2 PMF plan.

use crate::{
    Encoder, R, bald_eagle_1d, bald_eagle_1d_execution, bald_eagle_p17, dataset,
    geometry_source::schema_fingerprint_with_fill_values,
    group, invalid, junction_hdf, muncie_sidecars, parse_dates,
    sidecar::Sidecars,
    source::{ProjectSources, read_ras_text},
    stock_1d_execution::columns,
    value, weise_plan,
};
use hdf5_reader::Hdf5File;
use serde_json::Value;
use std::path::{Path, PathBuf};

pub(crate) const PROFILE: &str = "bald-eagle-7.0.2-g06-p13";
const AREAS: [&str; 3] = ["193", "194", "LockHaven"];
const BREACH: &str = "/Plan Data/Breach Data";

pub(crate) fn require_profile(sources: &ProjectSources, manifest: &Value) -> R<()> {
    if sources.plan_number != "13"
        || sources.geometry_number != "06"
        || !sources.english
        || sources.sediment_active
        || sources.gridded_dss.is_some()
    {
        return Err(invalid("unsupported Bald Eagle p13 coupled configuration").into());
    }
    for (role, expected) in [
        (
            "project",
            "a112974c1216382971d60926aaf5f1d0324a4b3da0fe0309bd58e8d13f61a082",
        ),
        (
            "plan",
            "f6ace3162ad70589a2fa52d6ed1e5f9f928b8d98e448a6c04e19120da570cf5f",
        ),
        (
            "geometry",
            "ec756f88e888bcbbb536f9b5ea438c85e2a3f4e223a6ef05cfaf72fd97e649ad",
        ),
        (
            "unsteady",
            "b011acbb0e128b9bf6115187f5dc6d7bc22b963417abca1b97e244e4f732ff42",
        ),
        (
            "mapper",
            "3addd19b8a231a3bdd1ffae41f8cce5059745d5080758c29118da061512bca53",
        ),
        (
            "projection",
            "2a9f311e4f888ebb17c49fb71d1152dbc9f993378f38eda19f2fb107944a9cc4",
        ),
    ] {
        if !crate::project_revision::role_matches(sources, manifest, role, expected) {
            return Err(invalid(&format!("unqualified Bald Eagle p13 {role} revision")).into());
        }
    }
    Ok(())
}

pub(crate) fn require_geometry(schema: &Value, directory: &Path) -> R<()> {
    if schema_fingerprint_with_fill_values(schema, directory)?
        != "2adc603eac00350d8af625ffe2fd67e82516e0da2cca30573edb0e9ea91d84bf"
        && !crate::provenance_pin::admits(crate::provenance_pin::BALD_EAGLE_P13, schema, directory)?
    {
        return Err(invalid("Bald Eagle p13 requires its qualified refreshed geometry").into());
    }
    Ok(())
}

pub(crate) fn dss_input(sources: &ProjectSources) -> R<(PathBuf, Value)> {
    bald_eagle_1d::signed_dss(
        sources,
        "8620624578666100ceeb119093602fc3929e42822f725597f48eaa30ec47e258",
    )
}

struct Breach<'a> {
    location: [&'a str; 3],
    settings: &'a str,
    is_piping: bool,
    width: f32,
    slopes: [f32; 2],
}

fn breaches(plan: &str) -> R<Vec<Breach<'_>>> {
    let mut breaches = Vec::new();
    for block in plan.split("\nBreach Loc=").skip(1) {
        let (header, body) = block
            .split_once('\n')
            .ok_or_else(|| invalid("missing p13 breach settings"))?;
        let fields = header.split(',').map(str::trim).collect::<Vec<_>>();
        let &[river, reach, station, "True", ""] = fields.as_slice() else {
            return Err(invalid("unexpected active p13 breach location").into());
        };
        let fields = value(body, "Breach Geom")?
            .split(',')
            .map(str::trim)
            .collect::<Vec<_>>();
        let &[
            _,
            width,
            _,
            left,
            right,
            mode @ ("True" | "False"),
            _,
            _,
            _,
            _,
        ] = fields.as_slice()
        else {
            return Err(invalid("unexpected p13 breach geometry fields").into());
        };
        breaches.push(Breach {
            location: [river, reach, station],
            settings: body,
            is_piping: mode == "True",
            width: width.parse()?,
            slopes: [left.parse()?, right.parse()?],
        });
    }
    if !matches!(breaches.as_slice(), [lateral, inline] if !lateral.is_piping && inline.is_piping) {
        return Err(invalid("p13 requires one lateral and one inline breach").into());
    }
    Ok(breaches)
}

pub(crate) fn write_breaches(out: &mut String, plan: &str, nodes: &[[&str; 5]]) -> R<()> {
    let breaches = breaches(plan)?;
    out.push_str("Breach Data\n");
    columns(out, &[&breaches.len().to_string()])?;
    for breach in breaches {
        let kind = if breach.is_piping {
            "Inline Weir"
        } else {
            "Lateral Struct"
        };
        let index = nodes
            .iter()
            .position(|row| row[..3] == breach.location && row[3] == kind)
            .ok_or_else(|| invalid("p13 breach location did not resolve to its structure"))?;
        if breach.is_piping {
            muncie_sidecars::write_piping_breach_record(out, breach.settings, index + 1)?;
        } else {
            bald_eagle_p17::write_lateral_breach(out, breach.settings, index + 1)?;
        }
    }
    Ok(())
}

fn append_breaches(enc: &mut Encoder<'_>, schema: &mut Value, plan: &str) -> R<()> {
    let breaches = breaches(plan)?;
    let names = breaches
        .iter()
        .map(|breach| {
            let kind = if breach.is_piping {
                "Inline Structure"
            } else {
                "Lateral Structure"
            };
            let [river, reach, rs] = breach.location;
            format!("{kind}|{river}|{reach}|{rs}")
        })
        .collect::<Vec<_>>();
    let names = names.iter().map(String::as_str).collect::<Vec<_>>();
    let widths = breaches
        .iter()
        .map(|breach| breach.width)
        .collect::<Vec<_>>();
    let slopes = breaches
        .iter()
        .flat_map(|breach| breach.slopes)
        .collect::<Vec<_>>();
    schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing p13 groups"))?
        .push(group(BREACH, vec![]));
    schema["datasets"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing p13 datasets"))?
        .extend([
            dataset(
                enc.string(&format!("{BREACH}/Names"), &names, true)?,
                vec![],
            ),
            dataset(
                enc.f32s(
                    &format!("{BREACH}/Bottom Widths"),
                    &widths,
                    Some(vec![breaches.len()]),
                )?,
                vec![],
            ),
            dataset(
                enc.f32s(
                    &format!("{BREACH}/Side Slopes"),
                    &slopes,
                    Some(vec![breaches.len(), 2]),
                )?,
                vec![],
            ),
        ]);
    Ok(())
}

pub(crate) fn compile(
    enc: &mut Encoder<'_>,
    schema: &mut Value,
    sources: &ProjectSources,
    dss: &Path,
) -> R<Sidecars> {
    let plan = read_ras_text(&sources.plan)?;
    let flow = read_ras_text(&sources.unsteady)?;
    if value(&flow, "Use Restart")? != "0" {
        return Err(invalid("p13 requires computed initial conditions").into());
    }
    let (start, end) = parse_dates(&plan)?;
    junction_hdf::append_plan_with_output_interval(enc, schema, sources, "Mapping Interval")?;
    weise_plan::append_2d_parameters(enc, &plan, schema, &AREAS)?;
    let only = schema["groups"]
        .as_array_mut()
        .and_then(|groups| {
            groups
                .iter_mut()
                .find(|g| g["name"] == "/Plan Data/Plan Parameters")
        })
        .and_then(|group| group["attrs"].as_array_mut())
        .and_then(|attrs| attrs.iter_mut().find(|entry| entry["name"] == "2D Only"))
        .ok_or_else(|| invalid("missing p13 2D Only plan parameter"))?;
    *only = enc.string("2D Only", &["False"], false)?;
    append_breaches(enc, schema, &plan)?;
    let storages = flow
        .lines()
        .filter_map(|line| line.strip_prefix("Initial Storage Elev="))
        .map(|record| {
            record
                .split_once(',')
                .map(|(name, z)| (name.trim(), z.trim()))
                .ok_or_else(|| invalid("invalid p13 initial-storage record"))
        })
        .collect::<std::io::Result<Vec<_>>>()?;
    let initial = storages
        .into_iter()
        .filter(|(name, _)| !AREAS.contains(name))
        .collect::<Vec<_>>();
    if initial.len() != 2 {
        return Err(invalid("unexpected p13 lumped storage initials").into());
    }
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    bald_eagle_1d::append_river_event(enc, schema, &file, &flow, &initial, Some(dss), start, end)?;
    Ok(Sidecars {
        boundary: bald_eagle_1d::boundary::compile(sources, Some(dss))?,
        execution: bald_eagle_1d_execution::compile(sources)?,
    })
}
