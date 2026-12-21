//! The contacts store: a folder of `.vcf` files, one contact or list per file.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use vcard_lite::{parse, write_all, write_v4, Version};

use crate::fsutil::{create_private_dir, sync_dir, write_atomic};
use crate::group::{is_group_card, Group};
use crate::model::Contact;

/// Errors of store operations.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// A file or folder could not be read or written.
    #[error("{path}: {source}")]
    Io {
        /// The file or folder.
        path: PathBuf,
        /// The underlying error.
        source: io::Error,
    },
    /// The store folder is not safe to use.
    #[error("refusing to use {path} as contacts store: {reason}")]
    Unsafe {
        /// The store folder.
        path: PathBuf,
        /// Why.
        reason: String,
    },
    /// No contact has this UID.
    #[error("no contact with UID {0:?}")]
    NotFound(String),
    /// No list has this UID.
    #[error("no list with UID {0:?}")]
    ListNotFound(String),
    /// A list needs a name.
    #[error("a list needs a name")]
    EmptyListName,
    /// A contact without UID cannot be saved.
    #[error("contact has no UID")]
    MissingUid,
}

fn io_error(path: &Path) -> impl FnOnce(io::Error) -> StoreError + '_ {
    move |source| StoreError::Io {
        path: path.to_owned(),
        source,
    }
}

/// A file that could not be loaded; the other files load normally.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadError {
    /// The file.
    pub path: PathBuf,
    /// What went wrong.
    pub message: String,
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.path.display(), self.message)
    }
}

/// What [`Store::import`] does with a card whose UID is already in the store.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum OnConflict {
    /// Overwrite the stored contact (the default: a new export from the Mac wins).
    #[default]
    Replace,
    /// Keep the stored contact, ignore the imported one.
    Skip,
    /// Keep both: the imported card gets a new UID.
    KeepBoth,
}

/// The outcome of an import.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportReport {
    /// UIDs of new contacts.
    pub added: Vec<String>,
    /// UIDs of contacts that were overwritten.
    pub replaced: Vec<String>,
    /// UIDs of imported cards that were ignored ([`OnConflict::Skip`]).
    pub skipped: Vec<String>,
    /// One message per card (or file) that failed.
    pub failed: Vec<String>,
    /// UIDs of the lists (group cards) that were imported, new or replaced. They
    /// are not counted in `added`, `replaced` or `skipped`.
    pub lists: Vec<String>,
}

/// Everything in the store folder, from [`Store::load`].
#[derive(Debug, Clone, Default)]
pub struct Loaded {
    /// The contacts, in store order.
    pub contacts: Vec<Contact>,
    /// The lists, in store order. Members that are not in `contacts` are left out
    /// (they are dropped from the file at the list's next save).
    pub groups: Vec<Group>,
    /// Files and cards that could not be loaded.
    pub errors: Vec<LoadError>,
}

impl Loaded {
    /// The list with this UID.
    pub fn group(&self, uid: &str) -> Option<&Group> {
        self.groups.iter().find(|g| g.uid == uid)
    }

    /// The lists a contact is in, in store order.
    pub fn groups_of<'a>(&'a self, contact_uid: &'a str) -> impl Iterator<Item = &'a Group> + 'a {
        self.groups.iter().filter(move |g| g.contains(contact_uid))
    }

    /// The contacts of a list, in store order.
    pub fn members<'a>(&'a self, group: &'a Group) -> impl Iterator<Item = &'a Contact> + 'a {
        self.contacts.iter().filter(move |c| group.contains(&c.uid))
    }
}

/// One card of a store file: a contact or a list.
#[derive(Debug, Clone)]
enum Card {
    Contact(Box<Contact>),
    Group(Group),
}

impl Card {
    fn from_vcard(card: &vcard_lite::VCard) -> Card {
        if is_group_card(card) {
            Card::Group(Group::from_vcard(card))
        } else {
            Card::Contact(Box::new(Contact::from_vcard(card)))
        }
    }

    fn uid(&self) -> &str {
        match self {
            Card::Contact(c) => &c.uid,
            Card::Group(g) => &g.uid,
        }
    }

    fn set_uid(&mut self, uid: String) {
        match self {
            Card::Contact(c) => c.uid = uid,
            Card::Group(g) => g.uid = uid,
        }
    }

