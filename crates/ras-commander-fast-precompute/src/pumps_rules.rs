//! Serialize the pump and inline-gate rule cards supported by the stock plans.

use crate::{
    R, invalid,
    pumps_plan::{Location, Nodes, fields, records},
    stock_1d_execution::{columns, numeric},
};
use std::{collections::HashMap, fmt::Write};

fn parameters(text: &str) -> HashMap<&str, &str> {
    text.split(',')
        .filter_map(|field| field.split_once('='))
        .map(|(key, value)| (key.trim(), value.trim()))
        .collect()
}

fn flag(active: bool) -> &'static str {
    if active { "T" } else { "F" }
}

struct Operation<'a> {
    row: usize,
    kind: u8,
    params: HashMap<&'a str, &'a str>,
    expressions: Vec<HashMap<&'a str, &'a str>>,
    table: Option<RuleTable<'a>>,
}

impl<'a> Operation<'a> {
    fn param(&self, key: &str) -> &'a str {
        self.params.get(key).copied().unwrap_or("")
    }

    fn branch(&self) -> R<Option<u8>> {
        if self.kind != 4 {
            return Ok(None);
        }
        let tag = self.param("Branch Type").parse()?;
        if !matches!(tag, 0 | 1 | 2 | 3 | 4 | 5) {
            return Err(invalid("unsupported stock pump rule branch").into());
        }
        Ok(Some(tag))
    }
}

struct RuleTable<'a> {
    columns: usize,
    rows: usize,
    values: Vec<Vec<&'a str>>,
}

fn read_operations(body: &str) -> R<Vec<Operation<'_>>> {
    let mut output: Vec<Operation<'_>> = Vec::new();
    let mut row = 0;
    let mut lines = body.lines();
    while let Some(line) = lines.next() {
        if let Some(input) = line.strip_prefix("Rule Operation=") {
            row += 1;
            let params = parameters(input);
            let kind = params
                .get("Type")
                .ok_or_else(|| invalid("missing pump rule operation type"))?
                .parse()?;
            if !matches!(
                (kind, params.get("Var Type").copied()),
                (1, Some("1" | "2")) | (0 | 2 | 3 | 4 | 5 | 6, Some("1"))
            ) {
                return Err(invalid("unsupported stock pump rule operation").into());
            }
            output.push(Operation {
                row,
                kind,
                params,
                expressions: Vec::new(),
                table: None,
            });
        } else if let Some(input) = line.strip_prefix("Rule Expression=") {
            if input.trim().is_empty() {
                if let Some(op) = output.last_mut().filter(|op| op.kind == 5) {
                    op.expressions.push(HashMap::new());
                }
                continue;
            }
            output
                .last_mut()
                .ok_or_else(|| invalid("unbound pump rule expression"))?
                .expressions
                .push(parameters(input));
        } else if let Some(input) = line.strip_prefix("Rule Table=") {
            let op = output
                .last_mut()
                .filter(|op| op.kind == 6 && op.table.is_none())
                .ok_or_else(|| invalid("unbound stock rule table"))?;
            let dimensions = fields(input);
            let [columns, rows] = dimensions.as_slice() else {
                return Err(invalid("invalid stock rule table dimensions").into());
            };
            let columns = columns.parse::<usize>()?;
            let rows = rows.parse::<usize>()?;
            if columns == 0 || rows == 0 {
                return Err(invalid("empty stock rule table").into());
            }
            let two_dimensional = match op.param("Table2D") {
                "-1" => true,
                "0" if rows == 1 => false,
                _ => return Err(invalid("unsupported stock rule table dimensionality").into()),
            };
            let mut widths = vec![columns];
            if two_dimensional {
                widths.push(rows);
            }
            widths.extend(std::iter::repeat_n(columns, rows));
            let mut values = Vec::new();
            for width in widths {
                let mut cells = Vec::new();
                for _ in 0..width.div_ceil(10) {
                    let row = lines
                        .next()
                        .ok_or_else(|| invalid("short stock rule table"))?;
                    cells.extend(
                        row.as_bytes()
                            .chunks_exact(8)
                            .map(|field| std::str::from_utf8(field).map(str::trim))
                            .collect::<Result<Vec<_>, _>>()?,
                    );
                }
                if cells.len() != width {
                    return Err(invalid("stock rule table column count mismatch").into());
                }
                values.push(cells);
            }
            op.table = Some(RuleTable {
                columns,
                rows,
                values,
            });
        }
    }
    output.retain(|op| op.kind != 0);
    Ok(output)
}

