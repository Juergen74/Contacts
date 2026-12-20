//! Fixture, round-trip and robustness tests for `vcard-lite`.

use std::path::PathBuf;

use vcard_lite::{
    decode_binary, parse, split_structured, write_v3, write_v4, Param, Property, VCard,
};

fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn cards(name: &str) -> Vec<VCard> {
    parse(&fixture(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
}

const FIXTURES: [&str; 3] = ["apple-export.vcf", "legacy-21.vcf", "v4.vcf"];

fn value<'a>(card: &'a VCard, name: &str) -> &'a str {
    card.get(name).map(|p| p.value.as_str()).unwrap_or_default()
}

/// A property in a version-independent form: binary values decoded, the
/// parameters that only describe the encoding removed.
#[derive(Debug, PartialEq)]
enum Normal {
    Text(Property),
    Binary {
        group: Option<String>,
        name: String,
        params: Vec<Param>,
        bytes: Vec<u8>,
        mime: Option<String>,
    },
}

fn normalize(card: &VCard) -> Vec<Normal> {
    card.properties
        .iter()
        .filter(|p| p.name != "VERSION")
        .map(|p| match decode_binary(p) {
            Some((bytes, mime)) => Normal::Binary {
                group: p.group.clone(),
                name: p.name.clone(),
                params: p
                    .params
                    .iter()
                    .filter(|q| {
                        !matches!(
                            q.name.as_str(),
                            "ENCODING" | "TYPE" | "VALUE" | "MEDIATYPE" | "BASE64"
                        )
                    })
                    .cloned()
                    .collect(),
                bytes,
                mime,
            },
            None => Normal::Text(p.clone()),
        })
        .collect()
}

fn without_version(card: &VCard) -> Vec<Property> {
    card.properties
        .iter()
        .filter(|p| p.name != "VERSION")
        .cloned()
        .collect()
}

#[test]
fn every_card_found_with_property_count() {
    let expected: [(&str, &[usize]); 3] = [
        ("apple-export.vcf", &[18, 10, 15, 12, 13, 14, 10, 12, 8]),
        ("legacy-21.vcf", &[3, 3, 4, 2, 2, 2, 2, 2, 2, 4]),
        ("v4.vcf", &[4, 11, 7]),
    ];
    for (name, counts) in expected {
        let found: Vec<usize> = cards(name).iter().map(|c| c.properties.len()).collect();
        assert_eq!(found, counts, "{name}");
    }
}

#[test]
fn apple_export_details() {
    let all = cards("apple-export.vcf");
    let juergen = &all[0];
    assert_eq!(value(juergen, "FN"), "Jürgen Müller");
    assert_eq!(value(juergen, "PRODID"), "-//Apple Inc.//macOS 15.2//EN");
    assert_eq!(
        split_structured(value(juergen, "N")),
        ["Müller", "Jürgen", "", "", ""]
    );

    let tel = juergen.get("TEL").expect("TEL");
    assert_eq!(tel.group.as_deref(), Some("item1"));
    assert!(tel.has_type("pref"));
    let label: Vec<_> = juergen
        .group("item1")
        .filter(|p| p.name == "X-ABLABEL")
        .collect();
    assert_eq!(label[0].value, "_$!<Mobile>!$_");
    let custom = juergen
        .group("item2")
        .find(|p| p.name == "X-ABLABEL")
        .expect("label");
    assert_eq!(custom.text(), "Ferienhaus");

    let adr = juergen.get("ADR").expect("ADR");
    assert!(adr.has_type("HOME"));
    assert_eq!(
        split_structured(&adr.value),
        ["", "", "Musterstr. 1", "Berlin", "", "10115", "Deutschland"]
    );
    assert_eq!(
        juergen.get("NOTE").map(Property::text).as_deref(),
        Some("Erste Zeile\nZweite Zeile, mit Komma")
    );

    let (photo, mime) = decode_binary(juergen.get("PHOTO").expect("PHOTO")).expect("decodes");
    assert_eq!(mime.as_deref(), Some("image/jpeg"));
    assert_eq!(photo.len(), 655);
    assert_eq!(&photo[..2], b"\xff\xd8");
    assert_eq!(&photo[photo.len() - 2..], b"\xff\xd9");

    let anna = &all[1];
    let bday = anna.get("BDAY").expect("BDAY");
    assert_eq!(bday.value, "1604-03-15");
    assert_eq!(
        bday.param("X-APPLE-OMIT-YEAR").map(|p| p.values.clone()),
        Some(vec!["1604".into()])
    );
    let cell = anna.get("TEL").expect("TEL");
    assert!(cell.has_type("CELL") && cell.has_type("voice") && cell.has_type("PREF"));

    let company = &all[2];
    assert_eq!(value(company, "X-ABSHOWAS"), "COMPANY");
    assert_eq!(
        split_structured(value(company, "ORG")),
        ["Beispiel GmbH", "Vertrieb"]
    );

    assert_eq!(value(&all[3], "FN"), "Jörg Größe");
    assert_eq!(value(&all[6], "TEL"), "**610");
    // The shared landline is on two cards.
    let landline = |c: &VCard| c.get_all("TEL").any(|t| t.value.ends_with("555-0100"));
    assert_eq!(all.iter().filter(|c| landline(c)).count(), 2);
}