    fn to_vcard(&self) -> vcard_lite::VCard {
        match self {
            Card::Contact(c) => c.to_vcard(),
            Card::Group(g) => g.to_vcard(),
        }
    }
}

#[derive(Debug, Clone)]
struct Entry {
    path: PathBuf,
    /// The file holds more than one card (only files put there by hand).
    shared: bool,
    /// The card is a list, not a contact.
    group: bool,
}

/// The store folder. Use one `Store` per process; it remembers which file holds
/// which UID (the UID inside the file is authoritative, file names are only a hint).
#[derive(Debug)]
pub struct Store {
    dir: PathBuf,
    entries: HashMap<String, Entry>,
    indexed: bool,
}

/// A new UID: an upper-case UUID v7, so contacts imported later sort after earlier
/// ones by file name (which keeps lookups in import order).
pub fn new_uid() -> String {
    uuid::Uuid::now_v7()
        .hyphenated()
        .to_string()
        .to_ascii_uppercase()
}

/// The file name stem for a UID: the UID itself if it only uses `A-Za-z0-9._-` and
/// is at most 200 bytes, otherwise every other byte replaced by `_` (and cut to 200
/// bytes). A leading `.` becomes `_`, so the file is never hidden.
pub fn file_stem_for(uid: &str) -> String {
    let mut stem: String = uid
        .bytes()
        .take(200)
        .map(|b| {
            if b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-') {
                b as char
            } else {
                '_'
            }
        })
        .collect();
    if stem.is_empty() {
        stem.push('_');
    }
    if stem.starts_with('.') {
        stem.replace_range(..1, "_");
    }
    stem
}

/// Whether a folder entry is a contact file the store reads.
fn is_contact_file(name: &str) -> bool {
    !name.starts_with('.') && name.len() > 4 && name[name.len() - 4..].eq_ignore_ascii_case(".vcf")
}

/// UID for a card without one, derived from its file so it stays stable.
fn derived_uid(path: &Path, index: usize, count: usize) -> String {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    if count == 1 {
        stem
    } else {
        format!("{stem}-{}", index + 1)
    }
}

/// Reads one file into contacts and lists (UIDs filled in).
fn read_file(path: &Path) -> Result<Vec<Card>, String> {
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    let cards = parse(&bytes).map_err(|e| e.to_string())?;
    let count = cards.len();
    Ok(cards
        .iter()
        .enumerate()
        .map(|(i, vcard)| {
            let mut card = Card::from_vcard(vcard);
            if card.uid().is_empty() {
                card.set_uid(derived_uid(path, i, count));
            }
            card
        })
        .collect())
}

impl Store {
    /// Opens the store folder, creating it with mode 700 if missing. Refuses a
    /// folder that is a symlink to a world-writable place, or not a folder.
    pub fn open(dir: impl Into<PathBuf>) -> Result<Store, StoreError> {
        let dir = dir.into();
        if let Ok(meta) = fs::symlink_metadata(&dir) {
            if meta.file_type().is_symlink() {
                let target = fs::canonicalize(&dir).map_err(io_error(&dir))?;
                let target_meta = fs::metadata(&target).map_err(io_error(&target))?;
                if target_meta.permissions().mode() & 0o002 != 0 {
                    return Err(StoreError::Unsafe {
                        path: dir,
                        reason: format!(
                            "it links to {}, which everyone can write",
                            target.display()
                        ),
                    });
                }
            }
        }
        create_private_dir(&dir).map_err(io_error(&dir))?;
        if !fs::metadata(&dir).map_err(io_error(&dir))?.is_dir() {
            return Err(StoreError::Unsafe {
                path: dir,
                reason: "it is not a folder".into(),
            });
        }
        Ok(Store {
            dir,
            entries: HashMap::new(),
            indexed: false,
        })
    }

    /// The store folder.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The file holding a contact, as of the last load or save.
    pub fn path_of(&self, uid: &str) -> Option<&Path> {
        self.entries.get(uid).map(|e| e.path.as_path())
    }

    /// Whether a contact shares its file with other cards (a hand-made multi-card
    /// file), so deleting the file would delete them too.
    pub fn shares_file(&self, uid: &str) -> bool {
        self.entries.get(uid).is_some_and(|e| e.shared)
    }

    /// Loads every contact (not the lists): see [`Store::load`].
    pub fn load_all(&mut self) -> (Vec<Contact>, Vec<LoadError>) {
        let loaded = self.load();
        (loaded.contacts, loaded.errors)
    }

