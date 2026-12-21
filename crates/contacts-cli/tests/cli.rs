//! End-to-end tests of the `contacts-cli` binary against temp stores.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use assert_cmd::Command;
use contacts_core::{Contact, Store};
use tempfile::TempDir;

const JUERGEN: &str = "5E1A1B2C-0001-4D3E-9F00-AAAAAAAA0001";
const ANNA: &str = "5E1A1B2C-0002-4D3E-9F00-AAAAAAAA0002";

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

/// A command with a private HOME/XDG setup, so no real config or store is touched.
fn cli(home: &Path) -> Command {
    let mut cmd = Command::cargo_bin("contacts-cli").expect("binary");
    cmd.env_clear()
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_DATA_HOME", home.join("data"));
    cmd
}

struct Env {
    home: TempDir,
    store: PathBuf,
}

impl Env {
    fn new() -> Env {
        let home = TempDir::new().expect("temp dir");
        let store = home.path().join("store");
        Env { home, store }
    }

    /// `contacts-cli --store <store> <args>`.
    fn run(&self, args: &[&str]) -> Command {
        let mut cmd = cli(self.home.path());
        cmd.arg("--store").arg(&self.store).args(args);
        cmd
    }

    fn imported() -> Env {
        let env = Env::new();
        env.run(&["import"])
            .arg(fixture("apple-export.vcf"))
            .assert()
            .success();
        env
    }

    fn contacts(&self) -> Vec<Contact> {
        let (contacts, errors) = Store::open(&self.store).expect("store").load_all();
        assert!(errors.is_empty(), "{errors:?}");
        contacts
    }
}

fn stdout(cmd: &mut Command) -> String {
    let out = cmd.output().expect("run");
    String::from_utf8(out.stdout).expect("utf-8")
}

#[test]
fn import_then_lookup() {
    let env = Env::new();
    env.run(&["import"])
        .arg(fixture("apple-export.vcf"))
        .assert()
        .success()
        .stdout("added 9, replaced 0, skipped 0, failed 0\n");
    env.run(&["lookup", "030 555-0120"])
        .assert()
        .success()
        .stdout("Jörg Größe\n");
    // Number given as several words, international form.
    env.run(&["lookup", "+49", "30", "5550120"])
        .assert()
        .success()
        .stdout("Jörg Größe\n");
}

#[test]
fn lookup_shared_number_and_all() {
    let env = Env::imported();
    env.run(&["lookup", "030 555-0100"])
        .assert()
        .success()
        .stdout("Jürgen Müller / Anna Müller\n");
    env.run(&["lookup", "--all", "0049 30 5550100"])
        .assert()
        .success()
        .stdout("Jürgen Müller\nAnna Müller\n");
}

#[test]
fn lookup_unknown_exits_1() {
    let env = Env::imported();
    for number in ["030 999999", "**610", "anonymous", ""] {
        env.run(&["lookup", number]).assert().code(1).stdout("");
    }
}

#[test]
fn import_from_stdin_and_report() {
    let env = Env::new();
    let bytes = fs::read(fixture("v4.vcf")).expect("fixture");
    let out = stdout(env.run(&["import", "-"]).write_stdin(bytes));
    assert!(out.starts_with("added "), "{out}");
    assert!(!env.contacts().is_empty());
}

#[test]
fn import_several_files_and_conflicts() {
    let env = Env::imported();
    let out = stdout(
        env.run(&["import"])
            .arg(fixture("apple-export.vcf"))
            .arg(fixture("legacy-21.vcf")),
    );
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 3, "{out}");
    assert!(lines[0].ends_with("apple-export.vcf: added 0, replaced 9, skipped 0, failed 0"));
    assert!(lines[1].contains("legacy-21.vcf: added "));
    let count = env.contacts().len();

    env.run(&["import", "--on-conflict", "skip"])
        .arg(fixture("apple-export.vcf"))
        .assert()
        .success()
        .stdout("added 0, replaced 0, skipped 9, failed 0\n");
    assert_eq!(env.contacts().len(), count);

    env.run(&["import", "--on-conflict", "keep-both"])
        .arg(fixture("apple-export.vcf"))
        .assert()
        .success()
        .stdout("added 9, replaced 0, skipped 0, failed 0\n");
    assert_eq!(env.contacts().len(), count + 9);
}

