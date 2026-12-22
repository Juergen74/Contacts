//! `contactsd`: the D-Bus caller-name lookup service.
//!
//! The service is a library so that tests can run it over any zbus connection
//! (peer to peer or a real bus). The binary in `main.rs` only parses arguments,
//! connects to the bus, claims the name and handles Unix signals.
//!
//! - [`serve`] loads the store, builds the [`PhoneIndex`] and exports the
//!   [`Lookup`] object at [`OBJECT_PATH`].
//! - [`Daemon::reload`] reloads the store and emits `ContactsChanged` when
//!   something changed; [`Daemon::watch`] calls it when a contact file or
//!   `config.toml` changes, and re-attaches itself when the store folder (or the
//!   config folder) is deleted and created again.
//! - [`claim_name`] requests [`BUS_NAME`].
//! - When `[birthday_calendar]` is on in `config.toml`, [`caldav`] serves the
//!   birthdays as a read-only CalDAV calendar on `127.0.0.1` (see
//!   `docs/BIRTHDAY_CALENDAR.md`), and Clockenstein is asked to refresh it
//!   after every change.
//! - When `[address_book]` is on, the same server offers the contacts as
//!   read-only CardDAV address books for Thunderbird ([`carddav`], see
//!   `docs/THUNDERBIRD.md`).
#![forbid(unsafe_code)]

pub mod birthdays;
pub mod caldav;
pub mod carddav;
pub mod i18n;

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Context as _;
use contacts_core::{
    file_stem_for, sort_key, BirthdayCalendar, Config, Contact, Group, LoadError, PhoneIndex,
    Query, Store,
};
use notify_debouncer_full::notify::RecursiveMode;
use notify_debouncer_full::{new_debouncer, DebounceEventResult};
use tracing::{debug, info, warn};
use zbus::fdo::{RequestNameFlags, RequestNameReply};
use zbus::object_server::{InterfaceRef, SignalEmitter};
use zbus::{interface, Connection, Variant};

/// Well-known bus name of the service.
pub const BUS_NAME: &str = "io.github.juergen74.Contacts";
/// Object path of the lookup object.
pub const OBJECT_PATH: &str = "/io/github/juergen74/Contacts";
/// D-Bus interface name.
pub const INTERFACE: &str = "io.github.juergen74.Contacts1";
/// Value of the `Version` property.
pub const API_VERSION: u32 = 1;
/// Results of `Search` when the caller passes a limit of 0.
pub const DEFAULT_SEARCH_LIMIT: usize = 50;
/// Debounce time for store changes.
pub const DEBOUNCE: Duration = Duration::from_millis(250);
/// Environment variable naming the window binary that `ShowContact` starts.
pub const APP_BIN_ENV: &str = "CONTACTS_APP_BIN";

/// Errors returned to D-Bus callers.
#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "io.github.juergen74.Contacts1.Error")]
pub enum Error {
    /// A zbus error.
    #[zbus(error)]
    ZBus(zbus::Error),
    /// No contact has the given UID.
    NotFound(String),
    /// The request could not be carried out.
    Failed(String),
}

/// Where the service finds its files.
#[derive(Debug, Clone)]
pub struct Settings {
    /// The contacts store folder.
    pub store_dir: PathBuf,
    /// `config.toml`; `None` uses the defaults.
    pub config_file: Option<PathBuf>,
    /// Folder for photos handed out by `LookupNumberDetailed`.
    pub photo_cache: PathBuf,
    /// Folder for the address books' change history.
    pub state_dir: PathBuf,
    /// Binary started by `ShowContact`; `None` means `$CONTACTS_APP_BIN`, else `contacts`.
    pub app_bin: Option<PathBuf>,
}

/// Everything loaded from disk, immutable once built.
#[derive(Debug, Default)]
struct Snapshot {
    config: Config,
    contacts: Vec<Contact>,
    /// The lists, only for the address books (not part of [`Snapshot::same_as`]).
    groups: Vec<Group>,
    by_uid: HashMap<String, usize>,
    index: PhoneIndex,
    all_numbers: HashMap<String, Vec<String>>,
}