    /// Loads every contact and list: all `*.vcf` files in the folder (not hidden
    /// files, not subfolders), sorted by file name, cards in file order. Group cards
    /// (`KIND:group`, `X-ADDRESSBOOKSERVER-KIND:group`) are lists, every other card
    /// is a contact. A file that cannot be read is reported and skipped; so is a
    /// card whose UID an earlier file already has.
    pub fn load(&mut self) -> Loaded {
        let mut contacts = Vec::new();
        let mut groups: Vec<Group> = Vec::new();
        let mut errors = Vec::new();
        self.entries.clear();
        self.indexed = true;

        let mut files: Vec<PathBuf> = match fs::read_dir(&self.dir) {
            Ok(read) => read
                .filter_map(Result::ok)
                .filter(|e| is_contact_file(&e.file_name().to_string_lossy()))
                .map(|e| e.path())
                .filter(|p| p.is_file())
                .collect(),
            Err(e) => {
                errors.push(LoadError {
                    path: self.dir.clone(),
                    message: e.to_string(),
                });
                return Loaded {
                    contacts,
                    groups,
                    errors,
                };
            }
        };
        files.sort();

        for path in files {
            match read_file(&path) {
                Ok(cards) => {
                    let shared = cards.len() > 1;
                    for card in cards {
                        if let Some(first) = self.entries.get(card.uid()) {
                            errors.push(LoadError {
                                path: path.clone(),
                                message: format!(
                                    "UID {:?} is already used by {}; card skipped",
                                    card.uid(),
                                    first.path.display()
                                ),
                            });
                            continue;
                        }
                        self.entries.insert(
                            card.uid().to_owned(),
                            Entry {
                                path: path.clone(),
                                shared,
                                group: matches!(card, Card::Group(_)),
                            },
                        );
                        match card {
                            Card::Contact(contact) => contacts.push(*contact),
                            Card::Group(group) => groups.push(group),
                        }
                    }
                }
                Err(message) => errors.push(LoadError { path, message }),
            }
        }
        let known: std::collections::HashSet<&str> =
            contacts.iter().map(|c| c.uid.as_str()).collect();
        for group in &mut groups {
            group.members.retain(|m| known.contains(m.as_str()));
        }
        Loaded {
            contacts,
            groups,
            errors,
        }
    }

    fn ensure_indexed(&mut self) {
        if !self.indexed {
            let _ = self.load_all();
        }
    }

    /// A free file path for a new contact.
    fn allocate_path(&self, uid: &str) -> PathBuf {
        let stem = file_stem_for(uid);
        (1..)
            .map(|n| {
                let name = if n == 1 {
                    format!("{stem}.vcf")
                } else {
                    format!("{stem}-{n}.vcf")
                };
                self.dir.join(name)
            })
            .find(|path| {
                fs::symlink_metadata(path).is_err()
                    && !self.entries.values().any(|e| &e.path == path)
            })
            .unwrap_or_else(|| self.dir.join(format!("{stem}.vcf")))
    }

    /// Saves a contact as vCard 4.0 in its own file, atomically (temporary file,
    /// fsync, rename, fsync of the folder). A contact that was in a hand-made file
    /// with several cards moves to its own file.
    pub fn save(&mut self, contact: &Contact) -> Result<PathBuf, StoreError> {
        self.save_card(&contact.uid, &contact.to_vcard(), false)
    }

    /// Saves a list (group card) in its own file, like [`Store::save`].
    pub fn save_group(&mut self, group: &Group) -> Result<PathBuf, StoreError> {
        self.save_card(&group.uid, &group.to_vcard(), true)
    }

    fn save_card(
        &mut self,
        uid: &str,
        card: &vcard_lite::VCard,
        group: bool,
    ) -> Result<PathBuf, StoreError> {
        if uid.trim().is_empty() {
            return Err(StoreError::MissingUid);
        }
        self.ensure_indexed();
        let old = self.entries.get(uid).cloned();
        let path = match &old {
            Some(entry) if !entry.shared => entry.path.clone(),
            _ => self.allocate_path(uid),
        };
        let text = write_v4(card);
        write_atomic(&path, text.as_bytes()).map_err(io_error(&path))?;
        if let Some(entry) = old.filter(|e| e.shared) {
            self.remove_from_shared(&entry.path, uid)?;
        }
        self.entries.insert(
            uid.to_owned(),
            Entry {
                path: path.clone(),
                shared: false,
                group,
            },
        );
        Ok(path)
    }

