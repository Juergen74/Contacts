//! `config.toml` and the XDG paths of the store, config and caches.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::fsutil;
use crate::phone::DEFAULT_COUNTRY_CODE;

/// How contacts are sorted in lists.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortOrder {
    /// By family name, then given name (Apple's default).
    #[default]
    Family,
    /// By given name, then family name.
    Given,
}

/// How names are shown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisplayOrder {
    /// "Given Family" (Apple's default).
    #[default]
    GivenFirst,
    /// "Family Given".
    FamilyFirst,
}

/// Which web map opens when an address is clicked.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MapProvider {
    /// OpenStreetMap (the default).
    #[default]
    Openstreetmap,
    /// Google Maps.
    Google,
}

impl MapProvider {
    /// The web address that searches the map for `address` (one line of text).
    ///
    /// ```
    /// use contacts_core::MapProvider;
    /// assert_eq!(
    ///     MapProvider::Google.search_url("Unter den Linden 1, Berlin"),
    ///     "https://www.google.com/maps/search/?api=1&query=Unter%20den%20Linden%201%2C%20Berlin"
    /// );
    /// ```
    pub fn search_url(self, address: &str) -> String {
        let query = percent_encode(address);
        match self {
            MapProvider::Openstreetmap => {
                format!("https://www.openstreetmap.org/search?query={query}")
            }
            MapProvider::Google => {
                format!("https://www.google.com/maps/search/?api=1&query={query}")
            }
        }
    }
}

/// Percent-encodes everything but RFC 3986 unreserved characters.
fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Port of the local birthday calendar when `config.toml` names none.
pub const DEFAULT_BIRTHDAY_PORT: u16 = 52640;

/// The local CalDAV calendar of birthdays and anniversaries (`[birthday_calendar]`).
///
/// `contactsd` serves it on `127.0.0.1` only, so nothing leaves the computer;
/// the password keeps other users of the same computer out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BirthdayCalendar {
    /// Whether `contactsd` serves the calendar.
    pub enabled: bool,
    /// TCP port on `127.0.0.1`.
    pub port: u16,
    /// Password for HTTP Basic authentication; empty means the calendar is off.
    pub password: String,
}

impl Default for BirthdayCalendar {
    fn default() -> Self {
        Self {
            enabled: false,
            port: DEFAULT_BIRTHDAY_PORT,
            password: String::new(),
        }
    }
}

impl BirthdayCalendar {
    /// The user name shown in Preferences (any user name is accepted).
    pub const USER: &'static str = "contacts";

    /// Whether the calendar is switched on and has a password.
    pub fn active(&self) -> bool {
        self.enabled && !self.password.is_empty()
    }

    /// A new random password (32 hex digits).
    pub fn new_password() -> String {
        uuid::Uuid::new_v4().simple().to_string()
    }

    /// The address to enter in the calendar app.
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/", self.port)
    }

    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// The local CardDAV address book for Thunderbird and other mail apps
/// (`[address_book]`).
///
/// It is served by the same server on `127.0.0.1` as the birthday calendar, with
/// the port and password of `[birthday_calendar]`, so one account in a mail app
/// and one in a calendar app share the same three values.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AddressBook {
    /// Whether `contactsd` serves the address book.
    pub enabled: bool,
}

impl AddressBook {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// The settings in `config.toml`; every key is optional.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Country code used for national numbers with a leading `0`, digits only.
    pub default_country_code: String,
    /// List sort order.
    pub sort_order: SortOrder,
    /// Name display order.
    pub display_order: DisplayOrder,
    /// UID of the user's own card ("My Card").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub me_uid: Option<String>,
    /// The web map used for addresses.
    pub map_provider: MapProvider,
    /// The local birthday calendar.
    #[serde(skip_serializing_if = "BirthdayCalendar::is_default")]
    pub birthday_calendar: BirthdayCalendar,
    /// The local address book for mail apps (port and password are the birthday
    /// calendar's).
    #[serde(skip_serializing_if = "AddressBook::is_default")]
    pub address_book: AddressBook,
}

impl Config {
    /// Whether the address book is switched on and has a password.
    pub fn address_book_active(&self) -> bool {
        self.address_book.enabled && !self.birthday_calendar.password.is_empty()
    }

    /// Whether the local server runs: for the calendar, the address book or both.
    pub fn local_server_active(&self) -> bool {
        self.birthday_calendar.active() || self.address_book_active()
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            default_country_code: DEFAULT_COUNTRY_CODE.to_owned(),
            sort_order: SortOrder::default(),
            display_order: DisplayOrder::default(),
            me_uid: None,
            map_provider: MapProvider::default(),
            birthday_calendar: BirthdayCalendar::default(),
            address_book: AddressBook::default(),
        }
    }
}

