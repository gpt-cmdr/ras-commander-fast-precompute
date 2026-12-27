//! Fixed-width legacy records for the pinned synthetic-reach fixtures.
//!
//! The two-dimensional event conditions and pipe hydraulics are carried by
//! the plan HDF. The legacy boundary file drives a synthetic reach. Those
//! synthetic flows and defaults are versioned profile values.

use crate::{
    R,
    davis_hdf::DavisRelease,
    event_date,
    geometry_source::{compound, trim_field},
    invalid, parse_dates,
    same_area::{DssRules, Profile as AreaProfile},
    sidecar::Sidecars,
    source::ProjectSources,
    value,
};
use hdf5_reader::{Dataset, Hdf5File};
use std::{fs, path::Path};

const PREPROCESS: &str = "/Geometry/GeomPreprocess";

struct Table {
    dataset: Dataset,
    bytes: Vec<u8>,
    width: usize,
}

impl Table {
    fn read(file: &Hdf5File, name: &str) -> R<Self> {
        let dataset = file.dataset(name)?;
        let width = dataset.raw_element_size()?;
        let bytes = dataset.read_raw_bytes()?;
        if width == 0 || !bytes.len().is_multiple_of(width) {
            return Err(invalid(&format!("inconsistent Davis geometry table {name}")).into());
        }
        Ok(Self {
            dataset,
            bytes,
            width,
        })
    }

    fn field(&self, row: usize, field: &str) -> R<&str> {
        let (_, index, width) = compound(&self.dataset, field)?;
        let row = self
            .bytes
            .chunks_exact(self.width)
            .nth(row)
            .ok_or_else(|| invalid("Davis geometry row out of range"))?;
        trim_field(&row[index..index + width])
    }

    fn len(&self) -> usize {
        self.bytes.len() / self.width
    }
}

fn numeric(raw: &str) -> R<String> {
    let value: f64 = raw.parse()?;
    if !value.is_finite() || raw.len() > 8 {
        return Err(invalid("Davis sidecar number exceeds its fixed-width field").into());
    }
    if value == 0.0 {
        return Ok("0".to_owned());
    }
    Ok(match raw.strip_prefix("0.") {
        Some(fraction) => format!(".{fraction}"),
        None => raw.to_owned(),
    })
}

fn plan_number(plan: &str, key: &str) -> R<String> {
    numeric(value(plan, key)?)
}

fn serialize(lines: Vec<String>) -> Vec<u8> {
    (lines.join("\r\n") + "\r\n").into_bytes()
}

struct BoundaryLayout {
    reach_start: usize,
    area_count: usize,
    hydrograph_count: usize,
    wa2: bool,
    banner: &'static str,
    set_switch: bool,
}