// Branch targets count executable rows only. The record label retains the source
// row number, including comments. A successful branch skips the following
// alternative clauses, while a false condition reaches the next one.
fn jump_targets(branches: &[Option<u8>], index: usize) -> R<(usize, usize)> {
    let following = if index + 1 < branches.len() {
        index + 2
    } else {
        0
    };
    let following_branch = branches.get(index + 1).copied().flatten();
    let target = |stop_at_alternate: bool| -> R<usize> {
        let mut depth = 0;
        for (position, branch) in branches.iter().enumerate().skip(index + 1) {
            match branch {
                Some(0 | 1) => depth += 1,
                Some(5) if depth == 0 => return Ok(position + 1),
                Some(5) => depth -= 1,
                Some(2 | 3 | 4) if depth == 0 && stop_at_alternate => return Ok(position + 1),
                _ => {}
            }
        }
        Err(invalid("stock rule branch has no matching End If").into())
    };
    match branches[index] {
        Some(0 | 1 | 2 | 3) => Ok((following, target(true)?)),
        None | Some(5) if matches!(following_branch, Some(2 | 3 | 4)) => {
            let close = target(false)?;
            Ok((close, close))
        }
        _ => Ok((following, following)),
    }
}

fn expression(
    out: &mut String,
    data: Option<&HashMap<&str, &str>>,
    variables: &HashMap<&str, usize>,
) -> R<()> {
    let var = data.and_then(|parameters| parameters.get("Variable"));
    let constant = data.and_then(|parameters| parameters.get("Constant"));
    let coefficient = data
        .and_then(|parameters| parameters.get("Coefficient"))
        .copied();
    if let Some(value) = coefficient
        && !value.parse::<f32>()?.is_finite()
    {
        return Err(invalid("nonfinite stock rule coefficient").into());
    }
    let reference = var
        .map(|name| {
            variables
                .get(name)
                .copied()
                .ok_or_else(|| invalid("unknown pump rule variable"))
        })
        .transpose()?
        .unwrap_or(0);
    let literal = if let Some(value) = constant {
        if !value.parse::<f32>()?.is_finite() {
            return Err(invalid("nonfinite stock pump rule constant").into());
        }
        numeric(value)
    } else {
        ""
    };
    if data.is_some_and(|x| {
        x.keys()
            .any(|field| !matches!(*field, "Variable" | "Constant" | "Coefficient"))
    }) {
        return Err(invalid("unsupported stock pump expression operand").into());
    }
    out.push_str("Exprsn: ");
    columns(
        out,
        &[
            flag(coefficient.is_some()),
            numeric(coefficient.unwrap_or_default()),
            flag(var.is_some()),
            &reference.to_string(),
            "F",
            "0",
            "F",
            "",
            flag(constant.is_some()),
            literal,
        ],
    )
}

