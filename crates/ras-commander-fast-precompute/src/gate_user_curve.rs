//! Inline-structure gates that read their discharge from a user-defined curve set.
//!
//! A gate whose `Type` field is `4` has no gate equation. Its discharge comes from the
//! authored `IW Gate User Curve Set` block: a table of flow against headwater elevation
//! and gate opening. No fast-precompute route encoded this block before the Toro Negro
//! Upper profile.
//!
//! # Source layout (`.g##`, inside the inline-structure node)
//!
//! ```text
//! IW Gate Name Wd,H,Inv,GCoef,Exp_T,Exp_O,Exp_H,Type,WCoef,Is_Ogee,SpillHt,DesHd,#Openings
//! <name>,<Wd>,<H>,<Inv>,,0,1,0.5,4,3,0,,,<n>,0,<tol>,0,,<curve set name>,0,0,0,0
//!      <centerline stations: n fields of 8 columns>
//! IW Gate User Curve Set=<name>
//! IW Gate User Curve Set Headwater=<N>
//!      <N headwater elevations, 10 fields of 8 columns per line>
//! IW Gate User Curve Set Gate Opening=<M>
//!      <M gate openings, 10 fields per line>
//! IW Gate User Curve Set Flows
//!      <N lines of M flows, one line per headwater elevation>
//! ```
//!
//! # Execution record (`.x##`, after `Section - Gate Data`)
//!
//! Derived from the 2026-12-01 full native 7.0.2 run of ScienceBase Rio Toro Negro Upper
//! p05 (development reference only, not a qualified capture):
//!
//! | `.x01` record | Source |
//! | --- | --- |
//! | `Section - Gate Data`, then the name in 16 columns and eight 8-column fields | height `H`, width `Wd`, invert, the field after the opening count's initial value (`0.8`), `F`, opening count, `T`, `F` |
//! | `Section - User Defined Gate Curve Data` | replaces `Section - Hydraulic Gate Computation Data` |
//! | opening count `M`, headwater count `N` | `Gate Opening=` and `Headwater=` counts, in that order |
//! | the `M` openings | `Gate Opening` values |
//! | per headwater: its elevation, then its `M` flows | `Headwater` values and `Flows` rows |
//! | `Section - Gate Opening Data`: opening count, `H` | as the sluice-gate route (`contexp_execution`) |
//! | `Section - Gate Centerline Data`: opening count, the centerlines | as the other gate routes |
//!
//! The seventh field of the `Section - Gate Data` row is `T` for a user-curve gate; every
//! other gate route writes `F`. This is the one evidence point for it.
//!
//! The `.b##` record is the ordinary gate-opening time series; the curve set does not
//! appear in the boundary sidecar or the plan HDF.
use crate::{R, invalid, stock_1d_execution::columns, stock_1d_execution::numeric};
use std::fmt::Write;

const GATE_HEADER: &str =
    "IW Gate Name Wd,H,Inv,GCoef,Exp_T,Exp_O,Exp_H,Type,WCoef,Is_Ogee,SpillHt,DesHd,#Openings";
const SET: &str = "IW Gate User Curve Set";
const FIELD: usize = 8;
const PER_LINE: usize = 10;

/// The `Type` value HEC-RAS authors for a gate defined by a curve set.
const USER_CURVE_TYPE: &str = "4";

/// One authored curve set. Values keep their authored text so the execution record
/// reproduces the source digits.
#[derive(Debug, PartialEq)]
pub(crate) struct CurveSet<'a> {
    pub(crate) name: &'a str,
    pub(crate) openings: Vec<&'a str>,
    pub(crate) headwaters: Vec<&'a str>,
    /// `flows[headwater][opening]`.
    pub(crate) flows: Vec<Vec<&'a str>>,
}

/// The single user-curve gate of an inline structure.
#[derive(Debug, PartialEq)]
pub(crate) struct UserCurveGate<'a> {
    pub(crate) name: &'a str,
    pub(crate) width: &'a str,
    pub(crate) height: &'a str,
    pub(crate) invert: &'a str,
    pub(crate) tolerance: &'a str,
    pub(crate) centerlines: Vec<&'a str>,
    pub(crate) curve: CurveSet<'a>,
}

fn finite(token: &str) -> R<f64> {
    let number = token.parse::<f64>()?;
    if !number.is_finite() {
        return Err(invalid("non-finite user gate curve ordinate").into());
    }
    Ok(number)
}

fn count(structure: &str, key: &str) -> R<usize> {
    let mut found = structure.lines().filter_map(|line| {
        let (name, item) = line.split_once('=')?;
        (name.trim() == key).then_some(item.trim())
    });
    let first = found
        .next()
        .ok_or_else(|| invalid("missing user gate curve count"))?;
    if found.next().is_some() {
        return Err(invalid("multiple user gate curve counts").into());
    }
    let parsed = first.parse::<usize>()?;
    if parsed == 0 {
        return Err(invalid("empty user gate curve axis").into());
    }
    Ok(parsed)
}