fn boundary(
    project_title: &str,
    project_name: &str,
    plan: &str,
    nodes: &Table,
    layout: BoundaryLayout,
) -> R<Vec<u8>> {
    let BoundaryLayout {
        reach_start,
        area_count,
        hydrograph_count,
        wa2,
        banner,
        set_switch,
    } = layout;
    let title = value(plan, "Plan Title")?;
    let short = value(plan, "Short Identifier")?;
    let compute = value(plan, "Computation Interval")?;
    let profile = value(plan, "Instantaneous Interval")?;
    let hydrograph = value(plan, "Output Interval")?;
    let (start, end) = parse_dates(plan)?;
    let river = nodes.field(reach_start - 1, "River")?;
    let reach = nodes.field(reach_start - 1, "Reach")?;
    let station = nodes.field(reach_start - 1, "Station")?;
    let theta = plan_number(plan, "UNET Theta")?;
    let theta_warmup = plan_number(plan, "UNET Theta Warmup")?;
    let friction = plan_number(plan, "Unsteady Friction Slope Method")?;
    let iterations = plan_number(plan, "UNET MxIter")?;
    let unimproved = plan_number(plan, "UNET Max Iter WO Improvement")?;
    let warmup_steps = plan_number(plan, "UNET MaxInSteps")?;
    let abort_z = plan_number(plan, "UNET DZMax Abort")?;
    let dz = plan_number(plan, "UNET ZTol")?;
    let dzsa = plan_number(plan, "UNET ZSATol")?;
    let weir = plan_number(plan, "UNET WFStab")?;
    let spillway = plan_number(plan, "UNET SFStab")?;
    let dss = plan_number(plan, "UNET DSS MLevel")?;
    let froude_power = plan_number(plan, "UNET Froude Power")?;
    let froude_limit = plan_number(plan, "UNET Froude Limit")?;
    let warmup_number = plan_number(plan, "UNET DtIC")?;
    let warmup_interval = if wa2 {
        value(plan, "UNET DtIC")?
    } else {
        &warmup_number
    };
    // These two positional switches are pinned to the observed legacy
    // synthetic-reach layouts. Their field names remain unverified. The 7.0.1
    // same-area layout sets them; the 7.0.2 same-area capture clears them.
    // The 6.6 WA3 capture clears both, and WA5 sets both.
    let layout_switch = if set_switch { "       T" } else { "       F" };
    let froude = if wa2 {
        match value(plan, "UNET Froude Reduction")? {
            "True" => 'T',
            "False" => 'F',
            _ => return Err(invalid("invalid Froude reduction flag").into()),
        }
    } else {
        'F'
    };
    let mut lines = [
        banner,
        "       1       1       0       0",
        "       0       0",
        layout_switch,
        "       1",
        "Initial Conditions Flow Information",
        "       1        Initial Profile",
        &format!(" 3.1E+38{reach_start:>8}"),
        "Flow and Seasonal Roughness Flag (plan)",
        "       F       F",
        "       2       0       0",
        // Synthetic reach closure slope. The real DS Normal 0.003 slope is
        // stored under /Event Conditions in the plan HDF.
        "       3       0    .001",
    ]
    .map(str::to_owned)
    .to_vec();
    // One unset initial elevation per authored storage area. The remaining
    // positional values are stable for this pinned synthetic-reach profile.
    lines.extend(std::iter::repeat_n(" 3.1E+38".to_owned(), area_count));
    lines.extend([
        "       1       1       0       0",
        "       0       0",
        layout_switch,
        "Project Title, Plan Title and Plan ShortID",
        project_title,
        title,
        &format!("{short:<64}"),
        "Job Control Information",
        &format!("  Computation Interval  = {compute}"),
        &format!("  Warmup Interval       =  {warmup_interval} "),
        &format!("  Instantaneous Profile = {profile}"),
        &format!("  Hydrograph Interval   = {hydrograph}"),
        &format!("  Theta Simulation      = {theta:>8}"),
        &format!("  Theta Warmup          = {theta_warmup:>8}"),
        &format!("  Friction Slope Method = {friction:>8}"),
        &format!("  Maximum Iterations    = {iterations:>8}"),
        &format!("  Max Iter WOImprovement= {unimproved:>8}"),
        &format!("  Number Warmup Steps   = {warmup_steps:>8}"),
        &format!("  Abort DZ Tolerance    = {abort_z:>8}"),
        &format!("  DZ Tolerance          = {dz:>8}"),
        &format!("  DZSA Tolerance        = {dzsa:>8}"),
        "  DQ Tolerance          =  3.1E+38",
        &format!("  Weir Flow Stability   = {weir:>8}"),
        &format!("  Spillway Stability    = {spillway:>8}"),
        "  Write Restart File    =        F       F",
        "  Echo Input TS         =        F",
        "  Echo Parameters       =        F",
        "  Echo Output TS        =        F",
        &format!("  DSS Message Level     = {dss:>8}"),
        "  Write HDF5 File       =        T",
        "  Write DSS File        =        T",
        &format!("{project_name}.dss"),
        "Computational Time Window",
        &format!("  Start Date/Time       = {}", event_date(start)),
        &format!("  End Date/Time         = {}", event_date(end)),
        "Initial Conditions (use restart file?)",
        "       F",
        "Log File Information",
        "       T-3.4E+38 3.4E+38",
        "Computation Level Output",
        &format!("       F-3.4E+38 3.4E+38       F       F       F       F       F       F       F       F       F{hydrograph:>8}"),
        "Mixed Flow - Acceleration term reduction based on Froude number",
        &format!("       {froude}{froude_power:>8}{froude_limit:>8}       1"),
        "Number of Gate Groups and Internal Boundaries with Gates",
        "       0       0       0       0",
        "Breach Data",
        "       0",
        "Hydrograph Data",
        &format!("{hydrograph_count:>8}"),
        "       F       F       T       F       F               F",
        &format!("Upstream Flow Hydrograph - River: {river}  Reach: {reach}  RS: {station}"),
        "       2",
        "       0     100    8760     100",
        " 3.4E+38",
        "       F       F       F       T       F",
        "Downstream Normal Depth",
        "    .001",
        "Internal Observed Stage/Flow Boundaries",
        "       0",
        "Ground Water Interflows",
        "       0",
        "Old River Diversions",
        "       F",
        "Lateral Inflows, Ungaged Lateral Inflows, Outlet TS, and Observed DSS",
        "       0       0       0       0",
        "Stage and Flow Boundary and Ungaged Areas",
        "       0       0",
        "Time Slicing Parameters",
        "       F",
        "HYDROGRAPH LOCATIONS",
        " 0 ",
        "Rules (number of rule sets, number of lookbacks, number of tables)",
        "       0       0       0",
        "Extra Commands",
        "       0",
    ].map(str::to_owned));
    Ok(serialize(lines))
}

