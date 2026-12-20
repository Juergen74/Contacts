//! The real `contactsd` binary on a session bus. Run under `dbus-run-session`
//! (CI does); skipped when no session bus is available.
//!
//! Everything is one test because all parts compete for the same bus name.

mod common;

use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use common::{card, write_card, Contacts1Proxy, TestEnv, CHANGE_TIMEOUT};
use contactsd::BUS_NAME;
use futures_util::StreamExt;
use zbus::fdo::DBusProxy;
use zbus::Connection;

/// Kills the child on drop so a failing test leaves no daemon behind.
struct Daemon(Child);

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn command(env: &TestEnv) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_contactsd"));
    let home = env.dir.path();
    cmd.arg("--store")
        .arg(env.store())
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("XDG_DATA_HOME", home.join("data"))
        .env_remove("CONTACTS_STORE")
        .stdin(Stdio::null());
    cmd
}

fn spawn(env: &TestEnv, extra: &[&str]) -> Daemon {
    Daemon(command(env).args(extra).spawn().expect("start contactsd"))
}

async fn wait_for_owner(dbus: &DBusProxy<'_>, want: bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let has = dbus
            .name_has_owner(BUS_NAME.try_into().expect("name"))
            .await
            .expect("NameHasOwner");
        if has == want {
            return;
        }
        assert!(Instant::now() < deadline, "name owner never became {want}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn owner(dbus: &DBusProxy<'_>) -> String {
    dbus.get_name_owner(BUS_NAME.try_into().expect("name"))
        .await
        .expect("GetNameOwner")
        .to_string()
}

fn wait_exit(daemon: &mut Daemon, within: Duration) -> std::process::ExitStatus {
    let deadline = Instant::now() + within;
    loop {
        if let Some(status) = daemon.0.try_wait().expect("try_wait") {
            return status;
        }
        assert!(Instant::now() < deadline, "contactsd did not exit");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn kill(daemon: &Daemon, signal: &str) {
    let status = Command::new("kill")
        .arg(format!("-{signal}"))
        .arg(daemon.0.id().to_string())
        .status()
        .expect("kill");
    assert!(status.success());
}

fn busctl(args: &[&str]) -> Output {
    Command::new("busctl")
        .arg("--user")
        .args(args)
        .env("LC_ALL", "C.UTF-8")
        .output()
        .expect("run busctl")
}

#[tokio::test]
async fn contactsd_on_the_session_bus() {
    if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() {
        eprintln!("no session bus (run under dbus-run-session); skipping");
        return;
    }
    let env = TestEnv::new(&["apple-export.vcf"]);
    let conn = Connection::session().await.expect("session bus");
    let dbus = DBusProxy::new(&conn).await.expect("dbus proxy");

    let mut first = spawn(&env, &[]);
    wait_for_owner(&dbus, true).await;
    let first_owner = owner(&dbus).await;

    // The plan's acceptance check, literally with busctl.
    if Path::new("/usr/bin/busctl").exists() {
        let out = busctl(&[
            "call",
            BUS_NAME,
            "/io/github/juergen74/Contacts",
            "io.github.juergen74.Contacts1",
            "LookupNumber",
            "s",
            "030 555-0100",
        ]);
        assert!(out.status.success(), "{out:?}");
        // busctl prints non-ASCII bytes as octal escapes in some locales.
        let printed = String::from_utf8_lossy(&out.stdout)
            .trim()
            .replace(r"\303\274", "ü");
        assert_eq!(printed, r#"as 2 "Jürgen Müller" "Anna Müller""#);
        let out = busctl(&[
            "call",
            BUS_NAME,
            "/io/github/juergen74/Contacts",
            "io.github.juergen74.Contacts1",
            "LookupNumber",
            "s",
            "**610",
        ]);
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "as 0");
    }

    // Signals through a real bus.
    let proxy = Contacts1Proxy::new(&conn).await.expect("proxy");
    assert_eq!(proxy.version().await.expect("prop"), 1);
    let mut changed = proxy.receive_contacts_changed().await.expect("subscribe");
    let mut generation = proxy.receive_generation_changed().await;
    write_card(
        &env.store(),
        "bus.vcf",
        &card("bus", "Bus Fahrer", "030 555-0192"),
    );
    let signal = tokio::time::timeout(CHANGE_TIMEOUT, changed.next())
        .await
        .expect("ContactsChanged within 1 s")
        .expect("stream");
    assert_eq!(signal.args().expect("args").generation, 2);
    let prop = tokio::time::timeout(CHANGE_TIMEOUT, async {
        loop {
            let change = generation.next().await.expect("stream");
            if change.get().await.expect("value") == 2 {
                break;
            }
        }
    })
    .await;
    assert!(prop.is_ok(), "PropertiesChanged for Generation");
    assert_eq!(
        proxy.lookup_number("030 555-0192").await.expect("call"),
        ["Bus Fahrer"]
    );

    // SIGHUP reloads without exiting (and without a change, without a signal).
    kill(&first, "HUP");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(first.0.try_wait().expect("try_wait").is_none());
    assert_eq!(proxy.generation().await.expect("prop"), 2);

    // A second instance refuses to start while the name is taken.
    let out = command(&env).output().expect("run second");
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("--replace"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(owner(&dbus).await, first_owner);

    // --replace takes over; the old instance exits cleanly.
    let mut second = spawn(&env, &["--replace"]);
    let status = wait_exit(&mut first, Duration::from_secs(10));
    assert!(status.success(), "{status:?}");
    wait_for_owner(&dbus, true).await;
    assert_ne!(owner(&dbus).await, first_owner);
    assert_eq!(
        proxy.lookup_number("030 555-0192").await.expect("call"),
        ["Bus Fahrer"]
    );

    // SIGTERM: clean exit, name released.
    kill(&second, "TERM");
    let status = wait_exit(&mut second, Duration::from_secs(10));
    assert!(status.success(), "{status:?}");
    wait_for_owner(&dbus, false).await;
}