#[test]
fn import_failures_exit_1_but_keep_the_rest() {
    let env = Env::new();
    let garbage = env.home.path().join("garbage.vcf");
    fs::write(&garbage, "this is not a vcard\n").expect("write");
    let out = env
        .run(&["import"])
        .arg(env.home.path().join("missing.vcf"))
        .arg(&garbage)
        .arg(fixture("apple-export.vcf"))
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(1));
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.ends_with("added 9, replaced 0, skipped 0, failed 2\n"),
        "{text}"
    );
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("missing.vcf") && err.contains("garbage.vcf"),
        "{err}"
    );
    assert_eq!(env.contacts().len(), 9);
}

#[test]
fn export_v3_round_trips() {
    let env = Env::imported();
    env.run(&["import"])
        .arg(fixture("legacy-21.vcf"))
        .arg(fixture("v4.vcf"))
        .assert()
        .success();
    let text = stdout(&mut env.run(&["export"]));
    assert!(text.starts_with("BEGIN:VCARD\r\nVERSION:3.0\r\n"), "{text}");

    let fresh = Env::new();
    fresh
        .run(&["import", "-"])
        .write_stdin(text)
        .assert()
        .success();
    assert_eq!(fresh.contacts(), env.contacts());
}

#[test]
fn export_selected_v4_to_file() {
    let env = Env::imported();
    let file = env.home.path().join("out.vcf");
    env.run(&["export", "--v4", "--uid", ANNA, "-o"])
        .arg(&file)
        .assert()
        .success()
        .stdout("");
    let text = fs::read_to_string(&file).expect("read");
    assert!(text.contains("VERSION:4.0") && text.contains("FN:Anna Müller"));
    assert!(!text.contains("Jürgen"));
    let mode = fs::metadata(&file).expect("meta").permissions().mode();
    assert_eq!(mode & 0o777, 0o600);

    env.run(&["export", "--uid", "nope"]).assert().code(1);
    env.run(&["export", "--v3", "--v4"]).assert().code(2);
}

#[test]
fn list_text_and_json() {
    let env = Env::imported();
    let out = stdout(&mut env.run(&["list"]));
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 9);
    assert_eq!(
        lines[0],
        "5E1A1B2C-0003-4D3E-9F00-AAAAAAAA0003\tBeispiel GmbH\t030 555-0110"
    );
    // Sorted by family name; "123 Taxi Berlin" has family name "Taxi".
    let names: Vec<&str> = lines
        .iter()
        .map(|l| l.split('\t').nth(1).unwrap_or_default())
        .collect();
    let pos = |n: &str| names.iter().position(|x| *x == n).unwrap_or(usize::MAX);
    assert!(pos("Anna Müller") < pos("Jürgen Müller"));
    assert!(pos("Jürgen Müller") < pos("Lars Ölbaum"));

    let json: serde_json::Value =
        serde_json::from_str(&stdout(&mut env.run(&["list", "--json"]))).expect("json");
    let items = json.as_array().expect("array");
    assert_eq!(items.len(), 9);
    let juergen = items
        .iter()
        .find(|c| c["uid"] == JUERGEN)
        .expect("Jürgen in JSON");
    assert_eq!(juergen["name"], "Jürgen Müller");
    assert_eq!(juergen["phones"][0]["label"], "mobile");
    assert_eq!(juergen["phones"][0]["number"], "+49 151 555-0101");
    assert_eq!(juergen["phones"][2]["label"], "Ferienhaus");
    assert_eq!(
        juergen["emails"][0]["address"],
        "juergen.mueller@example.org"
    );
}

#[test]
fn list_empty_store() {
    let env = Env::new();
    env.run(&["list"]).assert().success().stdout("");
    env.run(&["list", "--json"])
        .assert()
        .success()
        .stdout("[]\n");
}

