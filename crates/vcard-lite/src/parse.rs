//! The lenient reader.
//!
//! The rules follow FritzMonitor's `VCardContacts` parser: skip anything outside
//! `BEGIN:VCARD` … `END:VCARD`, drop a card that never ends, unfold continuation
//! lines, join vCard 2.1 quoted-printable soft line breaks, and fall back to
//! Latin-1 for text that is not valid UTF-8.

use crate::model::{Param, Property, VCard};

/// Why [`parse`] found nothing.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ParseError {
    /// The input holds no complete `BEGIN:VCARD` … `END:VCARD` block.
    #[error("no vCard found in the input")]
    NoCards,
}

/// Parses every complete card in `input`.
///
/// Never panics. Garbage between cards is skipped, a card without `END:VCARD`
/// at the end of the input is dropped, and so is a card interrupted by another
/// `BEGIN:VCARD`. Returns [`ParseError::NoCards`] only when nothing usable is found.
///
/// While reading, quoted-printable values are decoded (their `ENCODING` parameter is
/// removed), raw line breaks inside decoded values become `\n` escapes, and `CHARSET`
/// parameters are removed because every value is UTF-8 afterwards.
pub fn parse(input: &[u8]) -> Result<Vec<VCard>, ParseError> {
    let input = input.strip_prefix(b"\xef\xbb\xbf").unwrap_or(input);
    let mut cards = Vec::new();
    let mut current: Option<VCard> = None;

    for line in logical_lines(input) {
        let Some(property) = parse_line(&line) else {
            continue;
        };
        let is_vcard = property.value.trim().eq_ignore_ascii_case("VCARD");
        match property.name.as_str() {
            "BEGIN" if is_vcard => current = Some(VCard::new()),
            "END" if is_vcard => {
                if let Some(card) = current.take() {
                    cards.push(card);
                }
            }
            _ => {
                if let Some(card) = current.as_mut() {
                    card.push(property);
                }
            }
        }
    }

    if cards.is_empty() {
        Err(ParseError::NoCards)
    } else {
        Ok(cards)
    }
}

/// Splits into physical lines (LF or CRLF) and joins folded ones.
fn logical_lines(input: &[u8]) -> Vec<Vec<u8>> {
    let mut lines = Vec::new();
    let mut line: Vec<u8> = Vec::new();
    for physical in input.split(|&b| b == b'\n') {
        let physical = physical.strip_suffix(b"\r").unwrap_or(physical);
        if line.last() == Some(&b'=') && is_quoted_printable_line(&line) {
            // A quoted-printable soft line break continues on the next line.
            line.pop();
            line.extend_from_slice(physical);
        } else if matches!(physical.first(), Some(b' ' | b'\t')) {
            line.extend_from_slice(&physical[1..]);
        } else {
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            line.extend_from_slice(physical);
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

/// Position of the first colon outside double quotes.
fn header_end(line: &[u8]) -> Option<usize> {
    let mut quoted = false;
    for (i, &b) in line.iter().enumerate() {
        match b {
            b'"' => quoted = !quoted,
            b':' if !quoted => return Some(i),
            _ => {}
        }
    }
    None
}

/// Splits on `separator` outside double quotes.
fn split_unquoted(text: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut quoted = false;
    let mut start = 0;
    for (i, c) in text.char_indices() {
        if c == '"' {
            quoted = !quoted;
        } else if c == separator && !quoted {
            parts.push(&text[start..i]);
            start = i + c.len_utf8();
        }
    }
    parts.push(&text[start..]);
    parts
}

fn is_qp_param(segment: &str) -> bool {
    let segment = segment.trim();
    segment.eq_ignore_ascii_case("QUOTED-PRINTABLE")
        || segment.split_once('=').is_some_and(|(name, value)| {
            name.trim().eq_ignore_ascii_case("ENCODING")
                && value
                    .trim()
                    .trim_matches('"')
                    .eq_ignore_ascii_case("QUOTED-PRINTABLE")
        })
}

fn is_quoted_printable_line(line: &[u8]) -> bool {
    let Some(end) = header_end(line) else {
        return false;
    };
    let header = String::from_utf8_lossy(&line[..end]);
    split_unquoted(&header, ';')
        .iter()
        .skip(1)
        .any(|s| is_qp_param(s))
}

fn parse_line(line: &[u8]) -> Option<Property> {
    let end = header_end(line)?;
    let header = to_utf8(&line[..end]);
    let mut segments = split_unquoted(&header, ';').into_iter();
    let full_name = segments.next()?.trim();
    let (group, name) = match full_name.rfind('.') {
        Some(dot) => (Some(full_name[..dot].to_owned()), &full_name[dot + 1..]),
        None => (None, full_name),
    };
    if name.is_empty() {
        return None;
    }

    let mut quoted_printable = false;
    let mut params = Vec::new();
    for segment in segments {
        if segment.trim().is_empty() {
            continue;
        }
        if is_qp_param(segment) {
            quoted_printable = true;
            continue;
        }
        let param = parse_param(segment);
        if param.name != "CHARSET" {
            params.push(param);
        }
    }

    let raw = &line[end + 1..];
    let value = if quoted_printable {
        let decoded = decode_quoted_printable(raw);
        escape_line_breaks(&to_utf8(&decoded))
    } else {
        to_utf8(raw)
    };

    Some(Property {
        group: group.filter(|g| !g.is_empty()),
        name: name.to_ascii_uppercase(),
        params,
        value,
    })
}

fn parse_param(segment: &str) -> Param {
    match segment.split_once('=') {
        Some((name, values)) => Param {
            name: name.trim().to_ascii_uppercase(),
            values: split_unquoted(values, ',')
                .into_iter()
                .map(|v| v.trim().trim_matches('"').to_owned())
                .collect(),
        },
        None => Param {
            name: segment.trim().to_ascii_uppercase(),
            values: Vec::new(),
        },
    }
}

fn hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'A'..=b'F' => Some(b - b'A' + 10),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    }
}

fn decode_quoted_printable(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        let b = text[i];
        if b == b'=' {
            if let (Some(hi), Some(lo)) = (
                text.get(i + 1).copied().and_then(hex),
                text.get(i + 2).copied().and_then(hex),
            ) {
                out.push(hi * 16 + lo);
                i += 3;
                continue;
            }
            if i + 1 == text.len() {
                break; // A soft line break that was not followed by another line.
            }
        }
        out.push(b);
        i += 1;
    }
    out
}

