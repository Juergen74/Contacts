//! Imports the shared fixtures and FritzMonitor's test cards into a temporary
//! store and checks the model, lookups and store behaviour end to end.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use contacts_core::{
    join_names, Config, Contact, Kind, Label, OnConflict, PartialDate, PhoneIndex, Store, Version,
};

fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name);
    fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).expect("metadata").permissions().mode() & 0o777
}

/// A fresh store in a subfolder of a temp dir (so `open` creates it).
fn temp_store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::open(dir.path().join("contacts")).expect("open");
    (dir, store)
}

fn lookup(contacts: &[Contact], number: &str) -> String {
    join_names(&PhoneIndex::build(contacts, "49").names(number))
}

fn by_name<'a>(contacts: &'a [Contact], name: &str) -> &'a Contact {
    contacts
        .iter()
        .find(|c| c.lookup_name() == name)
        .unwrap_or_else(|| panic!("no contact {name}"))
}

#[test]
fn fritzmonitor_vcard_cases() {
    let (_dir, mut store) = temp_store();
    let report = store.import(
        b"\xef\xbb\xbfBEGIN:VCARD\r\nVERSION:3.0\r\n\
          FN:Example\\, J\xc3\xb6\r\n rg\r\n\
          item1.TEL;TYPE=HOME:(030) 555-0123\r\n\
          TEL:0305550124\r\nEND:VCARD\r\n\
          BEGIN:VCARD\nVERSION:4.0\nFN:Other\n\
          TEL;VALUE=uri:tel:+49305550124\n\
          TEL;TYPE=\"test:work\":tel:+49305550125\nEND:VCARD\n\
          BEGIN:VCARD\nFN:Incomplete\nTEL:0305550126",
        OnConflict::Replace,
    );
    assert_eq!((report.added.len(), report.failed.len()), (2, 0));
    let (contacts, errors) = store.load_all();
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(lookup(&contacts, "0049 30 5550123"), "Example, Jörg");
    assert_eq!(lookup(&contacts, "0305550125"), "Other");
    assert_eq!(lookup(&contacts, "0305550124"), "Example, Jörg / Other");
    assert_eq!(lookup(&contacts, "0305550126"), "");
    assert_eq!(lookup(&contacts, "anonymous"), "");

    let report = store.import(b"not a vCard", OnConflict::Replace);
    assert_eq!(report.failed.len(), 1);
    assert!(report.added.is_empty());
}

#[test]
fn fritzmonitor_legacy_cases() {
    let (_dir, mut store) = temp_store();
    let report = store.import(&fixture("legacy-21.vcf"), OnConflict::Replace);
    assert_eq!(report.added.len(), 10, "{report:?}");
    let (contacts, errors) = store.load_all();
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(
        lookup(&contacts, "0305550200"),
        "Jürgen Müller / Anna Müller"
    );
    assert_eq!(lookup(&contacts, "0305550201"), "Jörg Größe");
    assert_eq!(lookup(&contacts, "0305550202"), "B / C / D +2");
    assert_eq!(lookup(&contacts, "+49 171 5550203"), "Max Beispiel");
    let max = by_name(&contacts, "Max Beispiel");
    assert_eq!(
        max.note,
        "Zeile eins\nZeile zwei mit einer sehr langen Fortsetzung, die umgebrochen ist"
    );
    assert!(max.phones[0].preferred);
    assert_eq!(max.phones[0].label, Label::Mobile);
    let joerg = by_name(&contacts, "Jörg Größe");
    let photo = joerg.photo.as_ref().expect("photo");
    assert_eq!(
        (photo.bytes.as_slice(), photo.mime.as_str()),
        (&b"ABC"[..], "image/jpeg")
    );
}