impl Snapshot {
    fn build(config: Config, contacts: Vec<Contact>) -> Snapshot {
        let index = PhoneIndex::build(&contacts, &config.default_country_code);
        let all_numbers = index.names_by_key();
        let by_uid = contacts
            .iter()
            .enumerate()
            .map(|(i, c)| (c.uid.clone(), i))
            .collect();
        Snapshot {
            config,
            contacts,
            groups: Vec::new(),
            by_uid,
            index,
            all_numbers,
        }
    }

    /// Whether a client could see a difference between the two snapshots. Only
    /// the settings that change lookups or search results count (not My Card or
    /// the map provider).
    fn same_as(&self, other: &Snapshot) -> bool {
        let (a, b) = (&self.config, &other.config);
        self.contacts == other.contacts
            && self.index == other.index
            && a.default_country_code == b.default_country_code
            && a.sort_order == b.sort_order
            && a.display_order == b.display_order
    }

    fn contact(&self, uid: &str) -> Option<&Contact> {
        self.by_uid.get(uid).map(|&i| &self.contacts[i])
    }
}

/// The exported object implementing `io.github.juergen74.Contacts1`.
pub struct Lookup {
    snapshot: Snapshot,
    generation: u64,
    settings: Settings,
}

fn variant<'a>(value: impl Into<Variant<'a>>) -> Variant<'a> {
    value.into()
}

#[interface(name = "io.github.juergen74.Contacts1")]
impl Lookup {
    /// Every known number (match key) with the names of its owners, in contact order.
    async fn get_all_numbers(&self) -> HashMap<String, Vec<String>> {
        self.snapshot.all_numbers.clone()
    }

    /// The names for a number as shown by the phone; empty if unknown.
    async fn lookup_number(&self, number: &str) -> Vec<String> {
        self.snapshot.index.names(number)
    }

    /// One dictionary per match: uid, name, organization, label, photo_path.
    async fn lookup_number_detailed(&self, number: &str) -> Vec<HashMap<String, Variant<'static>>> {
        self.snapshot
            .index
            .lookup(number)
            .iter()
            .map(|m| {
                let photo_path = self
                    .snapshot
                    .contact(&m.uid)
                    .and_then(|c| self.photo_path(c))
                    .unwrap_or_default();
                HashMap::from([
                    ("uid".to_owned(), variant(m.uid.clone())),
                    ("name".to_owned(), variant(m.name.clone())),
                    ("organization".to_owned(), variant(m.organization.clone())),
                    ("label".to_owned(), variant(m.label.api_name())),
                    ("photo_path".to_owned(), variant(photo_path)),
                ])
            })
            .collect()
    }

    /// Contacts matching a search query, sorted like the app; limit 0 means 50.
    async fn search(&self, query: &str, limit: u32) -> Vec<HashMap<String, Variant<'static>>> {
        let snapshot = &self.snapshot;
        let config = &snapshot.config;
        let query = Query::new(query, &config.default_country_code);
        let mut found: Vec<(String, &Contact)> = snapshot
            .contacts
            .iter()
            .filter(|c| query.matches(c))
            .map(|c| (sort_key(c, config), c))
            .collect();
        found.sort_by(|a, b| a.0.cmp(&b.0));
        let limit = match limit {
            0 => DEFAULT_SEARCH_LIMIT,
            n => usize::try_from(n).unwrap_or(usize::MAX),
        };
        found
            .into_iter()
            .take(limit)
            .map(|(_, c)| {
                let phones: Vec<String> = c.phones.iter().map(|p| p.value.clone()).collect();
                let emails: Vec<String> = c.emails.iter().map(|e| e.value.clone()).collect();
                HashMap::from([
                    ("uid".to_owned(), variant(c.uid.clone())),
                    ("name".to_owned(), variant(c.display_name(config))),
                    ("organization".to_owned(), variant(c.organization.clone())),
                    ("phones".to_owned(), variant(phones)),
                    ("emails".to_owned(), variant(emails)),
                ])
            })
            .collect()
    }

    /// Opens the contact in the Contacts window.
    async fn show_contact(&self, uid: &str) -> Result<(), Error> {
        if self.snapshot.contact(uid).is_none() {
            return Err(Error::NotFound(format!("no contact with UID {uid}")));
        }
        let bin = self
            .settings
            .app_bin
            .clone()
            .or_else(|| std::env::var_os(APP_BIN_ENV).map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("contacts"));
        tokio::process::Command::new(&bin)
            .arg("--store")
            .arg(&self.settings.store_dir)
            .arg("--show-contact")
            .arg(uid)
            .stdin(std::process::Stdio::null())
            .spawn()
            .map(drop)
            .map_err(|e| Error::Failed(format!("cannot start {}: {e}", bin.display())))
    }

    /// Emitted after a reload that changed something, with the new generation.
    #[zbus(signal)]
    async fn contacts_changed(emitter: &SignalEmitter<'_>, generation: u64) -> zbus::Result<()>;

    /// API version, always 1.
    #[zbus(property(emits_changed_signal = "const"))]
    async fn version(&self) -> u32 {
        API_VERSION
    }

    /// Starts at 1 and grows by one with every reload that changed something.
    #[zbus(property)]
    async fn generation(&self) -> u64 {
        self.generation
    }
}

