//! M6 on the core level: editing a contact through [`ContactDraft`] and saving it
//! keeps Apple-only data, writes custom labels Apple can read, and updates lookups.

use std::fs;
use std::path::PathBuf;

use contacts_core::{
    Contact, ContactDraft, DisplayOrder, FieldKind, Label, Labeled, OnConflict, PartialDate,
    PhoneIndex, Store, Version,
};

const JUERGEN: &str = "5E1A1B2C-0001-4D3E-9F00-AAAAAAAA0001";
const ERIKA: &str = "5E1A1B2C-0005-4D3E-9F00-AAAAAAAA0005";

fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name);
    fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The contact without `X-ABLABEL` entries in its fields' `related` lists.
fn without_label_companions(contact: &Contact) -> Contact {
    fn strip<T: Clone>(list: &[Labeled<T>]) -> Vec<Labeled<T>> {
        list.iter()
            .map(|f| {
                let mut f = f.clone();
                f.related.retain(|p| p.name != "X-ABLABEL");
                f
            })
            .collect()
    }
    let mut c = contact.clone();
    c.phones = strip(&c.phones);
    c.emails = strip(&c.emails);
    c.urls = strip(&c.urls);
    c.addresses = strip(&c.addresses);
    c.dates = strip(&c.dates);
    c.photo = None; // compared separately, to keep failure output short
    c
}

fn imported_store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut store = Store::open(dir.path().join("contacts")).expect("open");
    let report = store.import(&fixture("apple-export.vcf"), OnConflict::Replace);
    assert!(report.failed.is_empty(), "{report:?}");
    (dir, store)
}

