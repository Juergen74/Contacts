//! M12: the lists sidebar through the real `contacts` binary: make a list, drag
//! contacts onto it, remove one, see it again after a restart, a new contact made
//! inside a list, an import into a new list, a replaced contacts folder and the
//! hidden trash emptied on close. Needs a display (CI runs the tests under
//! `xvfb-run`); without one the test is skipped, except that a missing display is
//! an error when `CI` is set.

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

struct Home {
    dir: tempfile::TempDir,
}

impl Home {
    fn new() -> Home {
        let dir = tempfile::tempdir().expect("tempdir");
        for sub in ["config", "state", "data", "cache", "runtime"] {
            std::fs::create_dir_all(dir.path().join(sub)).expect("mkdir");
        }
        Home { dir }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn store_dir(&self) -> PathBuf {
        self.path("store")
    }

    fn store(&self) -> contacts_core::Store {
        contacts_core::Store::open(self.store_dir()).expect("open")
    }

    fn import(&self, name: &str) -> usize {
        let bytes = std::fs::read(fixture(name)).expect("fixture");
        let report = self
            .store()
            .import(&bytes, contacts_core::OnConflict::Replace);
        assert!(report.failed.is_empty(), "{report:?}");
        report.added.len()
    }

    /// The lists as (name, number of contacts), sorted by name.
    fn lists(&self) -> Vec<(String, usize)> {
        let loaded = self.store().load();
        assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
        let mut lists: Vec<(String, usize)> = loaded
            .groups
            .iter()
            .map(|g| (g.name.clone(), g.members.len()))
            .collect();
        lists.sort();
        lists
    }

    fn smoke(&self, mode: &str, env: &[(&str, &str)]) -> String {
        let output = Command::new(env!("CARGO_BIN_EXE_contacts"))
            .arg("--store")
            .arg(self.store_dir())
            .arg(format!("--smoke-test={mode}"))
            .env("XDG_CONFIG_HOME", self.path("config"))
            .env("XDG_STATE_HOME", self.path("state"))
            .env("XDG_DATA_HOME", self.path("data"))
            .env("XDG_CACHE_HOME", self.path("cache"))
            .env("XDG_RUNTIME_DIR", self.path("runtime"))
            .env("GTK_A11Y", "none")
            .env("CONTACTS_SMOKE_SIZE", "1100x700")
            .envs(env.iter().copied())
            .output()
            .expect("the contacts binary starts");
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(output.status.success(), "{mode} failed:\n{stderr}");
        stderr
    }
}

#[test]
fn make_a_list_drag_in_two_and_remove_one() {
    if !has_display() {
        return;
    }
    let home = Home::new();
    let total = home.import("apple-export.vcf");
    let shot = home.path("lists.png");
    let stderr = home.smoke(
        "lists",
        &[("CONTACTS_SMOKE_SCREENSHOT", shot.to_str().expect("utf-8"))],
    );
    assert!(
        stderr.contains("new list Some(\"Untitled List\")"),
        "{stderr}"
    );
    assert!(stderr.contains("dragging 2 contacts"), "{stderr}");
    assert!(stderr.contains("added 2 contacts to list"), "{stderr}");
    assert!(stderr.contains("in the list 2 shown"), "{stderr}");
    assert!(stderr.contains("after remove 1 shown"), "{stderr}");
    assert!(
        stderr.contains("lists [Familie (1)], shown list Some(\"Familie\"), 1 shown"),
        "{stderr}"
    );
    assert!(std::fs::metadata(&shot).expect("screenshot").len() > 1000);
    assert_eq!(home.lists(), [("Familie".to_owned(), 1)]);
    // The contacts are all still there.
    assert_eq!(home.store().load_all().0.len(), total);

    // After a restart the list is still there and can be opened.
    let stderr = home.smoke("view", &[("CONTACTS_SMOKE_OPEN_LIST", "familie")]);
    assert!(
        stderr.contains("shown list Some(\"Familie\"), 1 shown"),
        "{stderr}"
    );
    assert!(stderr.contains("card shown: true"), "{stderr}");

    // A new contact made inside the list goes into it (and into All Contacts).
    home.smoke(
        "new-save",
        &[
            ("CONTACTS_SMOKE_OPEN_LIST", "Familie"),
            ("CONTACTS_SMOKE_GIVEN_NAME", "Neu"),
        ],
    );
    assert_eq!(home.lists(), [("Familie".to_owned(), 2)]);
    assert_eq!(home.store().load_all().0.len(), total + 1);

    // A second list gets its own name; the Delete key inside it asks first, so
    // nothing more changes.
    let stderr = home.smoke(
        "lists",
        &[
            ("CONTACTS_SMOKE_LIST", "Arbeit"),
            ("CONTACTS_SMOKE_ASK", "1"),
        ],
    );
    assert!(!stderr.contains("deleted contact"), "{stderr}");
    assert_eq!(
        home.lists(),
        [("Arbeit".to_owned(), 1), ("Familie".to_owned(), 2)]
    );
}

#[test]
fn import_into_a_new_list() {
    if !has_display() {
        return;
    }
    let home = Home::new();
    home.import("apple-export.vcf");
    let file = home.path("Verein.vcf");
    std::fs::copy(fixture("v4.vcf"), &file).expect("copy");
    let expected = contacts_core::count_contact_cards(&std::fs::read(&file).expect("read"));
    assert!(expected > 0);

    // Unanswered, nothing is imported.
    let stderr = home.smoke(
        "import",
        &[("CONTACTS_SMOKE_IMPORT", file.to_str().expect("utf-8"))],
    );
    assert!(!stderr.contains("imported: "), "{stderr}");
    assert!(home.lists().is_empty());

    let stderr = home.smoke(
        "import",
        &[
            ("CONTACTS_SMOKE_IMPORT", file.to_str().expect("utf-8")),
            ("CONTACTS_SMOKE_ANSWER", "import"),
            ("CONTACTS_SMOKE_IMPORT_LIST", "Verein"),
        ],
    );
    assert!(stderr.contains("imported: "), "{stderr}");
    assert!(stderr.contains(", 1 lists"), "{stderr}");
    assert!(
        stderr.contains(&format!("shown list Some(\"Verein\"), {expected} shown")),
        "{stderr}"
    );
    assert_eq!(home.lists(), [("Verein".to_owned(), expected)]);

    // The same file again (its contacts exist now), skipping them: a second list
    // with the same number of contacts, its name made unique.
    let stderr = home.smoke(
        "import",
        &[
            ("CONTACTS_SMOKE_IMPORT", file.to_str().expect("utf-8")),
            ("CONTACTS_SMOKE_ANSWER", "skip"),
            ("CONTACTS_SMOKE_IMPORT_LIST", "Verein"),
        ],
    );
    // (Cards without a UID are added again; the others are skipped.)
    assert!(stderr.contains(" skipped, 0 failed, 1 lists"), "{stderr}");
    assert_eq!(
        home.lists(),
        [
            ("Verein".to_owned(), expected),
            ("Verein 2".to_owned(), expected)
        ]
    );
}

#[test]
fn closing_the_window_empties_the_hidden_trash() {
    if !has_display() {
        return;
    }
    let home = Home::new();
    let total = home.import("apple-export.vcf");
    let trash = home.store_dir().join(contacts_core::TRASH_DIR);
    let stderr = home.smoke(
        "delete-many",
        &[
            ("CONTACTS_SMOKE_SELECT", "2"),
            ("CONTACTS_SMOKE_CLOSE", "1"),
        ],
    );
    assert_eq!(stderr.matches("deleted contact").count(), 2, "{stderr}");
    let left = std::fs::read_dir(&trash).map_or(0, Iterator::count);
    assert_eq!(left, 0, "the hidden trash is empty after closing");
    assert_eq!(home.store().load_all().0.len(), total - 2);
}

#[test]
fn a_replaced_contacts_folder_is_loaded() {
    if !has_display() {
        return;
    }
    let home = Home::new();
    home.import("apple-export.vcf");
    // A second folder with other contacts, swapped in while the window is open.
    let other = home.path("other");
    let mut store = contacts_core::Store::open(&other).expect("open");
    let bytes = std::fs::read(fixture("v4.vcf")).expect("fixture");
    let added = store
        .import(&bytes, contacts_core::OnConflict::Replace)
        .added
        .len();
    let script = format!(
        "sleep 0.3; mv '{store}' '{old}' && mv '{other}' '{store}'",
        store = home.store_dir().display(),
        old = home.path("old").display(),
        other = other.display()
    );
    let mut swap = Command::new("sh")
        .arg("-c")
        .arg(&script)
        .spawn()
        .expect("sh");
    // The smoke test waits ~1.2 s before it reports, enough for the swap and the
    // reload after it.
    let stderr = home.smoke("view", &[]);
    assert!(swap.wait().expect("swap").success());
    assert!(
        stderr.contains("the contacts folder was replaced"),
        "{stderr}"
    );
    assert!(
        stderr.contains(&format!("smoke test: {added} contacts")),
        "{stderr}"
    );
}