fn area_records(geometry: &str) -> R<Vec<String>> {
    let mut lines = Vec::new();
    for area in geometry.split("\nStorage Area=").skip(1) {
        let name = area
            .split_once(',')
            .ok_or_else(|| invalid("missing Davis area name"))?
            .0
            .trim();
        let count = value(area, "Storage Area Surface Line")?.parse::<usize>()?;
        if value(area, "Storage Area Is2D")? != "-1" || name.len() > 16 || !name.is_ascii() {
            return Err(invalid("unsupported Davis storage area").into());
        }
        lines.push(format!("SA     8{empty:56}{name:<16}", empty = ""));
        lines.push(format!("       0       0       0{count:>8}       T"));
    }
    Ok(lines)
}

fn pump_records(file: &Hdf5File, geometry: &str, nodes: &Table) -> R<Vec<String>> {
    let station = Table::read(file, "/Geometry/Pump Stations/Attributes")?;
    let pipes = Table::read(file, "/Geometry/Pipe Nodes/Attributes")?;
    let name = station.field(0, "Name")?;
    let inlet = station.field(0, "Inlet Pipe Node")?;
    let outlet = station.field(0, "Outlet SA/2D")?;
    let authored_name = value(geometry, "Pump Station")?
        .split(',')
        .next()
        .unwrap_or_default()
        .trim();
    if station.len() != 1 || name != authored_name {
        return Err(invalid("expected the single compiled Davis pump station").into());
    }

    let mut inlet_id = None;
    for row in 0..pipes.len() {
        let node = pipes.field(row, "Name")?;
        let system = pipes.field(row, "System Name")?;
        if format!("{system} [{node}]") == inlet && inlet_id.replace(row).is_some() {
            return Err(invalid("ambiguous Davis pump inlet").into());
        }
    }
    let inlet_id = inlet_id.ok_or_else(|| invalid("missing Davis pump inlet"))?;
    let inlet_record = inlet_id + 1;
    let mut outlet_id = None;
    for row in 0..nodes.len() {
        if nodes.field(row, "Name")? == outlet
            && nodes.field(row, "Type")? == "2D Area"
            && outlet_id.replace(row + 1).is_some()
        {
            return Err(invalid("ambiguous Davis pump outlet").into());
        }
    }
    let outlet_id = outlet_id.ok_or_else(|| invalid("missing Davis pump outlet"))?;

    let group: Vec<_> = value(geometry, "Pump Station Group")?
        .split(',')
        .map(str::trim)
        .collect();
    let [group_name, "False", startup, "", _] = group.as_slice() else {
        return Err(invalid("unsupported Davis pump group settings").into());
    };
    let startup = numeric(startup)?;
    let pump: Vec<_> = value(geometry, "Pump Station Group Pump")?
        .split(',')
        .map(str::trim)
        .collect();
    let [pump_name, on, off] = pump.as_slice() else {
        return Err(invalid("unsupported Davis pump start/stop settings").into());
    };
    let (on, off) = (numeric(on)?, numeric(off)?);
    let (_, hq) = geometry
        .split_once("\nPump Station Group HQ=")
        .ok_or_else(|| invalid("missing Davis pump ratings"))?;
    let mut hq = hq.lines();
    let count = hq
        .next()
        .ok_or_else(|| invalid("missing Davis pump rating count"))?
        .trim()
        .parse::<usize>()?;
    let fields: Vec<_> = hq
        .take_while(|line| !line.trim().is_empty())
        .flat_map(str::split_whitespace)
        .map(numeric)
        .collect::<R<_>>()?;
    let (pairs, remainder) = fields.as_chunks::<2>();
    if !remainder.is_empty() || pairs.len() != count {
        return Err(invalid("invalid Davis pump rating count").into());
    }
    // The native outlet/reference fields for this inlet type repeat the
    // one-based pipe inlet id. Unbound reference fields use -1.
    let mut lines = vec![
        format!("Pump  12{empty:56}{name:<16}", empty = ""),
        format!(
            "       1{inlet_record:>8}{outlet_id:>8}{inlet_record:>8}{empty:24}       F    .001 3.1E+38       F{inlet_id:>8}      -1      -1",
            empty = ""
        ),
        "Section - Pump Group Data".to_owned(),
        format!("{group_name:<16}       1{count:>8}       F       F{startup:>8}        "),
    ];
    for row in pairs.chunks(5) {
        // Source is head/discharge. The execution sidecar stores discharge/head.
        let packed = row
            .iter()
            .map(|[head, discharge]| format!("{discharge:>8}{head:>8}"))
            .collect::<String>();
        lines.push(packed);
    }
    lines.push(format!("{pump_name:<16}{on:>8}{off:>8}"));
    Ok(lines)
}

