//! M8: opening .vcf files given on the command line (the desktop file's `%F`) and the
//! German translation, driven through the real `contacts` binary.
//!
//! Needs a display (CI runs the tests under `xvfb-run`). The German test also needs
//! `msgfmt` and the `de_DE.UTF-8` locale. Without them the tests are skipped, except
//! when `CI` is set, where that is an error.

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

fn repo() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

fn fixture(name: &str) -> PathBuf {
    repo().join("tests/fixtures").join(name)
}

/// A `contacts --smoke-test` command with a temp home of its own.
fn contacts(home: &Path, args: &[&str]) -> Command {
    for sub in ["config", "state", "data", "cache", "runtime"] {
        std::fs::create_dir_all(home.join(sub)).expect("mkdir");
    }
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_contacts"));
    cmd.arg("--store")
        .arg(home.join("store"))
        .arg("--smoke-test")
        .args(args)
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_STATE_HOME", home.join("state"))
        .env("XDG_DATA_HOME", home.join("data"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("XDG_RUNTIME_DIR", home.join("runtime"))
        .env("GTK_A11Y", "none")
        .env("CONTACTS_SMOKE_SIZE", "1100x700");
    cmd
}

fn run(mut cmd: Command) -> String {
    let output = cmd.output().expect("the contacts binary starts");
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(output.status.success(), "smoke test failed:\n{stderr}");
    stderr
}

#[test]
fn vcf_file_argument_is_imported() {
    if !has_display() {
        return;
    }
    let home = tempfile::tempdir().expect("tempdir");
    let file = fixture("apple-export.vcf");
    // Like on the Mac, opening a .vcf asks "Import 9 Contacts?" first (M12).
    let mut cmd = contacts(home.path(), &[file.to_str().expect("UTF-8 path")]);
    cmd.env("CONTACTS_SMOKE_ANSWER", "import");
    let stderr = run(cmd);
    assert!(stderr.contains("smoke test: 9 contacts"), "{stderr}");

    // A relative path is resolved against the caller's directory; opening the same
    // file again asks about the conflicts instead of importing straight away.
    let mut cmd = contacts(home.path(), &["apple-export.vcf"]);
    cmd.current_dir(repo().join("tests/fixtures"));
    let stderr = run(cmd);
    assert!(stderr.contains("smoke test: 9 contacts"), "{stderr}");
    let mut store = contacts_core::Store::open(home.path().join("store")).expect("open");
    assert_eq!(store.load_all().0.len(), 9);
}

fn has_german_locale() -> bool {
    let output = Command::new("locale").arg("-a").output();
    let found = output.is_ok_and(|o| {
        String::from_utf8_lossy(&o.stdout)
            .lines()
            .any(|l| l.eq_ignore_ascii_case("de_DE.utf8") || l == "de_DE.UTF-8")
    });
    if !found {
        assert!(
            std::env::var_os("CI").is_none(),
            "the de_DE.UTF-8 locale is missing in CI: run locale-gen de_DE.UTF-8"
        );
        eprintln!("skipping: no de_DE.UTF-8 locale");
    }
    found
}

#[test]
fn german_window_title() {
    if !has_display() || !has_german_locale() {
        return;
    }
    let home = tempfile::tempdir().expect("tempdir");
    let messages = home.path().join("locale/de/LC_MESSAGES");
    std::fs::create_dir_all(&messages).expect("mkdir");
    let status = Command::new("msgfmt")
        .arg("--check")
        .arg("-o")
        .arg(messages.join("contacts.mo"))
        .arg(repo().join("po/de.po"))
        .status()
        .expect("msgfmt (gettext) is installed");
    assert!(status.success(), "msgfmt failed");

    let mut cmd = contacts(home.path(), &[]);
    cmd.env_remove("LC_ALL")
        .env_remove("LC_MESSAGES")
        .env_remove("LANGUAGE")
        .env("LANG", "de_DE.UTF-8")
        .env("CONTACTS_LOCALEDIR", home.path().join("locale"))
        .env("CONTACTS_SMOKE_EXPECT_TITLE", "Kontakte");
    let stderr = run(cmd);
    assert!(
        stderr.contains("window title \"Kontakte\""),
        "the window is not in German:\n{stderr}"
    );
}