#[test]
fn apple_export_imports_one_file_per_card() {
    let (dir, mut store) = temp_store();
    let report = store.import(&fixture("apple-export.vcf"), OnConflict::Replace);
    assert_eq!(report.added.len(), 9, "{report:?}");
    assert!(report.failed.is_empty());

    let store_dir = dir.path().join("contacts");
    assert_eq!(mode(&store_dir), 0o700);
    let mut files: Vec<_> = fs::read_dir(&store_dir)
        .expect("read_dir")
        .map(|e| e.expect("entry").path())
        .collect();
    files.sort();
    assert_eq!(files.len(), 9);
    for file in &files {
        assert_eq!(mode(file), 0o600, "{}", file.display());
        assert_eq!(
            vcard_lite::parse(&fs::read(file).expect("read"))
                .expect("parse")
                .len(),
            1
        );
    }
    assert_eq!(
        files[0].file_name().and_then(|n| n.to_str()),
        Some("5E1A1B2C-0001-4D3E-9F00-AAAAAAAA0001.vcf")
    );

    // Reloading gives exactly what was imported.
    let imported: Vec<Contact> = vcard_lite::parse(&fixture("apple-export.vcf"))
        .expect("parse")
        .iter()
        .map(Contact::from_vcard)
        .collect();
    let (loaded, errors) = Store::open(&store_dir).expect("reopen").load_all();
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(loaded, imported);

    // Details.
    let juergen = by_name(&loaded, "Jürgen Müller");
    let labels: Vec<_> = juergen.phones.iter().map(|p| p.label.clone()).collect();
    assert_eq!(
        labels,
        [
            Label::Mobile,
            Label::Home,
            Label::Custom("Ferienhaus".into())
        ]
    );
    assert!(juergen.phones[0].preferred && !juergen.phones[1].preferred);
    assert_eq!(juergen.phones[2].label.display(), "Ferienhaus");
    assert_eq!(juergen.emails[0].label, Label::Home);
    assert_eq!(juergen.addresses[0].value.street, "Musterstr. 1");
    assert_eq!(juergen.addresses[0].value.locality, "Berlin");
    assert_eq!(juergen.addresses[0].related[0].name, "X-ABADR");
    assert_eq!(
        juergen.birthday,
        Some(PartialDate {
            year: Some(1980),
            month: 4,
            day: 1
        })
    );
    assert_eq!(juergen.note, "Erste Zeile\nZweite Zeile, mit Komma");
    assert_eq!(juergen.categories, ["Familie", "Freunde"]);
    let photo = juergen.photo.as_ref().expect("photo");
    assert_eq!(photo.mime, "image/jpeg");
    assert!(photo.bytes.starts_with(&[0xFF, 0xD8]));

    let anna = by_name(&loaded, "Anna Müller");
    assert_eq!(
        anna.birthday,
        Some(PartialDate {
            year: None,
            month: 3,
            day: 15
        })
    );
    assert_eq!(anna.phones[0].label, Label::Mobile);

    let company = by_name(&loaded, "Beispiel GmbH");
    assert_eq!(company.kind, Kind::Organization);
    assert_eq!(
        (company.organization.as_str(), company.department.as_str()),
        ("Beispiel GmbH", "Vertrieb")
    );
    assert_eq!(company.phones[1].label, Label::WorkFax);
    assert_eq!(
        company.urls[0].label,
        Label::Custom("_$!<HomePage>!$_".into())
    );
    assert_eq!(company.urls[0].label.display(), "homepage");
    assert_eq!(company.addresses[0].value.street, "Industriestr. 5\nHaus B");

    let erika = by_name(&loaded, "Erika Mustermann");
    assert_eq!(erika.nickname, "Riki");
    assert_eq!(erika.phones[0].label, Label::Iphone);
    assert_eq!(
        erika.dates[0].value,
        PartialDate {
            year: Some(2005),
            month: 6,
            day: 18
        }
    );
    assert_eq!(erika.dates[0].label.display(), "anniversary");
    assert!(erika.extra.iter().any(|p| p.name == "X-ABRELATEDNAMES"));

    let hp = by_name(&loaded, "Dr. Hans-Peter Karl von Musterhausen jun.");
    assert_eq!(hp.name.prefix, "Dr.");
    assert_eq!(hp.name.suffix, "jun.");
    let labels: Vec<_> = hp.phones.iter().map(|p| p.label.clone()).collect();
    assert_eq!(labels, [Label::Main, Label::Pager, Label::HomeFax]);
    assert_eq!(hp.addresses[0].label, Label::Work);
    assert_eq!(hp.addresses[0].value.po_box, "Postfach 12 34");

    let lars = by_name(&loaded, "Lars Ölbaum");
    assert_eq!(lars.phones[0].label, Label::Custom("Büro Wien".into()));
    assert_eq!(lars.emails[0].label, Label::Other);

    // Lookups on the Apple data.
    assert_eq!(
        lookup(&loaded, "030 555-0100"),
        "Jürgen Müller / Anna Müller"
    );
    assert_eq!(lookup(&loaded, "0151 5550101"), "Jürgen Müller");
    assert_eq!(lookup(&loaded, "+49 30 5550110"), "Beispiel GmbH");
    assert_eq!(lookup(&loaded, "0043 1 5550150"), "Lars Ölbaum");
    assert_eq!(lookup(&loaded, "**610"), "");
    let index = PhoneIndex::build(&loaded, "49");
    let shared = index.lookup("030 555-0100");
    assert_eq!(shared[0].label, Label::Home);
    assert_eq!(shared[1].uid, "5E1A1B2C-0002-4D3E-9F00-AAAAAAAA0002");
}