/// `lines` following the line that satisfies `is_header`, split into 8-column fields.
fn fields_after(
    structure: &str,
    is_header: impl Fn(&str) -> bool,
    lines: usize,
    expected: usize,
) -> R<Vec<&str>> {
    let mut rows = structure.lines();
    rows.find(|line| is_header(line))
        .ok_or_else(|| invalid("missing user gate curve block"))?;
    let mut out = Vec::with_capacity(expected);
    for line in rows.take(lines) {
        // The last record of a node body can keep the carriage return of its line ending.
        let line = line.trim_end_matches('\r');
        if !line.is_ascii() || line.len() % FIELD != 0 {
            return Err(invalid("user gate curve line is not whole 8-column fields").into());
        }
        for raw in line.as_bytes().chunks(FIELD) {
            out.push(std::str::from_utf8(raw)?.trim());
        }
    }
    if out.len() != expected {
        return Err(invalid("incomplete user gate curve block").into());
    }
    Ok(out)
}

fn ascending(tokens: &[&str]) -> R<()> {
    let numbers = tokens
        .iter()
        .map(|token| finite(token))
        .collect::<R<Vec<_>>>()?;
    if numbers.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(invalid("user gate curve axis is not strictly ascending").into());
    }
    Ok(())
}

impl<'a> CurveSet<'a> {
    /// Reads the one curve set authored in an inline-structure node body.
    pub(crate) fn read(structure: &'a str) -> R<Self> {
        let names = structure
            .lines()
            .filter_map(|line| {
                let (key, item) = line.split_once('=')?;
                (key.trim() == SET).then_some(item.trim())
            })
            .collect::<Vec<_>>();
        let &[name] = names.as_slice() else {
            return Err(invalid("expected exactly one user gate curve set").into());
        };
        if name.is_empty() {
            return Err(invalid("unnamed user gate curve set").into());
        }
        let headwater_count = count(structure, &format!("{SET} Headwater"))?;
        let opening_count = count(structure, &format!("{SET} Gate Opening"))?;
        // One flow line per headwater. More than ten openings would wrap lines in a layout
        // no native witness covers.
        if opening_count > PER_LINE {
            return Err(invalid("unqualified user gate curve dimensions").into());
        }
        let headwaters = fields_after(
            structure,
            |line| {
                line.split_once('=')
                    .is_some_and(|(key, _)| key.trim() == format!("{SET} Headwater"))
            },
            headwater_count.div_ceil(PER_LINE),
            headwater_count,
        )?;
        let openings = fields_after(
            structure,
            |line| {
                line.split_once('=')
                    .is_some_and(|(key, _)| key.trim() == format!("{SET} Gate Opening"))
            },
            1,
            opening_count,
        )?;
        let flat = fields_after(
            structure,
            |line| line.trim_end() == format!("{SET} Flows"),
            headwater_count,
            headwater_count * opening_count,
        )?;
        ascending(&headwaters)?;
        ascending(&openings)?;
        let mut flows = Vec::with_capacity(headwater_count);
        for row in flat.chunks(opening_count) {
            if row
                .iter()
                .any(|token| finite(token).map_or(true, |flow| flow < 0.0))
            {
                return Err(invalid("user gate curve flow is negative or not finite").into());
            }
            flows.push(row.to_vec());
        }
        Ok(Self {
            name,
            openings,
            headwaters,
            flows,
        })
    }

    /// The `.x##` records from the counts through the last flow row.
    pub(crate) fn execution_records(&self, out: &mut String) -> R<()> {
        out.push_str("Section - User Defined Gate Curve Data\n");
        columns(
            out,
            &[
                &self.openings.len().to_string(),
                &self.headwaters.len().to_string(),
            ],
        )?;
        write_row(out, &self.openings)?;
        for (headwater, row) in self.headwaters.iter().zip(&self.flows) {
            write_row(out, &[*headwater])?;
            write_row(out, row)?;
        }
        Ok(())
    }
}

fn write_row(out: &mut String, tokens: &[&str]) -> R<()> {
    let tokens = tokens
        .iter()
        .map(|token| numeric(token))
        .collect::<Vec<_>>();
    for row in tokens.chunks(PER_LINE) {
        columns(out, row)?;
    }
    Ok(())
}

