//! M10: deleting several contacts at once, with Undo, through the real `contacts`
//! binary. Needs a display (CI runs the tests under `xvfb-run`); without one the
//! test is skipped, except that a missing display is an error when `CI` is set.

use std::path::{Path, PathBuf};
use std::process::Command;

fn has_display() -> bool {
    let found = ["DISPLAY", "WAYLAND_DISPLAY"]
        .iter()
        .any(|v| std::env::var_os(v).is_some_and(|s| !s.is_empty()));
    if !found {
        assert!(
            std::env::var_os("CI").is_none(),
            "no display in CI: run the tests under xvfb-run"
        );
        eprintln!("skipping: no display");
    }
    found
}

fn fixture(name: &str) -> PathBuf {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures")).join(name)
}

fn uids(store: &Path) -> Vec<String> {
    let mut store = contacts_core::Store::open(store).expect("open");
    let (contacts, errors) = store.load_all();
    assert!(errors.is_empty(), "{errors:?}");
    let mut uids: Vec<String> = contacts.into_iter().map(|c| c.uid).collect();
    uids.sort();
    uids
}

fn smoke(home: &Path, mode: &str, env: &[(&str, &str)]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_contacts"))
        .arg("--store")
        .arg(home.join("store"))
        .arg(format!("--smoke-test={mode}"))
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_STATE_HOME", home.join("state"))
        .env("XDG_DATA_HOME", home.join("data"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("XDG_RUNTIME_DIR", home.join("runtime"))
        .env("GTK_A11Y", "none")
        .env("CONTACTS_SMOKE_SIZE", "1100x700")
        .envs(env.iter().copied())
        .output()
        .expect("the contacts binary starts");
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(output.status.success(), "{mode} failed:\n{stderr}");
    stderr
}

#[test]
fn delete_several_and_undo() {
    if !has_display() {
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let home = dir.path();
    for sub in ["config", "state", "data", "cache", "runtime"] {
        std::fs::create_dir_all(home.join(sub)).expect("mkdir");
    }
    let store_dir = home.join("store");
    let mut store = contacts_core::Store::open(&store_dir).expect("open");
    let bytes = std::fs::read(fixture("apple-export.vcf")).expect("fixture");
    assert!(store
        .import(&bytes, contacts_core::OnConflict::Replace)
        .failed
        .is_empty());
    let before = uids(&store_dir);
    assert!(before.len() >= 5, "{before:?}");

    // Make the first contact My Card, then select 5 and delete them, then Undo.
    smoke(home, "my-card", &[]);
    let config_file = home.join("config/contacts/config.toml");
    let config = std::fs::read_to_string(&config_file).expect("config");
    assert!(config.contains("me_uid = "), "{config}");
    let shot = home.join("multi.png");
    let stderr = smoke(
        home,
        "delete-many",
        &[
            ("CONTACTS_SMOKE_SELECT", "5"),
            ("CONTACTS_SMOKE_UNDO", "1"),
            ("CONTACTS_SMOKE_SCREENSHOT", shot.to_str().expect("utf-8")),
        ],
    );
    assert!(
        stderr.contains("5 selected, multi delete button: true"),
        "{stderr}"
    );
    assert!(
        stderr.contains(&format!("after delete {} contacts", before.len() - 5)),
        "{stderr}"
    );
    assert!(stderr.contains("restored 5 contacts"), "{stderr}");
    assert!(stderr.contains("selection size 5"), "{stderr}");
    assert_eq!(uids(&store_dir), before);
    let config = std::fs::read_to_string(&config_file).expect("config");
    assert!(
        config.contains("me_uid = "),
        "My Card back after Undo: {config}"
    );

    // Without Undo: 3 are gone, wait in the hidden trash, and My Card is cleared.
    let stderr = smoke(home, "delete-many", &[("CONTACTS_SMOKE_SELECT", "3")]);
    assert_eq!(stderr.matches("deleted contact").count(), 3, "{stderr}");
    let after = uids(&store_dir);
    assert_eq!(after.len(), before.len() - 3);
    let trash = store_dir.join(contacts_core::TRASH_DIR);
    assert_eq!(std::fs::read_dir(&trash).expect("trash").count(), 3);
    let config = std::fs::read_to_string(&config_file).expect("config");
    assert!(!config.contains("me_uid = "), "My Card cleared: {config}");

    // The next start empties the hidden trash; the contacts stay deleted.
    smoke(home, "view", &[]);
    assert_eq!(std::fs::read_dir(&trash).expect("trash").count(), 0);
    assert_eq!(uids(&store_dir), after);
}