impl Lookup {
    /// Writes the contact's photo to the cache (if not there yet) and returns its path.
    fn photo_path(&self, contact: &Contact) -> Option<String> {
        let photo = contact.photo.as_ref()?;
        let ext = match photo.mime.as_str() {
            "image/png" => "png",
            "image/gif" => "gif",
            _ => "jpg",
        };
        let path = self
            .settings
            .photo_cache
            .join(format!("{}.{ext}", file_stem_for(&contact.uid)));
        match write_private(&self.settings.photo_cache, &path, &photo.bytes) {
            Ok(()) => Some(path.to_string_lossy().into_owned()),
            Err(e) => {
                warn!("cannot write photo {}: {e:#}", path.display());
                None
            }
        }
    }
}

/// Writes `bytes` to `path` (mode 600, dir 700) unless it already holds them.
fn write_private(dir: &Path, path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    if fs::read(path).is_ok_and(|old| old == bytes) {
        return Ok(());
    }
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .with_context(|| format!("creating {}", dir.display()))?;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    let tmp = path.with_extension("tmp");
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(&tmp, path)?;
    Ok(())
}

/// Loads config and contacts. A broken config file keeps `fallback`.
fn load_snapshot(store: &mut Store, config_file: Option<&Path>, fallback: &Config) -> Snapshot {
    let config = match config_file.map(Config::load) {
        None => fallback.clone(),
        Some(Ok(config)) => config,
        Some(Err(e)) => {
            warn!("{e}; keeping the previous settings");
            fallback.clone()
        }
    };
    let loaded = store.load();
    for LoadError { path, message } in &loaded.errors {
        warn!("skipping {}: {message}", path.display());
    }
    let mut snapshot = Snapshot::build(config, loaded.contacts);
    snapshot.groups = loaded.groups;
    snapshot
}

/// Handle to a running service.
#[derive(Clone)]
pub struct Daemon {
    conn: Connection,
    store: Arc<Mutex<Store>>,
    settings: Settings,
    calendar: Arc<BirthdayServer>,
}

/// Clockenstein's calendar service (Linux Mint 27), asked to refresh the
/// birthday calendar after a change.
const CLOCKENSTEIN_NAME: &str = "org.x.clockenstein.Calendar.Service";
const CLOCKENSTEIN_PATH: &str = "/org/x/clockenstein/Calendar/Service";

