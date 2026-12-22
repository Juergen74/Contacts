//! The service over a peer-to-peer connection (no bus needed).

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::{Duration, Instant};

use common::{card, p2p_pair, write_card, Contacts1Proxy, TestEnv, CHANGE_TIMEOUT};
use contactsd::serve;
use futures_util::StreamExt;
use zbus::OwnedVariant;

const JUERGEN: &str = "5E1A1B2C-0001-4D3E-9F00-AAAAAAAA0001";
const ANNA: &str = "5E1A1B2C-0002-4D3E-9F00-AAAAAAAA0002";

fn string(v: &OwnedVariant) -> String {
    String::try_from(v.clone()).expect("string variant")
}

fn strings(v: &OwnedVariant) -> Vec<String> {
    Vec::<String>::try_from(v.clone()).expect("array of strings")
}

async fn start(env: &TestEnv) -> (contactsd::Daemon, Contacts1Proxy<'static>, zbus::Connection) {
    let (server, client) = p2p_pair().await;
    let daemon = serve(&server, env.settings()).await.expect("serve");
    let proxy = Contacts1Proxy::new(&client).await.expect("proxy");
    (daemon, proxy, server)
}

#[tokio::test]
async fn lookups_on_the_apple_fixture() {
    let env = TestEnv::new(&["apple-export.vcf"]);
    let (_daemon, proxy, _server) = start(&env).await;

    assert_eq!(
        proxy.lookup_number("+49 151 555-0101").await.expect("call"),
        ["Jürgen Müller"]
    );
    // Shared family landline: both names, in contact (file) order.
    for number in ["030 555-0100", "+49 30 5550100", "0049305550100"] {
        assert_eq!(
            proxy.lookup_number(number).await.expect("call"),
            ["Jürgen Müller", "Anna Müller"],
            "{number}"
        );
    }
    for number in ["**610", "anonymous", "", "00", "0301234567"] {
        assert!(
            proxy.lookup_number(number).await.expect("call").is_empty(),
            "{number}"
        );
    }

    let all = proxy.get_all_numbers().await.expect("call");
    assert_eq!(
        all.get("+49305550100").map(Vec::as_slice),
        Some(&["Jürgen Müller".to_owned(), "Anna Müller".to_owned()][..])
    );
    assert_eq!(
        all.get("+491715550130").map(Vec::as_slice),
        Some(&["Erika Mustermann".to_owned()][..])
    );
    assert!(all.keys().all(|k| !k.contains('*')));

    assert_eq!(proxy.version().await.expect("prop"), 1);
    assert_eq!(proxy.generation().await.expect("prop"), 1);
}

