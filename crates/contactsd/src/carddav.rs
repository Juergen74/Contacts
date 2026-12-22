//! The read-only CardDAV address books, served by the same server as the
//! birthday calendar (see [`crate::caldav`]).
//!
//! Thunderbird and other mail apps add them as a CardDAV address book (RFC 6352)
//! and suggest e-mail addresses from them:
//!
//! - `/contacts/` holds every contact,
//! - `/list-<id>/` holds the members of one list (Thunderbird can't sync lists
//!   themselves, so each list is offered as an address book of its own),
//! - `<book>/<uid>.vcf` is one contact as a vCard 4.0.
//!
//! Every book answers `sync-collection` (RFC 6578), so a mail app fetches only
//! what changed since its last sync. Sync tokens name the start of the book's
//! history (`epoch`) and a counter. The history is kept on disk ([`save`],
//! [`load`]), so tokens stay good when the daemon or the computer restarts. That
//! matters: Thunderbird 140 can't recover well from a refused token on a
//! read-only book. A token that can't be answered is refused with 400 and
//! `valid-sync-token`, and the app compares the whole book again.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use contacts_core::{export_contacts, Config, Contact, Group, Version};
use serde::{Deserialize, Serialize};

/// Path segment of the book with every contact.
pub const ALL_CONTACTS: &str = "contacts";
/// Prefix of the path segment of a list's book.
const LIST_PREFIX: &str = "list-";
/// Changes remembered per book for `sync-collection`.
const MAX_CHANGES: usize = 10_000;
/// Start of every sync token.
const TOKEN_PREFIX: &str = "http://contacts.invalid/ns/sync/";

/// One contact as served.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Card {
    /// The contact's UID.
    pub uid: String,
    /// The vCard 4.0 text; not part of the saved history.
    #[serde(skip)]
    pub vcard: String,
    /// Its ETag (a hash of `vcard`, quoted).
    pub etag: String,
}

impl Card {
    /// The card of `contact`. A contact without a formatted name (`FN`) gets the
    /// name the Contacts window shows (name parts, company, e-mail, number):
    /// vCard 4.0 requires `FN`, and Thunderbird shows a blank entry without it.
    pub fn of(contact: &Contact, config: &Config) -> Card {
        let vcard = if contact.formatted_name.trim().is_empty() {
            let mut named = contact.clone();
            named.formatted_name = contact.display_name(config);
            export_contacts([&named], Version::V4)
        } else {
            export_contacts([contact], Version::V4)
        };
        let etag = format!("\"{:016x}\"", fnv(vcard.as_bytes(), FNV_START));
        Card {
            uid: contact.uid.clone(),
            vcard,
            etag,
        }
    }
}

/// What one book should hold, before its change history is attached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookContent {
    /// The path segment (`contacts`, `list-…`).
    pub id: String,
    /// The name shown in the mail app.
    pub name: String,
    /// The cards, sorted by UID.
    pub cards: Vec<Card>,
}

/// One address book with its change history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Book {
    /// The path segment (`contacts`, `list-…`).
    pub id: String,
    /// The name shown in the mail app.
    pub name: String,
    /// The cards, sorted by UID.
    pub cards: Vec<Card>,
    /// When the history started; never reused, so old tokens can't match.
    epoch: u64,
    /// The current revision: bumped by every change.
    revision: u64,
    /// The oldest revision a token may name and still be answered.
    floor: u64,
    /// `(revision, uid)`: the card `uid` was added, changed or removed then.
    changes: Vec<(u64, String)>,
}

