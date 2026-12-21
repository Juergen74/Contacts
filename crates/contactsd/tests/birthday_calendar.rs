//! The birthday calendar: started, updated and stopped by `config.toml`, and
//! only reachable on 127.0.0.1 with the password.

mod common;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use base64::Engine as _;
use common::{p2p_pair, write_card, TestEnv};
use contacts_core::{BirthdayCalendar, Config};
use contactsd::serve;

/// A port that was free a moment ago.
fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .expect("bind")
        .local_addr()
        .expect("addr")
        .port()
}

/// One request; `None` if nothing listens.
fn request(port: u16, method: &str, path: &str, password: &str, body: &str) -> Option<String> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let token = base64::engine::general_purpose::STANDARD.encode(format!("contacts:{password}"));
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Basic {token}\r\nDepth: 1\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .ok()?;
    let mut out = String::new();
    stream.read_to_string(&mut out).ok()?;
    Some(out)
}

const QUERY: &str = r#"<c:calendar-query xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav"><d:prop><c:calendar-data/></d:prop><c:filter><c:comp-filter name="VCALENDAR"><c:comp-filter name="VEVENT"><c:time-range start="20270101T000000Z" end="20271231T000000Z"/></c:comp-filter></c:comp-filter></c:filter></c:calendar-query>"#;

/// [`request`] off the test's (single) runtime thread, which the server needs.
async fn ask(
    port: u16,
    method: &'static str,
    path: &'static str,
    password: &'static str,
    body: &'static str,
) -> Option<String> {
    tokio::task::spawn_blocking(move || request(port, method, path, password, body))
        .await
        .expect("task")
}

async fn wait_for<F: std::future::Future<Output = bool>>(what: &str, mut check: impl FnMut() -> F) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !check().await {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn birthday_card(uid: &str, name: &str, bday: &str) -> String {
    format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{uid}\r\nFN:{name}\r\nBDAY:{bday}\r\nEND:VCARD\r\n")
}

#[tokio::test]
async fn follows_the_config_and_the_contacts() {
    let env = TestEnv::new(&[]);
    write_card(
        &env.store(),
        "a.vcf",
        &birthday_card("anna", "Anna Muster", "1980-04-01"),
    );
    let port = free_port();
    let config_file = env.settings().config_file.expect("config path");
    let config = Config {
        birthday_calendar: BirthdayCalendar {
            enabled: true,
            port,
            password: "s3cret".into(),
        },
        ..Config::default()
    };
    config.save(&config_file).expect("save");

    let (server, _client) = p2p_pair().await;
    let daemon = serve(&server, env.settings()).await.expect("serve");
    let _watcher = daemon.watch().expect("watch");
    assert_eq!(
        daemon.calendar_address(),
        Some(std::net::SocketAddr::from(([127, 0, 0, 1], port)))
    );

    let unauthorized = ask(port, "PROPFIND", "/", "wrong", "")
        .await
        .expect("listening");
    assert!(unauthorized.starts_with("HTTP/1.1 401"), "{unauthorized}");
    let answer = ask(port, "REPORT", "/birthdays/", "s3cret", QUERY)
        .await
        .expect("listening");
    assert!(answer.starts_with("HTTP/1.1 207"), "{answer}");
    assert!(
        answer.contains("SUMMARY:Anna Muster's Birthday"),
        "{answer}"
    );
    assert!(answer.contains("DTSTART;VALUE=DATE:20270401"), "{answer}");

    // A new contact shows up without a restart.
    write_card(
        &env.store(),
        "b.vcf",
        &birthday_card("bob", "Bob Baum", "--1224"),
    );
    wait_for("Bob's birthday", || async move {
        ask(port, "REPORT", "/birthdays/", "s3cret", QUERY)
            .await
            .is_some_and(|a| a.contains("Bob Baum's Birthday") && a.contains("20271224"))
    })
    .await;

    // Switched off: the port closes.
    let off = Config {
        birthday_calendar: BirthdayCalendar {
            enabled: false,
            ..config.birthday_calendar.clone()
        },
        ..config.clone()
    };
    off.save(&config_file).expect("save");
    wait_for("the server to stop", || async move {
        ask(port, "OPTIONS", "/", "", "").await.is_none()
    })
    .await;
    assert_eq!(daemon.calendar_address(), None);

    // On again on another port.
    let other = free_port();
    let on = Config {
        birthday_calendar: BirthdayCalendar {
            enabled: true,
            port: other,
            ..config.birthday_calendar.clone()
        },
        ..config
    };
    on.save(&config_file).expect("save");
    wait_for("the server on the new port", || async move {
        ask(other, "PROPFIND", "/birthdays/", "s3cret", "")
            .await
            .is_some_and(|a| a.starts_with("HTTP/1.1 207"))
    })
    .await;
}
