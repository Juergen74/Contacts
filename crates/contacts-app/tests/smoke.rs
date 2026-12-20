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

fn run_smoke(store: &Path, size: &str, extra_env: &[(&str, &str)]) {
    let output = Command::new(env!("CARGO_BIN_EXE_contacts"))
        .arg("--store")
        .arg(store)
        .arg("--smoke-test")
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