/// The local server (birthday calendar and address books): what it serves and
/// the running server, if any.
#[derive(Default)]
struct BirthdayServer {
    feed: caldav::SharedFeed,
    /// The running server: its settings and task.
    running: Mutex<Option<(BirthdayCalendar, tokio::task::AbortHandle)>>,
}

impl Drop for BirthdayServer {
    fn drop(&mut self) {
        if let Some((_, task)) = self.running.get_mut().ok().and_then(Option::take) {
            task.abort();
        }
    }
}

/// The event titles, translated with the app's gettext domain.
fn birthday_events(config: &Config, contacts: &[Contact]) -> Vec<birthdays::Event> {
    birthdays::events(
        contacts,
        config,
        // Translators: the title of a birthday in the calendar; {name} is the contact.
        |name| i18n::tr("{name}'s Birthday").replace("{name}", name),
        // Translators: the title of an anniversary in the calendar; {name} is the contact.
        |name| i18n::tr("{name}'s Anniversary").replace("{name}", name),
    )
}

/// The address books, named with the app's gettext domain.
fn address_book_contents(
    config: &Config,
    contacts: &[Contact],
    groups: &[Group],
) -> Vec<carddav::BookContent> {
    carddav::contents(
        contacts,
        groups,
        config,
        // Translators: the name of the address book in Thunderbird.
        &i18n::tr("Contacts"),
        // Translators: the name of a list's address book in Thunderbird; {list} is the list.
        |list| i18n::tr("Contacts: {list}").replace("{list}", list),
    )
}

/// Exports the lookup object on `conn` after loading the store. Does not claim
/// the bus name (see [`claim_name`]); peer-to-peer connections need none.
pub async fn serve(conn: &Connection, settings: Settings) -> anyhow::Result<Daemon> {
    let config = match &settings.config_file {
        Some(path) => Config::load(path)?,
        None => Config::default(),
    };
    let mut store = Store::open(&settings.store_dir)?;
    let snapshot = load_snapshot(&mut store, None, &config);
    info!(
        "loaded {} contacts with {} numbers from {}",
        snapshot.contacts.len(),
        snapshot.index.len(),
        settings.store_dir.display()
    );
    let lookup = Lookup {
        snapshot,
        generation: 1,
        settings: settings.clone(),
    };
    conn.object_server()
        .at(OBJECT_PATH, lookup)
        .await
        .context("exporting the lookup object")?;
    let daemon = Daemon {
        conn: conn.clone(),
        store: Arc::new(Mutex::new(store)),
        settings,
        calendar: Arc::default(),
    };
    let (config, contacts, groups) = {
        let lookup = daemon.iface().await?;
        let lookup = lookup.get().await;
        (
            lookup.snapshot.config.clone(),
            lookup.snapshot.contacts.clone(),
            lookup.snapshot.groups.clone(),
        )
    };
    daemon.update_calendar(&config, &contacts, &groups).await;
    Ok(daemon)
}

impl Daemon {
    async fn iface(&self) -> zbus::Result<InterfaceRef<Lookup>> {
        self.conn
            .object_server()
            .interface::<_, Lookup>(OBJECT_PATH)
            .await
    }

    /// The current generation.
    pub async fn generation(&self) -> anyhow::Result<u64> {
        Ok(self.iface().await?.get().await.generation)
    }