impl Book {
    /// `content` as a book, continuing the history of `old` (the same book as
    /// served until now) or starting a new one at `epoch`.
    pub fn new(content: BookContent, old: Option<&Book>, epoch: u64) -> Book {
        let Some(old) = old else {
            return Book {
                id: content.id,
                name: content.name,
                cards: content.cards,
                epoch,
                revision: 0,
                floor: 0,
                changes: Vec::new(),
            };
        };
        let before: HashMap<&str, &str> = old
            .cards
            .iter()
            .map(|c| (c.uid.as_str(), c.etag.as_str()))
            .collect();
        let after: HashMap<&str, &str> = content
            .cards
            .iter()
            .map(|c| (c.uid.as_str(), c.etag.as_str()))
            .collect();
        let mut changed: BTreeSet<String> = BTreeSet::new();
        for (uid, etag) in &after {
            if before.get(uid) != Some(etag) {
                changed.insert((*uid).to_owned());
            }
        }
        for uid in before.keys() {
            if !after.contains_key(uid) {
                changed.insert((*uid).to_owned());
            }
        }
        let mut book = Book {
            id: content.id,
            name: content.name.clone(),
            cards: content.cards,
            epoch: old.epoch,
            revision: old.revision,
            floor: old.floor,
            changes: old.changes.clone(),
        };
        if changed.is_empty() && content.name == old.name {
            return book;
        }
        book.revision += 1;
        let revision = book.revision;
        book.changes
            .extend(changed.into_iter().map(|uid| (revision, uid)));
        if book.changes.len() > MAX_CHANGES {
            let cut = book.changes.len() - MAX_CHANGES;
            // Drop whole revisions only, so a kept token sees all of its changes.
            let last_dropped = book.changes[cut - 1].0;
            book.changes.retain(|(r, _)| *r > last_dropped);
            book.floor = last_dropped;
        }
        book
    }

    /// The current sync token.
    pub fn sync_token(&self) -> String {
        format!("{TOKEN_PREFIX}{}-{}", self.epoch, self.revision)
    }

    /// The UIDs changed since `token`, or `None` if the token can't be
    /// answered (another epoch, too old, not ours): the app must start over.
    /// An empty token means "everything", as for an initial sync.
    pub fn changes_since(&self, token: &str) -> Option<Vec<String>> {
        let token = token.trim();
        if token.is_empty() {
            return Some(self.cards.iter().map(|c| c.uid.clone()).collect());
        }
        let (epoch, revision) = token.strip_prefix(TOKEN_PREFIX)?.split_once('-')?;
        let (epoch, revision): (u64, u64) = (epoch.parse().ok()?, revision.parse().ok()?);
        if epoch != self.epoch || revision < self.floor || revision > self.revision {
            return None;
        }
        let uids: BTreeSet<&str> = self
            .changes
            .iter()
            .filter(|(r, _)| *r > revision)
            .map(|(_, uid)| uid.as_str())
            .collect();
        Some(uids.into_iter().map(str::to_owned).collect())
    }

    /// The index of the card `uid`.
    pub fn card(&self, uid: &str) -> Option<usize> {
        self.cards
            .binary_search_by(|c| c.uid.as_str().cmp(uid))
            .ok()
    }

    /// The book's ctag: changes whenever a card or the name does.
    pub fn ctag(&self) -> String {
        let hash = self
            .cards
            .iter()
            .fold(fnv(self.name.as_bytes(), FNV_START), |h, c| {
                fnv(c.etag.as_bytes(), h)
            });
        format!("\"{hash:016x}\"")
    }
}

/// The books for `contacts` and `groups`: every contact first, then one book
/// per list, sorted by name. `all_name` names the first; `list_name` turns a
/// list's name into its book's name.
pub fn contents(
    contacts: &[Contact],
    groups: &[Group],
    config: &Config,
    all_name: &str,
    list_name: impl Fn(&str) -> String,
) -> Vec<BookContent> {
    let mut cards: Vec<Card> = contacts.iter().map(|c| Card::of(c, config)).collect();
    cards.sort_by(|a, b| a.uid.cmp(&b.uid));
    cards.dedup_by(|a, b| a.uid == b.uid);
    let by_uid: HashMap<&str, &Card> = cards.iter().map(|c| (c.uid.as_str(), c)).collect();
    let mut lists: Vec<&Group> = groups.iter().collect();
    lists.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.uid.cmp(&b.uid))
    });
    let mut books = Vec::with_capacity(lists.len() + 1);
    let mut list_books = Vec::with_capacity(lists.len());
    for group in lists {
        let mut members: Vec<Card> = group
            .members
            .iter()
            .filter_map(|uid| by_uid.get(uid.as_str()).map(|c| (*c).clone()))
            .collect();
        members.sort_by(|a, b| a.uid.cmp(&b.uid));
        members.dedup_by(|a, b| a.uid == b.uid);
        list_books.push(BookContent {
            id: list_id(&group.uid),
            name: list_name(&group.name),
            cards: members,
        });
    }
    books.push(BookContent {
        id: ALL_CONTACTS.to_owned(),
        name: all_name.to_owned(),
        cards,
    });
    books.extend(list_books);
    books
}