struct ReachLayout {
    first: usize,
    areas: Vec<String>,
    include_pump: bool,
    release: DavisRelease,
}

fn execution(
    file: &Hdf5File,
    project: &[u8],
    plan: &str,
    geometry: &str,
    nodes: &Table,
    layout: ReachLayout,
) -> R<Vec<u8>> {
    let ReachLayout {
        first,
        areas,
        include_pump,
        release,
    } = layout;
    let area_count = areas.len() / 2;
    let total_nodes = nodes.len();
    let pump_count = usize::from(include_pump);
    let last = first + 1;
    let short = value(plan, "Short Identifier")?;
    let river = nodes.field(first - 1, "River")?;
    let lengths = file
        .dataset(&format!("{PREPROCESS}/XSEC Properties/SLGCH"))?
        .read_array::<f32>()?;
    if lengths.len() != 2 {
        return Err(invalid("expected two synthetic Davis cross sections").into());
    }
    let (reach_flags, loss_sections, section_controls) = match release {
        DavisRelease::V701 => (
            "       T       T",
            vec![
                format!("       0       0{first:>8}"),
                "Section - Expansion and Contraction Coefficients (Unsteady)".to_owned(),
                "       2".to_owned(),
                "       0       0       0       0".to_owned(),
                "Section - Minor Loss Coefficients (Geometry)".to_owned(),
                "       2".to_owned(),
                "       0       0".to_owned(),
            ],
            vec![
                "       0       0       0       0       F       F       0     100       F       F       0       0       0       0".to_owned(),
                "       1       0       F".to_owned(),
                "       0     100       0".to_owned(),
                "       0       T".to_owned(),
                "       0       0       0".to_owned(),
            ],
        ),
        DavisRelease::V702 => {
            // The same 7.0.2 synthetic reach layout is used by Ether Hollow.
            // The sidecar orders the authored coefficients contraction first.
            let defaults = project
                .split(|byte| *byte == b'\n')
                .find_map(|line| line.strip_prefix(b"Default Exp/Contr="))
                .unwrap_or(b"0.3,0.1");
            let defaults = std::str::from_utf8(defaults)?;
            let (expansion, contraction) = defaults
                .split_once(',')
                .ok_or_else(|| invalid("expected project expansion and contraction coefficients"))?;
            let loss_number = |raw: &str| -> R<String> {
                let raw = raw.trim();
                if !(0.0..=1.0).contains(&raw.parse::<f64>()?) {
                    return Err(invalid("project loss coefficient is outside the qualified range").into());
                }
                numeric(raw)
            };
            let expansion = loss_number(expansion)?;
            let contraction = loss_number(contraction)?;
            (
                "       F       F",
                vec![format!("{contraction:>8}{expansion:>8}{first:>8}")],
                vec![
                    format!("{blank:32}       F       F       0     100       F       F{contraction:>8}{expansion:>8}{blank:16}", blank = ""),
                    "       0       0       F".to_owned(),
                    "       0       F".to_owned(),
                ],
            )
        }
    };
    let mut lines = [
        release.banner(),
        "Section - Arrays Sizes",
        &format!("{short:<64}"),
        "       1       1       0       2       8       F",
        &format!("{total_nodes:>8}{total_nodes:>8}       0       0       0       0       0       0"),
        &format!("       0       0       0       F       T       0       0       0{area_count:>8}       0       0       0"),
        &format!("       0       0       F       F       0{pump_count:>8}       0       F       0       0       F"),
        "       0",
        &format!("       1       1       0       F       T       F       0{total_nodes:>8}      30{reach_flags}       F       0"),
        "       0     .01       F     .01      20      .3     .01       T       5       T       F",
        "Section - Expansion and Contraction Coefficients",
    ].map(str::to_owned).to_vec();
    lines.extend(loss_sections);
    lines.extend(
        [
            "Section - Job Control",
            "       1       1       1       F       F       1",
            "Section - Junction Information",
            "Section - Reach Boundaries",
            &format!("       T       T{first:>8}{last:>8}        {river:<16}       F       F"),
            "Section - Encroachment Data",
            "Section - Observed Water Surface Data",
            "Section - Roughness Change Factors",
            "Section - Breach Data",
            "Section - Storage Area Data",
        ]
        .map(str::to_owned),
    );
    lines.extend(areas);
    lines.push("Section - Storage Area Connection Data".to_owned());
    lines.push("Section - Pump Station Data".to_owned());
    if include_pump {
        lines.extend(pump_records(file, geometry, nodes)?);
    }
    lines.push("Section - River Reach Data".to_owned());
    for (offset, length) in lengths.iter().enumerate() {
        let reach = nodes.field(first + offset - 1, "Reach")?;
        let station = nodes.field(first + offset - 1, "Station")?;
        let length = if *length == 0.0 {
            String::new()
        } else {
            length.to_string()
        };
        // Synthetic cross sections share the same default section template
        // (four points, Manning n and tabulation settings) as Ether Hollow.
        lines.push(format!(
            "NODE   1{reach:<16}{station:<16}{length:>8}{empty:8}       0{empty:48}",
            empty = ""
        ));
        lines.extend(
            [
                "       1       F",
                "       4",
                "       0      10       0       0     100       0     100      10",
                "Section - XS Manning's/Roughness Data",
                "       1       F       F       0",
                "       0     .03",
            ]
            .map(str::to_owned),
        );
        lines.extend(section_controls.iter().cloned());
        lines.push("      .5     .47      20".to_owned());
    }
    Ok(serialize(lines))
}