    /// Whether this UID is a list (as of the last load or save).
    pub fn is_group(&self, uid: &str) -> bool {
        self.entries.get(uid).is_some_and(|e| e.group)
    }

    /// Deletes a contact's (or list's) file.
    pub fn delete(&mut self, uid: &str) -> Result<(), StoreError> {
        self.ensure_indexed();
        let entry = self
            .entries
            .get(uid)
            .cloned()
            .ok_or_else(|| StoreError::NotFound(uid.to_owned()))?;
        if entry.shared {
            self.remove_from_shared(&entry.path, uid)?;
        } else {
            fs::remove_file(&entry.path).map_err(io_error(&entry.path))?;
            sync_dir(&self.dir).map_err(io_error(&self.dir))?;
        }
        self.entries.remove(uid);
        Ok(())
    }

    /// Rewrites a multi-card file without the card `uid`. The remaining cards get
    /// their (possibly derived) UIDs written into the file so they stay stable.
    fn remove_from_shared(&mut self, path: &Path, uid: &str) -> Result<(), StoreError> {
        let rest: Vec<Card> = read_file(path)
            .map_err(|message| StoreError::Io {
                path: path.to_owned(),
                source: io::Error::other(message),
            })?
            .into_iter()
            .filter(|c| c.uid() != uid)
            .collect();
        if rest.is_empty() {
            fs::remove_file(path).map_err(io_error(path))?;
            return sync_dir(&self.dir).map_err(io_error(&self.dir));
        }
        let cards: Vec<_> = rest.iter().map(Card::to_vcard).collect();
        write_atomic(path, write_all(&cards, Version::V4).as_bytes()).map_err(io_error(path))?;
        if rest.len() == 1 {
            if let Some(entry) = self.entries.get_mut(rest[0].uid()) {
                entry.shared = false;
            }
        }
        Ok(())
    }

    /// Imports a `.vcf` file (one or more cards). Cards without UID get a new one;
    /// cards whose UID exists are handled by `on_conflict`. Group cards in the file
    /// become lists ([`ImportReport::lists`]); they are imported after the contacts,
    /// so with [`OnConflict::KeepBoth`] they point to the contacts' new UIDs. A list
    /// whose UID exists is replaced, except with [`OnConflict::Skip`].
    /// `CATEGORIES` stay on the contacts and don't make lists.
    pub fn import(&mut self, bytes: &[u8], on_conflict: OnConflict) -> ImportReport {
        let mut report = ImportReport::default();
        let cards = match parse(bytes) {
            Ok(cards) => cards,
            Err(e) => {
                report.failed.push(e.to_string());
                return report;
            }
        };
        self.ensure_indexed();
        let mut renamed: HashMap<String, String> = HashMap::new();
        let mut groups = Vec::new();
        for card in &cards {
            if is_group_card(card) {
                groups.push(Group::from_vcard(card));
                continue;
            }
            let mut contact = Contact::from_vcard(card);
            if contact.uid.trim().is_empty() {
                contact.uid = new_uid();
            }
            let exists = self.entries.contains_key(&contact.uid);
            let target = match (exists, on_conflict) {
                (true, OnConflict::Skip) => {
                    report.skipped.push(contact.uid);
                    continue;
                }
                (true, OnConflict::KeepBoth) => {
                    let old = std::mem::replace(&mut contact.uid, new_uid());
                    renamed.insert(old, contact.uid.clone());
                    &mut report.added
                }
                (true, OnConflict::Replace) => &mut report.replaced,
                (false, _) => &mut report.added,
            };
            match self.save(&contact) {
                Ok(_) => target.push(contact.uid),
                Err(e) => report.failed.push(format!("{}: {e}", contact.uid)),
            }
        }
        for mut group in groups {
            if group.uid.trim().is_empty() {
                group.uid = new_uid();
            }
            for member in &mut group.members {
                if let Some(new) = renamed.get(member) {
                    member.clone_from(new);
                }
            }
            match self.entries.get(&group.uid).map(|e| e.group) {
                Some(_) if on_conflict == OnConflict::Skip => continue,
                // A contact has this UID: keep both.
                Some(false) => group.uid = new_uid(),
                _ => {}
            }
            match self.save_group(&group) {
                Ok(_) => report.lists.push(group.uid),
                Err(e) => report.failed.push(format!("{}: {e}", group.uid)),
            }
        }
        report
    }