    /// Reloads config and store. If anything changed, bumps the generation and
    /// emits `ContactsChanged` and `PropertiesChanged`; returns whether it did.
    ///
    /// While the store folder is missing (deleted, about to be replaced) the
    /// loaded contacts are kept, so lookups don't go blank in between.
    pub async fn reload(&self) -> anyhow::Result<bool> {
        if !self.settings.store_dir.is_dir() {
            info!(
                "{} is missing; keeping the loaded contacts until it is back",
                self.settings.store_dir.display()
            );
            return Ok(false);
        }
        let iface = self.iface().await?;
        let fallback = iface.get().await.snapshot.config.clone();
        let store = Arc::clone(&self.store);
        let config_file = self.settings.config_file.clone();
        let snapshot = tokio::task::spawn_blocking(move || {
            let mut store = store.lock().unwrap_or_else(|e| e.into_inner());
            load_snapshot(&mut store, config_file.as_deref(), &fallback)
        })
        .await
        .context("reload task failed")?;
        self.update_calendar(&snapshot.config, &snapshot.contacts, &snapshot.groups)
            .await;
        let generation = {
            let mut lookup = iface.get_mut().await;
            if lookup.snapshot.same_as(&snapshot) {
                debug!("reload: nothing changed");
                return Ok(false);
            }
            lookup.snapshot = snapshot;
            lookup.generation += 1;
            info!(
                "reloaded {} contacts with {} numbers, generation {}",
                lookup.snapshot.contacts.len(),
                lookup.snapshot.index.len(),
                lookup.generation
            );
            lookup.generation
        };
        let emitter = iface.signal_emitter();
        Lookup::contacts_changed(emitter, generation).await?;
        iface.get().await.generation_changed(emitter).await?;
        Ok(true)
    }

