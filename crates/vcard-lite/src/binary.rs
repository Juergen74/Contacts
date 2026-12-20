//! Binary values (photos, logos).

use base64::alphabet;
use base64::engine::{DecodePaddingMode, Engine, GeneralPurpose, GeneralPurposeConfig};

use crate::model::Property;

/// Lenient decoder: padding optional, trailing bits allowed.
const LENIENT: GeneralPurpose = GeneralPurpose::new(
    &alphabet::STANDARD,
    GeneralPurposeConfig::new()
        .with_decode_padding_mode(DecodePaddingMode::Indifferent)
        .with_decode_allow_trailing_bits(true),
);

/// Standard base64 with padding, as written by [`crate::write_v3`] and [`crate::write_v4`].
pub fn encode_base64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn decode_base64(text: &str) -> Option<Vec<u8>> {
    let compact: String = text.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    LENIENT.decode(compact).ok()
}

/// Whether the property uses the vCard 2.1/3.0 inline base64 encoding
/// (`ENCODING=b`, `ENCODING=BASE64`, or a bare `BASE64` parameter).
pub(crate) fn is_inline_base64(property: &Property) -> bool {
    property
        .param_values("ENCODING")
        .any(|v| v.eq_ignore_ascii_case("b") || v.eq_ignore_ascii_case("BASE64"))
        || property
            .params
            .iter()
            .any(|p| p.values.is_empty() && p.name == "BASE64")
}

/// Splits a `data:` URI into its media type and base64 payload. Only base64 data
/// URIs are supported.
pub(crate) fn split_data_uri(value: &str) -> Option<(Option<String>, &str)> {
    let rest = value.trim();
    let prefix = rest.get(..5)?;
    if !prefix.eq_ignore_ascii_case("data:") {
        return None;
    }
    let (meta, data) = rest[5..].split_once(',')?;
    let mut parts = meta.split(';');
    let mime = parts.next().map(str::trim).filter(|m| !m.is_empty());
    if !parts.any(|p| p.trim().eq_ignore_ascii_case("base64")) {
        return None;
    }
    Some((mime.map(str::to_ascii_lowercase), data))
}

/// Media type of a vCard 3.0 binary property from its `TYPE` parameter:
/// `JPEG` → `image/jpeg`, a full `image/png` stays as it is.
fn mime_from_type(property: &Property) -> Option<String> {
    let kind = property.param_values("TYPE").next()?;
    Some(if kind.contains('/') {
        kind.to_ascii_lowercase()
    } else {
        format!("image/{}", kind.to_ascii_lowercase())
    })
}

/// Decodes a binary value: vCard 3.0 `ENCODING=b` / 2.1 `ENCODING=BASE64` with
/// `TYPE=JPEG`, or a vCard 4.0 `data:image/jpeg;base64,…` URI. Whitespace inside the
/// base64 text is ignored. Returns the bytes and the media type when one is given;
/// `None` for anything else (such as a plain URL) or broken base64.
pub fn decode_binary(property: &Property) -> Option<(Vec<u8>, Option<String>)> {
    if let Some((mime, data)) = split_data_uri(&property.value) {
        return Some((decode_base64(data)?, mime));
    }
    if is_inline_base64(property) {
        return Some((decode_base64(&property.value)?, mime_from_type(property)));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_variants() {
        let v3 = Property::new("PHOTO", "QUJD")
            .with_param("ENCODING", &["b"])
            .with_param("TYPE", &["JPEG"]);
        assert_eq!(
            decode_binary(&v3),
            Some((b"ABC".to_vec(), Some("image/jpeg".into())))
        );

        let v21 = Property::new("PHOTO", "QU JD\n").with_param("ENCODING", &["BASE64"]);
        assert_eq!(decode_binary(&v21), Some((b"ABC".to_vec(), None)));

        let bare = Property::new("PHOTO", "QUI").with_param("BASE64", &[]);
        assert_eq!(decode_binary(&bare), Some((b"AB".to_vec(), None)));

        let v4 = Property::new("PHOTO", "data:image/PNG;base64,QUJD");
        assert_eq!(
            decode_binary(&v4),
            Some((b"ABC".to_vec(), Some("image/png".into())))
        );

        assert_eq!(
            decode_binary(&Property::new("PHOTO", "https://example.org/a.jpg")),
            None
        );
        assert_eq!(
            decode_binary(&Property::new("PHOTO", "data:text/plain,hello")),
            None
        );
        let broken = Property::new("PHOTO", "!!!").with_param("ENCODING", &["b"]);
        assert_eq!(decode_binary(&broken), None);
    }

    #[test]
    fn encode_round_trip() {
        let bytes: Vec<u8> = (0..=255).collect();
        assert_eq!(decode_base64(&encode_base64(&bytes)), Some(bytes));
    }
}