#[test]
fn search_like_the_app() {
    let env = Env::imported();
    let names = |args: &[&str]| -> Vec<String> {
        stdout(&mut env.run(args))
            .lines()
            .map(|l| l.split('\t').nth(1).unwrap_or_default().to_owned())
            .collect()
    };
    assert_eq!(
        names(&["search", "muller"]),
        ["Anna Müller", "Jürgen Müller"]
    );
    assert_eq!(names(&["search", "jürgen", "mü"]), ["Jürgen Müller"]);
    assert_eq!(names(&["search", "0305550120"]), ["Jörg Größe"]);
    assert_eq!(names(&["search", "--limit", "1", "mül"]), ["Anna Müller"]);
    env.run(&["search", "nobody"]).assert().code(1).stdout("");
    let json: serde_json::Value =
        serde_json::from_str(&stdout(&mut env.run(&["search", "--json", "größe"]))).expect("json");
    assert_eq!(json[0]["name"], "Jörg Größe");
}

#[test]
fn show_prints_all_fields() {
    let env = Env::imported();
    let out = stdout(&mut env.run(&["show", JUERGEN]));
    for want in [
        "Name:       Jürgen Müller\n",
        "  mobile      +49 151 555-0101 (preferred)\n",
        "  Ferienhaus  +49 38301 555-0102\n",
        "  home  Musterstr. 1 (preferred)\n",
        "10115 Berlin\n",
        "Birthday:   1980-04-01\n",
        "Note:       Erste Zeile\n            Zweite Zeile, mit Komma\n",
        "Categories: Familie, Freunde\n",
        "Photo:      image/jpeg",
        &format!("UID:        {JUERGEN}\n"),
    ] {
        assert!(out.contains(want), "missing {want:?} in\n{out}");
    }
    let anna = stdout(&mut env.run(&["show", ANNA]));
    assert!(anna.contains("Birthday:   --03-15 (no year)"), "{anna}");

    env.run(&["show", "nope"])
        .assert()
        .code(1)
        .stdout("")
        .stderr("contacts-cli: no contact with UID \"nope\"\n");
}

#[test]
fn store_from_environment() {
    let env = Env::imported();
    cli(env.home.path())
        .env("CONTACTS_STORE", &env.store)
        .args(["lookup", "030 555-0120"])
        .assert()
        .success()
        .stdout("Jörg Größe\n");
}

#[test]
fn default_store_is_xdg_data() {
    let home = TempDir::new().expect("temp dir");
    cli(home.path())
        .arg("import")
        .arg(fixture("apple-export.vcf"))
        .assert()
        .success();
    let store = home.path().join("data/contacts");
    assert_eq!(fs::read_dir(&store).expect("store").count(), 9);
    let mode = fs::metadata(&store).expect("meta").permissions().mode();
    assert_eq!(mode & 0o777, 0o700);
}

#[test]
fn usage_errors_exit_2() {
    let env = Env::new();
    for args in [
        &["bogus"][..],
        &["import"],
        &["lookup"],
        &["import", "--on-conflict", "merge", "x.vcf"],
        &["search", "--limit", "many", "x"],
    ] {
        env.run(args).assert().code(2);
    }
}

#[test]
fn help_has_description_and_example() {
    let env = Env::new();
    for sub in ["import", "export", "list", "lookup", "search", "show"] {
        let out = stdout(&mut env.run(&[sub, "--help"]));
        let first = out.lines().next().unwrap_or_default();
        assert!(!first.is_empty(), "{sub}: no description");
        assert!(
            out.contains("Example:\n  contacts-cli "),
            "{sub}: no example\n{out}"
        );
    }
}

