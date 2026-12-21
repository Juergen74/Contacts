//! M7: import, export, My Card, ShowContact, Preferences, About and the shortcuts
//! window, driven through the real `contacts` binary.
//!
//! Needs a display (CI runs the tests under `xvfb-run`); the ShowContact tests also
//! need a session bus (`dbus-run-session`) and the `contactsd` binary next to
//! `contacts` (built by `cargo test --workspace`). Without them they are skipped,
//! except that a missing display is an error when `CI` is set.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const JUERGEN: &str = "5E1A1B2C-0001-4D3E-9F00-AAAAAAAA0001";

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

fn has_session_bus() -> bool {
    std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some_and(|s| !s.is_empty())
}

fn fixture(name: &str) -> PathBuf {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures")).join(name)
}

/// A temp home: store, config, state and runtime folders of its own.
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

    fn store(&self) -> PathBuf {
        self.dir.path().join("store")
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn import(&self, names: &[&str]) {
        let mut store = contacts_core::Store::open(self.store()).expect("open");
        for name in names {
            let bytes = std::fs::read(fixture(name)).expect("fixture");
            let report = store.import(&bytes, contacts_core::OnConflict::Replace);
            assert!(report.failed.is_empty(), "{report:?}");
        }
    }

    fn load(&self) -> Vec<contacts_core::Contact> {
        let mut store = contacts_core::Store::open(self.store()).expect("open");
        let (mut contacts, errors) = store.load_all();
        assert!(errors.is_empty(), "{errors:?}");
        contacts.sort_by(|a, b| a.uid.cmp(&b.uid));
        contacts
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_contacts"));
        cmd.arg("--store")
            .arg(self.store())
            .args(args)
            .env("XDG_CONFIG_HOME", self.path("config"))
            .env("XDG_STATE_HOME", self.path("state"))
            .env("XDG_DATA_HOME", self.path("data"))
            .env("XDG_CACHE_HOME", self.path("cache"))
            .env("XDG_RUNTIME_DIR", self.path("runtime"))
            .env("GTK_A11Y", "none")
            .env("CONTACTS_SMOKE_SIZE", "1100x700");
        cmd
    }

    /// Runs `--smoke-test=MODE` and returns stderr; fails if the smoke test fails.
    fn smoke(&self, mode: &str, args: &[&str], env: &[(&str, &str)]) -> String {
        let output = self
            .command(args)
            .arg(format!("--smoke-test={mode}"))
            .envs(env.iter().copied())
            .output()
            .expect("the contacts binary starts");
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(output.status.success(), "{mode} failed:\n{stderr}");
        assert!(stderr.contains("help overlay: true"), "{stderr}");
        stderr
    }
}

#[test]
fn import_from_empty_state_and_conflicts() {
    if !has_display() {
        return;
    }
    let home = Home::new();
    let file = fixture("apple-export.vcf");
    let file = file.to_string_lossy();
    let shot = home.path("toast.png");
    let stderr = home.smoke(
        "import",
        &[],
        &[
            ("CONTACTS_SMOKE_IMPORT", &file),
            // M12: every import asks first ("Import N Contacts?").
            ("CONTACTS_SMOKE_ANSWER", "import"),
            ("CONTACTS_SMOKE_SCREENSHOT", &shot.to_string_lossy()),
        ],
    );
    assert!(stderr.contains("imported: "), "{stderr}");
    assert!(stderr.contains("card shown: true"), "{stderr}");
    let contacts = home.load();
    assert!(contacts.len() >= 8, "{}", contacts.len());
    assert!(std::fs::metadata(&shot).expect("screenshot").len() > 1000);

    // Importing the same file again asks first; unanswered, nothing changes.
    let stderr = home.smoke("import", &[], &[("CONTACTS_SMOKE_IMPORT", &file)]);
    assert!(!stderr.contains("imported: "), "{stderr}");
    assert_eq!(home.load(), contacts);
}