#[test]
fn reimport_conflicts() {
    let (_dir, mut store) = temp_store();
    let apple = fixture("apple-export.vcf");
    store.import(&apple, OnConflict::Replace);

    let report = store.import(&apple, OnConflict::Skip);
    assert_eq!((report.added.len(), report.skipped.len()), (0, 9));

    let edited = String::from_utf8(apple.clone())
        .expect("utf8")
        .replace("FN:Anna Müller", "FN:Anna Schmidt");
    let report = store.import(edited.as_bytes(), OnConflict::Replace);
    assert_eq!((report.added.len(), report.replaced.len()), (0, 9));
    let (contacts, _) = store.load_all();
    assert_eq!(contacts.len(), 9);
    assert_eq!(lookup(&contacts, "0160 5550103"), "Anna Schmidt");

    let report = store.import(&apple, OnConflict::KeepBoth);
    assert_eq!(report.added.len(), 9);
    let (contacts, _) = store.load_all();
    assert_eq!(contacts.len(), 18);
    // New UIDs (UUID v7, "019…") sort before Apple's "5E1A…" file names.
    assert_eq!(
        lookup(&contacts, "0160 5550103"),
        "Anna Müller / Anna Schmidt"
    );
}

#[test]
fn export_round_trips() {
    for version in [Version::V3, Version::V4] {
        let (_dir, mut store) = temp_store();
        for name in ["apple-export.vcf", "legacy-21.vcf", "v4.vcf"] {
            store.import(&fixture(name), OnConflict::Replace);
        }
        let (contacts, _) = store.load_all();
        let text = store.export(&[], version).expect("export");
        let (_dir2, mut fresh) = temp_store();
        let report = fresh.import(text.as_bytes(), OnConflict::Replace);
        assert_eq!(report.added.len(), contacts.len());
        let (again, _) = fresh.load_all();
        assert_eq!(again, contacts, "{version:?}");
    }

    let (_dir, mut store) = temp_store();
    store.import(&fixture("apple-export.vcf"), OnConflict::Replace);
    let uid = "5E1A1B2C-0002-4D3E-9F00-AAAAAAAA0002".to_owned();
    let one = store
        .export(std::slice::from_ref(&uid), Version::V3)
        .expect("export");
    assert!(one.contains("FN:Anna Müller") && !one.contains("Jürgen"));
    assert!(one.contains("BDAY;X-APPLE-OMIT-YEAR=1604:1604-03-15"));
    assert!(store.export(&["missing".into()], Version::V3).is_err());
}

#[test]
fn save_is_atomic() {
    let (dir, mut store) = temp_store();
    store.import(&fixture("apple-export.vcf"), OnConflict::Replace);
    let (contacts, _) = store.load_all();
    let mut anna = by_name(&contacts, "Anna Müller").clone();
    let path = store.path_of(&anna.uid).expect("path").to_owned();
    let before = fs::read(&path).expect("read");

    // Make the temporary file impossible to create: a folder in its place.
    let name = path.file_name().and_then(|n| n.to_str()).expect("name");
    let temp = dir.path().join("contacts").join(format!(".{name}.tmp"));
    fs::create_dir(&temp).expect("mkdir");
    anna.formatted_name = "Changed".into();
    assert!(store.save(&anna).is_err());
    assert_eq!(fs::read(&path).expect("read"), before);
    assert!(temp.is_dir(), "a folder in the way is not removed");
    let (after, errors) = store.load_all();
    assert!(errors.is_empty(), "the folder is ignored: {errors:?}");
    assert_eq!(by_name(&after, "Anna Müller").uid, anna.uid);

    fs::remove_dir(&temp).expect("rmdir");
    assert_eq!(store.save(&anna).expect("save"), path);
    assert!(!temp.exists());
    let (after, _) = store.load_all();
    assert_eq!(by_name(&after, "Changed").uid, anna.uid);
}

