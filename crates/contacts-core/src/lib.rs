//! `contacts-core`: everything the window, the CLI and the daemon share.
//!
//! - [`Contact`] and its mapping to and from vCards ([`Contact::from_vcard`],
//!   [`Contact::to_vcard`]), lossless thanks to [`Contact::extra`].
//! - Phone match keys ported from FritzMonitor ([`match_key`], [`join_names`]) and
//!   the lookup index ([`PhoneIndex`]).
//! - The folder store ([`Store`]): one `.vcf` file per contact or list, atomic writes.
//! - Lists ([`Group`]): group cards with `MEMBER` lines, like iCloud and Apple.
//! - Search ([`Query`], [`fold`]), sorting ([`sort_key`], [`section_letter`]).
//! - `config.toml` and XDG paths ([`Config`], [`Paths`]), photo normalization
//!   ([`normalize_photo`]).
//! - The edit model ([`ContactDraft`]) used by the window's edit mode.
#![forbid(unsafe_code)]

mod config;
mod draft;
mod fsutil;
mod group;
mod index;
mod model;
mod phone;
mod photo;
mod search;
mod sort;
mod store;

pub use config::{
    AddressBook, BirthdayCalendar, Config, ConfigError, DisplayOrder, MapProvider, Paths,
    SortOrder, DEFAULT_BIRTHDAY_PORT, STORE_ENV,
};
pub use draft::{
    days_in_month, label_choices, next_label, phone_warning, ContactDraft, DraftError, FieldKind,
};
pub use group::{export_groups, is_group_card, Group};
pub use index::{Match, PhoneIndex};
pub use model::{Address, Contact, Kind, Label, Labeled, Name, PartialDate, Photo};
pub use phone::{join_names, match_key, strip_tel_prefix, DEFAULT_COUNTRY_CODE};
pub use photo::{normalize_photo, PhotoError, MAX_PHOTO_SIZE};
pub use search::{fold, matches, Query};
pub use sort::{section_letter, sort_key};
pub use store::{
    count_contact_cards, export_contacts, file_stem_for, new_uid, ImportReport, LoadError, Loaded,
    OnConflict, Store, StoreError, Trashed, TRASH_DIR,
};
pub use vcard_lite::Version;