#[test]
fn legacy_21_names_decode() {
    let all = cards("legacy-21.vcf");
    assert_eq!(value(&all[0], "FN"), "Jürgen Müller");
    assert_eq!(
        split_structured(value(&all[1], "N"))[..2],
        ["Müller", "Anna"]
    );
    assert_eq!(
        split_structured(value(&all[2], "N"))[..2],
        ["Größe", "Jörg"]
    );
    assert!(all[0]
        .get("TEL")
        .is_some_and(|t| t.has_type("HOME") && t.has_type("VOICE")));
    let (photo, mime) = decode_binary(all[2].get("PHOTO").expect("PHOTO")).expect("decodes");
    assert_eq!(
        (photo.as_slice(), mime.as_deref()),
        (&b"ABC"[..], Some("image/jpeg"))
    );
    assert_eq!(
        all[9].get("NOTE").map(Property::text).as_deref(),
        Some("Zeile eins\nZeile zwei mit einer sehr langen Fortsetzung, die umgebrochen ist")
    );
    for card in &all {
        for p in &card.properties {
            assert!(
                p.param("CHARSET").is_none()
                    && p.param("ENCODING")
                        .is_none_or(|e| e.values != ["QUOTED-PRINTABLE"])
            );
        }
    }
}

#[test]
fn v4_details() {
    let all = cards("v4.vcf");
    let other: Vec<_> = all[0].get_all("TEL").collect();
    assert_eq!(other[0].value, "tel:+49305550124");
    assert_eq!(other[1].params[0].values, ["test:work"]);
    let sabine = &all[1];
    let cell = sabine.get("TEL").expect("TEL");
    assert!(cell.has_type("cell") && cell.has_type("VOICE"));
    assert_eq!(value(sabine, "BDAY"), "--0315");
    let adr = sabine.get("ADR").expect("ADR");
    assert_eq!(
        adr.param("LABEL").map(|p| p.values.clone()),
        Some(vec!["Gartenweg 2\\nBerlin; Ortsteil: Mitte".into()])
    );
    let (photo, mime) = decode_binary(sabine.get("PHOTO").expect("PHOTO")).expect("decodes");
    assert_eq!((photo.len(), mime.as_deref()), (632, Some("image/jpeg")));
    assert_eq!(value(&all[2], "KIND"), "org");
}

#[test]
fn round_trip_v4_and_v3() {
    for name in FIXTURES {
        for (i, card) in cards(name).iter().enumerate() {
            for (version, text) in [("v4", write_v4(card)), ("v3", write_v3(card))] {
                let back =
                    parse(text.as_bytes()).unwrap_or_else(|e| panic!("{name}#{i} {version}: {e}"));
                assert_eq!(back.len(), 1, "{name}#{i} {version}");
                assert_eq!(
                    normalize(&back[0]),
                    normalize(card),
                    "{name}#{i} {version}\n{text}"
                );
            }
        }
    }
}

#[test]
fn round_trip_is_exact_in_the_source_version() {
    // Cards are kept property for property, photos included, when written in
    // the version they were read in.
    for card in cards("apple-export.vcf") {
        let back = parse(write_v3(&card).as_bytes()).expect("parses");
        assert_eq!(back[0], card);
    }
    for card in cards("v4.vcf") {
        let back = parse(write_v4(&card).as_bytes()).expect("parses");
        assert_eq!(without_version(&back[0]), without_version(&card));
    }
}

#[test]
fn written_lines_never_exceed_75_octets() {
    let mut card = VCard::new();
    card.push(Property::new(
        "FN",
        format!("{}😀{}", "a".repeat(71), "ü".repeat(60)),
    ));
    card.push(Property::new("NOTE", "😀".repeat(100)));
    let mut all = cards("apple-export.vcf");
    all.extend(cards("v4.vcf"));
    all.push(card.clone());
    for card in &all {
        for text in [write_v4(card), write_v3(card)] {
            assert!(text.ends_with("\r\n"));
            for line in text.split("\r\n") {
                assert!(line.len() <= 75, "{} octets: {line}", line.len());
            }
        }
    }
    let back = parse(write_v4(&card).as_bytes()).expect("parses");
    assert_eq!(without_version(&back[0]), card.properties);
}

/// Small deterministic xorshift generator, so the robustness test needs no dependency.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

fn exercise(input: &[u8]) {
    if let Ok(cards) = parse(input) {
        for card in &cards {
            for text in [write_v4(card), write_v3(card)] {
                for line in text.split("\r\n") {
                    assert!(line.len() <= 75);
                }
                let _ = parse(text.as_bytes());
            }
            for p in &card.properties {
                let _ = decode_binary(p);
                let _ = split_structured(&p.value);
                let _ = p.text();
            }
        }
    }
}

#[test]
fn never_panics_on_random_or_mutated_input() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    const SPECIAL: &[u8] = b":;,=\"\\.\r\n \t\xc3\xb6\xff\xf0BEGIN:VCARDEND";

    for _ in 0..2_000 {
        let len = rng.below(400);
        let bytes: Vec<u8> = (0..len)
            .map(|_| match rng.below(3) {
                0 => SPECIAL[rng.below(SPECIAL.len())],
                _ => rng.next() as u8,
            })
            .collect();
        exercise(&bytes);
        let mut wrapped = b"BEGIN:VCARD\n".to_vec();
        wrapped.extend_from_slice(&bytes);
        wrapped.extend_from_slice(b"\nEND:VCARD\n");
        exercise(&wrapped);
    }

    for name in FIXTURES {
        let original = fixture(name);
        for _ in 0..300 {
            let mut bytes = original.clone();
            for _ in 0..=rng.below(8) {
                if bytes.is_empty() {
                    break;
                }
                let at = rng.below(bytes.len());
                match rng.below(4) {
                    0 => bytes[at] = rng.next() as u8,
                    1 => bytes.insert(at, SPECIAL[rng.below(SPECIAL.len())]),
                    2 => {
                        bytes.remove(at);
                    }
                    _ => bytes.truncate(at),
                }
            }
            exercise(&bytes);
        }
    }
}
