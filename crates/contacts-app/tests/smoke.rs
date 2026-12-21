//! Runs the window's `--smoke-test` on a store holding the synthetic fixtures.
//!
//! Needs a display: CI runs it under `xvfb-run`. Without one it is skipped, except
//! when `CI` is set, where a missing display is an error.

use std::path::Path;
use std::process::Command;

fn has_display() -> bool {
    ["DISPLAY", "WAYLAND_DISPLAY"]
        .iter()
        .any(|v| std::env::var_os(v).is_some_and(|s| !s.is_empty()))
}

fn fixtures() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures"))
}

fn run_smoke(store: &Path, size: &str, extra_env: &[(&str, &str)]) -> String {
    run_smoke_mode(store, "view", size, extra_env)
}

fn run_smoke_mode(store: &Path, mode: &str, size: &str, extra_env: &[(&str, &str)]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_contacts"))
        .arg("--store")
        .arg(store)
        .arg(format!("--smoke-test={mode}"))
        .env("CONTACTS_SMOKE_SIZE", size)
        .env("GTK_A11Y", "none")
        .envs(extra_env.iter().copied())
        .output()
        .expect("the contacts binary starts");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "smoke test failed ({}):\n{stderr}",
        output.status
    );
    assert!(
        stderr.contains("card shown: true") || stderr.contains("0 contacts"),
        "{stderr}"
    );
    stderr.into_owned()
}

fn imported_store(dir: &Path) -> Result<std::path::PathBuf, Box<dyn std::error::Error>> {
    let store_dir = dir.join("store");
    let mut store = contacts_core::Store::open(&store_dir)?;
    for name in ["apple-export.vcf", "v4.vcf"] {
        let report = store.import(
            &std::fs::read(fixtures().join(name))?,
            contacts_core::OnConflict::Replace,
        );
        assert!(report.failed.is_empty(), "{name}: {report:?}");
    }
    Ok(store_dir)
}

fn load(store_dir: &Path) -> Vec<contacts_core::Contact> {
    let mut store = contacts_core::Store::open(store_dir).expect("open");
    let (contacts, errors) = store.load_all();
    assert!(errors.is_empty(), "{errors:?}");
    contacts
}

#[test]
fn smoke_test_wide_medium_narrow() -> Result<(), Box<dyn std::error::Error>> {
    if !has_display() {
        assert!(
            std::env::var_os("CI").is_none(),
            "no display in CI: run the tests under xvfb-run"
        );
        eprintln!("skipping the GUI smoke test: no display");
        return Ok(());
    }
    let dir = tempfile::tempdir()?;
    let store_dir = dir.path().join("store");
    let mut store = contacts_core::Store::open(&store_dir)?;
    for name in ["apple-export.vcf", "v4.vcf"] {
        let report = store.import(
            &std::fs::read(fixtures().join(name))?,
            contacts_core::OnConflict::Replace,
        );
        assert!(report.failed.is_empty(), "{name}: {report:?}");
    }
    let shot = dir.path().join("narrow.png");
    let shot_text = shot.to_string_lossy().into_owned();
    run_smoke(&store_dir, "1100x700", &[]);
    run_smoke(&store_dir, "700x600", &[]);
    run_smoke(
        &store_dir,
        "400x700",
        &[
            ("CONTACTS_SMOKE_SHOW_CARD", "1"),
            ("CONTACTS_SMOKE_SEARCH", "muller"),
            ("CONTACTS_SMOKE_SCREENSHOT", &shot_text),
        ],
    );
    assert!(std::fs::metadata(&shot)?.len() > 1000);

    // An empty store shows the empty state and still succeeds.
    let empty = dir.path().join("empty");
    run_smoke(&empty, "1100x700", &[]);
    Ok(())
}

