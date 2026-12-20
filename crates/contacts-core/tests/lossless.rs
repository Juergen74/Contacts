//! Reading a card into a `Contact` and writing it back keeps every property.

use std::path::PathBuf;

use contacts_core::{Contact, Label, PartialDate};
use vcard_lite::{
    decode_binary, encode_base64, parse, split_structured, unescape_text, Property, VCard, Version,
};

fn cards(name: &str) -> Vec<VCard> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name);
    parse(&std::fs::read(&path).expect("read")).expect("parse")
}

/// One property in a version-independent form.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Norm {
    name: String,
    params: Vec<(String, String)>,
    value: String,
}

fn normalize(p: &Property) -> Norm {
    let mut params = Vec::new();
    for param in &p.params {
        if param.values.is_empty() {
            params.push(("TYPE".to_owned(), param.name.to_lowercase()));
            continue;
        }
        for value in param.values.iter().flat_map(|v| v.split(',')) {
            params.push((param.name.clone(), value.trim().to_lowercase()));
        }
    }
    // Preference: TYPE=pref (3.0) and PREF=1 (4.0) say the same.
    for param in &mut params {
        if param.0 == "PREF" {
            *param = ("TYPE".into(), "pref".into());
        }
    }
    let mut value = p.value.clone();
    match p.name.as_str() {
        "TEL" => {
            // TEL;VALUE=uri:tel:… is stored as a plain number.
            params.retain(|(n, _)| n != "VALUE");
            value = contacts_core::strip_tel_prefix(&value).to_owned();
        }
        "PHOTO" => {
            if let Some((bytes, _)) = decode_binary(p) {
                params.retain(|(n, _)| {
                    !matches!(n.as_str(), "ENCODING" | "TYPE" | "VALUE" | "MEDIATYPE")
                });
                value = encode_base64(&bytes);
            }
        }
        "BDAY" | "X-ABDATE" => {
            params.retain(|(n, _)| n != "X-APPLE-OMIT-YEAR");
            if let Some(date) = PartialDate::parse(&value) {
                value = format!("{date:?}");
            }
        }
        "N" | "ADR" | "ORG" => {
            let mut parts = split_structured(&value);
            while parts.last().is_some_and(String::is_empty) {
                parts.pop();
            }
            value = parts.join(";");
        }
        // 2.1 cards don't escape commas; compare the text.
        _ => value = unescape_text(&value),
    }
    params.sort();
    Norm {
        name: p.name.clone(),
        params,
        value,
    }
}

/// Properties without groups, and the contents of each group, both as sorted
/// multisets. Group names don't matter (item numbers are regenerated).
fn shape(card: &VCard) -> (Vec<Norm>, Vec<Vec<Norm>>) {
    let kept: Vec<&Property> = card
        .properties
        .iter()
        .filter(|p| !matches!(p.name.as_str(), "VERSION" | "PRODID"))
        // vCard 3.0 requires N, so an empty one is added to cards without.
        .filter(|p| !(p.name == "N" && split_structured(&p.value).iter().all(String::is_empty)))
        .collect();
    let mut all: Vec<Norm> = kept.iter().map(|p| normalize(p)).collect();
    all.sort();
    let mut names: Vec<String> = kept
        .iter()
        .filter_map(|p| p.group.as_ref().map(|g| g.to_lowercase()))
        .collect();
    names.sort();
    names.dedup();
    let mut groups: Vec<Vec<Norm>> = names
        .iter()
        .map(|g| {
            let mut members: Vec<Norm> = kept
                .iter()
                .filter(|p| p.group.as_ref().is_some_and(|x| x.eq_ignore_ascii_case(g)))
                .map(|p| normalize(p))
                .collect();
            members.sort();
            members
        })
        .collect();
    groups.sort();
    (all, groups)
}

fn source_version(card: &VCard) -> Version {
    match card.get("VERSION").map(|p| p.value.as_str()) {
        Some("4.0") => Version::V4,
        _ => Version::V3,
    }
}

