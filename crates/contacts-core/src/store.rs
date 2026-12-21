//! The contacts store: a folder of `.vcf` files, one contact per file.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use vcard_lite::{parse, write_all, write_v4, Version};

use crate::fsutil::{create_private_dir, sync_dir, write_atomic};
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
}

#[derive(Debug, Clone)]
struct Entry {
    path: PathBuf,
    /// The file holds more than one card (only files put there by hand).
    shared: bool,
}

/// A contact that [`Store::delete_many`] moved into the store's hidden `.trash/`
/// folder; [`Store::restore`] moves it back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trashed {
    /// The contact's UID.
    pub uid: String,
    /// Its file inside `.trash/`.
    pub file: PathBuf,
    /// Where the file was in the store (restored there if that name is still free).
    pub original: PathBuf,
}

/// The name of the hidden folder inside the store that holds deleted contacts until
/// they are restored (Undo) or the trash is emptied.
pub const TRASH_DIR: &str = ".trash";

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

/// Reads one file into contacts (UIDs filled in).
fn read_file(path: &Path) -> Result<Vec<Contact>, String> {
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    let cards = parse(&bytes).map_err(|e| e.to_string())?;
    let count = cards.len();
    Ok(cards
        .iter()
        .enumerate()
        .map(|(i, card)| {
            let mut contact = Contact::from_vcard(card);
            if contact.uid.is_empty() {
                contact.uid = derived_uid(path, i, count);
            }
            contact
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

    /// Loads every contact: all `*.vcf` files in the folder (not hidden files, not
    /// subfolders), sorted by file name, cards in file order. A file that cannot be
    /// read is reported and skipped; so is a card whose UID an earlier file already has.
    pub fn load_all(&mut self) -> (Vec<Contact>, Vec<LoadError>) {
        let mut contacts = Vec::new();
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
                return (contacts, errors);
            }
        };
        files.sort();

        for path in files {
            match read_file(&path) {
                Ok(cards) => {
                    let shared = cards.len() > 1;
                    for contact in cards {
                        if let Some(first) = self.entries.get(&contact.uid) {
                            errors.push(LoadError {
                                path: path.clone(),
                                message: format!(
                                    "UID {:?} is already used by {}; card skipped",
                                    contact.uid,
                                    first.path.display()
                                ),
                            });
                            continue;
                        }
                        self.entries.insert(
                            contact.uid.clone(),
                            Entry {
                                path: path.clone(),
                                shared,
                            },
                        );
                        contacts.push(contact);
                    }
                }
                Err(message) => errors.push(LoadError { path, message }),
            }
        }
        (contacts, errors)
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
        if contact.uid.trim().is_empty() {
            return Err(StoreError::MissingUid);
        }
        self.ensure_indexed();
        let old = self.entries.get(&contact.uid).cloned();
        let path = match &old {
            Some(entry) if !entry.shared => entry.path.clone(),
            _ => self.allocate_path(&contact.uid),
        };
        let text = write_v4(&contact.to_vcard());
        write_atomic(&path, text.as_bytes()).map_err(io_error(&path))?;
        if let Some(entry) = old.filter(|e| e.shared) {
            self.remove_from_shared(&entry.path, &contact.uid)?;
        }
        self.entries.insert(
            contact.uid.clone(),
            Entry {
                path: path.clone(),
                shared: false,
            },
        );
        Ok(path)
    }

    /// Deletes a contact's file.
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

    /// The hidden folder that holds deleted contacts: `.trash/` inside the store.
    /// The store never reads it as contacts.
    pub fn trash_dir(&self) -> PathBuf {
        self.dir.join(TRASH_DIR)
    }

    /// A free name in `.trash/` for a file called `name`.
    fn trash_path(&self, name: &str) -> PathBuf {
        let trash = self.trash_dir();
        let stem = name.strip_suffix(".vcf").unwrap_or(name);
        (1..)
            .map(|n| {
                if n == 1 {
                    trash.join(format!("{stem}.vcf"))
                } else {
                    trash.join(format!("{stem}-{n}.vcf"))
                }
            })
            .find(|path| fs::symlink_metadata(path).is_err())
            .unwrap_or_else(|| trash.join(format!("{stem}.vcf")))
    }

    /// Moves contacts into `.trash/` (mode 700), so they can be restored with
    /// [`Store::restore`]. A contact in its own file is moved as it is (the file
    /// keeps every byte); one in a hand-made file with several cards is written to
    /// its own file in the trash and removed from the shared file. Returns what was
    /// moved, in the order of `uids`, and an error for each UID that failed (the
    /// others are still deleted).
    pub fn delete_many(&mut self, uids: &[String]) -> (Vec<Trashed>, Vec<(String, StoreError)>) {
        self.ensure_indexed();
        let mut trashed = Vec::new();
        let mut failed = Vec::new();
        let trash = self.trash_dir();
        if let Err(source) = create_private_dir(&trash) {
            let err = || StoreError::Io {
                path: trash.clone(),
                source: io::Error::new(source.kind(), source.to_string()),
            };
            return (
                Vec::new(),
                uids.iter().map(|u| (u.clone(), err())).collect(),
            );
        }
        for uid in uids {
            match self.trash_one(uid) {
                Ok(item) => trashed.push(item),
                Err(err) => failed.push((uid.clone(), err)),
            }
        }
        if !trashed.is_empty() {
            let _ = sync_dir(&trash);
            let _ = sync_dir(&self.dir);
        }
        (trashed, failed)
    }

    fn trash_one(&mut self, uid: &str) -> Result<Trashed, StoreError> {
        let entry = self
            .entries
            .get(uid)
            .cloned()
            .ok_or_else(|| StoreError::NotFound(uid.to_owned()))?;
        let name = entry
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| format!("{}.vcf", file_stem_for(uid)));
        let file = if entry.shared {
            let contact = read_file(&entry.path)
                .map_err(|message| StoreError::Io {
                    path: entry.path.clone(),
                    source: io::Error::other(message),
                })?
                .into_iter()
                .find(|c| c.uid == uid)
                .ok_or_else(|| StoreError::NotFound(uid.to_owned()))?;
            let file = self.trash_path(&format!("{}.vcf", file_stem_for(uid)));
            write_atomic(&file, write_v4(&contact.to_vcard()).as_bytes())
                .map_err(io_error(&file))?;
            if let Err(err) = self.remove_from_shared(&entry.path, uid) {
                let _ = fs::remove_file(&file);
                return Err(err);
            }
            file
        } else {
            let file = self.trash_path(&name);
            fs::rename(&entry.path, &file).map_err(io_error(&entry.path))?;
            file
        };
        self.entries.remove(uid);
        Ok(Trashed {
            uid: uid.to_owned(),
            file,
            original: entry.path,
        })
    }

    /// Moves contacts that [`Store::delete_many`] put into `.trash/` back into the
    /// store: to their old file name if it is still free, otherwise to a new one.
    /// A contact whose UID is in the store again (made or imported since) stays in
    /// the trash and is reported as failed. Returns the restored UIDs.
    pub fn restore(&mut self, items: &[Trashed]) -> (Vec<String>, Vec<(String, StoreError)>) {
        self.ensure_indexed();
        let mut restored = Vec::new();
        let mut failed = Vec::new();
        for item in items {
            if self.entries.contains_key(&item.uid) {
                failed.push((
                    item.uid.clone(),
                    StoreError::Io {
                        path: item.file.clone(),
                        source: io::Error::new(
                            io::ErrorKind::AlreadyExists,
                            "the store has a contact with this UID again",
                        ),
                    },
                ));
                continue;
            }
            let original_free = item.original.parent() == Some(self.dir.as_path())
                && fs::symlink_metadata(&item.original).is_err()
                && !self.entries.values().any(|e| e.path == item.original);
            let path = if original_free {
                item.original.clone()
            } else {
                self.allocate_path(&item.uid)
            };
            match fs::rename(&item.file, &path) {
                Ok(()) => {
                    self.entries.insert(
                        item.uid.clone(),
                        Entry {
                            path,
                            shared: false,
                        },
                    );
                    restored.push(item.uid.clone());
                }
                Err(source) => failed.push((
                    item.uid.clone(),
                    StoreError::Io {
                        path: item.file.clone(),
                        source,
                    },
                )),
            }
        }
        if !restored.is_empty() {
            let _ = sync_dir(&self.dir);
        }
        (restored, failed)
    }

    /// The files in `.trash/` (sorted), e.g. to move them to the desktop's trash.
    pub fn trash_files(&self) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = fs::read_dir(self.trash_dir())
            .map(|read| {
                read.filter_map(Result::ok)
                    .map(|e| e.path())
                    .filter(|p| fs::symlink_metadata(p).is_ok_and(|m| m.is_file()))
                    .collect()
            })
            .unwrap_or_default();
        files.sort();
        files
    }

    /// Deletes every file in `.trash/` for good. Returns how many were removed.
    pub fn empty_trash(&self) -> Result<usize, StoreError> {
        let mut removed = 0;
        for file in self.trash_files() {
            fs::remove_file(&file).map_err(io_error(&file))?;
            removed += 1;
        }
        Ok(removed)
    }

    /// Rewrites a multi-card file without the card `uid`. The remaining cards get
    /// their (possibly derived) UIDs written into the file so they stay stable.
    fn remove_from_shared(&mut self, path: &Path, uid: &str) -> Result<(), StoreError> {
        let rest: Vec<Contact> = read_file(path)
            .map_err(|message| StoreError::Io {
                path: path.to_owned(),
                source: io::Error::other(message),
            })?
            .into_iter()
            .filter(|c| c.uid != uid)
            .collect();
        if rest.is_empty() {
            fs::remove_file(path).map_err(io_error(path))?;
            return sync_dir(&self.dir).map_err(io_error(&self.dir));
        }
        let cards: Vec<_> = rest.iter().map(Contact::to_vcard).collect();
        write_atomic(path, write_all(&cards, Version::V4).as_bytes()).map_err(io_error(path))?;
        if rest.len() == 1 {
            if let Some(entry) = self.entries.get_mut(&rest[0].uid) {
                entry.shared = false;
            }
        }
        Ok(())
    }

    /// Imports a `.vcf` file (one or more cards). Cards without UID get a new one;
    /// cards whose UID exists are handled by `on_conflict`.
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
        for card in &cards {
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
                    contact.uid = new_uid();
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
        report
    }

    /// Exports contacts as one multi-card `.vcf` text: the given UIDs in that
    /// order, or every contact in store order when `uids` is empty.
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
