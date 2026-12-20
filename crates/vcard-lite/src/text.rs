//! Escaping helpers for TEXT values.

/// Resolves vCard text escapes: `\n`/`\N` become a newline, `\,` `\;` `\\` their
/// character. Any other backslash is kept as it is.
pub fn unescape_text(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n' | 'N') => out.push('\n'),
            Some(next @ (',' | ';' | '\\')) => out.push(next),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// Escapes text for a vCard value: backslash, newline, `,` and `;`.
/// A CR LF pair or a lone CR also becomes `\n`.
pub fn escape_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.push_str("\\\\"),
            ',' => out.push_str("\\,"),
            ';' => out.push_str("\\;"),
            '\n' => out.push_str("\\n"),
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push_str("\\n");
            }
            _ => out.push(c),
        }
    }
    out
}

/// Splits on every separator that is not escaped, keeping the escapes.
fn split_unescaped(value: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut escaped = false;
    for (i, c) in value.char_indices() {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == separator {
            parts.push(&value[start..i]);
            start = i + c.len_utf8();
        }
    }
    parts.push(&value[start..]);
    parts
}

/// Splits a structured value (`N`, `ADR`, `ORG`) on unescaped `;` and unescapes
/// each component. `"Müller;Anna;;;"` gives `["Müller", "Anna", "", "", ""]`.
pub fn split_structured(value: &str) -> Vec<String> {
    split_unescaped(value, ';')
        .into_iter()
        .map(unescape_text)
        .collect()
}

/// Splits a list value (`CATEGORIES`, `NICKNAME`) on unescaped `,` and unescapes
/// each item. Empty items are kept, so the caller decides what they mean.
pub fn split_list(value: &str) -> Vec<String> {
    split_unescaped(value, ',')
        .into_iter()
        .map(unescape_text)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unescape_table() {
        let cases = [
            (r"a\nb", "a\nb"),
            (r"a\Nb", "a\nb"),
            (r"a\,b\;c\\d", r"a,b;c\d"),
            (r"keep\x", r"keep\x"),
            (r"trailing\", r"trailing\"),
            ("Jürgen", "Jürgen"),
        ];
        for (input, expected) in cases {
            assert_eq!(unescape_text(input), expected, "{input}");
        }
    }

    #[test]
    fn escape_round_trip() {
        for text in [
            "plain",
            "a,b;c\\d\ne",
            "Größe; Straße, 1\n\nZeile",
            "",
            "\\n literal",
        ] {
            assert_eq!(unescape_text(&escape_text(text)), text, "{text:?}");
        }
        assert_eq!(escape_text("a\r\nb\rc"), r"a\nb\nc");
    }

    #[test]
    fn structured_and_list() {
        assert_eq!(
            split_structured(r"Müller;Anna;;;"),
            ["Müller", "Anna", "", "", ""]
        );
        assert_eq!(
            split_structured(r";;Musterstr. 1\, Hinterhaus;Berlin;;10115;Deutschland"),
            [
                "",
                "",
                "Musterstr. 1, Hinterhaus",
                "Berlin",
                "",
                "10115",
                "Deutschland"
            ]
        );
        assert_eq!(split_structured(r"a\\;b"), [r"a\", "b"]);
        assert_eq!(
            split_list(r"Familie,Freunde\, alt,Arbeit"),
            ["Familie", "Freunde, alt", "Arbeit"]
        );
        assert_eq!(split_list(""), [""]);
    }
}