#[test]
fn every_property_survives() {
    let mut checked = 0;
    for name in ["apple-export.vcf", "legacy-21.vcf", "v4.vcf"] {
        for card in cards(name) {
            let contact = Contact::from_vcard(&card);
            let version = source_version(&card);
            let written = contact.to_vcard_for(version);
            assert_eq!(
                shape(&written),
                shape(&card),
                "{name}: {}",
                contact.lookup_name()
            );

            // And through the actual text format, in both versions.
            for version in [Version::V3, Version::V4] {
                let text = vcard_lite::write(&contact.to_vcard_for(version), version);
                let back = parse(text.as_bytes()).expect("parse written");
                assert_eq!(back.len(), 1);
                assert_eq!(
                    Contact::from_vcard(&back[0]),
                    contact,
                    "{name} via {version:?}: {text}"
                );
            }
            checked += 1;
        }
    }
    assert_eq!(checked, 9 + 10 + 3);
}

#[test]
fn edits_are_written() {
    let apple = cards("apple-export.vcf");
    let mut juergen = Contact::from_vcard(&apple[0]);

    // A changed Apple label replaces the X-ABLabel and its item group.
    juergen.phones[0].set_label(Label::Work);
    juergen.phones[2].set_label(Label::Custom("Boot".into()));
    juergen.phones[1].set_label(Label::Custom("Garten".into()));
    let text = vcard_lite::write_v3(&juergen.to_vcard_for(Version::V3));
    assert!(
        text.contains("\r\nTEL;TYPE=WORK;TYPE=pref:+49 151 555-0101\r\n"),
        "{text}"
    );
    assert!(!text.contains("Mobile"));
    assert!(text.contains(".X-ABLABEL:Boot\r\n"), "{text}");
    assert!(text.contains(".TEL;TYPE=VOICE:030 555-0100\r\n"), "{text}");
    assert!(text.contains(".X-ABLABEL:Garten\r\n"), "{text}");
    let back = Contact::from_vcard(&parse(text.as_bytes()).expect("parse")[0]);
    let labels = |c: &Contact| c.phones.iter().map(|p| p.label.clone()).collect::<Vec<_>>();
    assert_eq!(labels(&back), labels(&juergen));
    assert_eq!(vcard_lite::write_v3(&back.to_vcard_for(Version::V3)), text);

    // Group numbers never collide with groups kept in `extra`.
    let erika = Contact::from_vcard(&apple[4]);
    let card = erika.to_vcard_for(Version::V4);
    let mut groups: Vec<_> = card
        .properties
        .iter()
        .filter_map(|p| p.group.clone().map(|g| (g, p.name.clone())))
        .collect();
    groups.sort();
    assert_eq!(
        groups,
        [
            ("item1".to_owned(), "X-ABDATE".to_owned()),
            ("item1".to_owned(), "X-ABLABEL".to_owned()),
            ("item2".to_owned(), "X-ABLABEL".to_owned()),
            ("item2".to_owned(), "X-ABRELATEDNAMES".to_owned()),
        ]
    );
}

#[test]
fn store_format_is_vcard4() {
    let apple = cards("apple-export.vcf");
    let anna = Contact::from_vcard(&apple[1]);
    let text = vcard_lite::write_v4(&anna.to_vcard());
    assert!(text.starts_with("BEGIN:VCARD\r\nVERSION:4.0\r\n"));
    assert!(text.contains("\r\nBDAY:--0315\r\n"), "{text}");
    assert!(
        text.contains("\r\nTEL;TYPE=cell;TYPE=VOICE;PREF=1:+49 160 555-0103\r\n"),
        "{text}"
    );
    let company = Contact::from_vcard(&apple[2]);
    let text = vcard_lite::write_v4(&company.to_vcard());
    assert!(
        text.contains("\r\nKIND:org\r\n") && !text.contains("X-ABSHOWAS"),
        "{text}"
    );
    assert!(
        !text.contains("\r\nN:"),
        "an empty N is not written in 4.0: {text}"
    );
    let text = vcard_lite::write_v3(&company.to_vcard_for(Version::V3));
    assert!(
        text.contains("\r\nX-ABSHOWAS:COMPANY\r\n") && !text.contains("KIND"),
        "{text}"
    );
    assert!(text.contains("\r\nN:;;;;\r\n"), "{text}");
}