    /// The address of the running birthday calendar, if it runs.
    pub fn calendar_address(&self) -> Option<std::net::SocketAddr> {
        let running = self
            .calendar
            .running
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        running
            .as_ref()
            .map(|(c, _)| std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, c.port)))
    }

    /// The address books for `contents`, continuing the history of `current` or,
    /// after a start, the saved one. Saved before anyone sees the new tokens, so
    /// a token is never handed out twice for different contents.
    fn update_books(
        &self,
        contents: Vec<carddav::BookContent>,
        current: &[carddav::Book],
    ) -> Vec<carddav::Book> {
        let dir = &self.settings.state_dir;
        let file = dir.join("address-books.json");
        let saved;
        let old = if current.is_empty() {
            saved = carddav::load(&file).unwrap_or_default();
            &saved
        } else {
            current
        };
        let epoch = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_micros()).unwrap_or(0));
        let books = carddav::books(contents, old, epoch);
        let written = carddav::save(&books)
            .map_err(anyhow::Error::from)
            .and_then(|json| write_private(dir, &file, &json));
        if let Err(e) = written {
            warn!("cannot save {}: {e:#}", file.display());
            // An outdated history would answer tokens wrongly after a restart.
            let _ = fs::remove_file(&file);
        }
        books
    }

    /// Brings the local server in line with the config and contacts: starts or
    /// stops it and updates the birthday calendar and the address books it
    /// serves. After a change of the events, asks Clockenstein (if it runs) to
    /// fetch them again.
    async fn update_calendar(&self, config: &Config, contacts: &[Contact], groups: &[Group]) {
        let wanted = &config.birthday_calendar;
        let active = config.local_server_active();
        let calendar_on = wanted.active();
        let mut feed = if active {
            caldav::Feed {
                // Translators: the name of the birthday calendar in the calendar app.
                name: i18n::tr("Contacts Birthdays"),
                password: wanted.password.clone(),
                calendar: calendar_on,
                events: if calendar_on {
                    birthday_events(config, contacts)
                } else {
                    Vec::new()
                },
                books: Vec::new(),
            }
        } else {
            caldav::Feed::default()
        };
        let book_contents = if config.address_book_active() {
            address_book_contents(config, contacts, groups)
        } else {
            Vec::new()
        };
        let events_changed = {
            let mut current = self
                .calendar
                .feed
                .write()
                .unwrap_or_else(|e| e.into_inner());
            if !book_contents.is_empty() {
                feed.books = self.update_books(book_contents, &current.books);
            }
            let changed = current.events != feed.events
                || current.name != feed.name
                || current.calendar != feed.calendar;
            *current = feed;
            changed
        };
        let restart = {
            let running = self
                .calendar
                .running
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            match running.as_ref() {
                Some((settings, _)) => !active || settings.port != wanted.port,
                None => active,
            }
        };
        if restart {
            if let Some((_, task)) = self
                .calendar
                .running
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take()
            {
                task.abort();
                info!("local CalDAV/CardDAV server stopped");
            }
            if active {
                match caldav::bind(wanted.port).await {
                    Ok(listener) => {
                        let task =
                            tokio::spawn(caldav::run(listener, Arc::clone(&self.calendar.feed)));
                        info!(
                            "local server at {} (birthday calendar {}, address book {})",
                            wanted.url(),
                            if calendar_on { "on" } else { "off" },
                            if config.address_book_active() {
                                "on"
                            } else {
                                "off"
                            }
                        );
                        *self
                            .calendar
                            .running
                            .lock()
                            .unwrap_or_else(|e| e.into_inner()) =
                            Some((wanted.clone(), task.abort_handle()));
                    }
                    Err(e) => warn!(
                        "cannot serve the birthday calendar on 127.0.0.1:{}: {e}",
                        wanted.port
                    ),
                }
            }
        }
        if calendar_on && (events_changed || restart) {
            let conn = self.conn.clone();
            let account = clockenstein_account_id(&wanted.url(), BirthdayCalendar::USER);
            tokio::spawn(async move {
                if let Err(e) = refresh_clockenstein(&conn, &account).await {
                    debug!("asking Clockenstein to refresh: {e}");
                }
            });
        }
    }

    /// Watches the store folder and `config.toml` and reloads (debounced) when a
    /// contact file or the config changes. Dotfiles and `.tmp` files are ignored.
    ///
    /// The parents of the store folder and of the config folder are watched too:
    /// when either folder is deleted and created again (a restore from backup, a
    /// sync tool), the watcher attaches to the new folder and reloads, so no
    /// restart or SIGHUP is needed. Watching stops when the returned guard is
    /// dropped.
    pub fn watch(&self) -> anyhow::Result<Watcher> {
        let targets = Arc::new(WatchTargets::new(&self.settings));
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Wake>();
        let classify = Arc::clone(&targets);
        let debouncer =
            new_debouncer(
                DEBOUNCE,
                None,
                move |result: DebounceEventResult| match result {
                    Ok(events) => {
                        let wake = events
                            .iter()
                            .flat_map(|e| e.paths.iter())
                            .fold(Wake::default(), |wake, path| {
                                wake.or(classify.classify(path))
                            });
                        if wake.reload {
                            let _ = tx.send(wake);
                        }
                    }
                    Err(errors) => {
                        for e in errors {
                            warn!("watching the store: {e}");
                        }
                    }
                },
            )
            .context("starting the file watcher")?;
        let debouncer = Arc::new(Mutex::new(debouncer));
        let mut watched = Vec::new();
        {
            let mut guard = debouncer.lock().unwrap_or_else(|e| e.into_inner());
            if !targets.attach(&mut guard, &mut watched) {
                anyhow::bail!("watching {}", self.settings.store_dir.display());
            }
        }
        let daemon = self.clone();
        let task_debouncer = Arc::clone(&debouncer);
        let task = tokio::spawn(async move {
            while let Some(mut wake) = rx.recv().await {
                // Coalesce events that queued up while the last reload ran.
                while let Ok(more) = rx.try_recv() {
                    wake = wake.or(more);
                }
                if wake.rewatch {
                    info!("a watched folder was replaced; watching it again");
                    let mut guard = task_debouncer.lock().unwrap_or_else(|e| e.into_inner());
                    targets.attach(&mut guard, &mut watched);
                }
                if let Err(e) = daemon.reload().await {
                    warn!("reload failed: {e:#}");
                }
            }
        });
        Ok(Watcher {
            _debouncer: Box::new(debouncer),
            task,
        })
    }
}

/// The account ID Clockenstein gives a CalDAV account: the first 20 hex digits
/// of SHA-256 over the server URL, a NUL byte and the user name.
fn clockenstein_account_id(url: &str, user: &str) -> String {
    use sha2::Digest as _;
    let digest = sha2::Sha256::digest(format!("{url}\0{user}").as_bytes());
    digest.iter().take(10).map(|b| format!("{b:02x}")).collect()
}