/// Errors from loading or saving the config.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// The file could not be read or written.
    #[error("{path}: {source}")]
    Io {
        /// The config file.
        path: PathBuf,
        /// The underlying error.
        source: std::io::Error,
    },
    /// The file is not valid TOML or has unknown keys or values.
    #[error("{path}: {message}")]
    Invalid {
        /// The config file.
        path: PathBuf,
        /// What is wrong.
        message: String,
    },
}

impl Config {
    /// Parses config text. A leading `+` on the country code is accepted.
    pub fn from_toml(text: &str) -> Result<Config, String> {
        let mut config: Config = toml::from_str(text).map_err(|e| e.to_string())?;
        let code = config
            .default_country_code
            .trim()
            .trim_start_matches('+')
            .to_owned();
        if code.is_empty()
            || code.len() > 3
            || !code.bytes().all(|b| b.is_ascii_digit())
            || code.starts_with('0')
        {
            return Err(format!(
                "default_country_code must be 1 to 3 digits, got {:?}",
                config.default_country_code
            ));
        }
        config.default_country_code = code;
        config.me_uid = config.me_uid.filter(|uid| !uid.is_empty());
        if config.birthday_calendar.port == 0 {
            return Err("birthday_calendar.port must be 1 to 65535".to_owned());
        }
        Ok(config)
    }

    /// Loads the config; a missing file gives the defaults.
    pub fn load(path: &Path) -> Result<Config, ConfigError> {
        match std::fs::read_to_string(path) {
            Ok(text) => Config::from_toml(&text).map_err(|message| ConfigError::Invalid {
                path: path.to_owned(),
                message,
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(source) => Err(ConfigError::Io {
                path: path.to_owned(),
                source,
            }),
        }
    }

    /// Writes the config atomically with mode 600, creating its folder (mode 700).
    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        let text = toml::to_string(self).map_err(|e| ConfigError::Invalid {
            path: path.to_owned(),
            message: e.to_string(),
        })?;
        let io = |source| ConfigError::Io {
            path: path.to_owned(),
            source,
        };
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            fsutil::create_private_dir(dir).map_err(io)?;
        }
        fsutil::write_atomic(path, text.as_bytes()).map_err(io)
    }
}

/// The environment variable that overrides the store folder.
pub const STORE_ENV: &str = "CONTACTS_STORE";

/// Resolved file locations (A.4 of the implementation plan).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    /// The contacts store folder.
    pub store: PathBuf,
    /// `config.toml`.
    pub config_file: PathBuf,
    /// The daemon's photo cache folder.
    pub photo_cache: PathBuf,
    /// Folder for window state and similar.
    pub state_dir: PathBuf,
}

impl Paths {
    /// Resolves the paths from the process environment. `store_override` is the
    /// `--store` argument; it wins over `CONTACTS_STORE`, which wins over XDG.
    pub fn resolve(store_override: Option<&Path>) -> Paths {
        Paths::from_env(store_override, |name| {
            std::env::var_os(name)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        })
    }

