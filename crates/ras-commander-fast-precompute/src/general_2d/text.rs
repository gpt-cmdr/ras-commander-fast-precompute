//! One line grammar for every authored file the general 2D route reads.
//!
//! All later stages (admission, HDF emission, both sidecars and the staged plan) work from the
//! records decoded here, so a spelling one reader accepts cannot be read differently by another.

use super::refuse;
use crate::{R, source};
use std::collections::BTreeMap;

/// Authored text, split into lines. No line holds a control character, so a bare carriage
/// return cannot hide a record inside another record's value.
pub(crate) struct Document {
    pub(crate) role: &'static str,
    pub(crate) lines: Vec<String>,
}

impl Document {
    pub(crate) fn decode(role: &'static str, bytes: Vec<u8>) -> R<Self> {
        let text = match source::decode_ras_text(bytes) {
            Ok(text) => text,
            Err(detail) => return refuse(format!("{role} text: {detail}")),
        };
        // A carriage return belongs to the line end only in front of a line feed.
        let lines: Vec<String> = text
            .split_inclusive('\n')
            .map(|line| match line.strip_suffix('\n') {
                Some(body) => body.strip_suffix('\r').unwrap_or(body).to_owned(),
                None => line.to_owned(),
            })
            .collect();
        for (index, line) in lines.iter().enumerate() {
            if let Some(found) = line
                .chars()
                .find(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
            {
                let what = if found == '\r' {
                    "a bare carriage return".to_owned()
                } else {
                    format!("the control character U+{:04X}", u32::from(found))
                };
                return refuse(format!(
                    "{role} text line {} holds {what} inside a record",
                    index + 1
                ));
            }
        }
        Ok(Self { role, lines })
    }
}

/// One authored line outside a description block.
#[derive(Clone, Copy)]
pub(crate) struct Record<'a> {
    /// Zero-based line index.
    pub(crate) line: usize,
    pub(crate) text: &'a str,
}

impl<'a> Record<'a> {
    /// The trimmed key and the raw text after the first `=`.
    pub(crate) fn card(&self) -> Option<(&'a str, &'a str)> {
        self.text
            .split_once('=')
            .map(|(key, value)| (key.trim(), value))
    }
}

/// Remove the description block. Delimiters are matched for this file type only, and every
/// other line must be ASCII.
pub(crate) fn records<'a>(doc: &'a Document, begin: &str, end: &str) -> R<Vec<Record<'a>>> {
    records_without(doc, begin, end, None)
}

/// [`records`] that also removes every block between the two lines of `repeated`.
pub(crate) fn records_without<'a>(
    doc: &'a Document,
    begin: &str,
    end: &str,
    repeated: Option<(&str, &str)>,
) -> R<Vec<Record<'a>>> {
    let mut end = end;
    let last = end;
    let role = doc.role;
    let mut out = Vec::with_capacity(doc.lines.len());
    let (mut inside, mut seen) = (false, false);
    for (line, text) in doc.lines.iter().enumerate() {
        let label = text.trim();
        let delimiter = |word: &str| {
            label.len() > word.len()
                && label.is_char_boundary(word.len())
                && label[..word.len()].eq_ignore_ascii_case(word)
                && label.to_ascii_uppercase().contains("DESCRIPTION")
        };
        if inside {
            if label == end {
                inside = false;
            } else if delimiter("BEGIN ") || delimiter("END ") {
                return refuse(format!(
                    "{role} text line {}: unmatched description delimiter {label:?}",
                    line + 1
                ));
            }
            continue;
        }
        if let Some((_, close)) = repeated.filter(|(open, _)| label == *open) {
            (inside, end) = (true, close);
            continue;
        }
        if label == begin {
            end = last;
            if seen {
                return refuse(format!("{role} text line {}: second description", line + 1));
            }
            (inside, seen) = (true, true);
            continue;
        }
        if delimiter("BEGIN ") || delimiter("END ") {
            return refuse(format!(
                "{role} text line {}: unmatched description delimiter {label:?}",
                line + 1
            ));
        }
        if !text.is_ascii() {
            return refuse(format!(
                "{role} text line {} is not ASCII outside the description",
                line + 1
            ));
        }
        out.push(Record { line, text });
    }
    if inside {
        return refuse(format!("{role} text: description has no {end}"));
    }
    Ok(out)
}

/// Records of one scope by key. A repeated key is refused.
#[derive(Default)]
pub(crate) struct Cards<'a> {
    values: BTreeMap<String, (&'a str, usize)>,
}