#[test]
fn hand_made_files() {
    let (dir, mut store) = temp_store();
    let root = dir.path().join("contacts");
    fs::write(
        root.join("family.vcf"),
        "BEGIN:VCARD\nVERSION:3.0\nFN:One\nTEL:0305550301\nEND:VCARD\n\
         BEGIN:VCARD\nVERSION:3.0\nFN:Two\nTEL:0305550302\nEND:VCARD\n\
         BEGIN:VCARD\nVERSION:3.0\nUID:three\nFN:Three\nEND:VCARD\n",
    )
    .expect("write");
    fs::write(root.join("broken.vcf"), "garbage").expect("write");
    fs::write(
        root.join("single.vcf"),
        "BEGIN:VCARD\nFN:Single\nEND:VCARD\n",
    )
    .expect("write");
    fs::write(
        root.join("zdup.vcf"),
        "BEGIN:VCARD\nUID:three\nFN:Dup\nEND:VCARD\n",
    )
    .expect("write");
    fs::write(
        root.join(".hidden.vcf"),
        "BEGIN:VCARD\nFN:Hidden\nEND:VCARD\n",
    )
    .expect("write");
    fs::write(root.join(".x.vcf.tmp"), "BEGIN:VCARD\nFN:Temp\nEND:VCARD\n").expect("write");
    fs::write(root.join("notes.txt"), "BEGIN:VCARD\nFN:Text\nEND:VCARD\n").expect("write");
    fs::create_dir(root.join("sub.vcf")).expect("mkdir");

    let (contacts, errors) = store.load_all();
    let names: Vec<_> = contacts.iter().map(Contact::lookup_name).collect();
    // Sorted by file name: broken, family (3 cards), single, zdup.
    assert_eq!(names, ["One", "Two", "Three", "Single"]);
    let uids: Vec<_> = contacts.iter().map(|c| c.uid.as_str()).collect();
    assert_eq!(uids, ["family-1", "family-2", "three", "single"]);
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert!(errors[0].path.ends_with("broken.vcf"));
    assert!(errors[1].path.ends_with("zdup.vcf"));
    assert!(errors[1].message.contains("three"));

    // Saving a card from the shared file moves it to its own file.
    let mut two = contacts[1].clone();
    two.note = "edited".into();
    let path = store.save(&two).expect("save");
    assert!(path.ends_with("family-2.vcf"));
    let (contacts, _) = store.load_all();
    let names: Vec<_> = contacts.iter().map(Contact::lookup_name).collect();
    // "family-2.vcf" sorts before "family.vcf".
    assert_eq!(names, ["Two", "One", "Three", "Single"]);
    assert_eq!(contacts[0].note, "edited");
    // The rest of the shared file kept stable UIDs.
    assert_eq!(contacts[1].uid, "family-1");

    store.delete("family-1").expect("delete");
    let (contacts, _) = store.load_all();
    let names: Vec<_> = contacts.iter().map(Contact::lookup_name).collect();
    assert_eq!(names, ["Two", "Three", "Single"]);
    store.delete("single").expect("delete");
    assert!(!root.join("single.vcf").exists());
    assert!(store.delete("single").is_err());
}

