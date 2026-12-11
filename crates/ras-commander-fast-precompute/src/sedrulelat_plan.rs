//! Typed 1D mobile-bed records for the stock concentration-rule fixture.

use crate::{
    Encoder, R,
    chippewa_sediment::{NAN, Overrides, Payloads, append_records, floats, ints, strings},
    geometry_source, group, invalid,
    source::ProjectSources,
    stock_1d::{self, StorageRatingProfile},
    value,
};
use roxmltree::{Document, Node};
use serde_json::Value;
use std::{collections::BTreeMap, fs, path::Path};

pub(crate) const PROFILE: &str = "sedrulelat-7.0.2-1d-sediment";
const SED: &str = "/Sediment";
const BED: &str = "/Sediment/Bed Gradation Data";
const GRAIN: &str = "/Sediment/Grain Class Data";
const XS: &str = "/Sediment/XS Parameters";
const OPT: &str = "/Sediment/Options";
const SCV: &str = "/Sediment/Sediment Control Volume";
const CLASSES: usize = 20;

fn child<'a, 'input>(node: Node<'a, 'input>, key: &str) -> R<Node<'a, 'input>> {
    node.children()
        .find(|item| item.has_tag_name(key))
        .ok_or_else(|| invalid(&format!("missing SedRuleLat XML element {key}")).into())
}

fn attr<'a>(node: Node<'a, '_>, key: &str) -> R<&'a str> {
    node.attribute(key)
        .map(str::trim)
        .ok_or_else(|| invalid(&format!("missing SedRuleLat attribute {key}")).into())
}

fn sparse(node: Node<'_, '_>, prefix: &str, index: usize) -> R<f32> {
    let key = format!("{prefix}{}", index + 1);
    match node.attribute(key.as_str()).map(str::trim) {
        Some(text) if !text.is_empty() => Ok(text.parse()?),
        _ => Ok(NAN),
    }
}

fn grain_records(root: Node<'_, '_>, output: &mut Payloads, options: &mut Overrides) -> R<()> {
    let grain = child(root, "Grain_Classes")?;
    let parameter = |key| {
        grain
            .children()
            .find(|item| item.attribute("Bound") == Some(key))
            .ok_or_else(|| invalid(&format!("missing SedRuleLat grain class {key}")))
    };
    let labels = parameter("Label")?;
    let names = (1..=CLASSES)
        .map(|index| attr(labels, &format!("Label{index}")))
        .collect::<R<Vec<_>>>()?;
    let names = strings(names, 4)?;
    output.insert(format!("{GRAIN}/Grain Class Names"), names.clone());
    output.insert("/Event Conditions/Sediment/Grain Class Names".into(), names);
    for (name, fields) in [
        (
            "Grain Class Bounds",
            &[("Lower", "GC"), ("Midpoint", "GC"), ("Upper", "GC")][..],
        ),
        (
            "Density Data",
            &[
                ("SpecificGravity", "SG"),
                ("Porosity", "Porosity"),
                ("Unit_Weight", "UW"),
            ][..],
        ),
        ("Settling Depth", &[("SettleDepth", "De")][..]),
    ] {
        let mut values = Vec::with_capacity(CLASSES * fields.len());
        for index in 0..CLASSES {
            for &(key, prefix) in fields {
                values.push(sparse(parameter(key)?, prefix, index)?);
            }
        }
        output.insert(format!("{GRAIN}/{name}"), floats(values));
    }
    let flags = parameter("Cohesive")?;
    let cohesive = (1..=CLASSES)
        .map(|index| Ok(attr(flags, &format!("KP{index}"))?.parse()?))
        .collect::<R<Vec<i32>>>()?;
    output.insert(format!("{GRAIN}/Cohesive Classes"), ints(cohesive));
    options.insert(
        (format!("{GRAIN}/Density Data"), "Density Method".into()),
        ints([attr(grain, "Density_Method")?.parse()?]),
    );
    Ok(())
}