/// Asks Clockenstein's calendar service to fetch the birthday account again, if
/// it runs (it is never started for this).
async fn refresh_clockenstein(conn: &Connection, account: &str) -> anyhow::Result<()> {
    let dbus = zbus::fdo::DBusProxy::new(conn).await?;
    let name = zbus::names::BusName::try_from(CLOCKENSTEIN_NAME)?;
    if !dbus.name_has_owner(name.clone()).await? {
        return Ok(());
    }
    conn.call_method(
        Some(name),
        CLOCKENSTEIN_PATH,
        Some(CLOCKENSTEIN_NAME),
        "RefreshAccount",
        &("caldav", account),
    )
    .await?;
    debug!("asked Clockenstein to refresh the birthday calendar");
    Ok(())
}

/// What a batch of file events asks the watcher to do.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Wake {
    /// Reload the store and config.
    reload: bool,
    /// A watched folder appeared, vanished or moved: watch the paths again first.
    rewatch: bool,
}

impl Wake {
    const NONE: Wake = Wake {
        reload: false,
        rewatch: false,
    };
    const RELOAD: Wake = Wake {
        reload: true,
        rewatch: false,
    };
    const REWATCH: Wake = Wake {
        reload: true,
        rewatch: true,
    };

    fn or(self, other: Wake) -> Wake {
        Wake {
            reload: self.reload || other.reload,
            rewatch: self.rewatch || other.rewatch,
        }
    }
}

/// The paths the watcher cares about.
#[derive(Debug)]
struct WatchTargets {
    store: PathBuf,
    config_file: Option<PathBuf>,
}

impl WatchTargets {
    fn new(settings: &Settings) -> WatchTargets {
        WatchTargets {
            store: settings.store_dir.clone(),
            config_file: settings.config_file.clone(),
        }
    }

    fn config_dir(&self) -> Option<&Path> {
        self.config_file.as_deref().and_then(Path::parent)
    }

    /// What a changed path means.
    fn classify(&self, path: &Path) -> Wake {
        if path == self.store || self.config_dir() == Some(path) {
            Wake::REWATCH
        } else if (path.parent() == Some(self.store.as_path()) && is_contact_file(path))
            || self.config_file.as_deref() == Some(path)
        {
            Wake::RELOAD
        } else {
            Wake::NONE
        }
    }

    /// The folders to watch (all non-recursive), as far as they exist: the store
    /// folder and its parent, and the config folder (or, while it doesn't exist
    /// yet, its parent, to see it being created).
    fn folders(&self) -> Vec<PathBuf> {
        let mut folders: Vec<PathBuf> = Vec::new();
        let mut add = |path: &Path| {
            if path.is_dir() && !folders.iter().any(|f| f == path) {
                folders.push(path.to_owned());
            }
        };
        add(&self.store);
        if let Some(parent) = self.store.parent() {
            add(parent);
        }
        if let Some(dir) = self.config_dir() {
            if dir.is_dir() {
                add(dir);
            } else if let Some(parent) = dir.parent() {
                add(parent);
            }
        }
        folders
    }

    /// Drops the old watches and watches [`Self::folders`] afresh (a replaced
    /// folder is a new inode, so the old watch would see nothing). Returns
    /// whether the store folder itself is watched.
    fn attach<W, C>(
        &self,
        debouncer: &mut notify_debouncer_full::Debouncer<W, C>,
        watched: &mut Vec<PathBuf>,
    ) -> bool
    where
        W: notify_debouncer_full::notify::Watcher,
        C: notify_debouncer_full::FileIdCache,
    {
        for path in watched.drain(..) {
            // The watch may be gone already with its folder.
            let _ = debouncer.unwatch(&path);
        }
        let mut store_watched = false;
        for folder in self.folders() {
            match debouncer.watch(&folder, RecursiveMode::NonRecursive) {
                Ok(()) => {
                    debug!("watching {}", folder.display());
                    store_watched |= folder == self.store;
                    watched.push(folder);
                }
                Err(e) => warn!("cannot watch {}: {e}", folder.display()),
            }
        }
        store_watched
    }
}