pub(crate) enum Profile {
    Davis(DavisRelease),
    #[cfg(feature = "dss")]
    Klawitter {
        dss_hydrographs: usize,
        release: DavisRelease,
    },
}

pub(crate) fn compile_synthetic_reach(
    project_path: &Path,
    plan_path: &Path,
    geometry_path: &Path,
    geometry_hdf: &Path,
    profile: Profile,
) -> R<Sidecars> {
    // Klawitter's plotting selections contain a Windows-1252 separator. The
    // title used by the legacy format is ASCII in both pinned projects.
    let project = fs::read(project_path)?;
    let title = project
        .split(|byte| *byte == b'\n')
        .find_map(|line| line.strip_prefix(b"Proj Title="))
        .ok_or_else(|| invalid("missing project title"))?;
    if !title.is_ascii() {
        return Err(invalid("expected an ASCII project title").into());
    }
    let title = std::str::from_utf8(title)?.trim();
    let plan = fs::read_to_string(plan_path)?;
    let geometry = fs::read_to_string(geometry_path)?;
    let file = Hdf5File::open(geometry_hdf)?;
    let nodes = Table::read(&file, &format!("{PREPROCESS}/Node Info/Node Attributes"))?;
    let project_name = project_path
        .file_stem()
        .and_then(|name| name.to_str())
        .ok_or_else(|| invalid("invalid project basename"))?;
    let mut reaches = Vec::new();
    for index in 0..nodes.len() {
        if nodes.field(index, "Type")? == "Cross Section" {
            reaches.push(index + 1);
        }
    }
    let [first, second] = reaches.as_slice() else {
        return Err(invalid("expected two synthetic reach nodes").into());
    };
    if second != &(first + 1) || *first < 2 {
        return Err(invalid("expected contiguous synthetic reach nodes").into());
    }
    let areas = area_records(&geometry)?;
    let area_count = areas.len() / 2;
    let (include_pump, hydrograph_count, release) = match profile {
        Profile::Davis(release) => (true, 2, release),
        // Native Klawitter counts the area hydrographs alongside the synthetic
        // upstream inflow. The area payloads remain exclusively in the HDF.
        #[cfg(feature = "dss")]
        Profile::Klawitter {
            dss_hydrographs,
            release,
        } => (false, dss_hydrographs + 1, release),
    };
    Ok(Sidecars {
        boundary: boundary(
            title,
            project_name,
            &plan,
            &nodes,
            BoundaryLayout {
                reach_start: *first,
                area_count,
                hydrograph_count,
                wa2: false,
                banner: release.banner(),
                set_switch: false,
            },
        )?,
        execution: execution(
            &file,
            &project,
            &plan,
            &geometry,
            &nodes,
            ReachLayout {
                first: *first,
                areas,
                include_pump,
                release,
            },
        )?,
    })
}

