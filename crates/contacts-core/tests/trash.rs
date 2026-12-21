//! M10: deleting several contacts into the store's hidden `.trash/` and restoring them.

use contacts_core::{OnConflict, Store, TRASH_DIR};
use std::fs;
use std::os::unix::fs::PermissionsExt;

fn card(uid: &str, name: &str) -> String {
    format!(
        "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{uid}\r\nFN:{name}\r\nTEL:+49 30 {}\r\nEND:VCARD\r\n",
        uid.len()
    )
}

fn uids(store: &mut Store) -> Vec<String> {
    let (contacts, errors) = store.load_all();
    assert!(errors.is_empty(), "{errors:?}");
    let mut uids: Vec<String> = contacts.into_iter().map(|c| c.uid).collect();
    uids.sort();
    uids
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn delete_many_and_restore() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut store = Store::open(dir.path().join("s")).expect("open");
    let text: String = ["a", "b", "c", "d", "e"]
        .iter()
        .map(|u| card(u, &u.to_uppercase()))
        .collect();
    assert_eq!(
        store
            .import(text.as_bytes(), OnConflict::Replace)
            .added
            .len(),
        5
    );
    let before: Vec<(String, Vec<u8>)> = ["a", "c", "e"]
        .iter()
        .map(|u| {
            let path = store.path_of(u).expect("path").to_owned();
            (path.display().to_string(), fs::read(&path).expect("read"))
        })
        .collect();

    let (trashed, failed) = store.delete_many(&strings(&["a", "c", "e", "zz"]));
    assert_eq!(trashed.len(), 3);
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].0, "zz");
    assert_eq!(uids(&mut store), ["b", "d"]);

    let trash = store.trash_dir();
    assert_eq!(trash, dir.path().join("s").join(TRASH_DIR));
    assert_eq!(
        fs::metadata(&trash).expect("trash").permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(store.trash_files().len(), 3);
    for item in &trashed {
        assert!(item.file.starts_with(&trash), "{item:?}");
        assert!(!item.original.exists());
    }

    let (restored, failed) = store.restore(&trashed);
    assert!(failed.is_empty(), "{failed:?}");
    assert_eq!(restored, ["a", "c", "e"]);
    assert_eq!(uids(&mut store), ["a", "b", "c", "d", "e"]);
    assert!(store.trash_files().is_empty());
    // Every byte is back, under the old file name.
    for (path, bytes) in before {
        assert_eq!(fs::read(&path).expect("restored"), bytes, "{path}");
    }
}

#[test]
fn shared_files_and_name_clashes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store_dir = dir.path().join("s");
    fs::create_dir(&store_dir).expect("mkdir");
    // A hand-made file with three cards.
    let shared = store_dir.join("family.vcf");
    fs::write(
        &shared,
        card("x", "Xaver") + &card("y", "Yvonne") + &card("z", "Zoe"),
    )
    .expect("write");
    let mut store = Store::open(&store_dir).expect("open");
    assert_eq!(uids(&mut store), ["x", "y", "z"]);

    let (trashed, failed) = store.delete_many(&strings(&["y"]));
    assert!(failed.is_empty(), "{failed:?}");
    assert_eq!(uids(&mut store), ["x", "z"]);
    let text = fs::read_to_string(&shared).expect("shared");
    assert!(!text.contains("Yvonne") && text.contains("Xaver"), "{text}");

    let (restored, _) = store.restore(&trashed);
    assert_eq!(restored, ["y"]);
    assert_eq!(uids(&mut store), ["x", "y", "z"]);
    // Restored into a file of its own.
    let path = store.path_of("y").expect("path").to_owned();
    assert_ne!(path, shared);
    assert!(fs::read_to_string(path)
        .expect("own file")
        .contains("Yvonne"));

    // Two deletes of files with the same name don't overwrite each other in the trash.
    let (first, _) = store.delete_many(&strings(&["y"]));
    store.import(card("y", "Yvonne 2").as_bytes(), OnConflict::Replace);
    let (second, _) = store.delete_many(&strings(&["y"]));
    assert_ne!(first[0].file, second[0].file);
    assert_eq!(store.trash_files().len(), 2);

    // A UID that is back in the store is not restored over.
    store.import(card("y", "Yvonne 3").as_bytes(), OnConflict::Replace);
    let (restored, failed) = store.restore(&first);
    assert!(restored.is_empty());
    assert_eq!(failed.len(), 1);
    assert_eq!(store.trash_files().len(), 2);

    assert_eq!(store.empty_trash().expect("empty"), 2);
    assert!(store.trash_files().is_empty());
}

#[test]
fn trash_is_not_read_as_contacts() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut store = Store::open(dir.path().join("s")).expect("open");
    store.import(card("a", "Anna").as_bytes(), OnConflict::Replace);
    let (trashed, _) = store.delete_many(&strings(&["a"]));
    assert_eq!(trashed.len(), 1);
    // A fresh Store (like contactsd) sees no contact.
    let mut other = Store::open(dir.path().join("s")).expect("open");
    assert!(uids(&mut other).is_empty());
    // The original file name was taken meanwhile: restore picks another one.
    fs::write(&trashed[0].original, card("b", "Bert")).expect("write");
    let (restored, _) = store.restore(&trashed);
    assert_eq!(restored, ["a"]);
    assert_ne!(store.path_of("a"), Some(trashed[0].original.as_path()));
    assert_eq!(uids(&mut store), ["a", "b"]);
}
