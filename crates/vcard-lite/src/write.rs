//! The writer: vCard 3.0 and 4.0, CRLF, folded at 75 octets.

use crate::binary::{decode_binary, encode_base64, is_inline_base64, split_data_uri};
use crate::model::{Param, Property, VCard};

/// The vCard version to write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Version {
    /// vCard 3.0 (RFC 2426), best for Apple Contacts.
    V3,
    /// vCard 4.0 (RFC 6350), the store format.
    V4,
}

impl Version {
    fn as_str(self) -> &'static str {
        match self {
            Version::V3 => "3.0",
            Version::V4 => "4.0",
        }
    }
}

/// Maximum octets per physical line, not counting CRLF.
const MAX_LINE: usize = 75;

/// Writes a card as vCard 4.0 (see [`write`]).
pub fn write_v4(card: &VCard) -> String {
    write(card, Version::V4)
}

/// Writes a card as vCard 3.0 (see [`write`]).
pub fn write_v3(card: &VCard) -> String {
    write(card, Version::V3)
}

/// Writes several cards into one string, one after the other.
pub fn write_all(cards: &[VCard], version: Version) -> String {
    cards.iter().map(|card| write(card, version)).collect()
}

/// Writes one card: CRLF line endings, `VERSION` right after `BEGIN` (any `VERSION`
/// property in the card is replaced), lines folded at 75 octets without splitting a
/// UTF-8 sequence, parameter values quoted when they contain `:`, `;` or `,`.
/// Groups are kept. Embedded binary values are converted to the version's form:
/// a `data:` URI in 4.0, `ENCODING=b;TYPE=JPEG` in 3.0.
pub fn write(card: &VCard, version: Version) -> String {
    let mut out = String::new();
    out.push_str("BEGIN:VCARD\r\n");
    push_folded(&mut out, &format!("VERSION:{}", version.as_str()));
    for property in &card.properties {
        if matches!(property.name.as_str(), "VERSION" | "BEGIN" | "END") {
            continue;
        }
        let converted = convert_binary(property, version);
        push_folded(
            &mut out,
            &content_line(converted.as_ref().unwrap_or(property)),
        );
    }
    out.push_str("END:VCARD\r\n");
    out
}

/// Re-encodes an embedded binary value for the target version, or `None` if the
/// property can be written as it is.
fn convert_binary(property: &Property, version: Version) -> Option<Property> {
    match version {
        Version::V4 if is_inline_base64(property) => {
            let (bytes, mime) = decode_binary(property)?;
            let mime = mime.unwrap_or_else(|| "application/octet-stream".to_owned());
            let params = property
                .params
                .iter()
                .filter(|p| !matches!(p.name.as_str(), "ENCODING" | "TYPE" | "BASE64"))
                .cloned()
                .collect();
            Some(Property {
                group: property.group.clone(),
                name: property.name.clone(),
                params,
                value: format!("data:{mime};base64,{}", encode_base64(&bytes)),
            })
        }
        Version::V3 if split_data_uri(&property.value).is_some() => {
            let (bytes, mime) = decode_binary(property)?;
            let mut params: Vec<Param> = property
                .params
                .iter()
                .filter(|p| !matches!(p.name.as_str(), "VALUE" | "MEDIATYPE"))
                .cloned()
                .collect();
            params.push(Param::new("ENCODING", &["b"]));
            if let Some(mime) = mime {
                let subtype = mime
                    .rsplit('/')
                    .next()
                    .unwrap_or(&mime)
                    .to_ascii_uppercase();
                params.push(Param::new("TYPE", &[subtype.as_str()]));
            }
            Some(Property {
                group: property.group.clone(),
                name: property.name.clone(),
                params,
                value: encode_base64(&bytes),
            })
        }
        _ => None,
    }
}

fn content_line(property: &Property) -> String {
    let mut line = String::new();
    if let Some(group) = property.group.as_deref().filter(|g| !g.is_empty()) {
        line.push_str(group);
        line.push('.');
    }
    line.push_str(&property.name);
    for param in &property.params {
        line.push(';');
        line.push_str(&param.name);
        if param.values.is_empty() {
            continue;
        }
        line.push('=');
        for (i, value) in param.values.iter().enumerate() {
            if i > 0 {
                line.push(',');
            }
            // A double quote cannot be written inside a parameter value.
            let value = value.replace('"', "'");
            if value.contains([':', ';', ',']) {
                line.push('"');
                line.push_str(&value);
                line.push('"');
            } else {
                line.push_str(&value);
            }
        }
    }
    line.push(':');
    // The value should already be escaped; guard against raw line breaks anyway.
    if property.value.contains(['\r', '\n']) {
        line.push_str(
            &property
                .value
                .replace("\r\n", "\\n")
                .replace(['\r', '\n'], "\\n"),
        );
    } else {
        line.push_str(&property.value);
    }
    line
}