pub(crate) fn compile_for(sources: &ProjectSources, release: DavisRelease) -> R<Sidecars> {
    compile_synthetic_reach(
        &sources.project,
        &sources.plan,
        &sources.geometry,
        &sources.geometry_hdf,
        Profile::Davis(release),
    )
}

/// In the two gridded Texas events, rain is meteorology and normal
/// depths are scalar conditions. Only an active DSS discharge adds to
/// the synthetic upstream hydrograph count.
fn texas_inventory(flow: &str, area: &str) -> R<(usize, usize)> {
    let mut normal_depths = 0;
    let mut hydrographs = 1;
    let mut labels = std::collections::BTreeSet::new();
    for block in flow.split("\nBoundary Location=").skip(1) {
        let fields: Vec<_> = block
            .lines()
            .next()
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .collect();
        let ["", "", "", "", "", location, "", label, ""] = fields.as_slice() else {
            return Err(invalid("invalid 6.6 Texas boundary location").into());
        };
        if *location != area || label.is_empty() || !labels.insert(*label) {
            return Err(invalid("unexpected or duplicate 6.6 Texas boundary").into());
        }
        if let Ok(slope) = value(block, "Friction Slope") {
            let slope = slope
                .strip_suffix(",0")
                .ok_or_else(|| invalid("unsupported Texas slope flags"))?
                .parse::<f32>()?;
            if !slope.is_finite() || slope <= 0. {
                return Err(invalid("invalid Texas normal depth").into());
            }
            normal_depths += 1;
        } else if *label == "Inflow_from_UPGU2"
            && value(block, "Use DSS")? == "True"
            && value(block, "Flow Hydrograph")? == "0"
            && !value(block, "DSS File")?.is_empty()
            && !value(block, "DSS Path")?.is_empty()
        {
            hydrographs += 1;
        } else {
            return Err(invalid("unexpected Texas flow record").into());
        }
    }
    Ok((normal_depths, hydrographs))
}