fn declaration(out: &mut String, op: &Operation<'_>, nodes: &Nodes) -> R<()> {
    let group = op.param("Sim Group");
    let function = op.param("Sim Function");
    let location = Location {
        river: op.param("River"),
        reach: op.param("Reach"),
        station: op.param("RS"),
    };
    let node = match (group, function) {
        ("Time", "Hour of Day" | "Minute of Hour" | "Day of Month") | ("Solution", "Time Step") => {
            0
        }
        ("Storage Areas", "WS Elevation" | "Net Inflow") => {
            nodes.named(op.param("SA"), "Storage Area")?
        }
        ("Cross Sections", "WS Elevation" | "Sediment Concentration" | "Flow") => {
            nodes.lookup(location, "Cross Section")?
        }
        ("Storage Area Connections", "Gate.Opening") => {
            nodes.named(op.param("Conn"), "SA Connection")?
        }
        ("Inline Structures", "Gate.Opening (target position)" | "Structure.Total Flow") => {
            nodes.lookup(location, "Inline Weir")?
        }
        _ => return Err(invalid("unsupported pump rule read operation").into()),
    };
    let instant = op.param("Time");
    if !matches!(instant, "1" | "2" | "5")
        || (instant == "2" && group != "Time")
        || !op.expressions.is_empty()
        || op.param("Var Name").is_empty()
    {
        return Err(invalid("unsupported stock pump rule variable initialization").into());
    }
    let gate = if function == "Structure.Total Flow" {
        ""
    } else {
        op.param("Gate")
    };
    writeln!(out, "{group:<64}{function:<64}{:>8}{node:>8}{gate:<80}", 0)?;
    columns(
        out,
        &[
            flag(instant == "1"),
            flag(instant == "2"),
            "F",
            "F",
            flag(instant == "5"),
            "F",
            "F",
            "F",
            op.param("LBStart"),
            op.param("LBEnd"),
        ],
    )
}

fn assignment(
    out: &mut String,
    op: &Operation<'_>,
    geometry: &str,
    variables: &HashMap<&str, usize>,
) -> R<()> {
    let group = op.param("Sim Group");
    let function = op.param("Sim Function");
    let pump = op.param("PumpName");
    let pump_group = op.param("PumpGroup");
    let gate = op.param("Gate");
    let valid = match (group, function) {
        ("Pump Stations", "Turn Pump On" | "Turn Pump Off" | "WSEL On") => {
            records(geometry, "Pump Station Group")
                .any(|row| fields(row).first() == Some(&pump_group))
                && records(geometry, "Pump Station Group Pump")
                    .any(|row| fields(row).first() == Some(&pump))
        }
        ("Pump Stations", "Station.Pump Flow Maximum") => pump_group.is_empty() && pump.is_empty(),
        (
            "Inline Structures",
            "Gate.Opening"
            | "Gate.Flow (Fixed)"
            | "Gate.Opening Rate"
            | "Gate.Closing Rate"
            | "Gate.Flow (Desired)"
            | "Structure.Total Flow (Fixed)",
        ) => geometry
            .lines()
            .zip(geometry.lines().skip(1))
            .any(|(header, row)| {
                header.starts_with("IW Gate Name Wd,")
                    && (gate.is_empty() || fields(row).first() == Some(&gate))
            }),
        ("Lateral Structures", "Structure.Total Flow (Fixed)") => gate.is_empty(),
        ("Lateral Structures", "Gate.Opening") => {
            gate.is_empty()
                && geometry
                    .lines()
                    .any(|row| row.starts_with("LW Gate Name Wd,"))
        }
        ("", "") => op.expressions.is_empty(),
        _ => false,
    };
    if !valid || op.expressions.len() > 1 {
        return Err(invalid("unsupported stock pump rule assignment").into());
    }
    write!(
        out,
        "{group:<64}{function:<64}{:>8}{:8}{:<16}",
        0,
        "",
        if group == "Inline Structures" {
            gate
        } else {
            pump_group
        }
    )?;
    if !pump.is_empty() {
        write!(out, "{pump:<16}")?;
    }
    out.push('\n');
    expression(out, op.expressions.first(), variables)
}