#[tokio::test]
async fn detailed_lookup_with_photo() {
    let env = TestEnv::new(&["apple-export.vcf"]);
    let (_daemon, proxy, _server) = start(&env).await;

    let matches = proxy
        .lookup_number_detailed("030 555-0100")
        .await
        .expect("call");
    assert_eq!(matches.len(), 2);
    assert_eq!(string(&matches[0]["uid"]), JUERGEN);
    assert_eq!(string(&matches[0]["name"]), "Jürgen Müller");
    assert_eq!(string(&matches[0]["label"]), "home");
    assert_eq!(string(&matches[1]["uid"]), ANNA);

    // Jürgen has a photo, Anna doesn't.
    let photo = string(&matches[0]["photo_path"]);
    assert!(photo.ends_with(&format!("{JUERGEN}.jpg")), "{photo}");
    let photo = Path::new(&photo);
    assert!(photo.is_absolute());
    let bytes = fs::read(photo).expect("photo file");
    assert_eq!(&bytes[..2], &[0xFF, 0xD8], "JPEG magic");
    assert_eq!(
        fs::metadata(photo).expect("meta").permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(string(&matches[1]["photo_path"]), "");

    let mobile = proxy
        .lookup_number_detailed("0151 5550101")
        .await
        .expect("call");
    assert_eq!(string(&mobile[0]["label"]), "mobile");

    let company = proxy
        .lookup_number_detailed("030 555-0110")
        .await
        .expect("call");
    assert_eq!(string(&company[0]["organization"]), "Beispiel GmbH");
    assert_eq!(string(&company[0]["label"]), "work");

    assert!(proxy
        .lookup_number_detailed("anonymous")
        .await
        .expect("call")
        .is_empty());
}

#[tokio::test]
async fn search() {
    let env = TestEnv::new(&["apple-export.vcf"]);
    let (_daemon, proxy, _server) = start(&env).await;

    let found = proxy.search("muller", 0).await.expect("call");
    let names: Vec<String> = found.iter().map(|m| string(&m["name"])).collect();
    // Sorted by family name, then given name.
    assert_eq!(names, ["Anna Müller", "Jürgen Müller"]);
    assert_eq!(
        strings(&found[1]["phones"]),
        ["+49 151 555-0101", "030 555-0100", "+49 38301 555-0102"]
    );
    assert!(found[0].contains_key("emails"));
    assert!(found[0].contains_key("organization"));

    assert_eq!(proxy.search("mül", 1).await.expect("call").len(), 1);
    assert!(proxy.search("0305550", 0).await.expect("call").len() >= 3);
    assert!(proxy.search("zzzz", 0).await.expect("call").is_empty());
    // An empty query lists everyone, capped at the limit.
    assert_eq!(proxy.search("", 3).await.expect("call").len(), 3);
}

#[tokio::test]
async fn show_contact() {
    let env = TestEnv::new(&["apple-export.vcf"]);
    let log = env.dir.path().join("app-args.txt");
    let script = env.dir.path().join("fake-contacts");
    fs::write(
        &script,
        format!("#!/bin/sh\necho \"$@\" > {}\n", log.display()),
    )
    .expect("script");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("chmod");

    let mut settings = env.settings();
    settings.app_bin = Some(script);
    let (server, client) = p2p_pair().await;
    let _daemon = serve(&server, settings).await.expect("serve");
    let proxy = Contacts1Proxy::new(&client).await.expect("proxy");

    let err = proxy.show_contact("nope").await.expect_err("unknown uid");
    assert!(
        matches!(&err, zbus::Error::MethodError(name, _, _)
            if name.as_str() == "io.github.juergen74.Contacts1.Error.NotFound"),
        "{err:?}"
    );

    proxy.show_contact(JUERGEN).await.expect("call");
    let deadline = Instant::now() + Duration::from_secs(5);
    while !log.exists() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let args = fs::read_to_string(&log).expect("app started");
    assert!(
        args.trim_end()
            .ends_with(&format!("--show-contact {JUERGEN}")),
        "{args}"
    );

    let mut settings = env.settings();
    settings.app_bin = Some(env.dir.path().join("missing-binary"));
    let (server, client) = p2p_pair().await;
    let _daemon = serve(&server, settings).await.expect("serve");
    let proxy = Contacts1Proxy::new(&client).await.expect("proxy");
    let err = proxy.show_contact(JUERGEN).await.expect_err("no app");
    assert!(
        matches!(&err, zbus::Error::MethodError(name, _, _)
            if name.as_str() == "io.github.juergen74.Contacts1.Error.Failed"),
        "{err:?}"
    );
}

#[tokio::test]
async fn reload_only_signals_real_changes() {
    let env = TestEnv::new(&["apple-export.vcf"]);
    let (daemon, proxy, _server) = start(&env).await;
    let mut changed = proxy.receive_contacts_changed().await.expect("subscribe");

    assert!(!daemon.reload().await.expect("reload"));
    assert_eq!(daemon.generation().await.expect("gen"), 1);

    write_card(
        &env.store(),
        "new.vcf",
        &card("new", "Neu Kontakt", "030 555-0190"),
    );
    assert!(daemon.reload().await.expect("reload"));
    let signal = tokio::time::timeout(CHANGE_TIMEOUT, changed.next())
        .await
        .expect("signal in time")
        .expect("stream");
    assert_eq!(signal.args().expect("args").generation, 2);
    assert_eq!(proxy.generation().await.expect("prop"), 2);
    assert_eq!(
        proxy.lookup_number("030 5550190").await.expect("call"),
        ["Neu Kontakt"]
    );

    // A config change that changes the country code is a change too.
    let config_dir = env.dir.path().join("config");
    fs::create_dir_all(&config_dir).expect("mkdir");
    fs::write(
        config_dir.join("config.toml"),
        "default_country_code = \"43\"\n",
    )
    .expect("config");
    assert!(daemon.reload().await.expect("reload"));
    // The national number now means +43, so the +49 form no longer matches.
    assert!(proxy
        .lookup_number("+49 30 5550190")
        .await
        .expect("call")
        .is_empty());
    assert_eq!(
        proxy.lookup_number("+43 30 5550190").await.expect("call"),
        ["Neu Kontakt"]
    );
    // A broken config keeps the previous one.
    fs::write(
        config_dir.join("config.toml"),
        "default_country_code = 43 nonsense",
    )
    .expect("config");
    assert!(!daemon.reload().await.expect("reload"));
}

#[tokio::test]
async fn file_watcher() {
    let env = TestEnv::new(&["apple-export.vcf"]);
    let (daemon, proxy, _server) = start(&env).await;
    let _watcher = daemon.watch().expect("watch");
    let mut changed = proxy.receive_contacts_changed().await.expect("subscribe");
    let text = card("watched", "Wanda Watcher", "030 555-0191");

    // New file: signal within a second, number resolves.
    let started = Instant::now();
    write_card(&env.store(), "watched.vcf", &text);
    let signal = tokio::time::timeout(CHANGE_TIMEOUT, changed.next())
        .await
        .expect("ContactsChanged within 1 s")
        .expect("stream");
    assert_eq!(signal.args().expect("args").generation, 2);
    eprintln!("change seen after {:?}", started.elapsed());
    assert_eq!(
        proxy.lookup_number("030 555-0191").await.expect("call"),
        ["Wanda Watcher"]
    );

    // Identical rewrite and temp/dot files: no signal.
    write_card(&env.store(), "watched.vcf", &text);
    fs::write(env.store().join(".scratch.tmp"), "junk").expect("tmp");
    assert!(
        tokio::time::timeout(Duration::from_millis(1500), changed.next())
            .await
            .is_err(),
        "no signal for an identical file"
    );
    assert_eq!(proxy.generation().await.expect("prop"), 2);

    // Delete: signal, number gone.
    fs::remove_file(env.store().join("watched.vcf")).expect("rm");
    let signal = tokio::time::timeout(CHANGE_TIMEOUT, changed.next())
        .await
        .expect("ContactsChanged within 1 s")
        .expect("stream");
    assert_eq!(signal.args().expect("args").generation, 3);
    assert!(proxy
        .lookup_number("030 555-0191")
        .await
        .expect("call")
        .is_empty());
}

/// M9: a new country code in `config.toml` applies without a restart, also when
/// the config folder only appears after the daemon started.
#[tokio::test]
async fn config_change_reloads() {
    let env = TestEnv::new(&[]);
    write_card(
        &env.store(),
        "c.vcf",
        &card("c", "Carla Config", "030 555-0192"),
    );
    let (daemon, proxy, _server) = start(&env).await;
    let _watcher = daemon.watch().expect("watch");
    let mut changed = proxy.receive_contacts_changed().await.expect("subscribe");
    assert_eq!(
        proxy.lookup_number("+49 30 5550192").await.expect("call"),
        ["Carla Config"]
    );

    // The config folder does not exist yet: the daemon sees it appear.
    let config_file = env.settings().config_file.expect("config path");
    let config = contacts_core::Config {
        default_country_code: "43".into(),
        ..contacts_core::Config::default()
    };
    config.save(&config_file).expect("save");
    let signal = tokio::time::timeout(CHANGE_TIMEOUT * 2, changed.next())
        .await
        .expect("ContactsChanged after the country code changed")
        .expect("stream");
    assert_eq!(signal.args().expect("args").generation, 2);
    assert_eq!(
        proxy.lookup_number("+43 30 5550192").await.expect("call"),
        ["Carla Config"]
    );
    assert!(proxy
        .lookup_number("+49 30 5550192")
        .await
        .expect("call")
        .is_empty());

    // Saved again the way the app saves it (atomic rename), now Switzerland.
    let config = contacts_core::Config {
        default_country_code: "41".into(),
        ..config
    };
    config.save(&config_file).expect("save");
    let signal = tokio::time::timeout(CHANGE_TIMEOUT, changed.next())
        .await
        .expect("ContactsChanged within 1 s")
        .expect("stream");
    assert_eq!(signal.args().expect("args").generation, 3);
    assert_eq!(
        proxy.lookup_number("0041 30 5550192").await.expect("call"),
        ["Carla Config"]
    );

    // A setting that lookups don't use (the map provider) is no change.
    let config = contacts_core::Config {
        map_provider: contacts_core::MapProvider::Google,
        ..config
    };
    config.save(&config_file).expect("save");
    assert!(
        tokio::time::timeout(Duration::from_millis(1500), changed.next())
            .await
            .is_err(),
        "no signal for the map provider"
    );
}

/// M9: the store folder deleted and created again (restore, sync tool) is picked
/// up without a restart, and the new folder is watched from then on.
#[tokio::test]
async fn replaced_store_folder_is_watched_again() {
    let env = TestEnv::new(&[]);
    let store = env.store();
    write_card(&store, "old.vcf", &card("old", "Otto Old", "030 555-0193"));
    let (daemon, proxy, _server) = start(&env).await;
    let _watcher = daemon.watch().expect("watch");
    let mut changed = proxy.receive_contacts_changed().await.expect("subscribe");

    // Build the replacement next to it, then swap the folders.
    let fresh = env.dir.path().join("contacts.restore");
    fs::create_dir(&fresh).expect("mkdir");
    write_card(&fresh, "new.vcf", &card("new", "Nina New", "030 555-0194"));
    fs::rename(&store, env.dir.path().join("contacts.old")).expect("move away");
    fs::rename(&fresh, &store).expect("move in");

    let signal = tokio::time::timeout(CHANGE_TIMEOUT * 2, changed.next())
        .await
        .expect("ContactsChanged after the folder was replaced")
        .expect("stream");
    let generation = signal.args().expect("args").generation;
    assert_eq!(
        proxy.lookup_number("030 555-0194").await.expect("call"),
        ["Nina New"]
    );
    assert!(proxy
        .lookup_number("030 555-0193")
        .await
        .expect("call")
        .is_empty());

    // The new folder is watched: a card written into it shows up.
    write_card(
        &store,
        "more.vcf",
        &card("more", "Mia More", "030 555-0195"),
    );
    let signal = tokio::time::timeout(CHANGE_TIMEOUT, changed.next())
        .await
        .expect("ContactsChanged for the new folder")
        .expect("stream");
    assert!(signal.args().expect("args").generation > generation);
    assert_eq!(
        proxy.lookup_number("030 555-0195").await.expect("call"),
        ["Mia More"]
    );

    // Deleted and created again (rm -rf, then a re-import).
    fs::remove_dir_all(&store).expect("rm -rf");
    // While the folder is gone, the loaded contacts stay.
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(
        proxy.lookup_number("030 555-0195").await.expect("call"),
        ["Mia More"]
    );
    fs::create_dir(&store).expect("mkdir");
    write_card(
        &store,
        "back.vcf",
        &card("back", "Bea Back", "030 555-0196"),
    );
    let deadline = Instant::now() + CHANGE_TIMEOUT * 3;
    loop {
        let names = proxy.lookup_number("030 555-0196").await.expect("call");
        if names == ["Bea Back"] {
            break;
        }
        assert!(Instant::now() < deadline, "recreated folder not picked up");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(proxy
        .lookup_number("030 555-0195")
        .await
        .expect("call")
        .is_empty());
}

/// M9: "(0)" after a foreign country code is dropped too.
#[tokio::test]
async fn trunk_zero_after_any_country_code() {
    let env = TestEnv::new(&[]);
    write_card(
        &env.store(),
        "wien.vcf",
        &card("wien", "Wiener Freund", "+43 (0)1 5550150"),
    );
    let (_daemon, proxy, _server) = start(&env).await;
    assert_eq!(
        proxy.lookup_number("0043 1 5550150").await.expect("call"),
        ["Wiener Freund"]
    );
}

#[tokio::test]
async fn missing_store_is_created() {
    let dir = tempfile::tempdir().expect("tempdir");
    let settings = contactsd::Settings {
        store_dir: dir.path().join("new/contacts"),
        config_file: None,
        photo_cache: dir.path().join("photos"),
        state_dir: dir.path().join("state"),
        app_bin: None,
    };
    let (server, client) = p2p_pair().await;
    let _daemon = serve(&server, settings).await.expect("serve");
    assert!(dir.path().join("new/contacts").is_dir());
    let proxy = Contacts1Proxy::new(&client).await.expect("proxy");
    assert!(proxy.get_all_numbers().await.expect("call").is_empty());
}

/// Plan: `GetAllNumbers` on 5,000 contacts answers in under 50 ms (release).
#[tokio::test]
#[ignore = "timing test, run with --release -- --ignored"]
async fn get_all_numbers_is_fast() {
    let env = TestEnv::new(&[]);
    let store = env.store();
    for i in 0..5000u32 {
        let text = format!(
            "BEGIN:VCARD\r\nVERSION:4.0\r\nUID:load-{i:05}\r\nFN:Person {i}\r\nN:Nachname{i};Vorname;;;\r\nTEL;TYPE=cell:+49 151 {:07}\r\nTEL;TYPE=home:030 {:07}\r\nEMAIL:p{i}@example.org\r\nEND:VCARD\r\n",
            1_000_000 + i,
            2_000_000 + i
        );
        fs::write(store.join(format!("load-{i:05}.vcf")), text).expect("write");
    }
    let (_daemon, proxy, _server) = start(&env).await;
    // Warm up once (first call sets up the proxy), then measure.
    assert_eq!(proxy.get_all_numbers().await.expect("call").len(), 10_000);
    let started = Instant::now();
    let all = proxy.get_all_numbers().await.expect("call");
    let elapsed = started.elapsed();
    assert_eq!(all.len(), 10_000);
    eprintln!("GetAllNumbers on 5,000 contacts: {elapsed:?}");
    assert!(elapsed < Duration::from_millis(50), "{elapsed:?}");
}

#[tokio::test]
async fn lists_are_not_contacts() {
    let plain = TestEnv::new(&["apple-export.vcf"]);
    let (_d, plain_proxy, _s) = start(&plain).await;
    let expected = plain_proxy.get_all_numbers().await.expect("call");

    let env = TestEnv::new(&["apple-export.vcf", "apple-groups.vcf"]);
    let (daemon, proxy, _server) = start(&env).await;
    assert_eq!(proxy.get_all_numbers().await.expect("call"), expected);
    assert_eq!(proxy.search("", 0).await.expect("call").len(), 9);
    assert!(proxy.search("Arbeit", 0).await.expect("call").is_empty());

    // A list whose name looks like a number, made and filled like the CLI does:
    // no lookup hit, and no ContactsChanged (FritzMonitor needn't refetch).
    let mut store = contacts_core::Store::open(env.store()).expect("store");
    let group = store.create_group("030 555-0190").expect("create");
    store.add_to_group(&group.uid, &[ANNA]).expect("add");
    assert!(!daemon.reload().await.expect("reload"));
    assert_eq!(proxy.generation().await.expect("prop"), 1);
    assert!(proxy
        .lookup_number("030 555-0190")
        .await
        .expect("call")
        .is_empty());
    assert_eq!(proxy.get_all_numbers().await.expect("call"), expected);
    // The list is still there after the reload.
    assert!(store
        .load()
        .group(&group.uid)
        .is_some_and(|g| g.contains(ANNA)));
}

/// M10: deleting several contacts into the store's `.trash/` removes their numbers
/// from lookups, and restoring them (Undo) brings them back.
#[tokio::test]
async fn delete_many_and_undo() {
    let env = TestEnv::new(&[]);
    let mut store = contacts_core::Store::open(env.store()).expect("open");
    let numbers: Vec<String> = (1..=5).map(|i| format!("030 555-01{i:02}")).collect();
    for (i, number) in numbers.iter().enumerate() {
        let text = card(&format!("u{i}"), &format!("Person {i}"), number);
        let report = store.import(text.as_bytes(), contacts_core::OnConflict::Replace);
        assert_eq!(report.added.len(), 1);
    }
    let (daemon, proxy, _server) = start(&env).await;
    let _watcher = daemon.watch().expect("watch");
    let mut changed = proxy.receive_contacts_changed().await.expect("subscribe");
    for number in &numbers {
        assert_eq!(proxy.lookup_number(number).await.expect("call").len(), 1);
    }

    let uids: Vec<String> = (0..5).map(|i| format!("u{i}")).collect();
    let (trashed, failed) = store.delete_many(&uids);
    assert!(failed.is_empty(), "{failed:?}");
    tokio::time::timeout(CHANGE_TIMEOUT * 3, changed.next())
        .await
        .expect("ContactsChanged after the delete")
        .expect("stream");
    // Changes may arrive in more than one batch; wait until all numbers are gone.
    let deadline = Instant::now() + CHANGE_TIMEOUT * 3;
    loop {
        let mut left = 0;
        for number in &numbers {
            left += proxy.lookup_number(number).await.expect("call").len();
        }
        if left == 0 {
            break;
        }
        assert!(Instant::now() < deadline, "{left} numbers still resolve");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    let (restored, failed) = store.restore(&trashed);
    assert!(failed.is_empty(), "{failed:?}");
    assert_eq!(restored.len(), 5);
    let deadline = Instant::now() + CHANGE_TIMEOUT * 3;
    loop {
        let mut found = 0;
        for number in &numbers {
            found += proxy.lookup_number(number).await.expect("call").len();
        }
        if found == 5 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "only {found} numbers resolve again"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}