impl<'a> UserCurveGate<'a> {
    /// Reads the one gate group of an inline-structure node body. The gate must be a
    /// user-curve gate that names the node's curve set.
    pub(crate) fn read(structure: &'a str) -> R<Self> {
        if structure
            .lines()
            .filter(|line| *line == GATE_HEADER)
            .count()
            != 1
        {
            return Err(invalid("expected one inline gate group").into());
        }
        let mut lines = structure
            .lines()
            .skip_while(|line| *line != GATE_HEADER)
            .skip(1);
        let definition = lines
            .next()
            .ok_or_else(|| invalid("missing inline gate definition"))?
            .split(',')
            .map(str::trim)
            .collect::<Vec<_>>();
        let &[
            name,
            width,
            height,
            invert,
            _gate_coefficient,
            _exponent_t,
            _exponent_o,
            _exponent_h,
            USER_CURVE_TYPE,
            _weir_coefficient,
            "0",
            "",
            "",
            openings,
            "0",
            tolerance,
            "0",
            "",
            set,
            "0",
            "0",
            "0",
            "0",
        ] = definition.as_slice()
        else {
            return Err(invalid("unsupported user-curve gate definition").into());
        };
        let opening_count = openings.parse::<usize>()?;
        let centerline_line = lines
            .next()
            .ok_or_else(|| invalid("missing gate centerlines"))?;
        let centerline_line = centerline_line.trim_end_matches('\r');
        if opening_count == 0
            || !centerline_line.is_ascii()
            || centerline_line.len() != opening_count * FIELD
        {
            return Err(invalid("invalid user-curve gate centerlines").into());
        }
        let centerlines = centerline_line
            .as_bytes()
            .chunks(FIELD)
            .map(|raw| Ok(std::str::from_utf8(raw)?.trim()))
            .collect::<R<Vec<_>>>()?;
        for token in &centerlines {
            finite(token)?;
        }
        if name.is_empty() || !name.is_ascii() || name.len() > 12 {
            return Err(invalid("invalid user-curve gate name").into());
        }
        for token in [width, height, invert, tolerance] {
            finite(token)?;
        }
        let curve = CurveSet::read(structure)?;
        if curve.name != set {
            return Err(invalid("gate does not name the authored user gate curve set").into());
        }
        Ok(Self {
            name,
            width,
            height,
            invert,
            tolerance,
            centerlines,
            curve,
        })
    }

    pub(crate) fn opening_count(&self) -> usize {
        self.centerlines.len()
    }