#[test]
fn smoke_test_edit_new_save_delete() -> Result<(), Box<dyn std::error::Error>> {
    if !has_display() {
        assert!(
            std::env::var_os("CI").is_none(),
            "no display in CI: run the tests under xvfb-run"
        );
        eprintln!("skipping the GUI smoke test: no display");
        return Ok(());
    }
    let dir = tempfile::tempdir()?;
    let store_dir = imported_store(dir.path())?;
    let before = load(&store_dir);

    // Edit mode opens (wide and narrow) and a new contact starts empty; nothing is saved.
    run_smoke_mode(&store_dir, "edit", "1100x700", &[]);
    run_smoke_mode(
        &store_dir,
        "edit",
        "400x700",
        &[("CONTACTS_SMOKE_SHOW_CARD", "1")],
    );
    run_smoke_mode(&store_dir, "new", "1100x700", &[]);
    assert_eq!(
        load(&store_dir),
        before,
        "opening the editor changed the store"
    );

    // Editing and saving through the window writes the file; extra data stays.
    let stderr = run_smoke_mode(
        &store_dir,
        "edit-save",
        "1100x700",
        &[
            ("CONTACTS_SMOKE_JOB_TITLE", "Smoke Tester"),
            ("CONTACTS_SMOKE_GIVEN_NAME", "Sabina"),
        ],
    );
    assert!(stderr.contains("saved contact"), "{stderr}");
    let after = load(&store_dir);
    assert_eq!(after.len(), before.len());
    let edited = after
        .iter()
        .find(|c| c.job_title == "Smoke Tester")
        .expect("the edited contact");
    assert_eq!(edited.name.given, "Sabina");
    let original = before
        .iter()
        .find(|c| c.uid == edited.uid)
        .expect("same UID");
    assert_eq!(edited.extra, original.extra);
    assert_eq!(edited.phones, original.phones);
    assert!(edited.formatted_name.starts_with("Sabina"), "{edited:?}");

    // Deleting removes exactly that contact from the store.
    let stderr = run_smoke_mode(&store_dir, "delete", "1100x700", &[]);
    assert!(stderr.contains("deleted contact"), "{stderr}");
    let remaining = load(&store_dir);
    assert_eq!(remaining.len(), before.len() - 1);
    assert!(!remaining.iter().any(|c| c.uid == edited.uid));
    Ok(())
}

/// M9: the lists sidebar toggle and the edit form's "Delete Contact" button.
#[test]
fn smoke_test_sidebar_and_edit_form_delete() -> Result<(), Box<dyn std::error::Error>> {
    if !has_display() {
        assert!(
            std::env::var_os("CI").is_none(),
            "no display in CI: run the tests under xvfb-run"
        );
        eprintln!("skipping the GUI smoke test: no display");
        return Ok(());
    }
    let dir = tempfile::tempdir()?;
    let store_dir = imported_store(dir.path())?;
    let before = load(&store_dir);

    // Wide: the sidebar shows; F9 hides it. Narrow: it starts hidden (overlay).
    let stderr = run_smoke(&store_dir, "1100x700", &[]);
    assert!(stderr.contains("sidebar shown: true"), "{stderr}");
    let stderr = run_smoke_mode(&store_dir, "toggle-sidebar", "1100x700", &[]);
    assert!(stderr.contains("sidebar shown: false"), "{stderr}");
    let stderr = run_smoke(&store_dir, "600x700", &[]);
    assert!(stderr.contains("sidebar shown: false"), "{stderr}");
    let stderr = run_smoke_mode(&store_dir, "toggle-sidebar", "600x700", &[]);
    assert!(stderr.contains("sidebar shown: true"), "{stderr}");

    // The edit form of a saved contact has the button, a new contact's doesn't.
    let stderr = run_smoke_mode(&store_dir, "edit", "1100x700", &[]);
    assert!(stderr.contains("delete button: true"), "{stderr}");
    let stderr = run_smoke_mode(&store_dir, "new", "1100x700", &[]);
    assert!(stderr.contains("delete button: false"), "{stderr}");

    // Deleting from the edit form ends edit mode and deletes the contact.
    let stderr = run_smoke_mode(&store_dir, "edit-delete", "1100x700", &[]);
    assert!(stderr.contains("deleted contact"), "{stderr}");
    assert!(stderr.contains("editing: false"), "{stderr}");
    assert_eq!(load(&store_dir).len(), before.len() - 1);
    Ok(())
}