fn bed_records(root: Node<'_, '_>, geometry: &str, output: &mut Payloads) -> R<()> {
    let name = value(geometry, "River Reach")?;
    let (river, reach) = name
        .split_once(',')
        .ok_or_else(|| invalid("missing SedRuleLat reach"))?;
    let keys = [river.trim(), reach.trim()];
    let beds = child(child(child(root, "Moveable_Bed_Data")?, "River")?, "Reach")?;
    if [attr(beds.parent().unwrap(), "Name")?, attr(beds, "Name")?] != keys {
        return Err(invalid("sediment sections refer to a different reach").into());
    }
    let mut by_station = beds
        .children()
        .filter(|node| node.has_tag_name("RS"))
        .map(|node| Ok((attr(node, "Name")?, node)))
        .collect::<R<BTreeMap<_, _>>>()?;
    let mut samples = child(root, "Bed_Gradation")?
        .children()
        .filter(|node| node.has_tag_name("Sample"))
        .map(|node| Ok((attr(node, "Name")?, node)))
        .collect::<R<BTreeMap<_, _>>>()?;
    if samples.len() != 1 {
        return Err(invalid("expected one authored cumulative sediment gradation").into());
    }
    let (sample_name, sample) = samples
        .pop_first()
        .ok_or_else(|| invalid("missing sediment gradation"))?;
    if attr(sample, "Format")? != "Cumulative" || attr(sample, "Cohesive")? != "Global" {
        return Err(invalid("unsupported SedRuleLat gradation configuration").into());
    }
    let gradation = child(sample, "Gradation")?;
    let base = (0..CLASSES)
        .map(|index| sparse(gradation, "GC", index))
        .collect::<R<Vec<_>>>()?;
    let mut bottom = Vec::new();
    let mut limits = Vec::new();
    let mut laterals = Vec::new();
    let lateral_reach = child(child(child(root, "LW_Methods")?, "River")?, "Reach")?;
    for line in geometry
        .lines()
        .filter_map(|line| line.strip_prefix("Type RM Length L Ch R ="))
    {
        let mut parts = line.split(',').map(str::trim);
        let kind = parts.next().unwrap_or_default();
        let station = parts
            .next()
            .ok_or_else(|| invalid("missing SedRuleLat station"))?;
        match kind {
            "1" => {
                let section = by_station
                    .remove(station)
                    .ok_or_else(|| invalid("missing sediment station assignment"))?;
                if attr(section, "Limit_Type")? != "1"
                    || attr(section, "Bed_Gradation")? != sample_name
                {
                    return Err(invalid("unsupported sediment bed limits or gradation").into());
                }
                bottom.extend([attr(section, "Max_Erod_Depth")?.parse()?, NAN]);
                for side in ["Left", "Right"] {
                    limits.push(attr(child(section, side)?, "Station1")?.parse()?);
                }
            }
            "6" => {
                // The old XML can carry a movable-bed placeholder for a lateral
                // node. The 1D XS arrays exclude that hydraulic structure.
                by_station.remove(station);

                let source = lateral_reach
                    .children()
                    .find(|item| {
                        item.attribute("Name")
                            .is_some_and(|name| name.trim() == station)
                    })
                    .ok_or_else(|| invalid("missing lateral sediment method"))?;
                laterals.push(attr(source, "LW_Method")?.parse()?);
            }
            _ => return Err(invalid("unsupported SedRuleLat geometry node").into()),
        }
    }
    if !by_station.is_empty() || bottom.is_empty() || laterals.len() != 1 {
        return Err(invalid("incomplete SedRuleLat sediment station map").into());
    }
    let count = bottom.len() / 2;
    limits.extend([0.0, 0.0]);
    output.insert(format!("{SCV}/Bottom"), floats(bottom));
    output.insert(format!("{SCV}/Movable Bed Limits"), floats(limits));
    output.insert(
        format!("{BED}/Base Cohesive"),
        floats((0..count).flat_map(|_| [NAN, NAN, NAN, NAN, 0.0])),
    );
    output.insert(
        format!("{BED}/Base Gradation"),
        floats((0..count).flat_map(|_| base.iter().copied())),
    );
    output.insert(format!("{BED}/Base MWClass"), ints(vec![0; count]));
    for label in ["Soil Type Gradations", "Soil Type ID", "Soil Type Names"] {
        output.insert(format!("{BED}/TwoD Soil Grad/{label}"), Vec::new());
    }
    for label in ["Observed Data", "Subsidence"] {
        output.insert(format!("{XS}/{label}"), floats(vec![NAN; count]));
    }
    for label in ["Pass Through", "Pool Pass Through"] {
        output.insert(format!("{XS}/{label}"), ints(vec![0; count]));
    }
    output.insert(format!("{XS}/Lateral Structure Method"), ints(laterals));
    for label in [
        "Deposition Channel",
        "Deposition Overbank",
        "Erosion Channel",
        "Erosion Overbank",
    ] {
        output.insert(
            format!("{OPT}/Bed Change/XS Specific/Method/{label}"),
            strings(vec!["Default"; count], 15)?,
        );
    }
    output.insert(
        format!("{OPT}/Bed Change/XS Specific/Properties"),
        floats(vec![NAN; count * 6]),
    );
    Ok(())
}