#[test]
fn export_and_reimport() {
    if !has_display() {
        return;
    }
    for v4 in [false, true] {
        let home = Home::new();
        home.import(&["apple-export.vcf", "v4.vcf"]);
        let before = home.load();
        let out = home.path("Contacts.vcf");
        let mut env = vec![("CONTACTS_SMOKE_EXPORT", out.to_str().expect("utf-8"))];
        if v4 {
            env.push(("CONTACTS_SMOKE_EXPORT_V4", "1"));
        }
        let stderr = home.smoke("export", &[], &env);
        assert!(stderr.contains("exported"), "{stderr}");
        let text = std::fs::read_to_string(&out).expect("exported file");
        let version = if v4 { "VERSION:4.0" } else { "VERSION:3.0" };
        assert_eq!(text.matches(version).count(), before.len());

        let fresh = Home::new();
        let mut store = contacts_core::Store::open(fresh.store()).expect("open");
        let report = store.import(text.as_bytes(), contacts_core::OnConflict::Replace);
        assert!(report.failed.is_empty(), "{report:?}");
        let after = fresh.load();
        assert_eq!(after.len(), before.len());
        for (a, b) in before.iter().zip(&after) {
            assert_eq!(
                (&a.uid, &a.name, &a.phones, &a.emails),
                (&b.uid, &b.name, &b.phones, &b.emails)
            );
            assert_eq!((&a.photo, &a.birthday), (&b.photo, &b.birthday));
        }
    }
}

#[test]
fn my_card_preferences_about() {
    if !has_display() {
        return;
    }
    let home = Home::new();
    home.import(&["apple-export.vcf"]);
    let stderr = home.smoke("my-card", &[], &[]);
    let config =
        std::fs::read_to_string(home.path("config/contacts/config.toml")).expect("config written");
    assert!(config.contains("me_uid = "), "{config}\n{stderr}");

    // The next start shows the tag and still knows My Card.
    let stderr = home.smoke("view", &[], &[]);
    assert!(stderr.contains("my card Some("), "{stderr}");

    let shot = home.path("preferences.png");
    home.smoke(
        "preferences",
        &[],
        &[("CONTACTS_SMOKE_SCREENSHOT", &shot.to_string_lossy())],
    );
    assert!(std::fs::metadata(&shot).expect("screenshot").len() > 1000);
    home.smoke("about", &[], &[]);
}

#[test]
fn show_contact_argument() {
    if !has_display() {
        return;
    }
    let home = Home::new();
    home.import(&["apple-export.vcf"]);
    // Not the first contact in the list, so selecting it is a real choice.
    let stderr = home.smoke(
        "view",
        &["--show-contact", JUERGEN],
        &[("CONTACTS_SMOKE_EXPECT_UID", JUERGEN)],
    );
    assert!(
        stderr.contains(&format!("showing contact {JUERGEN}")),
        "{stderr}"
    );
    let stderr = home.smoke("view", &["--show-contact", "no-such-uid"], &[]);
    assert!(
        stderr.contains("no contact with UID no-such-uid"),
        "{stderr}"
    );
}

/// Reads `child`'s stderr in the background; `wait_for` polls the collected text.
struct Logged {
    child: Child,
    text: std::sync::Arc<std::sync::Mutex<String>>,
}

impl Logged {
    fn spawn(mut cmd: Command) -> Logged {
        let mut child = cmd
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn");
        let text = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let stderr = child.stderr.take().expect("stderr");
        let sink = text.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                if let Ok(mut text) = sink.lock() {
                    text.push_str(&line);
                    text.push('\n');
                }
            }
        });
        Logged { child, text }
    }

    fn text(&self) -> String {
        self.text.lock().map(|t| t.clone()).unwrap_or_default()
    }

    fn wait_for(&self, needle: &str, timeout: Duration) -> bool {
        let start = Instant::now();
        while start.elapsed() < timeout {
            if self.text().contains(needle) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        false
    }
}

