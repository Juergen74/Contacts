//! Lists (group cards) in the store: Apple import, round trips, operations,
//! missing members.

use std::fs;
use std::path::PathBuf;

use contacts_core::{export_groups, OnConflict, PhoneIndex, Store, StoreError, Version};

const JUERGEN: &str = "5E1A1B2C-0001-4D3E-9F00-AAAAAAAA0001";
const ANNA: &str = "5E1A1B2C-0002-4D3E-9F00-AAAAAAAA0002";
const FIRMA: &str = "5E1A1B2C-0003-4D3E-9F00-AAAAAAAA0003";
const LARS: &str = "5E1A1B2C-0008-4D3E-9F00-AAAAAAAA0008";
const FAMILIE: &str = "5E1A1B2C-9001-4D3E-9F00-BBBBBBBB0001";
const ARBEIT: &str = "5E1A1B2C-9002-4D3E-9F00-BBBBBBBB0002";

fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name);
    fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn temp_store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::open(dir.path().join("contacts")).expect("open");
    (dir, store)
}

/// A store with the Apple fixture and its two lists.
fn apple_store() -> (tempfile::TempDir, Store) {
    let (dir, mut store) = temp_store();
    let report = store.import(&fixture("apple-export.vcf"), OnConflict::Replace);
    assert_eq!(report.added.len(), 9);
    let report = store.import(&fixture("apple-groups.vcf"), OnConflict::Replace);
    assert!(
        report.added.is_empty() && report.failed.is_empty(),
        "{report:?}"
    );
    assert_eq!(report.lists, [FAMILIE, ARBEIT]);
    (dir, store)
}

#[test]
fn apple_group_cards_become_lists() {
    let (_dir, mut store) = apple_store();
    let loaded = store.load();
    assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
    assert_eq!(loaded.contacts.len(), 9, "group cards are not contacts");
    let names: Vec<&str> = loaded.groups.iter().map(|g| g.name.as_str()).collect();
    assert_eq!(names, ["Familie", "Arbeit"]);

    // The member that is not in the store is skipped.
    let familie = loaded.group(FAMILIE).expect("Familie");
    assert_eq!(familie.members, [JUERGEN, ANNA]);
    // A contact can be in several lists.
    let of_juergen: Vec<&str> = loaded.groups_of(JUERGEN).map(|g| g.name.as_str()).collect();
    assert_eq!(of_juergen, ["Familie", "Arbeit"]);
    // Members come in store order, not list order.
    let arbeit = loaded.group(ARBEIT).expect("Arbeit");
    let members: Vec<&str> = loaded.members(arbeit).map(|c| c.uid.as_str()).collect();
    assert_eq!(members, [JUERGEN, FIRMA, LARS]);

    // Stored as vCard 4.0 group cards; unknown properties are kept.
    let text = fs::read_to_string(store.path_of(FAMILIE).expect("file")).expect("read");
    assert!(text.contains("KIND:group\r\n"), "{text}");
    assert!(
        text.contains(&format!("MEMBER:urn:uuid:{ANNA}\r\n")),
        "{text}"
    );
    assert!(text.contains("X-ABUID:"), "{text}");
    assert!(!text.contains("X-ADDRESSBOOKSERVER-MEMBER"), "{text}");
}

#[test]
fn categories_do_not_make_lists() {
    let (_dir, mut store) = temp_store();
    store.import(&fixture("apple-export.vcf"), OnConflict::Replace);
    let loaded = store.load();
    assert!(loaded.groups.is_empty());
    let juergen = loaded
        .contacts
        .iter()
        .find(|c| c.uid == JUERGEN)
        .expect("J");
    assert_eq!(juergen.categories, ["Familie", "Freunde"]);
}

#[test]
fn lookups_and_search_ignore_lists() {
    let (_dir, mut store) = temp_store();
    store.import(&fixture("apple-export.vcf"), OnConflict::Replace);
    let before = PhoneIndex::build(&store.load_all().0, "49").names_by_key();
    store.import(&fixture("apple-groups.vcf"), OnConflict::Replace);
    let group = store.create_group("030 555-0100").expect("create");
    store.add_to_group(&group.uid, &[ANNA]).expect("add");
    let (contacts, _) = store.load_all();
    assert_eq!(contacts.len(), 9);
    assert_eq!(PhoneIndex::build(&contacts, "49").names_by_key(), before);
    let query = contacts_core::Query::new("Familie", "49");
    assert!(!contacts
        .iter()
        .any(|c| query.matches(c) && c.uid == FAMILIE));
}

#[test]
fn list_operations() {
    let (_dir, mut store) = apple_store();
    let files_of = |store: &Store| {
        [JUERGEN, ANNA].map(|uid| fs::read(store.path_of(uid).expect("path")).expect("read"))
    };
    let before = files_of(&store);

    let group = store.create_group("  Nachbarn ").expect("create");
    assert_eq!(group.name, "Nachbarn");
    assert!(matches!(
        store.create_group(" "),
        Err(StoreError::EmptyListName)
    ));
    assert_eq!(
        store
            .add_to_group(&group.uid, &[JUERGEN, ANNA])
            .expect("add"),
        2
    );
    assert_eq!(store.add_to_group(&group.uid, &[ANNA]).expect("again"), 0);
    assert!(matches!(
        store.add_to_group(&group.uid, &[ANNA, "nobody"]),
        Err(StoreError::NotFound(uid)) if uid == "nobody"
    ));
    assert!(matches!(
        store.add_to_group(JUERGEN, &[ANNA]),
        Err(StoreError::ListNotFound(_))
    ));
    // The contacts' own files are not touched.
    assert_eq!(files_of(&store), before);

    let renamed = store
        .rename_group(&group.uid, "Nachbarn Süd")
        .expect("rename");
    assert_eq!(renamed.members, [JUERGEN, ANNA]);
    assert_eq!(
        store
            .remove_from_group(&group.uid, &[JUERGEN, "x"])
            .expect("remove"),
        1
    );

    // A fresh Store (like a restart) sees the same.
    let mut again = Store::open(store.dir()).expect("open");
    let loaded = again.load();
    let found = loaded.group(&group.uid).expect("list");
    assert_eq!(
        (found.name.as_str(), found.members.as_slice()),
        ("Nachbarn Süd", &[ANNA.to_owned()][..])
    );

    store.delete_group(&group.uid).expect("delete");
    assert!(matches!(
        store.delete_group(ANNA),
        Err(StoreError::ListNotFound(_))
    ));
    let loaded = store.load();
    assert_eq!(loaded.groups.len(), 2);
    assert_eq!(loaded.contacts.len(), 9, "contacts stay");
}