fn rating_records(root: Node<'_, '_>, output: &mut Payloads, options: &mut Overrides) -> R<()> {
    let node = child(child(root, "Load_Specification")?, "Node")?;
    if attr(child(node, "Load_Type")?, "Type")? != "Rating Curve" {
        return Err(invalid("expected a SedRuleLat sediment load rating").into());
    }
    let curve = child(node, "Rating_Curve")?;
    let origin = format!(
        "{SED}/Boundary Conditions/Sediment Rating Curve/River: {} Reach: {} RS: {}",
        attr(node, "River")?,
        attr(node, "Reach")?,
        attr(node, "RS")?
    );
    let rows: Vec<_> = curve
        .children()
        .filter(|node| node.has_tag_name("RC_Record"))
        .collect();
    let mut values = Vec::new();
    for label in ["Flow", "Load"] {
        for row in &rows {
            values.push(attr(*row, label)?.parse()?);
        }
    }
    for index in 0..CLASSES {
        for row in &rows {
            values.push(sparse(child(*row, "Gradations")?, "GC", index)?);
        }
    }
    output.insert(format!("{origin}/Flow Load"), floats(values));
    options.insert(
        (origin.clone(), "Diversion Flag".into()),
        ints([attr(child(node, "Diversion")?, "Flag")?.parse()?]),
    );
    options.insert(
        (origin, "Load or Conc".into()),
        ints([attr(curve, "LoadOrConc")?.parse()?]),
    );
    Ok(())
}

pub(crate) fn require_profile(sources: &ProjectSources, manifest: &Value) -> R<()> {
    if !sources.sediment_active
        || !sources.english
        || sources.geometry_number != "03"
        || sources.gridded_dss.is_some()
    {
        return Err(invalid("unsupported SedRuleLat source settings").into());
    }
    for (key, hash) in [
        (
            "project",
            "8cb5a8f62c266aac4551177d312c699120d32a483258f519aa8a11ac7370ec02",
        ),
        (
            "plan",
            "885809808c95a08e2addbc245746c0e5344a034e2005172cc6cc45f5d9adc475",
        ),
        (
            "geometry",
            "70dc7965c605cd0ee871d563cfc236a812a2eaf08b515f0206e1025e777cbbd9",
        ),
        (
            "unsteady",
            "2d7530430778b92ee6fb7cdbc513e3a7488ae5a03366930750d5e57b704d23d6",
        ),
        (
            "sediment",
            "0a0e68d14c84102281b7de1b1a5a34925cb723a98ab2ef21bff9d1a670c44327",
        ),
    ] {
        if manifest["inputs"][key]["sha256"] != hash {
            return Err(invalid(&format!("unqualified SedRuleLat {key} revision")).into());
        }
    }
    Ok(())
}

pub(crate) fn require_geometry(schema: &Value, directory: &Path) -> R<()> {
    if geometry_source::schema_fingerprint_with_fill_values(schema, directory)?
        != "5f7e5249e8444d017b050b99fb1c1ac7eb1e307ab0ee3a9e578975f333b384ee"
    {
        return Err(invalid("SedRuleLat requires the qualified 7.0.2 refreshed geometry").into());
    }
    Ok(())
}

