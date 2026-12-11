//! Source-built sediment payloads for the pinned Weise 7.0.2 SI handoff.

use crate::{
    Encoder, R,
    chippewa_sediment::{
        BED, NAN, OPTIONS, Overrides, Payloads, append_records, bed_data, floats, grain_data, ints,
        loads, selected_options,
    },
    invalid,
    source::ProjectSources,
    value,
    weise_plan::AREA,
};
use ras_commander_fast_precompute_sediment::decode_sediment;
use serde_json::Value;
use std::fs;

const OUTPUT: &str = "/Plan Data/Sediment/Output Parameters";
const RUN: &str = "/Plan Data/Sediment/Sediment Run Parameters";

fn plan_settings(plan: &str, values: &mut Overrides) -> R<()> {
    let transport_increment = plan
        .lines()
        .find_map(|line| line.strip_prefix("Transport Output Increment "))
        .ok_or_else(|| invalid("missing Weise sediment transport output step"))?;
    values.insert(
        (OUTPUT.into(), "Transport Output Increment".into()),
        ints([transport_increment.trim().parse()?]),
    );
    for (name, key) in [
        ("DSS Sediment Output Type", "DSS Sediment Output Type"),
        ("Mass/Vol", "Mass or Volume Output"),
        ("Output Increment Type", "Output Increment Type"),
        ("Output Level", "Sediment Output Level"),
        (
            "Profile/TS Output Multiple",
            "Profile and TS Output Increment",
        ),
        ("Read Gradation Hotstart", "Read Gradation Hotstart"),
        ("Read HDF5 Sediment Hotstart", "Read HDF5 Sediment Hotstart"),
        ("Sediment Hotstart Type", "Sediment Hotstart Type"),
        ("Write Binary Output", "Write Binary Output"),
        ("Write DSS Output", "Write DSS Sediment File"),
        ("Write Gradation Hotstart", "Write Gradation File"),
        ("Write HDF5 Output", "Write HDF5 File"),
        ("XS Output Flag", "XS Output Flag"),
        ("XS Output Multiple", "XS Output Increment"),
    ] {
        values.insert(
            (OUTPUT.into(), name.into()),
            ints([value(plan, key)?.parse()?]),
        );
    }
    for (name, key) in [
        ("Gradation Hotstart Filename", "Gradation File Name"),
        ("Sediment Hotstart Date", "Sediment Hotstart Date"),
        ("Sediment Hotstart File", "Sediment Hotstart File"),
        ("Sediment Hotstart Time", "Sediment Hotstart Time"),
    ] {
        let content = value(plan, key)?;
        if !content.is_empty() {
            return Err(invalid("Weise sediment hotstart was not qualified").into());
        }
        values.insert((OUTPUT.into(), name.into()), vec![0]);
    }
    for (name, key) in [
        (
            "Convergence Maximum Iterations",
            "Maximum Outer Loop Convergence Iterations",
        ),
        ("Sediment Time Step X", "Sediment TS Multiplier"),
        ("Warm Up Method", "Warm Up Method"),
    ] {
        values.insert(
            (RUN.into(), name.into()),
            ints([value(plan, key)?.parse()?]),
        );
    }
    for (name, key) in [
        (
            "Convergence Maximum Absolute",
            "Convergence Maximum Absolute",
        ),
        (
            "Convergence Maximum Gradation Err",
            "Grain Fractions Max Abs Error",
        ),
        ("Convergence RMSE", "Convergence RMSE"),
        ("Implicit Weighting Factor", "Implicit Weighting Factor"),
    ] {
        values.insert(
            (RUN.into(), name.into()),
            floats([value(plan, key)?.parse()?]),
        );
    }
    for name in [
        "Warm Up Duration",
        "Warm Up Duration - Bathymetry",
        "Warm Up Duration - Concentration",
        "Warm Up Duration - Gradation",
    ] {
        let raw = value(plan, name)?;
        let duration = if raw.is_empty() { NAN } else { raw.parse()? };
        values.insert((RUN.into(), name.into()), floats([duration]));
    }
    for name in [
        "Initial Layer Thickness",
        "Max Layer Thickness",
        "Min Layer Thickness",
        "Max Subgrid Length Scale",
        "Max Subgrid Regions",
        "Number of Layers",
        "Processes Affected by Predictor",
    ] {
        values.insert(
            (RUN.into(), name.into()),
            value(plan, name)?.as_bytes().to_vec(),
        );
    }
    Ok(())
}

pub(crate) fn append(enc: &mut Encoder<'_>, schema: &mut Value, sources: &ProjectSources) -> R<()> {
    let source = sources
        .sediment
        .as_ref()
        .ok_or_else(|| invalid("missing Weise sediment source"))?;
    let xml = fs::read_to_string(source)?;
    let mut input = decode_sediment(&xml)?;
    if !input.bed_layer_groups.is_empty() || input.options.two_d.simulation_components != 4 {
        return Err(invalid("expected Weise 2D sediment with no layered bed groups").into());
    }
    // The pre-solve sediment tables retain rounded customary unit weights even
    // when the hydraulic geometry and event series use SI.
    const KG_M3_TO_LB_FT3: f64 = 0.062_427_96;
    for grain in &mut input.grain_classes {
        grain.unit_weight = grain
            .unit_weight
            .map(|weight| (weight * KG_M3_TO_LB_FT3 * 100.0).round() / 100.0);
    }
    let mut records = Payloads::new();
    let mut attributes = Overrides::new();
    grain_data(&input, &mut records)?;
    bed_data(&input, &mut records)?;
    for name in ["Layer Groups", "Layer Info", "Layer Names", "Thickness"] {
        records.remove(&format!("{BED}/{name}"));
    }
    loads(&input, &mut records, &mut attributes, AREA)?;
    selected_options(&input, &mut attributes);
    // Older 2D sediment XML uses -1 for the automatic partition setting.
    // 7.0.2 writes this legacy default as its nonpartitioned mode (0).
    if input.options.partition_method == -1 {
        attributes.insert(
            (
                format!("{OPTIONS}/AD Parameters"),
                "Partition Method".into(),
            ),
            floats([0.0]),
        );
    }
    plan_settings(&fs::read_to_string(&sources.plan)?, &mut attributes)?;
    let document = roxmltree::Document::parse(&xml)?;
    let parameters = document
        .descendants()
        .find(|node| node.has_tag_name("Hwang"))
        .ok_or_else(|| invalid("missing Weise cohesive parameters"))?;
    let settings = ["a", "b", "m", "n"].map(|key| -> R<f32> {
        Ok(parameters
            .attribute(key)
            .ok_or_else(|| invalid("missing Weise Hwang coefficient"))?
            .parse()?)
    });
    let hwang = settings.into_iter().collect::<R<Vec<_>>>()?;
    records.insert(
        format!("{OPTIONS}/Cohesive Parameters/Flocculation/Hwang"),
        floats(hwang.into_iter().chain([0.0; 8])),
    );
    records.insert(
        format!("{OPTIONS}/Cohesive Parameters/Global Parameters"),
        floats([NAN; 6].into_iter().chain([0.0; 12])),
    );
    let profile = serde_json::from_str(include_str!("weise_p01_sediment_schema.json"))?;
    append_records(enc, schema, &profile, records, attributes)
}
