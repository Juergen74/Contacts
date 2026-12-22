//! The address books for Thunderbird: served on 127.0.0.1 by the same server as
//! the birthday calendar, switched on by `[address_book]`, and kept up to date
//! for `sync-collection`.

mod common;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use base64::Engine as _;
use common::{p2p_pair, write_card, TestEnv};
use contacts_core::{AddressBook, BirthdayCalendar, Config};
use contactsd::serve;

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .expect("bind")
        .local_addr()
        .expect("addr")
        .port()
}

/// One request; `None` if nothing listens.
fn request(port: u16, method: &str, path: &str, depth: &str, body: &str) -> Option<String> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let token = base64::engine::general_purpose::STANDARD.encode("thunderbird:s3cret");
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Basic {token}\r\nDepth: {depth}\r\nConnection: close\r\nContent-Type: text/xml\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .ok()?;
    let mut out = String::new();
    stream.read_to_string(&mut out).ok()?;
    Some(out)
}

async fn ask(
    port: u16,
    method: &'static str,
    path: &'static str,
    depth: &'static str,
    body: String,
) -> Option<String> {
    tokio::task::spawn_blocking(move || request(port, method, path, depth, &body))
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

fn card(uid: &str, name: &str, email: &str) -> String {
    format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{uid}\r\nFN:{name}\r\nN:{name};;;;\r\nEMAIL;TYPE=INTERNET:{email}\r\nEND:VCARD\r\n")
}

const HOME: &str = r#"<propfind xmlns="DAV:"><prop><resourcetype/><displayname/><current-user-privilege-set/></prop></propfind>"#;
const TOKEN: &str = r#"<propfind xmlns="DAV:" xmlns:cs="http://calendarserver.org/ns/"><prop><displayname/><cs:getctag/><sync-token/></prop></propfind>"#;

fn sync_body(token: &str) -> String {
    format!(
        r#"<sync-collection xmlns="DAV:" xmlns:card="urn:ietf:params:xml:ns:carddav"><sync-token>{token}</sync-token><sync-level>1</sync-level><prop><getetag/><card:address-data/></prop></sync-collection>"#
    )
}

fn sync_token(answer: &str) -> String {
    let start = answer.find("<d:sync-token>").expect("a sync token") + "<d:sync-token>".len();
    let end = answer[start..].find("</d:sync-token>").expect("end") + start;
    answer[start..end].to_owned()
}

#[tokio::test]
async fn serves_and_follows_the_contacts() {
    let env = TestEnv::new(&[]);
    write_card(
        &env.store(),
        "a.vcf",
        &card("anna", "Anna Muster", "anna@example.org"),
    );
    write_card(
        &env.store(),
        "family.vcf",
        "BEGIN:VCARD\r\nVERSION:4.0\r\nKIND:group\r\nFN:Family\r\nMEMBER:urn:uuid:anna\r\nUID:fam\r\nEND:VCARD\r\n",
    );
    let port = free_port();
    let config_file = env.settings().config_file.expect("config path");
    // The address book alone: the birthday calendar stays off.
    let config = Config {
        birthday_calendar: BirthdayCalendar {
            enabled: false,
            port,
            password: "s3cret".into(),
        },
        address_book: AddressBook { enabled: true },
        ..Config::default()
    };
    config.save(&config_file).expect("save");

    let (server, _client) = p2p_pair().await;
    let daemon = serve(&server, env.settings()).await.expect("serve");
    let _watcher = daemon.watch().expect("watch");

    let home = ask(port, "PROPFIND", "/", "1", HOME.into())
        .await
        .expect("listening");
    assert!(home.starts_with("HTTP/1.1 207"), "{home}");
    assert!(home.contains("<d:href>/contacts/</d:href>"), "{home}");
    assert!(home.contains("<d:href>/list-fam/</d:href>"), "{home}");
    assert!(!home.contains("/birthdays/"), "calendar is off: {home}");

    let first = ask(port, "PROPFIND", "/contacts/", "0", TOKEN.into())
        .await
        .expect("listening");
    let token = sync_token(&first);
    let all = ask(port, "REPORT", "/contacts/", "1", sync_body(""))
        .await
        .expect("listening");
    assert!(all.contains("anna@example.org"), "{all}");
    assert!(!all.contains("KIND:group"), "lists are not cards: {all}");

    // A new contact shows up in the next sync, and only it.
    write_card(
        &env.store(),
        "b.vcf",
        &card("bob", "Bob Baum", "bob@example.org"),
    );
    wait_for("Bob in the sync", || {
        let token = token.clone();
        async move {
            ask(port, "REPORT", "/contacts/", "1", sync_body(&token))
                .await
                .is_some_and(|a| a.contains("bob@example.org") && !a.contains("anna@example.org"))
        }
    })
    .await;

    // A restart of the service, with a contact deleted while it was off: the old
    // token still works and tells only what changed.
    let before = ask(port, "PROPFIND", "/contacts/", "0", TOKEN.into())
        .await
        .expect("listening");
    let token = sync_token(&before);
    drop(_watcher);
    drop(daemon);
    drop(server);
    wait_for("the old service to stop", || async move {
        ask(port, "OPTIONS", "/", "0", String::new())
            .await
            .is_none()
    })
    .await;
    std::fs::remove_file(env.store().join("a.vcf")).expect("remove");
    let (server, _client) = p2p_pair().await;
    let daemon = serve(&server, env.settings()).await.expect("serve again");
    let _watcher = daemon.watch().expect("watch");
    let answer = ask(port, "REPORT", "/contacts/", "1", sync_body(&token))
        .await
        .expect("listening");
    assert!(answer.starts_with("HTTP/1.1 207"), "{answer}");
    assert!(
        answer.contains("anna.vcf</d:href><d:status>HTTP/1.1 404"),
        "{answer}"
    );
    assert!(!answer.contains("bob@example.org"), "{answer}");

    // Switched off: the port closes, since the calendar is off too.
    let off = Config {
        address_book: AddressBook { enabled: false },
        ..config
    };
    off.save(&config_file).expect("save");
    wait_for("the server to stop", || async move {
        ask(port, "OPTIONS", "/", "0", String::new())
            .await
            .is_none()
    })
    .await;
    assert_eq!(daemon.calendar_address(), None);
}