fn condition(out: &mut String, op: &Operation<'_>, variables: &HashMap<&str, usize>) -> R<()> {
    let comparisons = [op.param("BranchCompare1"), op.param("BranchCompare2")];
    let count = match op.expressions.len() {
        2 => 1,
        4 if comparisons[1] != "0" => 2,
        _ => return Err(invalid("unsupported stock rule condition terms").into()),
    };
    let or = match op.param("Branch Or") {
        "0" => "F",
        "-1" if count == 2 => "T",
        _ => return Err(invalid("invalid stock rule condition connective").into()),
    };
    columns(out, &[&(2 * count).to_string()])?;
    for (index, comparator) in comparisons.into_iter().take(count).enumerate() {
        if index == 1 {
            columns(out, &[or])?;
        }
        let symbol = match comparator {
            "1" => "<",
            "2" => "<=",
            "3" => ">",
            "4" => ">=",
            "5" => "=",
            "6" => "<>",
            _ => return Err(invalid("unsupported pump rule comparator").into()),
        };
        expression(out, Some(&op.expressions[2 * index]), variables)?;
        writeln!(
            out,
            "comp({symbol}){comparator:>width$}",
            width = 10 - symbol.len()
        )?;
        expression(out, Some(&op.expressions[2 * index + 1]), variables)?;
    }
    Ok(())
}

fn table(out: &mut String, op: &Operation<'_>, variables: &HashMap<&str, usize>) -> R<()> {
    let table = op
        .table
        .as_ref()
        .ok_or_else(|| invalid("missing stock rule table"))?;
    let dimensions = match op.param("Table2D") {
        "-1" => 2,
        "0" => 1,
        _ => return Err(invalid("unsupported stock rule table dimensions").into()),
    };
    if op.param("TableMode") != "1" || op.expressions.len() != dimensions {
        return Err(invalid("unsupported stock rule table operation").into());
    }
    columns(
        out,
        &[
            flag(dimensions == 2),
            "1",
            &table.columns.to_string(),
            &table.rows.to_string(),
            "0",
        ],
    )?;
    out.push_str("Table Data X\n");
    for row in table.values[0].chunks(10) {
        columns(out, row)?;
    }
    if dimensions == 2 {
        out.push_str("Table Data Y\n");
        for row in table.values[1].chunks(10) {
            columns(out, row)?;
        }
    }
    out.push_str("Table Data Values (by column)\n");
    for values in &table.values[dimensions..] {
        for row in values.chunks(10) {
            columns(out, row)?;
        }
    }
    for data in &op.expressions {
        expression(out, Some(data), variables)?;
    }
    Ok(())
}