#[test]
fn edit_keeps_apple_properties_and_custom_labels() {
    let (dir, mut store) = imported_store();
    let (contacts, _) = store.load_all();
    let juergen = contacts.iter().find(|c| c.uid == JUERGEN).expect("Jürgen");
    let erika = contacts.iter().find(|c| c.uid == ERIKA).expect("Erika");

    // Edit every kind of field on Jürgen.
    let mut draft = ContactDraft::edit(juergen);
    draft.name.family = "Müller-Lüdenscheidt".into();
    draft.name.middle = "Karl".into();
    draft.nickname = "Jürgi".into();
    draft.job_title = "Chef".into();
    let p = draft.add(FieldKind::Phone);
    draft.phones[p].value = "030 555-0199".into();
    draft.set_label(FieldKind::Phone, p, Label::Custom("Gartenhaus".into()));
    let e = draft.add(FieldKind::Email);
    draft.emails[e].value = "juergen@example.org".into();
    let u = draft.add(FieldKind::Url);
    draft.urls[u].value = "example.org".into();
    let a = draft.add(FieldKind::Address);
    draft.addresses[a].value.street = "Teststr. 9".into();
    draft.addresses[a].value.locality = "Rostock".into();
    draft.birthday = Some(PartialDate {
        year: None,
        month: 2,
        day: 29,
    });
    let d = draft.add(FieldKind::Date);
    draft.dates[d].value = PartialDate {
        year: Some(2001),
        month: 9,
        day: 8,
    };
    draft.note = "Line 1\nLine 2".into();
    let edited = draft.to_contact(DisplayOrder::GivenFirst);
    assert_eq!(edited.formatted_name, "Jürgen Karl Müller-Lüdenscheidt");
    let path = store.save(&edited).expect("save");

    // Erika: change only the job title; her X-SOCIALPROFILE and related names stay.
    let mut draft = ContactDraft::edit(erika);
    draft.job_title = "Lehrerin".into();
    store
        .save(&draft.to_contact(DisplayOrder::GivenFirst))
        .expect("save Erika");

    let text = fs::read_to_string(&path)
        .expect("read")
        .replace("\r\n ", "");
    for needle in [
        "X-ABUID:5E1A1B2C-0001-4D3E-9F00-AAAAAAAA0001:ABPerson",
        "X-ABADR:de",
        "X-ABLABEL:Ferienhaus",
        "X-ABLABEL:Gartenhaus",
        "BDAY:--0229",
    ] {
        assert!(text.contains(needle), "{needle} missing in\n{text}");
    }
    let gartenhaus_group = text
        .lines()
        .find(|l| l.ends_with("X-ABLABEL:Gartenhaus"))
        .and_then(|l| l.split_once('.'))
        .map(|(group, _)| group.to_owned())
        .expect("custom label in an itemN group");
    assert!(gartenhaus_group.starts_with("item"), "{gartenhaus_group}");
    assert!(
        text.lines()
            .any(|l| l.starts_with(&format!("{gartenhaus_group}.TEL"))
                && l.ends_with("030 555-0199")),
        "{text}"
    );

    // Survives a reload (an app restart) unchanged.
    let mut reopened = Store::open(store.dir()).expect("reopen");
    let (reloaded, errors) = reopened.load_all();
    assert!(errors.is_empty(), "{errors:?}");
    let again = reloaded.iter().find(|c| c.uid == JUERGEN).expect("Jürgen");
    // Reading back adds the X-ABLabel companions the writer created; otherwise equal.
    assert!(
        without_label_companions(again) == without_label_companions(&edited),
        "reloaded contact differs:\n{again:#?}"
    );
    assert!(again.photo == edited.photo, "photo changed");
    let erika_again = reloaded.iter().find(|c| c.uid == ERIKA).expect("Erika");
    assert_eq!(erika_again.job_title, "Lehrerin");
    assert_eq!(erika_again.extra, erika.extra);
    assert_eq!(erika_again.dates, erika.dates);

    // Lookups (what contactsd serves) see the new name and number.
    let index = PhoneIndex::build(&reloaded, "49");
    assert_eq!(
        index.names("+49 30 5550199"),
        ["Jürgen Karl Müller-Lüdenscheidt"]
    );
    assert_eq!(
        index.names("0151 5550101"),
        ["Jürgen Karl Müller-Lüdenscheidt"]
    );

    // Export for Apple (3.0) and import into a fresh store: the custom label is back.
    let exported = reopened.export(&[], Version::V3).expect("export");
    assert!(exported.contains("X-ABLabel:Gartenhaus") || exported.contains("X-ABLABEL:Gartenhaus"));
    let mut fresh = Store::open(dir.path().join("fresh")).expect("fresh");
    let report = fresh.import(exported.as_bytes(), OnConflict::Replace);
    assert!(report.failed.is_empty(), "{report:?}");
    let (fresh_contacts, _) = fresh.load_all();
    let j = fresh_contacts
        .iter()
        .find(|c| c.uid == JUERGEN)
        .expect("Jürgen");
    let phone = j
        .phones
        .iter()
        .find(|p| p.value == "030 555-0199")
        .expect("new phone");
    assert_eq!(phone.label, Label::Custom("Gartenhaus".into()));
    assert_eq!(j.birthday, edited.birthday);
    assert_eq!(j.note, "Line 1\nLine 2");
}

#[test]
fn new_contact_is_saved_in_its_own_file() {
    let (_dir, mut store) = imported_store();
    let mut draft = ContactDraft::new_contact(contacts_core::new_uid());
    assert!(draft.validate().is_err());
    draft.organization = "Neue Firma".into();
    draft.kind = contacts_core::Kind::Organization;
    let p = draft.add(FieldKind::Phone);
    draft.phones[p].value = "089 555-0177".into();
    draft.validate().expect("valid");
    let contact = draft.to_contact(DisplayOrder::GivenFirst);
    let path = store.save(&contact).expect("save");
    assert!(path.ends_with(format!("{}.vcf", contact.uid)));
    let (all, _) = store.load_all();
    let saved = all.iter().find(|c| c.uid == contact.uid).expect("saved");
    assert_eq!(saved.formatted_name, "Neue Firma");
    assert_eq!(saved.kind, contacts_core::Kind::Organization);
    assert_eq!(
        PhoneIndex::build(&all, "49").names("+49 89 5550177"),
        ["Neue Firma"]
    );
}