/// The 6.6 single-area Texas plans have no connections. All actual rain,
/// boundary ordinates and face bindings are produced in the event HDF.
pub(crate) fn texas_66(
    sources: &ProjectSources,
    area: &str,
    normal_depths: usize,
    dss_inflow: bool,
) -> R<Sidecars> {
    use crate::sidecar::{EtherRelease, synthetic_execution};
    use crate::source::read_ras_text;
    let project_name = sources
        .project
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or_else(|| invalid("invalid Texas project name"))?;
    let project = read_ras_text(&sources.project)?;
    let plan = read_ras_text(&sources.plan)?;
    let flow = read_ras_text(&sources.unsteady)?;
    let geometry = read_ras_text(&sources.geometry)?;
    let short = value(&plan, "Short Identifier")?;
    if !sources.english
        || sources.sediment_active
        || sources.gridded_dss.is_none()
        || sources.geometry_number != "01"
        || sources.unsteady.extension().and_then(|s| s.to_str()) != Some("u01")
        || short.is_empty()
        || !short.is_ascii()
        || short.len() > 64
        || value(&flow, "Use Restart")? != "0"
        || value(&geometry, "Storage Area")?
            .split(',')
            .next()
            .map(str::trim)
            != Some(area)
        || geometry
            .lines()
            .any(|l| l.starts_with("Connection=") || l.starts_with("River Reach="))
    {
        return Err(invalid("unsupported Texas single-area plan").into());
    }
    let (count, hydrograph_count) = texas_inventory(&flow, area)?;
    if count != normal_depths || hydrograph_count != 1 + usize::from(dss_inflow) {
        return Err(invalid("unexpected Texas boundary inventory").into());
    }
    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let nodes = Table::read(&file, &format!("{PREPROCESS}/Node Info/Node Attributes"))?;
    if nodes.len() != 3 || nodes.field(0, "Type")? != "2D Area" || nodes.field(0, "Name")? != area {
        return Err(invalid("expected one compiled Texas area and two sections").into());
    }
    for (row, station) in [(1, "100"), (2, "0")] {
        if nodes.field(row, "Type")? != "Cross Section"
            || nodes.field(row, "River")? != "Fake River"
            || nodes.field(row, "Reach")? != "Fake Reach"
            || nodes.field(row, "Station")? != station
        {
            return Err(invalid("unexpected Texas synthetic reach").into());
        }
    }
    let records = area_records(&geometry)?;
    let [name, surface] = records.as_slice() else {
        return Err(invalid("expected a single Texas area").into());
    };
    let wfx = plan_number(&plan, "UNET WFX")?;
    let sfx = plan_number(&plan, "UNET SFX")?;
    let execution = synthetic_execution(
        short,
        [name, surface],
        EtherRelease::V701,
        ("0", "0"),
        &format!("       1{wfx:>8}{sfx:>8}       F       F       1"),
    )
    .map_err(|e| invalid(&e))?;
    Ok(Sidecars {
        boundary: boundary(
            value(&project, "Proj Title")?,
            project_name,
            &plan,
            &nodes,
            BoundaryLayout {
                reach_start: 2,
                area_count: 1,
                hydrograph_count,
                wa2: true,
                banner: crate::same_area::Release::V66.banner(),
                set_switch: false,
            },
        )?,
        execution,
    })
}