/// The books for `contents`, continuing the histories of `old` by book id.
pub fn books(contents: Vec<BookContent>, old: &[Book], epoch: u64) -> Vec<Book> {
    contents
        .into_iter()
        .map(|content| {
            let previous = old.iter().find(|b| b.id == content.id);
            Book::new(content, previous, epoch)
        })
        .collect()
}

/// Reads the books' histories saved by [`save`]. `None` if there are none or
/// they can't be read; new histories start then.
pub fn load(file: &Path) -> Option<Vec<Book>> {
    serde_json::from_slice(&std::fs::read(file).ok()?).ok()
}

/// The histories of `books` for [`load`]: UIDs and ETags, no contact data but
/// the names of the lists.
pub fn save(books: &[Book]) -> serde_json::Result<Vec<u8>> {
    serde_json::to_vec(books)
}

/// The path segment of a list's book: the list's UID, with every character but
/// ASCII letters, digits, `-` and `_` as `_`.
fn list_id(uid: &str) -> String {
    let clean: String = uid
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("{LIST_PREFIX}{clean}")
}

/// A stable hash (FNV-1a), so ETags survive a restart of the daemon.
fn fnv(bytes: &[u8], mut hash: u64) -> u64 {
    for b in bytes {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

const FNV_START: u64 = 0xcbf2_9ce4_8422_2325;

#[cfg(test)]
mod tests {
    use super::*;

    fn contact(uid: &str, name: &str, email: &str) -> Contact {
        let mut c = Contact {
            uid: uid.into(),
            formatted_name: name.into(),
            ..Contact::default()
        };
        c.emails.push(contacts_core::Labeled {
            value: email.into(),
            ..Default::default()
        });
        c
    }

    fn group(uid: &str, name: &str, members: &[&str]) -> Group {
        Group {
            uid: uid.into(),
            name: name.into(),
            members: members.iter().map(|m| (*m).to_owned()).collect(),
            extra: Vec::new(),
        }
    }

    #[test]
    fn one_book_per_list() {
        let contacts = [
            contact("b", "Bob", "bob@example.org"),
            contact("a", "Anna", "anna@example.org"),
        ];
        let groups = [
            group("urn:uuid:2", "work", &["a"]),
            group("g1", "Family", &["b", "a", "gone"]),
        ];
        let books = contents(&contacts, &groups, &Config::default(), "Contacts", |n| {
            format!("Contacts: {n}")
        });
        let ids: Vec<&str> = books.iter().map(|b| b.id.as_str()).collect();
        assert_eq!(ids, ["contacts", "list-g1", "list-urn_uuid_2"]);
        assert_eq!(books[1].name, "Contacts: Family");
        let uids: Vec<&str> = books[1].cards.iter().map(|c| c.uid.as_str()).collect();
        assert_eq!(uids, ["a", "b"], "sorted, missing members left out");
        assert!(books[0].cards[0].vcard.contains("VERSION:4.0"));
        assert!(books[0].cards[0].vcard.contains("EMAIL"));
        assert!(books[0].cards[0].etag.starts_with('"'));
    }

    #[test]
    fn sync_tokens_follow_changes() {
        let mut contacts = vec![
            contact("a", "Anna", "anna@example.org"),
            contact("b", "Bob", "bob@example.org"),
        ];
        let make = |contacts: &[Contact], old: &[Book]| {
            books(
                contents(contacts, &[], &Config::default(), "Contacts", |n| {
                    n.to_owned()
                }),
                old,
                7,
            )
        };
        let first = make(&contacts, &[]);
        let book = &first[0];
        let token0 = book.sync_token();
        assert_eq!(token0, "http://contacts.invalid/ns/sync/7-0");
        assert_eq!(book.changes_since(&token0), Some(vec![]));
        assert_eq!(
            book.changes_since(""),
            Some(vec!["a".to_owned(), "b".to_owned()])
        );

        // Nothing changed: same token.
        let same = make(&contacts, &first);
        assert_eq!(same[0].sync_token(), token0);

        // Bob changes, Anna goes, Cleo comes.
        contacts[1].emails[0].value = "bob@example.com".into();
        contacts.remove(0);
        contacts.push(contact("c", "Cleo", "cleo@example.org"));
        let second = make(&contacts, &same);
        let book = &second[0];
        let token1 = book.sync_token();
        assert_ne!(token1, token0);
        assert_eq!(
            book.changes_since(&token0),
            Some(vec!["a".to_owned(), "b".to_owned(), "c".to_owned()])
        );
        assert_eq!(book.changes_since(&token1), Some(vec![]));
        assert!(book.card("a").is_none());
        assert!(book.card("c").is_some());

        // Tokens of another start, from the future or not ours are refused.
        assert_eq!(
            book.changes_since("http://contacts.invalid/ns/sync/8-0"),
            None
        );
        assert_eq!(
            book.changes_since("http://contacts.invalid/ns/sync/7-9"),
            None
        );
        assert_eq!(book.changes_since("data:,x"), None);
    }

    #[test]
    fn history_survives_a_restart() {
        let make = |contacts: &[Contact], old: &[Book], epoch| {
            let c = contents(contacts, &[], &Config::default(), "Contacts", |n| {
                n.to_owned()
            });
            books(c, old, epoch)
        };
        let anna = contact("a", "Anna", "anna@example.org");
        let bob = contact("b", "Bob", "bob@example.org");
        let before = make(&[anna.clone(), bob], &[], 7);
        let token = before[0].sync_token();
        let dir = tempfile::tempdir().expect("dir");
        let file = dir.path().join("books.json");
        assert!(load(&file).is_none());
        let json = save(&before).expect("json");
        assert!(!String::from_utf8_lossy(&json).contains("example.org"));
        std::fs::write(&file, json).expect("write");

        // Nothing changed while the daemon was off: the token stays the same.
        let saved = load(&file).expect("saved");
        let same = make(&[anna, contact("b", "Bob", "bob@example.org")], &saved, 8);
        assert_eq!(same[0].sync_token(), token);
        // Anna went and Bob changed meanwhile.
        let after = make(&[contact("b", "Bob", "new@example.org")], &saved, 8);
        assert_eq!(
            after[0].changes_since(&token),
            Some(vec!["a".to_owned(), "b".to_owned()])
        );
        std::fs::write(&file, "garbage").expect("write");
        assert!(load(&file).is_none());
    }

    #[test]
    fn every_card_has_a_name() {
        let mut c = Contact {
            uid: "x".into(),
            ..Contact::default()
        };
        let vcard = |c: &Contact| Card::of(c, &Config::default()).vcard;
        assert!(vcard(&c).contains("FN:No Name\r\n"));
        c.organization = "Firma GmbH".into();
        assert!(vcard(&c).contains("FN:Firma GmbH\r\n"));
        c.name.given = "Anna".into();
        c.name.family = "Muster".into();
        assert!(vcard(&c).contains("FN:Anna Muster\r\n"));
        c.formatted_name = "Dr. Anna".into();
        assert!(vcard(&c).contains("FN:Dr. Anna\r\n"));
    }

    #[test]
    fn old_history_is_dropped() {
        let mut old: Vec<Book> = Vec::new();
        let mut contacts = vec![contact("a", "Anna", "a0@example.org")];
        let mut first_token = String::new();
        for i in 0..(MAX_CHANGES + 5) {
            contacts[0].emails[0].value = format!("a{i}@example.org");
            old = books(
                contents(&contacts, &[], &Config::default(), "C", |n| n.to_owned()),
                &old,
                1,
            );
            if i == 0 {
                first_token = old[0].sync_token();
            }
        }
        let book = &old[0];
        assert!(book.changes.len() <= MAX_CHANGES);
        assert_eq!(book.changes_since(&first_token), None);
        assert_eq!(book.changes_since(&book.sync_token()), Some(vec![]));
    }
}