#[test]
fn file_names_and_collisions() {
    let (dir, mut store) = temp_store();
    let root = dir.path().join("contacts");
    let mut contact = Contact {
        uid: "urn:uuid:1".into(),
        formatted_name: "A".into(),
        ..Contact::default()
    };
    assert!(store
        .save(&contact)
        .expect("save")
        .ends_with("urn_uuid_1.vcf"));
    contact.uid = "urn_uuid_1".into();
    assert!(store
        .save(&contact)
        .expect("save")
        .ends_with("urn_uuid_1-2.vcf"));
    contact.uid = "urn/uuid/1".into();
    assert!(store
        .save(&contact)
        .expect("save")
        .ends_with("urn_uuid_1-3.vcf"));
    // Saving again keeps the file.
    contact.formatted_name = "B".into();
    assert!(store
        .save(&contact)
        .expect("save")
        .ends_with("urn_uuid_1-3.vcf"));
    let (contacts, _) = Store::open(&root).expect("open").load_all();
    let uids: Vec<_> = contacts.iter().map(|c| c.uid.as_str()).collect();
    // Store order is file name order: "-2.vcf" and "-3.vcf" sort before ".vcf".
    assert_eq!(uids, ["urn_uuid_1", "urn/uuid/1", "urn:uuid:1"]);
    contact.uid = String::new();
    assert!(store.save(&contact).is_err());
}

#[test]
fn refuses_world_writable_symlink() {
    let dir = tempfile::tempdir().expect("tempdir");
    let open = dir.path().join("open");
    fs::create_dir(&open).expect("mkdir");
    fs::set_permissions(&open, fs::Permissions::from_mode(0o777)).expect("chmod");
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&open, &link).expect("symlink");
    let err = Store::open(&link).expect_err("must refuse");
    assert!(err.to_string().contains("everyone can write"), "{err}");

    let private = dir.path().join("private");
    fs::create_dir(&private).expect("mkdir");
    fs::set_permissions(&private, fs::Permissions::from_mode(0o700)).expect("chmod");
    let link2 = dir.path().join("link2");
    std::os::unix::fs::symlink(&private, &link2).expect("symlink");
    assert!(Store::open(&link2).is_ok());

    let file = dir.path().join("file");
    fs::write(&file, "").expect("write");
    assert!(Store::open(&file).is_err());
}

#[test]
fn display_names() {
    let config = Config::default();
    let (_dir, mut store) = temp_store();
    store.import(&fixture("legacy-21.vcf"), OnConflict::Replace);
    store.import(
        b"BEGIN:VCARD\nUID:e\nEMAIL:x@example.org\nEND:VCARD\n\
          BEGIN:VCARD\nUID:n\nEND:VCARD\n",
        OnConflict::Replace,
    );
    let (contacts, _) = store.load_all();
    let names: Vec<_> = contacts.iter().map(|c| c.display_name(&config)).collect();
    assert!(names.contains(&"Anna Müller".to_owned()));
    assert!(names.contains(&"x@example.org".to_owned()));
    assert!(names.contains(&"No Name".to_owned()));
    // Not listed in lookups without a name.
    let e = contacts.iter().find(|c| c.uid == "e").expect("e");
    assert_eq!(e.lookup_name(), "");
}

/// 5,000 synthetic contacts load and index in under a second (release build).
/// Run with `cargo test --release -p contacts-core -- --ignored`.
#[test]
#[ignore = "timing test, run in release mode"]
fn load_5000_contacts_fast() {
    let (_dir, mut store) = temp_store();
    for i in 0..5000 {
        let contact = Contact {
            uid: format!("LOAD-{i:05}"),
            formatted_name: format!("Person {i}"),
            phones: vec![
                contacts_core::Labeled::new(Label::Mobile, format!("+49 151 {i:07}")),
                contacts_core::Labeled::new(Label::Home, format!("030 {i:07}")),
            ],
            emails: vec![contacts_core::Labeled::new(
                Label::Home,
                format!("p{i}@example.org"),
            )],
            note: "Synthetic contact for the load test".into(),
            ..Contact::default()
        };
        store.save(&contact).expect("save");
    }
    let start = std::time::Instant::now();
    let mut fresh = Store::open(store.dir()).expect("open");
    let (contacts, errors) = fresh.load_all();
    let index = PhoneIndex::build(&contacts, "49");
    let elapsed = start.elapsed();
    assert!(errors.is_empty());
    assert_eq!(contacts.len(), 5000);
    assert_eq!(index.len(), 10_000);
    assert!(elapsed.as_millis() < 1000, "took {elapsed:?}");
    eprintln!("load_all + PhoneIndex::build for 5000 contacts: {elapsed:?}");
}