/// Encode the same-area p01 boundary sidecar using its authored plan and refreshed
/// geometry. The 2D forcing ordinates belong to the event HDF.
pub(crate) fn wa2_boundary(sources: &ProjectSources, profile: &AreaProfile) -> R<Vec<u8>> {
    if !sources.english
        || sources.sediment_active
        || sources.plan_number != "01"
        || sources.geometry_number != "01"
        || sources.project.file_name().and_then(|name| name.to_str()) != Some(profile.project_file)
        || sources.unsteady.extension().and_then(|name| name.to_str()) != Some("u01")
    {
        return Err(invalid(&format!(
            "expected the {} p01/g01/u01 synthetic-reach profile",
            profile.name
        ))
        .into());
    }
    let project_name = sources
        .project
        .file_stem()
        .and_then(|name| name.to_str())
        .ok_or_else(|| invalid("invalid project name"))?;
    let project = fs::read_to_string(&sources.project)?;
    let plan = fs::read_to_string(&sources.plan)?;
    let flow = fs::read_to_string(&sources.unsteady)?;
    let geometry = fs::read_to_string(&sources.geometry)?;
    let title = value(&project, "Proj Title")?;
    if profile.area.is_some_and(|area| title != area)
        || value(&plan, "Short Identifier")?.len() > 64
        || value(&flow, "Use Restart")? != "0"
        || area_records(&geometry)?.len() != 2
        || geometry
            .lines()
            .any(|line| line.starts_with("River Reach="))
    {
        return Err(invalid("unsupported boundary scaffolding").into());
    }
    let mut hydrograph_count = 1; // Synthetic upstream boundary.
    let mut normal_depths = 0;
    let mut inline_count = 0;
    for record in flow.split("\nBoundary Location=").skip(1) {
        if let Ok(slope) = value(record, "Friction Slope") {
            if !slope.parse::<f64>()?.is_finite() {
                return Err(invalid("invalid normal depth").into());
            }
            normal_depths += 1;
        } else if matches!(profile.dss, DssRules::LegacyWa5)
            && value(record, "Use DSS")? == "False"
            && value(record, "Flow Hydrograph")? == "300"
        {
            inline_count += 1;
            hydrograph_count += 1;
        } else if value(record, "Use DSS")? == "True"
            && (value(record, "Flow Hydrograph").ok() == Some("0")
                || value(record, "Precipitation Hydrograph").ok() == Some("0"))
        {
            hydrograph_count += 1;
        } else {
            return Err(invalid("unsupported boundary record").into());
        }
    }
    let hydrographs_admitted = match profile.dss {
        DssRules::Fixed => hydrograph_count == 3,
        DssRules::LegacyWa5 => hydrograph_count == 12 && inline_count == 10,
        // The synthetic upstream boundary, a precipitation excess and an optional discharge.
        DssRules::AnyInterval => (2..=3).contains(&hydrograph_count),
    };
    if !hydrographs_admitted
        || profile
            .normal_depths
            .is_some_and(|count| count != normal_depths)
    {
        return Err(invalid("unsupported boundary inventory").into());
    }

    let file = Hdf5File::open(&sources.geometry_hdf)?;
    let nodes = Table::read(&file, &format!("{PREPROCESS}/Node Info/Node Attributes"))?;
    let mut reaches = Vec::new();
    for index in 0..nodes.len() {
        if nodes.field(index, "Type")? == "Cross Section" {
            reaches.push(index);
        }
    }
    let [first, second] = reaches.as_slice() else {
        return Err(invalid("expected the two synthetic reach nodes").into());
    };
    if second != &(first + 1)
        || nodes.field(*first, "River")? != "Fake River"
        || nodes.field(*first, "Reach")? != "Fake Reach"
        || nodes.field(*first, "Station")? != "100"
    {
        return Err(invalid("unexpected synthetic reach topology").into());
    }
    boundary(
        title,
        project_name,
        &plan,
        &nodes,
        BoundaryLayout {
            reach_start: *first + 1,
            area_count: 1,
            hydrograph_count,
            wa2: true,
            banner: profile.release.banner(),
            set_switch: if profile.release == crate::same_area::Release::V66 {
                matches!(profile.dss, DssRules::LegacyWa5)
            } else {
                profile.release.davis() == DavisRelease::V701
            },
        },
    )
}

#[cfg(test)]
mod texas_tests {
    use super::*;
    #[test]
    fn texas_gridded_rain_and_normal_depths_are_not_hydrographs() -> R<()> {
        let source = "Use Restart=0\nBoundary Location=,,,,,A,,Outlet,\nFriction Slope=0.002,0\nMet BC=Precipitation|Mode=Gridded\n";
        assert_eq!(texas_inventory(source, "A")?, (1, 1));
        let inflow = "Boundary Location=,,,,,A,,Inflow_from_UPGU2,\nFlow Hydrograph=0\nUse DSS=True\nDSS File=q.dss\nDSS Path=/A/B/FLOW/D/E/F/\n";
        assert_eq!(texas_inventory(&format!("{source}{inflow}"), "A")?, (1, 2));
        assert!(texas_inventory(&format!("{source}{source}"), "A").is_err());
        assert!(
            texas_inventory(&format!("{source}{inflow}").replace("True", "False"), "A").is_err()
        );
        Ok(())
    }
    #[test]
    fn texas_rejects_unknown_area_and_slope_flags() {
        let source = "Use Restart=0\nBoundary Location=,,,,,A,,Outlet,\nFriction Slope=0.002,0\n";
        assert!(texas_inventory(source, "B").is_err());
        for slope in ["NaN,0", "0.002,1", "0,0", "-1,0", "0.002"] {
            assert!(texas_inventory(&source.replace("0.002,0", slope), "A").is_err());
        }
    }
}