    /// `Section - Gate Data` through `Section - Gate Centerline Data`, with `\n` endings.
    pub(crate) fn execution_records(&self) -> R<String> {
        let mut out = String::from("Section - Gate Data\n");
        write!(out, "{:<16}", self.name)?;
        columns(
            &mut out,
            &[
                numeric(self.height),
                numeric(self.width),
                numeric(self.invert),
                numeric(self.tolerance),
                "F",
                &self.opening_count().to_string(),
                "T",
                "F",
            ],
        )?;
        self.curve.execution_records(&mut out)?;
        out.push_str("Section - Gate Opening Data\n");
        columns(
            &mut out,
            &[&self.opening_count().to_string(), numeric(self.height)],
        )?;
        out.push_str("Section - Gate Centerline Data\n");
        columns(&mut out, &[&self.opening_count().to_string()])?;
        for row in self.centerlines.chunks(PER_LINE) {
            columns(&mut out, row)?;
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A synthetic structure node. The numbers are invented for these tests.
    fn structure() -> String {
        [
            "IW Pilot Flow=0",
            "#Inline Weir SE= 2 ",
            "   10.5 100.25   90.5 100.25",
            GATE_HEADER,
            "Gate A      ,6,4,50.5,,0,1,0.5, 4 ,3, 0 ,,, 2 ,0,0.7, 0 ,,Set#7,0,0,0, 0 ",
            "      10      20",
            "IW Gate User Curve Set=Set#7",
            "IW Gate User Curve Set Headwater=3",
            "    50.5    51.5      53",
            "IW Gate User Curve Set Gate Opening=3",
            "       0       1       2",
            "IW Gate User Curve Set Flows",
            "       0       0       0",
            "       0     120   250.5",
            "       0     300    1000",
            "",
        ]
        .join("\n")
    }

    #[test]
    fn reads_the_curve_set_and_gate() {
        let text = structure();
        let gate = UserCurveGate::read(&text).unwrap();
        assert_eq!(gate.name, "Gate A");
        assert_eq!((gate.width, gate.height, gate.invert), ("6", "4", "50.5"));
        assert_eq!(gate.tolerance, "0.7");
        assert_eq!(gate.centerlines, ["10", "20"]);
        assert_eq!(gate.curve.name, "Set#7");
        assert_eq!(gate.curve.openings, ["0", "1", "2"]);
        assert_eq!(gate.curve.headwaters, ["50.5", "51.5", "53"]);
        assert_eq!(gate.curve.flows[1], ["0", "120", "250.5"]);
        assert_eq!(gate.curve.flows.len(), 3);
    }

    #[test]
    fn writes_the_execution_records_in_the_native_order() {
        let text = structure();
        let records = UserCurveGate::read(&text)
            .unwrap()
            .execution_records()
            .unwrap();
        let expected = [
            "Section - Gate Data",
            "@GATE@",
            "Section - User Defined Gate Curve Data",
            "       3       3",
            "       0       1       2",
            "    50.5",
            "       0       0       0",
            "    51.5",
            "       0     120   250.5",
            "      53",
            "       0     300    1000",
            "Section - Gate Opening Data",
            "       2       4",
            "Section - Gate Centerline Data",
            "       2",
            "      10      20",
            "",
        ]
        .join("\n")
        .replace(
            "@GATE@",
            &format!(
                "{:<16}{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}",
                "Gate A", "4", "6", "50.5", ".7", "F", "2", "T", "F"
            ),
        );
        assert_eq!(records, expected);
    }

    #[test]
    fn wraps_headwaters_at_ten_fields() {
        let mut text = structure();
        // Twelve headwaters need two lines, as the native layout does.
        text = text
            .replace(
                "IW Gate User Curve Set Headwater=3\n    50.5    51.5      53",
                "IW Gate User Curve Set Headwater=12\n    50.5    51.5      53      54      55      56      57      58      59      60\n      61      62",
            )
            .replace(
                "       0     300    1000\n",
                "       0     300    1000\n       0     301    1001\n       0     302    1002\n       0     303    1003\n       0     304    1004\n       0     305    1005\n       0     306    1006\n       0     307    1007\n       0     308    1008\n       0     309    1009\n",
            );
        let curve = CurveSet::read(&text).unwrap();
        assert_eq!(curve.headwaters.len(), 12);
        assert_eq!(curve.headwaters[10], "61");
        assert_eq!(curve.flows.len(), 12);
        assert_eq!(curve.flows[11], ["0", "309", "1009"]);
    }

    fn refused(text: &str) -> String {
        UserCurveGate::read(text).unwrap_err().to_string()
    }

    #[test]
    fn refuses_other_gate_types_and_unlisted_gate_options() {
        let base = structure();
        assert!(refused(&base.replace(", 4 ,3,", ", 1 ,3,")).contains("unsupported"));
        assert!(
            refused(&base.replace(",0,0.7, 0 ,,Set#7,", ",0,0.7, 1 ,,Set#7,"))
                .contains("unsupported")
        );
        assert!(
            refused(&base.replace("Set#7,0,0,0, 0 ", "Set#7,0,0,0, 1 ")).contains("unsupported")
        );
    }

    #[test]
    fn refuses_a_gate_that_names_another_curve_set() {
        let base = structure();
        assert!(
            refused(&base.replace("0.7, 0 ,,Set#7", "0.7, 0 ,,Set#9")).contains("does not name")
        );
    }

    #[test]
    fn refuses_zero_or_several_curve_sets_and_gates() {
        let base = structure();
        let none = base.replace("IW Gate User Curve Set=Set#7\n", "");
        assert!(refused(&none).contains("exactly one"));
        let two = base.replace(
            "IW Gate User Curve Set=Set#7\n",
            "IW Gate User Curve Set=Set#7\nIW Gate User Curve Set=Set#8\n",
        );
        assert!(refused(&two).contains("exactly one"));
        let second_gate = format!("{base}{GATE_HEADER}\n");
        assert!(refused(&second_gate).contains("one inline gate"));
    }

    #[test]
    fn refuses_malformed_axes_and_flows() {
        let base = structure();
        // Not strictly ascending.
        assert!(
            refused(&base.replace("    50.5    51.5      53", "    50.5    50.5      53"))
                .contains("ascending")
        );
        assert!(
            refused(&base.replace(
                "       0       1       2\nIW",
                "       0       2       1\nIW"
            ))
            .contains("ascending")
        );
        // A negative flow.
        assert!(
            refused(&base.replace("       0     120   250.5", "       0    -120   250.5"))
                .contains("negative")
        );
        // A short flow block.
        let short = base.replace("       0     300    1000\n", "");
        assert!(refused(&short).contains("incomplete"));
        // A field that is not eight columns wide.
        assert!(
            refused(&base.replace("       0     120   250.5", "       0     120  250.5"))
                .contains("8-column")
        );
        // Eleven openings would wrap flow lines.
        let wide = base.replace("Gate Opening=3", "Gate Opening=11");
        assert!(refused(&wide).contains("unqualified user gate curve dimensions"));
    }

    #[test]
    fn refuses_a_missing_gate_group() {
        let text = structure().replace(GATE_HEADER, "IW Gate Name");
        assert!(refused(&text).contains("one inline gate"));
    }
}