    /// Exports contacts as one multi-card `.vcf` text: the given UIDs in that
    /// order, or every contact in store order when `uids` is empty. Lists are not
    /// part of it (see [`crate::export_groups`]).
    pub fn export(&mut self, uids: &[String], version: Version) -> Result<String, StoreError> {
        let (contacts, _) = self.load_all();
        let selected: Vec<&Contact> = if uids.is_empty() {
            contacts.iter().collect()
        } else {
            uids.iter()
                .map(|uid| {
                    contacts
                        .iter()
                        .find(|c| &c.uid == uid)
                        .ok_or_else(|| StoreError::NotFound(uid.clone()))
                })
                .collect::<Result<_, _>>()?
        };
        Ok(export_contacts(selected, version))
    }

    /// The UIDs of the cards in `bytes` (a `.vcf` file) that are already in the
    /// store, i.e. what [`Store::import`] would replace, skip or duplicate.
    /// Cards without UID never conflict; a file that doesn't parse has none.
    pub fn conflicts(&mut self, bytes: &[u8]) -> Vec<String> {
        let Ok(cards) = parse(bytes) else {
            return Vec::new();
        };
        self.ensure_indexed();
        let mut uids: Vec<String> = cards
            .iter()
            .filter(|card| !is_group_card(card))
            .map(|card| Contact::from_vcard(card).uid)
            .filter(|uid| !uid.trim().is_empty() && self.entries.contains_key(uid))
            .collect();
        uids.dedup();
        uids
    }
}

/// Writes contacts as one multi-card `.vcf` text (what [`Store::export`] returns),
/// for contacts that are already loaded.
pub fn export_contacts<'a>(
    contacts: impl IntoIterator<Item = &'a Contact>,
    version: Version,
) -> String {
    let cards: Vec<_> = contacts
        .into_iter()
        .map(|c| c.to_vcard_for(version))
        .collect();
    write_all(&cards, version)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_stems() {
        assert_eq!(file_stem_for("ABC-1.2_x"), "ABC-1.2_x");
        assert_eq!(file_stem_for("urn:uuid:1/2"), "urn_uuid_1_2");
        assert_eq!(file_stem_for("ü"), "__");
        assert_eq!(file_stem_for(".."), "_.");
        assert_eq!(file_stem_for(""), "_");
        assert_eq!(file_stem_for(&"a".repeat(300)).len(), 200);
    }

    #[test]
    fn new_uids_sort_in_creation_order() {
        let uids: Vec<String> = (0..2000).map(|_| new_uid()).collect();
        let mut sorted = uids.clone();
        sorted.sort();
        assert_eq!(uids, sorted);
        assert_eq!(file_stem_for(&uids[0]), uids[0]);
    }

    #[test]
    fn contact_files() {
        assert!(is_contact_file("a.vcf"));
        assert!(is_contact_file("A.VCF"));
        assert!(!is_contact_file(".a.vcf"));
        assert!(!is_contact_file(".a.vcf.tmp"));
        assert!(!is_contact_file("a.vcf.tmp"));
        assert!(!is_contact_file(".vcf"));
        assert!(!is_contact_file("notes.txt"));
    }

    #[test]
    fn conflicts_and_export() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut store = Store::open(dir.path().join("s")).expect("open");
        let card = |uid: &str, name: &str| {
            format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{uid}\r\nFN:{name}\r\nEND:VCARD\r\n")
        };
        let first = card("a", "Anna") + &card("b", "Bert");
        assert!(store.conflicts(first.as_bytes()).is_empty());
        let report = store.import(first.as_bytes(), OnConflict::Replace);
        assert_eq!(report.added, ["a", "b"]);

        let second =
            card("b", "Bert") + &card("c", "Carl") + "BEGIN:VCARD\r\nFN:No Uid\r\nEND:VCARD\r\n";
        assert_eq!(store.conflicts(second.as_bytes()), ["b"]);
        assert!(store.conflicts(b"garbage").is_empty());

        let (contacts, _) = store.load_all();
        let text = export_contacts(&contacts, Version::V3);
        assert_eq!(text, store.export(&[], Version::V3).expect("export"));
        assert_eq!(text.matches("BEGIN:VCARD").count(), 2);
    }
}