#[test]
fn deleted_members_are_skipped_and_dropped_on_save() {
    let (_dir, mut store) = apple_store();
    store.delete(ANNA).expect("delete contact");
    assert_eq!(
        store.load().group(FAMILIE).expect("list").members,
        [JUERGEN]
    );
    let path = store.path_of(FAMILIE).expect("file").to_owned();
    assert!(
        fs::read_to_string(&path).expect("read").contains(ANNA),
        "file unchanged"
    );
    store.rename_group(FAMILIE, "Family").expect("rename");
    assert!(
        !fs::read_to_string(&path).expect("read").contains(ANNA),
        "dropped on save"
    );
}

#[test]
fn export_import_round_trip() {
    let (dir, mut store) = apple_store();
    for version in [Version::V3, Version::V4] {
        let text = store.export_group(FAMILIE, version).expect("export");
        assert_eq!(text.matches("BEGIN:VCARD").count(), 3, "2 contacts + list");
        if version == Version::V3 {
            assert!(
                text.contains("X-ADDRESSBOOKSERVER-KIND:group\r\n"),
                "{text}"
            );
            assert!(text.contains(&format!("X-ADDRESSBOOKSERVER-MEMBER:urn:uuid:{JUERGEN}")));
        }
        let mut target = Store::open(dir.path().join(format!("copy-{version:?}"))).expect("open");
        let report = target.import(text.as_bytes(), OnConflict::Replace);
        assert_eq!((report.added.len(), report.lists.len()), (2, 1));
        let loaded = target.load();
        let group = loaded.group(FAMILIE).expect("list");
        assert_eq!(group.name, "Familie");
        assert_eq!(group.members, [JUERGEN, ANNA]);
    }
    assert!(matches!(
        store.export_group(ANNA, Version::V3),
        Err(StoreError::ListNotFound(_))
    ));

    // Everything: contacts, then the lists.
    let loaded = store.load();
    let all = store.export(&[], Version::V3).expect("export")
        + &export_groups(&loaded.groups, Version::V3);
    let mut copy = Store::open(dir.path().join("all")).expect("open");
    let report = copy.import(all.as_bytes(), OnConflict::Replace);
    assert_eq!((report.added.len(), report.lists.len()), (9, 2));
    assert_eq!(copy.load().groups, loaded.groups);
}

#[test]
fn keep_both_points_lists_to_the_new_copies() {
    let (_dir, mut store) = apple_store();
    let text = store.export_group(FAMILIE, Version::V3).expect("export");
    let report = store.import(text.as_bytes(), OnConflict::KeepBoth);
    assert_eq!(report.added.len(), 2);
    let loaded = store.load();
    let familie = loaded.group(FAMILIE).expect("list");
    assert_eq!(
        familie.members, report.added,
        "the imported list holds the copies"
    );

    let report = store.import(text.as_bytes(), OnConflict::Skip);
    assert!(report.lists.is_empty());
    assert_eq!(report.skipped.len(), 2);
}

#[test]
fn conflicts_ignore_list_cards() {
    let (_dir, mut store) = apple_store();
    assert!(store.conflicts(&fixture("apple-groups.vcf")).is_empty());
}

#[test]
fn hand_made_file_with_contacts_and_a_list() {
    let (_dir, mut store) = temp_store();
    let text = "BEGIN:VCARD\r\nVERSION:4.0\r\nUID:a\r\nFN:Anna\r\nEND:VCARD\r\n\
        BEGIN:VCARD\r\nVERSION:4.0\r\nKIND:group\r\nUID:g\r\nFN:G\r\nMEMBER:urn:uuid:a\r\nEND:VCARD\r\n";
    fs::write(store.dir().join("by-hand.vcf"), text).expect("write");
    let loaded = store.load();
    assert_eq!(loaded.contacts.len(), 1);
    assert_eq!(loaded.group("g").expect("g").members, ["a"]);
    // Saving the list moves it to its own file and keeps the contact.
    store.rename_group("g", "Gruppe").expect("rename");
    let loaded = store.load();
    assert_eq!(loaded.contacts.len(), 1);
    assert_eq!(loaded.group("g").expect("g").name, "Gruppe");
    assert!(store.is_group("g") && !store.is_group("a"));
}

#[test]
fn count_contact_cards_leaves_lists_out() {
    assert_eq!(
        contacts_core::count_contact_cards(&fixture("apple-export.vcf")),
        9
    );
    assert_eq!(
        contacts_core::count_contact_cards(&fixture("apple-groups.vcf")),
        0
    );
    assert_eq!(contacts_core::count_contact_cards(b"not a vcard"), 0);
}
