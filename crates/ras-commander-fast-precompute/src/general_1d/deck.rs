//! Fixed-column sidecar text.

use std::fmt::Write;

/// A sidecar under construction. Rows hold right-aligned fields of eight characters.
#[derive(Default)]
pub(super) struct Deck(pub(super) String);

impl Deck {
    pub(super) fn line(&mut self, text: &str) {
        self.0.push_str(text);
        self.0.push('\n');
    }

    pub(super) fn cols<S: AsRef<str>>(&mut self, fields: &[S]) {
        for field in fields {
            // Writing to a String cannot fail.
            let _ = write!(self.0, "{:>8}", field.as_ref());
        }
        self.0.push('\n');
    }

    /// Numbers, `per_row` to a line.
    pub(super) fn table(&mut self, values: impl IntoIterator<Item = f32>, per_row: usize) {
        let fields: Vec<String> = values.into_iter().map(num).collect();
        for row in fields.chunks(per_row) {
            self.cols(row);
        }
    }

    /// Station and elevation pairs after their count.
    pub(super) fn profile(&mut self, points: &[[f32; 2]]) {
        self.cols(&[points.len().to_string()]);
        self.table(points.iter().flatten().copied(), 10);
    }
}

pub(super) const fn flag(on: bool) -> &'static str {
    if on { "T" } else { "F" }
}

/// Decimal digits and the exponent of the first digit for `digits` significant digits.
fn digits(value: f64, digits: usize) -> (String, i32) {
    let text = format!("{value:.*e}", digits.saturating_sub(1));
    let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
    let kept: String = mantissa
        .bytes()
        .filter(|b| *b != b'.')
        .map(char::from)
        .collect();
    let kept = kept.trim_end_matches('0');
    (kept.to_owned(), exponent.parse().unwrap_or(0))
}

/// An eight-column number as native writes a binary32 value.
///
/// Up to seven significant digits, no zero before the point, and an exponent below 0.1 when the
/// digits would run past the seventh decimal. Text that is too long loses digits: a positive
/// number is rounded again, a negative one and one with a negative exponent are cut.
/// A blank (NaN) is an empty field.
pub(super) fn num(value: f32) -> String {
    if value.is_nan() {
        return String::new();
    }
    if value == 0.0 {
        return "0".to_owned();
    }
    let sign = if value < 0.0 { "-" } else { "" };
    // One binary64 step up turns an exact tie into a round up, as native rounds, and moves
    // nothing else: the value has only binary32 digits.
    let exact = f64::from(value).abs().next_up();
    let (all, scale) = digits(exact, 7);
    let decimals = all.len() as i32 - 1 - scale;
    if scale >= 7 || (scale < -1 && decimals > 7) {
        if scale < 0 && all.len() > 1 {
            let tail = format!("E{}{:02}", if scale < 0 { '-' } else { '+' }, scale.abs());
            let mut text = format!("{sign}{}.{}", &all[..1], &all[1..]);
            text.truncate(8 - tail.len());
            return text + &tail;
        }
        for keep in (1..=all.len()).rev() {
            let (kept, scale) = digits(exact, keep);
            let (first, rest) = kept.split_at(1);
            let point = if rest.is_empty() { "" } else { "." };
            let mark = if scale < 0 { '-' } else { '+' };
            let text = format!("{sign}{first}{point}{rest}E{mark}{:02}", scale.abs());
            if text.len() <= 8 || keep == 1 {
                return text;
            }
        }
    }
    let render = |places: usize| {
        let text = format!("{exact:.places$}");
        let text = match text.split_once('.') {
            Some((whole, fraction)) => {
                let whole = if whole == "0" { "" } else { whole };
                match fraction.trim_end_matches('0') {
                    "" if whole.is_empty() => "0".to_owned(),
                    "" => whole.to_owned(),
                    fraction => format!("{whole}.{fraction}"),
                }
            }
            None => text,
        };
        format!("{sign}{text}")
    };
    let mut places = usize::try_from(decimals.max(0)).unwrap_or(0);
    if value < 0.0 {
        // Seven digits, the point and the sign need nine columns: native cuts the last digit.
        let mut text = render(places);
        if text.contains('.') {
            text.truncate(8);
        }
        return text;
    }
    loop {
        let text = render(places);
        if text.len() <= 8 || places == 0 {
            return text;
        }
        places -= 1;
    }
}

/// A sixteen-column coordinate with at most `places` decimals.
pub(super) fn coordinate(value: f64, places: usize) -> String {
    let text = format!("{value:.places$}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

#[cfg(test)]
mod tests {
    use super::{coordinate, num};

    #[test]
    fn numbers_match_the_native_field_spelling() {
        for (value, text) in [
            (0.0, "0"),
            (0.02, ".02"),
            (0.1, ".1"),
            (-10.84, "-10.84"),
            (-6.545_45, "-6.54545"),
            (-297.947_6, "-297.947"),
            (-0.668_717_5, "-.668717"),
            (-5.669_555, "-5.66955"),
            (0.030_878_66, "3.08E-02"),
            (-6.260_602, "-6.26060"),
            (-0.035_664_99, "-3.5E-02"),
            (0.083_333_336, "8.33E-02"),
            (43_906.93, "43906.93"),
            (68.418_4, "68.4184"),
            (3.4e38, "3.4E+38"),
            (100.0, "100"),
            (523.163, "523.163"),
            (-0.5, "-.5"),
            (0.007, ".007"),
            (4_801.812_5, "4801.813"),
            (1_131.562_5, "1131.563"),
        ] {
            assert_eq!(num(value), text);
        }
        assert_eq!(num(f32::NAN), "");
        assert_eq!(coordinate(3_164_715.317_04, 3), "3164715.317");
        assert_eq!(coordinate(0.69, 3), "0.69");
    }
}