/// Keeps the store watched while alive.
pub struct Watcher {
    _debouncer: Box<dyn std::any::Any + Send>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Whether a changed path can affect the loaded contacts.
fn is_contact_file(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    !name.starts_with('.') && !name.ends_with(".tmp")
}

/// Requests [`BUS_NAME`] without queueing. With `replace`, takes it over from
/// a running instance (which then exits). Fails if the name is taken.
pub async fn claim_name(conn: &Connection, replace: bool) -> anyhow::Result<()> {
    let mut flags = RequestNameFlags::DO_NOT_QUEUE | RequestNameFlags::ALLOW_REPLACEMENT;
    if replace {
        flags |= RequestNameFlags::REPLACE_EXISTING;
    }
    let taken = || {
        anyhow::anyhow!(
            "the bus name {BUS_NAME} is already taken (is contactsd running? use --replace to take over)"
        )
    };
    match conn.request_name_with_flags(BUS_NAME, flags).await {
        Ok(RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner) => Ok(()),
        Ok(_) | Err(zbus::Error::NameTaken) => Err(taken()),
        Err(e) => Err(e).context("requesting the bus name"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contact_file_filter() {
        assert!(is_contact_file(Path::new("/s/abc.vcf")));
        assert!(is_contact_file(Path::new("/s/notes.txt")));
        assert!(!is_contact_file(Path::new("/s/.abc.vcf.tmp")));
        assert!(!is_contact_file(Path::new("/s/abc.tmp")));
        assert!(!is_contact_file(Path::new("/s/.hidden")));
    }

    #[test]
    fn watch_targets() {
        let targets = WatchTargets {
            store: PathBuf::from("/d/contacts"),
            config_file: Some(PathBuf::from("/c/contacts/config.toml")),
        };
        let wake = |p: &str| targets.classify(Path::new(p));
        assert_eq!(wake("/d/contacts/a.vcf"), Wake::RELOAD);
        assert_eq!(wake("/d/contacts/.a.vcf.tmp"), Wake::NONE);
        assert_eq!(wake("/d/contacts"), Wake::REWATCH);
        assert_eq!(wake("/d/other"), Wake::NONE);
        assert_eq!(wake("/d/contacts/sub/a.vcf"), Wake::NONE);
        assert_eq!(wake("/c/contacts/config.toml"), Wake::RELOAD);
        assert_eq!(wake("/c/contacts/.config.toml.tmp"), Wake::NONE);
        assert_eq!(wake("/c/contacts"), Wake::REWATCH);
        assert_eq!(wake("/c/other.toml"), Wake::NONE);
        assert_eq!(Wake::NONE.or(Wake::RELOAD).or(Wake::NONE), Wake::RELOAD);
        assert_eq!(Wake::RELOAD.or(Wake::REWATCH), Wake::REWATCH);
    }

    #[test]
    fn photo_written_private_and_only_once() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cache = dir.path().join("cache/photos");
        let path = cache.join("a.jpg");
        write_private(&cache, &path, b"one").expect("write");
        assert_eq!(fs::read(&path).expect("read"), b"one");
        let mode = |p: &Path| fs::metadata(p).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(&cache), 0o700);
        let before = fs::metadata(&path)
            .expect("meta")
            .modified()
            .expect("mtime");
        std::thread::sleep(Duration::from_millis(20));
        write_private(&cache, &path, b"one").expect("write");
        let after = fs::metadata(&path)
            .expect("meta")
            .modified()
            .expect("mtime");
        assert_eq!(before, after);
        write_private(&cache, &path, b"two").expect("write");
        assert_eq!(fs::read(&path).expect("read"), b"two");
    }
}