pub(crate) fn append(enc: &mut Encoder<'_>, schema: &mut Value, sources: &ProjectSources) -> R<()> {
    let xml = fs::read_to_string(
        sources
            .sediment
            .as_ref()
            .ok_or_else(|| invalid("missing 1D sediment input"))?,
    )?;
    let document = Document::parse(&xml)?;
    let root = document.root_element();
    if root.tag_name().name() != "Data"
        || attr(child(root, "FileInfo")?, "Version")? != "HEC-RAS 6.0.0 Beta Aug 2020"
    {
        return Err(invalid("unknown SedRuleLat sediment authoring schema").into());
    }
    let plan = fs::read_to_string(&sources.plan)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let mut records = Payloads::new();
    let mut options = Overrides::new();
    grain_records(root, &mut records, &mut options)?;
    bed_records(root, &geometry, &mut records)?;
    rating_records(root, &mut records, &mut options)?;
    for (label, tag, key) in [
        ("Fall Velocity Method", "Fall_Vel", "Method"),
        ("Mobile Bed Mode", "Mobile_Bed_Debris", "Mode"),
        ("Sorting Method", "Sorting", "Method"),
        ("Transport Function", "Transport", "Function"),
    ] {
        options.insert(
            (SED.into(), label.into()),
            attr(child(root, tag)?, key)?.as_bytes().to_vec(),
        );
    }
    let hwang_source = child(child(child(root, "Cohesive")?, "Flocculation")?, "Hwang")?;
    let hwang = ["a", "b", "m", "n"]
        .into_iter()
        .map(|label| Ok(attr(hwang_source, label)?.parse()?))
        .collect::<R<Vec<_>>>()?;
    records.insert(
        format!("{OPT}/Cohesive Parameters/Flocculation/Hwang"),
        floats(hwang.into_iter().chain([0.0; 8])),
    );
    records.insert(
        format!("{OPT}/Cohesive Parameters/Global Parameters"),
        floats([NAN; 6].into_iter().chain([0.0; 12])),
    );
    stock_1d::append_for(enc, schema, sources, StorageRatingProfile::SedimentRules)?;
    let groups = schema["groups"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing SedRuleLat groups"))?;
    let attrs = groups
        .iter_mut()
        .find(|group| group["name"] == "/Plan Data/Plan Information")
        .and_then(|group| group["attrs"].as_array_mut())
        .ok_or_else(|| invalid("missing SedRuleLat plan attributes"))?;
    attrs.retain(|attribute| attribute["name"] != "Base Output Interval");
    attrs.push(enc.string(
        "Base Output Interval",
        &[value(&plan, "Mapping Interval")?],
        false,
    )?);
    for key in [
        "Computation Time Step Max Courant",
        "Computation Time Step Min Courant",
    ] {
        attrs.push(enc.f32s(key, &[value(&plan, key)?.parse()?], None)?);
    }
    for key in [
        "Computation Time Step Count To Double",
        "Computation Time Step Max Doubling",
        "Computation Time Step Max Halving",
    ] {
        attrs.push(enc.i32s(key, &[value(&plan, key)?.parse()?], false)?);
    }
    attrs.push(enc.string(
        "Computation Time Courant Method",
        &["Representative Length/Velocity"],
        false,
    )?);
    let parameters = groups
        .iter_mut()
        .find(|group| group["name"] == "/Plan Data/Plan Parameters")
        .and_then(|group| group["attrs"].as_array_mut())
        .ok_or_else(|| invalid("missing SedRuleLat hydraulic parameters"))?;
    parameters.retain(|attribute| attribute["name"] != "Gravity");
    parameters.push(enc.f32s("Gravity", &[value(&plan, "UNET Gravity")?.parse()?], None)?);
    groups.push(group("/Plan Data/Sediment", vec![]));
    let profile = serde_json::from_str(include_str!("sedrulelat_p05_sediment_schema.json"))?;
    append_records(enc, schema, &profile, records, options)
}
