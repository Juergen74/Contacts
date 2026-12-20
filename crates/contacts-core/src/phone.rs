//! Phone number match keys and name joining, ported from FritzMonitor.
//!
//! [`match_key`] is a line-by-line port of FritzMonitor's
//! `PhoneNumber::germanMatchKey` (`src/core/PhoneNumber.cpp`) with the German
//! country code `49` replaced by a parameter. [`join_names`] ports
//! `CallPresentation::joinContactNames`.

/// The country code used when the config does not set one (Germany).
pub const DEFAULT_COUNTRY_CODE: &str = "49";

/// The key two numbers share when they reach the same line, or `None` for numbers
/// that can never match a contact (`**610`, `anonymous`, `00`, empty).
///
/// Separators (space, tab, `-`, `.`, `/`) are removed, a leading `tel:` is stripped,
/// an optional trunk prefix written as `+CC(0)` or `00CC(0)` is dropped, then
/// parentheses are removed. International numbers (`+…`, `00…`) become `+<digits>`;
/// national numbers with a leading `0` become `+<country_code><rest>`; anything
/// else (a local number without area code) is kept as it is.
///
/// ```
/// use contacts_core::match_key;
/// assert_eq!(match_key("(030) 555-0123", "49").as_deref(), Some("+49305550123"));
/// assert_eq!(match_key("0043 30 5550123", "49").as_deref(), Some("+43305550123"));
/// assert_eq!(match_key("**610", "49"), None);
/// ```
pub fn match_key(number: &str, country_code: &str) -> Option<String> {
    let number = strip_tel_prefix(number.trim_start());
    let mut compact: String = number
        .chars()
        .filter(|c| !matches!(c, ' ' | '\t' | '-' | '.' | '/'))
        .collect();

    // Drop a trunk prefix only when it is explicitly marked as optional.
    let plus_trunk = format!("+{country_code}(0)");
    let zero_trunk = format!("00{country_code}(0)");
    if compact.starts_with(&plus_trunk) {
        compact.replace_range(1 + country_code.len()..plus_trunk.len(), "");
    } else if compact.starts_with(&zero_trunk) {
        compact.replace_range(2 + country_code.len()..zero_trunk.len(), "");
    }

    compact.retain(|c| c != '(' && c != ')');

    let international = compact.starts_with('+') || compact.starts_with("00");
    let digits = if let Some(rest) = compact.strip_prefix('+') {
        rest
    } else if let Some(rest) = compact.strip_prefix("00") {
        rest
    } else {
        &compact[..]
    };

    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }

    if international {
        return if digits.starts_with('0') {
            None
        } else {
            Some(format!("+{digits}"))
        };
    }

    if digits.len() > 1 && digits.starts_with('0') {
        return Some(format!("+{country_code}{}", &digits[1..]));
    }

    Some(compact)
}

/// Removes a leading `tel:` (any case), as used by vCard 4.0 URI values.
pub fn strip_tel_prefix(number: &str) -> &str {
    match number.get(..4) {
        Some(prefix) if prefix.eq_ignore_ascii_case("tel:") => &number[4..],
        _ => number,
    }
}

/// Joins the names sharing one number the way FritzMonitor shows them: up to three
/// names separated by `" / "`, then `" +N"` for the rest.
///
/// ```
/// use contacts_core::join_names;
/// let names: Vec<String> = ["B", "C", "D", "E", "F"].map(String::from).to_vec();
/// assert_eq!(join_names(&names), "B / C / D +2");
/// ```
pub fn join_names(names: &[String]) -> String {
    const MAX_SHOWN: usize = 3;
    let mut result = names
        .iter()
        .take(MAX_SHOWN)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(" / ");
    if names.len() > MAX_SHOWN {
        result.push_str(&format!(" +{}", names.len() - MAX_SHOWN));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every case from FritzMonitor's `tests/CoreTests.cpp`.
    #[test]
    fn fritzmonitor_table() {
        let cases = [
            ("(030) 555-0123", Some("+49305550123")),
            ("+49 30 5550123", Some("+49305550123")),
            ("0049 30 5550123", Some("+49305550123")),
            ("+49 (0)30 5550123", Some("+49305550123")),
            ("0049 (0)30 5550123", Some("+49305550123")),
            ("0043 30 5550123", Some("+43305550123")),
            ("5550123", Some("5550123")),
            ("**610", None),
            ("anonymous", None),
            ("00", None),
            ("", None),
        ];
        for (input, expected) in cases {
            assert_eq!(match_key(input, "49").as_deref(), expected, "{input:?}");
        }
    }

    #[test]
    fn more_cases() {
        let cases = [
            ("tel:+49-30-555-0124", Some("+49305550124")),
            ("TEL:0305550124", Some("+49305550124")),
            ("030/555.01\t24", Some("+49305550124")),
            ("+49(0)305550124", Some("+49305550124")),
            // The (0) is only dropped right after the own country code.
            ("+43 (0)1 5550150", Some("+43015550150")),
            ("+0 30", None),
            ("0049 030 555", Some("+49030555")),
            ("0", Some("0")),
            ("+", None),
            ("*31#", None),
            ("030 555-0100 ext 1", None),
            ("+49 30 555 Ö", None),
        ];
        for (input, expected) in cases {
            assert_eq!(match_key(input, "49").as_deref(), expected, "{input:?}");
        }
    }

    #[test]
    fn other_country_code() {
        assert_eq!(
            match_key("01 5550150", "43").as_deref(),
            Some("+4315550150")
        );
        assert_eq!(
            match_key("+43 (0)1 5550150", "43").as_deref(),
            Some("+4315550150")
        );
        assert_eq!(
            match_key("0043 (0)1 5550150", "43").as_deref(),
            Some("+4315550150")
        );
        assert_eq!(
            match_key("030 5550123", "43").as_deref(),
            Some("+43305550123")
        );
        assert_eq!(
            match_key("+49 30 5550123", "43").as_deref(),
            Some("+49305550123")
        );
    }

    #[test]
    fn join() {
        let names = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(join_names(&[]), "");
        assert_eq!(join_names(&names(&["A"])), "A");
        assert_eq!(
            join_names(&names(&["Example, Jörg", "Other"])),
            "Example, Jörg / Other"
        );
        assert_eq!(join_names(&names(&["B", "C", "D"])), "B / C / D");
        assert_eq!(
            join_names(&names(&["B", "C", "D", "E", "F"])),
            "B / C / D +2"
        );
    }
}