impl<'a> Cards<'a> {
    pub(crate) fn insert(&mut self, scope: &str, key: &str, value: &'a str, line: usize) -> R<()> {
        if let Some((_, first)) = self.values.get(key) {
            return refuse(format!(
                "duplicate {scope} record {key}= on lines {} and {}",
                first + 1,
                line + 1
            ));
        }
        self.values.insert(key.to_owned(), (value, line));
        Ok(())
    }

    pub(crate) fn raw(&self, key: &str) -> Option<&'a str> {
        self.values.get(key).map(|(value, _)| *value)
    }

    pub(crate) fn get(&self, key: &str) -> Option<&'a str> {
        self.raw(key).map(str::trim)
    }

    pub(crate) fn need(&self, scope: &str, key: &str) -> R<&'a str> {
        match self.get(key) {
            Some(value) => Ok(value),
            None => refuse(format!("missing {scope} record {key}=")),
        }
    }

    pub(crate) fn keys(&self) -> impl Iterator<Item = &str> {
        self.values.keys().map(String::as_str)
    }
}

/// A decimal number in plain notation: optional sign, digits, optional fraction.
pub(crate) fn decimal(text: &str) -> Option<f64> {
    let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    if whole.is_empty() && fraction.is_empty()
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    kept(text, digits)
}

/// The binary64 value of `text`, unless it overflows or its digits are lost to underflow.
fn kept(text: &str, mantissa: &str) -> Option<f64> {
    let zero = !mantissa.bytes().any(|b| matches!(b, b'1'..=b'9'));
    let value: f64 = text.parse().ok()?;
    (value.is_finite() && (value == 0.0) == zero).then_some(value)
}

/// [`decimal`], optionally with a decimal exponent.
pub(crate) fn number(text: &str) -> Option<f64> {
    if let Some((mantissa, exponent)) = text.split_once(['e', 'E']) {
        decimal(mantissa)?;
        let digits = exponent.strip_prefix(['-', '+']).unwrap_or(exponent);
        if digits.is_empty() || digits.len() > 3 || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        return kept(text, mantissa);
    }
    decimal(text)
}

pub(crate) fn integer(text: &str) -> Option<i32> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    if digits.is_empty()
        || !digits.bytes().all(|b| b.is_ascii_digit())
        || (digits.len() > 1 && digits.starts_with('0'))
    {
        return None;
    }
    text.parse().ok()
}

/// The binary32 value of a positive authored number, refused when it underflows or overflows.
pub(crate) fn positive_f32(text: &str) -> Option<f32> {
    let exact = number(text)?;
    let single: f32 = text.parse().ok()?;
    (exact > 0.0 && single.is_normal()).then_some(single)
}

/// Fixed-width rows of numbers, as HEC-RAS writes coordinate and ordinate tables.
///
/// `count` values of `width` characters follow, `per_row` to a row. Every row but the last is
/// full, and the last holds exactly the remainder. With `padded`, spaces may follow the last field.
pub(crate) fn fixed_rows(
    scope: &str,
    rows: &[Record<'_>],
    at: &mut usize,
    count: usize,
    width: usize,
    per_row: usize,
    padded: bool,
) -> R<Vec<f64>> {
    let mut out = Vec::with_capacity(count.min(1 << 22));
    while out.len() < count {
        let Some(row) = rows.get(*at) else {
            return refuse(format!(
                "{scope}: expected {count} values, found {}",
                out.len()
            ));
        };
        let expected = (count - out.len()).min(per_row);
        // Records are ASCII, so the split is on a character boundary.
        let filled = row.text.split_at_checked(expected * width);
        if !filled
            .is_some_and(|(_, rest)| rest.is_empty() || (padded && rest.bytes().all(|b| b == b' ')))
        {
            return refuse(format!(
                "{scope} line {}: expected {expected} fields of {width} characters",
                row.line + 1
            ));
        }
        for field in 0..expected {
            let text = row.text[field * width..(field + 1) * width].trim();
            match decimal(text) {
                Some(value) => out.push(value),
                None => {
                    return refuse(format!(
                        "{scope} line {}: {text:?} is not a plain decimal number",
                        row.line + 1
                    ));
                }
            }
        }
        *at += 1;
    }
    Ok(out)
}

/// The positive row count of a counted table.
pub(crate) fn count(scope: &str, key: &str, value: &str) -> R<usize> {
    match integer(value.trim()) {
        Some(n) if n > 0 => Ok(n as usize),
        _ => refuse(format!("{scope} {key}={value}: expected a positive count")),
    }
}