    /// Like [`Paths::resolve`], with the environment given as a function (for tests).
    pub fn from_env(store_override: Option<&Path>, env: impl Fn(&str) -> Option<PathBuf>) -> Paths {
        let home = env("HOME").unwrap_or_else(|| PathBuf::from("."));
        // XDG says relative paths must be ignored.
        let xdg = |name: &str, fallback: &str| {
            env(name)
                .filter(|p| p.is_absolute())
                .unwrap_or_else(|| home.join(fallback))
        };
        let data = xdg("XDG_DATA_HOME", ".local/share");
        let config = xdg("XDG_CONFIG_HOME", ".config");
        let cache = xdg("XDG_CACHE_HOME", ".cache");
        let state = xdg("XDG_STATE_HOME", ".local/state");
        let store = store_override
            .map(Path::to_owned)
            .or_else(|| env(STORE_ENV))
            .unwrap_or_else(|| data.join("contacts"));
        Paths {
            store,
            config_file: config.join("contacts/config.toml"),
            photo_cache: cache.join("contacts/photos"),
            state_dir: state.join("contacts"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_parsing() {
        assert_eq!(Config::from_toml(""), Ok(Config::default()));
        let config = Config::from_toml(
            "default_country_code = \"+43\"\nsort_order = \"given\"\ndisplay_order = \"family_first\"\nme_uid = \"abc\"\nmap_provider = \"google\"\n",
        );
        assert_eq!(
            config,
            Ok(Config {
                default_country_code: "43".into(),
                sort_order: SortOrder::Given,
                display_order: DisplayOrder::FamilyFirst,
                me_uid: Some("abc".into()),
                map_provider: MapProvider::Google,
                birthday_calendar: BirthdayCalendar::default(),
                address_book: AddressBook::default(),
            })
        );
        assert!(Config::from_toml("sort_order = \"random\"").is_err());
        assert!(Config::from_toml("unknown = 1").is_err());
        assert!(Config::from_toml("map_provider = \"bing\"").is_err());
        assert!(Config::from_toml("default_country_code = \"4x\"").is_err());
        assert!(Config::from_toml("default_country_code = \"049\"").is_err());
    }

    #[test]
    fn birthday_calendar() {
        let config = Config::default();
        assert!(!config.birthday_calendar.active());
        assert!(!toml::to_string(&config).expect("toml").contains("birthday"));
        let config =
            Config::from_toml("[birthday_calendar]\nenabled = true\npassword = \"secret\"\n")
                .expect("parse");
        assert!(config.birthday_calendar.active());
        assert_eq!(config.birthday_calendar.port, DEFAULT_BIRTHDAY_PORT);
        assert_eq!(config.birthday_calendar.url(), "http://127.0.0.1:52640/");
        let text = toml::to_string(&config).expect("toml");
        assert_eq!(Config::from_toml(&text).expect("again"), config);
        assert!(Config::from_toml("[birthday_calendar]\nport = 0\n").is_err());
        assert!(Config::from_toml("[birthday_calendar]\nhost = \"0.0.0.0\"\n").is_err());
    }

    #[test]
    fn address_book() {
        let config = Config::default();
        assert!(!config.address_book_active());
        assert!(!config.local_server_active());
        assert!(!toml::to_string(&config)
            .expect("toml")
            .contains("address_book"));
        // On, but without the calendar's password: nothing runs yet.
        let config = Config::from_toml("[address_book]\nenabled = true\n").expect("parse");
        assert!(!config.address_book_active());
        // The address book alone, calendar off: the server runs for it.
        let config = Config::from_toml(
            "[address_book]\nenabled = true\n[birthday_calendar]\nenabled = false\npassword = \"pw\"\n",
        )
        .expect("parse");
        assert!(config.address_book_active());
        assert!(!config.birthday_calendar.active());
        assert!(config.local_server_active());
        let text = toml::to_string(&config).expect("toml");
        assert_eq!(Config::from_toml(&text).expect("again"), config);
        assert!(Config::from_toml("[address_book]\nwritable = true\n").is_err());
    }

    #[test]
    fn map_urls() {
        assert_eq!(
            MapProvider::default().search_url("Straße 1, 10115 Berlin"),
            "https://www.openstreetmap.org/search?query=Stra%C3%9Fe%201%2C%2010115%20Berlin"
        );
        assert_eq!(
            MapProvider::Google.search_url("A&B"),
            "https://www.google.com/maps/search/?api=1&query=A%26B"
        );
    }

    #[test]
    fn load_and_save() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("sub/config.toml");
        assert_eq!(
            Config::load(&path).expect("missing is fine"),
            Config::default()
        );
        let config = Config {
            me_uid: Some("me".into()),
            sort_order: SortOrder::Given,
            ..Config::default()
        };
        config.save(&path).expect("save");
        assert_eq!(Config::load(&path).expect("load"), config);
        let mode = std::fs::metadata(&path).expect("meta").permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        std::fs::write(&path, "sort_order = 3").expect("write");
        assert!(matches!(
            Config::load(&path),
            Err(ConfigError::Invalid { .. })
        ));
    }

    #[test]
    fn paths() {
        let env = |vars: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                vars.iter()
                    .find(|(k, _)| *k == name)
                    .map(|(_, v)| PathBuf::from(v))
            }
        };
        let p = Paths::from_env(None, env(&[("HOME", "/home/j")]));
        assert_eq!(p.store, PathBuf::from("/home/j/.local/share/contacts"));
        assert_eq!(
            p.config_file,
            PathBuf::from("/home/j/.config/contacts/config.toml")
        );
        assert_eq!(
            p.photo_cache,
            PathBuf::from("/home/j/.cache/contacts/photos")
        );
        assert_eq!(p.state_dir, PathBuf::from("/home/j/.local/state/contacts"));

        let vars = &[
            ("HOME", "/home/j"),
            ("XDG_DATA_HOME", "/d"),
            ("XDG_CONFIG_HOME", "relative/ignored"),
            ("CONTACTS_STORE", "/env/store"),
        ];
        let p = Paths::from_env(None, env(vars));
        assert_eq!(p.store, PathBuf::from("/env/store"));
        assert_eq!(
            p.config_file,
            PathBuf::from("/home/j/.config/contacts/config.toml")
        );
        let p = Paths::from_env(Some(Path::new("/arg")), env(vars));
        assert_eq!(p.store, PathBuf::from("/arg"));
        let p = Paths::from_env(None, env(&[("HOME", "/h"), ("XDG_DATA_HOME", "/d")]));
        assert_eq!(p.store, PathBuf::from("/d/contacts"));
    }
}