/// Appends `line` folded to at most 75 octets per physical line, plus CRLF.
fn push_folded(out: &mut String, line: &str) {
    let mut rest = line;
    let mut limit = MAX_LINE;
    loop {
        if rest.len() <= limit {
            out.push_str(rest);
            out.push_str("\r\n");
            return;
        }
        let mut cut = limit;
        while !rest.is_char_boundary(cut) {
            cut -= 1;
        }
        out.push_str(&rest[..cut]);
        out.push_str("\r\n ");
        rest = &rest[cut..];
        // Continuation lines start with a space, which counts towards the limit.
        limit = MAX_LINE - 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folded(line: &str) -> String {
        let mut out = String::new();
        push_folded(&mut out, line);
        out
    }

    #[test]
    fn short_line_unchanged() {
        assert_eq!(folded("FN:A"), "FN:A\r\n");
        assert_eq!(folded(&"x".repeat(75)), format!("{}\r\n", "x".repeat(75)));
    }

    #[test]
    fn folds_at_75_octets() {
        let out = folded(&"x".repeat(200));
        for line in out.split("\r\n") {
            assert!(line.len() <= 75, "{} octets", line.len());
        }
        assert_eq!(out.split("\r\n").next().map(str::len), Some(75));
        let joined: String = out
            .split("\r\n")
            .enumerate()
            .map(|(i, l)| {
                if i == 0 {
                    l
                } else {
                    l.strip_prefix(' ').unwrap_or(l)
                }
            })
            .collect();
        assert_eq!(joined, "x".repeat(200));
    }

    #[test]
    fn emoji_at_fold_point_stays_intact() {
        // 73 ASCII octets, then a 4-byte emoji that would straddle octet 75.
        for prefix in 70..76 {
            let line = format!("{}😀tail", "a".repeat(prefix));
            let out = folded(&line);
            for physical in out.split("\r\n") {
                assert!(physical.len() <= 75);
            }
            // Every physical line is valid UTF-8 on its own (it is a &str slice) and
            // the emoji survives unfolding.
            let unfolded = out.replace("\r\n ", "");
            assert_eq!(unfolded.trim_end(), line);
        }
    }

    #[test]
    fn params_quoted_and_groups_kept() {
        let property = Property::new("TEL", "+49 30 555-0101")
            .with_group("item1")
            .with_param("TYPE", &["cell", "voice"])
            .with_param("LABEL", &["a:b"])
            .with_param("X-NOTE", &["x,y"])
            .with_param("HOME", &[]);
        assert_eq!(
            content_line(&property),
            "item1.TEL;TYPE=cell,voice;LABEL=\"a:b\";X-NOTE=\"x,y\";HOME:+49 30 555-0101"
        );
    }

    #[test]
    fn version_first_and_crlf() {
        let mut card = VCard::new();
        card.push(Property::new("FN", "A"));
        card.push(Property::new("VERSION", "2.1"));
        assert_eq!(
            write_v3(&card),
            "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:A\r\nEND:VCARD\r\n"
        );
        assert_eq!(
            write_v4(&card),
            "BEGIN:VCARD\r\nVERSION:4.0\r\nFN:A\r\nEND:VCARD\r\n"
        );
    }

    #[test]
    fn photo_conversion() {
        let mut card = VCard::new();
        card.push(
            Property::new("PHOTO", "QUJD")
                .with_param("ENCODING", &["b"])
                .with_param("TYPE", &["JPEG"]),
        );
        assert!(write_v4(&card).contains("\r\nPHOTO:data:image/jpeg;base64,QUJD\r\n"));
        assert!(write_v3(&card).contains("\r\nPHOTO;ENCODING=b;TYPE=JPEG:QUJD\r\n"));

        let mut v4 = VCard::new();
        v4.push(Property::new("PHOTO", "data:image/png;base64,QUJD"));
        assert!(write_v3(&v4).contains("\r\nPHOTO;ENCODING=b;TYPE=PNG:QUJD\r\n"));
        assert!(write_v4(&v4).contains("\r\nPHOTO:data:image/png;base64,QUJD\r\n"));
    }
}