pub(crate) fn append(out: &mut String, flow: &str, geometry: &str, nodes: &Nodes) -> R<()> {
    let rule_sets = flow
        .split("\nBoundary Location=")
        .skip(1)
        .filter(|block| records(block, "Rule Operation").next().is_some())
        .map(|block| {
            let (location, body) = block
                .split_once('\n')
                .ok_or_else(|| invalid("missing stock rule boundary location"))?;
            Ok((location, read_operations(body)?))
        })
        .collect::<R<Vec<_>>>()?;
    let lookbacks = rule_sets
        .iter()
        .flat_map(|(_, ops)| ops)
        .filter(|op| op.kind == 2 && op.param("Time") == "5")
        .count();
    let tables = rule_sets
        .iter()
        .flat_map(|(_, ops)| ops)
        .filter(|op| op.kind == 6)
        .count();
    out.push_str("Rules (number of rule sets, number of lookbacks, number of tables)\n");
    columns(
        out,
        &[
            &rule_sets.len().to_string(),
            &lookbacks.to_string(),
            &tables.to_string(),
        ],
    )?;
    for (where_, ops) in rule_sets {
        let parts = fields(where_);
        let anchor = if let Some(name) = parts.get(6).filter(|name| !name.is_empty()) {
            writeln!(out, "{name}")?;
            nodes.named(name, "")?
        } else {
            let place = Location::parse(where_)?;
            writeln!(out, "{} {} {}", place.river, place.reach, place.station)?;
            let lateral = ops
                .iter()
                .any(|op| op.kind == 3 && op.param("Sim Group") == "Lateral Structures");
            nodes.lookup(
                place,
                if lateral {
                    "Lateral Struct"
                } else {
                    "Inline Weir"
                },
            )?
        };
        let branches = ops.iter().map(Operation::branch).collect::<R<Vec<_>>>()?;
        columns(out, &[&anchor.to_string(), &ops.len().to_string()])?;
        let mut variables = HashMap::new();
        for (index, op) in ops.iter().enumerate() {
            let (next, alternate) = jump_targets(&branches, index)?;
            let name = op.param("Var Name");
            let condition_row = matches!(branches[index], Some(0 | 1 | 2 | 3));
            writeln!(
                out,
                "row:{:04}{next:>8}{alternate:>8}{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}{name}",
                op.row,
                flag(op.kind == 1),
                flag(op.kind == 2),
                flag(op.kind == 3),
                flag(condition_row),
                flag(op.kind == 5),
                flag(op.kind == 6)
            )?;
            match op.kind {
                1 => {
                    if name.is_empty() || variables.insert(name, index + 1).is_some() {
                        return Err(invalid("invalid stock rule user variable declaration").into());
                    }
                    if op.param("Var Type") == "2" {
                        let integer = op.param("Integer").parse::<i32>()?.to_string();
                        columns(out, &["F", "", "T", &integer, "F", "F"])?;
                    } else {
                        let real = op.param("Real");
                        if !real.is_empty() && !real.parse::<f32>()?.is_finite() {
                            return Err(invalid("nonfinite stock rule real variable").into());
                        }
                        columns(out, &["T", numeric(real), "F", "", "F", "F"])?;
                    }
                }
                2 => {
                    if variables.insert(name, index + 1).is_some() {
                        return Err(invalid("duplicate stock pump rule variable").into());
                    }
                    declaration(out, op, nodes)?;
                }
                3 => assignment(out, op, geometry, &variables)?,
                5 => {
                    let count = op.expressions.len();
                    if !(1..=4).contains(&count) {
                        return Err(invalid("invalid stock rule math operation").into());
                    }
                    let existing = match op.param("Use Existing") {
                        "-1" => *variables
                            .get(op.param("Existing Var"))
                            .ok_or_else(|| invalid("unknown existing stock rule variable"))?,
                        "" | "0" => 0,
                        _ => {
                            return Err(invalid("invalid existing stock rule variable flag").into());
                        }
                    };
                    if existing == 0 && (name.is_empty() || variables.contains_key(name)) {
                        return Err(invalid("invalid new stock rule math variable").into());
                    }
                    columns(out, &[&count.to_string(), &existing.to_string()])?;
                    expression(out, op.expressions.first(), &variables)?;
                    const OPERATORS: [&str; 3] =
                        ["MathOperator1", "MathOperator2", "MathOperator3"];
                    for (operand, key) in op.expressions.iter().skip(1).zip(OPERATORS) {
                        let operator = op.param(key).parse::<usize>()?;
                        if operator > 4 {
                            return Err(invalid("unsupported stock rule math operator").into());
                        }
                        let flags = [1, 2, 3, 4].map(|index| flag(index == operator));
                        columns(out, &flags)?;
                        expression(out, Some(operand), &variables)?;
                    }
                    if existing == 0 {
                        variables.insert(name, index + 1);
                    }
                }
                6 => {
                    table(out, op, &variables)?;
                    if name.is_empty() || variables.insert(name, index + 1).is_some() {
                        return Err(invalid("invalid stock rule table variable").into());
                    }
                }
                4 if condition_row => condition(out, op, &variables)?,
                4 if op.expressions.is_empty() => {}
                _ => return Err(invalid("malformed stock pump rule record").into()),
            }
        }
    }
    Ok(())
}