impl Drop for Logged {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn busctl_show_contact(uid: &str) -> std::process::Output {
    Command::new("busctl")
        .args([
            "--user",
            "call",
            "io.github.juergen74.Contacts",
            "/io/github/juergen74/Contacts",
            "io.github.juergen74.Contacts1",
            "ShowContact",
            "s",
            uid,
        ])
        .output()
        .expect("busctl runs")
}

/// `contactsd`'s ShowContact opens the window on the card: once when the app is
/// closed (contactsd starts it) and once when it is already running (the new
/// process hands the request to the running window).
#[test]
fn show_contact_over_dbus() {
    if !has_display() {
        return;
    }
    let daemon_bin = Path::new(env!("CARGO_BIN_EXE_contacts")).with_file_name("contactsd");
    if !has_session_bus()
        || !daemon_bin.exists()
        || Command::new("busctl").arg("--version").output().is_err()
    {
        eprintln!("skipping: needs a session bus, busctl and the contactsd binary");
        return;
    }
    let home = Home::new();
    home.import(&["apple-export.vcf"]);

    // The app as contactsd starts it, wrapped to run the smoke test and log.
    let log = home.path("app.log");
    let wrapper = home.path("contacts-wrapper.sh");
    let script = format!(
        "#!/bin/sh\necho \"$@\" >> '{args}'\nexec '{bin}' \"$@\" --smoke-test >> '{log}' 2>&1\n",
        args = home.path("args.txt").display(),
        bin = env!("CARGO_BIN_EXE_contacts"),
        log = log.display(),
    );
    std::fs::write(&wrapper, script).expect("wrapper");
    std::fs::set_permissions(
        &wrapper,
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .expect("chmod");

    let mut daemon_cmd = Command::new(&daemon_bin);
    daemon_cmd
        .arg("--store")
        .arg(home.store())
        .arg("--replace")
        .env("CONTACTS_APP_BIN", &wrapper)
        .env("CONTACTS_SMOKE_SIZE", "1100x700")
        .env("CONTACTS_SMOKE_EXPECT_UID", JUERGEN)
        .env("XDG_CONFIG_HOME", home.path("config"))
        .env("XDG_STATE_HOME", home.path("state"))
        .env("XDG_RUNTIME_DIR", home.path("runtime"))
        .env("XDG_CACHE_HOME", home.path("cache"))
        .env("GTK_A11Y", "none");
    let daemon = Logged::spawn(daemon_cmd);
    let start = Instant::now();
    loop {
        let out = busctl_show_contact(JUERGEN);
        if out.status.success() {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "contactsd did not answer: {}\n{}",
            String::from_utf8_lossy(&out.stderr),
            daemon.text()
        );
        std::thread::sleep(Duration::from_millis(200));
    }
    // App closed: contactsd started it with the right arguments, and it showed the card.
    let start = Instant::now();
    let finished = loop {
        let text = std::fs::read_to_string(&log).unwrap_or_default();
        if text.contains("smoke test: selected") {
            break text;
        }
        assert!(
            start.elapsed() < Duration::from_secs(40),
            "app log:\n{text}\ndaemon:\n{}",
            daemon.text()
        );
        std::thread::sleep(Duration::from_millis(200));
    };
    let args = std::fs::read_to_string(home.path("args.txt")).expect("args recorded");
    assert!(
        args.contains(&format!("--show-contact {JUERGEN}")),
        "{args}"
    );
    assert!(
        finished.contains(&format!("showing contact {JUERGEN}")),
        "{finished}"
    );
    assert!(
        finished.contains(&format!("selected Some(\"{JUERGEN}\")")),
        "{finished}"
    );

    // App already running: a second `contacts --show-contact` (what contactsd
    // starts) goes to the running window.
    let running = Logged::spawn(home.command(&[]));
    // Give it time to own its application ID on the bus.
    std::thread::sleep(Duration::from_secs(3));
    let second = home
        .command(&["--show-contact", JUERGEN])
        .output()
        .expect("second instance");
    assert!(
        second.status.success(),
        "{}",
        String::from_utf8_lossy(&second.stderr)
    );
    assert!(
        running.wait_for(
            &format!("showing contact {JUERGEN}"),
            Duration::from_secs(10)
        ),
        "running app:\n{}\nsecond:\n{}",
        running.text(),
        String::from_utf8_lossy(&second.stderr)
    );
}
