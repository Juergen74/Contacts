//! Shared helpers for the contactsd integration tests.
#![allow(dead_code)]

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use contacts_core::{OnConflict, Store};
use contactsd::Settings;
use zbus::{proxy, Connection, OwnedVariant};

/// Client side of `io.github.juergen74.Contacts1`.
#[proxy(
    interface = "io.github.juergen74.Contacts1",
    default_service = "io.github.juergen74.Contacts",
    default_path = "/io/github/juergen74/Contacts"
)]
pub trait Contacts1 {
    fn get_all_numbers(&self) -> zbus::Result<HashMap<String, Vec<String>>>;
    fn lookup_number(&self, number: &str) -> zbus::Result<Vec<String>>;
    fn lookup_number_detailed(
        &self,
        number: &str,
    ) -> zbus::Result<Vec<HashMap<String, OwnedVariant>>>;
    fn search(&self, query: &str, limit: u32) -> zbus::Result<Vec<HashMap<String, OwnedVariant>>>;
    fn show_contact(&self, uid: &str) -> zbus::Result<()>;
    #[zbus(signal)]
    fn contacts_changed(&self, generation: u64) -> zbus::Result<()>;
    #[zbus(property)]
    fn version(&self) -> zbus::Result<u32>;
    #[zbus(property)]
    fn generation(&self) -> zbus::Result<u64>;
}

/// Bytes of a shared fixture from `tests/fixtures`.
pub fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name);
    fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// A temp dir with `contacts/` (holding the imported fixtures), `cache/` and
/// no config file.
pub struct TestEnv {
    pub dir: tempfile::TempDir,
}

impl TestEnv {
    pub fn new(fixtures: &[&str]) -> TestEnv {
        let dir = tempfile::tempdir().expect("tempdir");
        let env = TestEnv { dir };
        let mut store = Store::open(env.store()).expect("open store");
        for name in fixtures {
            let report = store.import(&fixture(name), OnConflict::Replace);
            assert!(report.failed.is_empty(), "{name}: {report:?}");
        }
        env
    }

    pub fn store(&self) -> PathBuf {
        self.dir.path().join("contacts")
    }

    pub fn settings(&self) -> Settings {
        Settings {
            store_dir: self.store(),
            config_file: Some(self.dir.path().join("config/config.toml")),
            photo_cache: self.dir.path().join("cache/photos"),
            state_dir: self.dir.path().join("state"),
            app_bin: None,
        }
    }
}

/// A server and a client connection joined by a socket pair (no bus).
pub async fn p2p_pair() -> (Connection, Connection) {
    let (a, b) = std::os::unix::net::UnixStream::pair().expect("socketpair");
    let guid = zbus::Guid::generate();
    let server = zbus::connection::Builder::unix_stream(a)
        .server(guid)
        .p2p()
        .build();
    let client = zbus::connection::Builder::unix_stream(b).p2p().build();
    let (server, client) = tokio::join!(server, client);
    (server.expect("server"), client.expect("client"))
}

/// Writes a vCard file into the store the way an editor would (temp + rename).
pub fn write_card(store: &Path, file: &str, text: &str) {
    let tmp = store.join(format!(".{file}.tmp"));
    fs::write(&tmp, text).expect("write tmp");
    fs::rename(&tmp, store.join(file)).expect("rename");
}

/// A minimal vCard 4.0 card.
pub fn card(uid: &str, name: &str, phone: &str) -> String {
    format!("BEGIN:VCARD\r\nVERSION:4.0\r\nUID:{uid}\r\nFN:{name}\r\nTEL:{phone}\r\nEND:VCARD\r\n")
}

/// Generous upper bound for a reload after a file change (plan: 1 s).
pub const CHANGE_TIMEOUT: Duration = Duration::from_secs(1);