/// Turns raw line breaks (from decoded `=0D=0A`) into `\n` escapes, so the value
/// stays a valid single-line escaped value.
fn escape_line_breaks(text: &str) -> String {
    text.replace("\r\n", "\\n").replace(['\r', '\n'], "\\n")
}

/// UTF-8 as is; anything else is read as Latin-1, like FritzMonitor's `toUtf8`.
fn to_utf8(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => bytes.iter().map(|&b| char::from(b)).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(input: &str) -> VCard {
        let cards = parse(input.as_bytes()).expect("parses");
        assert_eq!(cards.len(), 1);
        cards.into_iter().next().unwrap_or_default()
    }

    fn value(card: &VCard, name: &str) -> String {
        card.get(name).map(|p| p.value.clone()).unwrap_or_default()
    }

    #[test]
    fn bom_crlf_and_lf() {
        let bom = parse(b"\xef\xbb\xbfBEGIN:VCARD\r\nFN:A\r\nEND:VCARD\r\n").expect("bom");
        assert_eq!(value(&bom[0], "FN"), "A");
        let lf = one("BEGIN:VCARD\nFN:B\nEND:VCARD\n");
        assert_eq!(value(&lf, "FN"), "B");
        let no_final_newline = one("BEGIN:VCARD\nFN:C\nEND:VCARD");
        assert_eq!(value(&no_final_newline, "FN"), "C");
    }

    #[test]
    fn unfolding_space_and_tab() {
        let card = one("BEGIN:VCARD\r\nNOTE:one \r\n two\r\n\tthree\r\nEND:VCARD\r\n");
        assert_eq!(value(&card, "NOTE"), "one twothree");
        let utf8 = one("BEGIN:VCARD\r\nFN:Example\\, Jö\r\n rg\r\nEND:VCARD\r\n");
        assert_eq!(value(&utf8, "FN"), "Example\\, Jörg");
    }

    #[test]
    fn folded_utf8_sequence_split_across_lines() {
        // "ö" is C3 B6; fold between the two bytes.
        let card = parse(b"BEGIN:VCARD\r\nFN:J\xc3\r\n \xb6rg\r\nEND:VCARD\r\n").expect("parses");
        assert_eq!(value(&card[0], "FN"), "Jörg");
    }

    #[test]
    fn quoted_printable_soft_breaks() {
        let card = parse(
            b"BEGIN:VCARD\r\nVERSION:2.1\r\nFN;CHARSET=UTF-8;ENCODING=QUOTED-PRINTABLE:J=C3=BCrgen M=C3=\r\n=BCller\r\nEND:VCARD\r\n",
        )
        .expect("parses");
        let fn_ = card[0].get("FN").expect("FN");
        assert_eq!(fn_.value, "Jürgen Müller");
        assert!(
            fn_.params.is_empty(),
            "encoding and charset removed: {:?}",
            fn_.params
        );
    }

    #[test]
    fn quoted_printable_bare_param_latin1_and_newlines() {
        let card = parse(b"BEGIN:VCARD\r\nN;QUOTED-PRINTABLE:Gr=F6=DFe;J=F6rg\r\nNOTE;ENCODING=QUOTED-PRINTABLE:a=0D=0Ab\r\nEND:VCARD\r\n")
            .expect("parses");
        assert_eq!(value(&card[0], "N"), "Größe;Jörg");
        assert_eq!(value(&card[0], "NOTE"), "a\\nb");
    }

    #[test]
    fn latin1_fallback_per_value() {
        let card = parse(b"BEGIN:VCARD\r\nN;CHARSET=ISO-8859-1:M\xfcller;Anna;;;\r\nFN:J\xc3\xbcrgen\r\nEND:VCARD\r\n")
            .expect("parses");
        assert_eq!(value(&card[0], "N"), "Müller;Anna;;;");
        assert_eq!(value(&card[0], "FN"), "Jürgen");
        assert!(card[0].get("N").is_some_and(|p| p.params.is_empty()));
    }

    #[test]
    fn quoted_params_with_colon_and_semicolon() {
        let card = one("BEGIN:VCARD\nTEL;TYPE=\"test:work\":tel:+49305550125\nADR;LABEL=\"Musterstr. 1; Berlin: Mitte\";TYPE=home:;;Musterstr. 1;Berlin;;;\nEND:VCARD\n");
        let tel = card.get("TEL").expect("TEL");
        assert_eq!(tel.value, "tel:+49305550125");
        assert_eq!(tel.params[0].values, ["test:work"]);
        let adr = card.get("ADR").expect("ADR");
        assert_eq!(
            adr.param("label").map(|p| p.values.clone()),
            Some(vec!["Musterstr. 1; Berlin: Mitte".into()])
        );
        assert!(adr.has_type("HOME"));
        assert_eq!(adr.value, ";;Musterstr. 1;Berlin;;;");
    }

    #[test]
    fn groups_and_param_lists() {
        let card = one("BEGIN:VCARD\nitem1.TEL;type=pref:+49 30 555-0101\nitem1.X-ABLabel:_$!<Mobile>!$_\nTEL;TYPE=cell,voice;TYPE=pref:1\nTEL;HOME;VOICE:2\nEND:VCARD\n");
        let tel = card.get("TEL").expect("TEL");
        assert_eq!(tel.group.as_deref(), Some("item1"));
        assert!(tel.has_type("PREF"));
        assert_eq!(card.group("item1").count(), 2);
        let tels: Vec<_> = card.get_all("TEL").collect();
        assert_eq!(tels[1].params[0].values, ["cell", "voice"]);
        assert!(tels[1].has_type("CELL") && tels[1].has_type("pref"));
        assert!(tels[2].has_type("home") && tels[2].has_type("VOICE"));
        assert_eq!(
            card.get("X-ABLABEL").map(|p| p.name.as_str()),
            Some("X-ABLABEL")
        );
    }

    #[test]
    fn leniency() {
        assert_eq!(parse(b"not a vCard"), Err(ParseError::NoCards));
        assert_eq!(parse(b""), Err(ParseError::NoCards));
        // Unterminated card at EOF is dropped, earlier ones are kept.
        let cards = parse(
            b"junk\nBEGIN:VCARD\nFN:A\nEND:VCARD\nmore junk\nBEGIN:VCARD\nFN:Incomplete\nTEL:1",
        )
        .expect("parses");
        assert_eq!(cards.len(), 1);
        // A card interrupted by BEGIN is dropped.
        let cards = parse(b"BEGIN:VCARD\nFN:A\nBEGIN:VCARD\nFN:B\nEND:VCARD\n").expect("parses");
        assert_eq!(cards.len(), 1);
        assert_eq!(value(&cards[0], "FN"), "B");
        // Lines without a colon and empty names are skipped; lowercase begin/end work.
        let card = one("begin:vcard\nno colon here\n:empty\nfn:A\nend:vcard\n");
        assert_eq!(card.properties.len(), 1);
    }
}