/// `lookup --bus` against a stand-in for `contactsd` on the session bus. Runs only
/// when a session bus is available (CI runs the tests under `dbus-run-session`).
#[test]
fn lookup_over_the_bus() {
    let Some(address) = std::env::var_os("DBUS_SESSION_BUS_ADDRESS") else {
        eprintln!("no session bus, skipping");
        return;
    };
    // The stand-in service runs on its own thread until `stop` is dropped.
    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<bool>();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let service = std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        runtime.block_on(async move {
            let connection = zbus::connection::Builder::session()
                .serve_at("/io/github/juergen74/Contacts", FakeContactsd)
                .name("io.github.juergen74.Contacts")
                .build()
                .await;
            let _ = ready_tx.send(connection.is_ok());
            if connection.is_ok() {
                let _ = stopped.await;
            }
        });
    });
    if !ready_rx.recv().unwrap_or(false) {
        // Name already taken (a real contactsd on a developer machine): skip.
        eprintln!("could not own the lookup service name, skipping");
        return;
    }
    let env = Env::new();
    let bus = |args: &[&str]| {
        let mut cmd = env.run(args);
        cmd.env("DBUS_SESSION_BUS_ADDRESS", &address);
        cmd
    };
    bus(&["lookup", "--bus", "030 555-0100"])
        .assert()
        .success()
        .stdout("Jürgen Müller / Anna Müller\n");
    bus(&["lookup", "--bus", "--all", "030 555-0100"])
        .assert()
        .success()
        .stdout("Jürgen Müller\nAnna Müller\n");
    bus(&["lookup", "--bus", "**610"])
        .assert()
        .code(1)
        .stdout("");
    drop(stop);
    service.join().expect("service thread");
}

struct FakeContactsd;

#[zbus::interface(name = "io.github.juergen74.Contacts1")]
impl FakeContactsd {
    fn lookup_number(&self, number: &str) -> Vec<String> {
        if number == "030 555-0100" {
            vec!["Jürgen Müller".into(), "Anna Müller".into()]
        } else {
            Vec::new()
        }
    }
}

#[test]
fn lists_from_the_command_line() {
    let env = Env::imported();
    env.run(&["lists"]).assert().success().stdout("");

    let uid = stdout(&mut env.run(&["lists", "create", "Familie"]));
    let uid = uid.trim();
    assert_eq!(uid.len(), 36, "{uid}");
    let out = env
        .run(&["lists", "create", "familie"])
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("already exists"));
    env.run(&["lists", "add", "FAMILIE", JUERGEN, ANNA, JUERGEN])
        .assert()
        .success()
        .stdout("added 2\n");
    env.run(&["lists", "add", "Familie", "nobody"])
        .assert()
        .code(1);
    let out = env
        .run(&["lists", "add", "Freunde", ANNA])
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("no list called"));

    env.run(&["lists"])
        .assert()
        .success()
        .stdout(format!("{uid}\tFamilie\t2\n"));
    let members = stdout(&mut env.run(&["list", "--in", "Familie"]));
    let uids: Vec<&str> = members
        .lines()
        .map(|l| l.split('\t').next().unwrap_or(""))
        .collect();
    assert_eq!(uids, [ANNA, JUERGEN], "sorted like the app");
    assert!(stdout(&mut env.run(&["show", ANNA])).contains("Lists:      Familie\n"));
    // The list is not a contact.
    assert_eq!(env.contacts().len(), 9);
    env.run(&["search", "Familie"]).assert().code(1);

    // Export the list, import it into an empty store: the list comes back.
    let file = env.home.path().join("familie.vcf");
    env.run(&["export", "--list", uid, "-o"])
        .arg(&file)
        .assert()
        .success();
    let copy = Env::new();
    copy.run(&["import"])
        .arg(&file)
        .assert()
        .success()
        .stdout("added 2, replaced 0, skipped 0, failed 0, lists 1\n");
    copy.run(&["lists"])
        .assert()
        .success()
        .stdout(format!("{uid}\tFamilie\t2\n"));

    // A full export has the lists only with --with-lists.
    let count = |args: &[&str]| stdout(&mut env.run(args)).matches("BEGIN:VCARD").count();
    assert_eq!(count(&["export"]), 9);
    assert_eq!(count(&["export", "--with-lists"]), 10);

    env.run(&["lists", "rename", "Familie", "Familie Müller"])
        .assert()
        .success();
    env.run(&["lists", "remove", uid, JUERGEN])
        .assert()
        .success()
        .stdout("removed 1\n");
    let json: serde_json::Value =
        serde_json::from_str(&stdout(&mut env.run(&["lists", "--json"]))).expect("json");
    assert_eq!(json[0]["name"], "Familie Müller");
    assert_eq!(json[0]["members"], serde_json::json!([ANNA]));

    env.run(&["lists", "delete", "familie müller"])
        .assert()
        .success();
    env.run(&["lists"]).assert().success().stdout("");
    assert_eq!(env.contacts().len(), 9, "contacts stay");
}
