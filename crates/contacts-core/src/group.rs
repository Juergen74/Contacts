//! Lists (groups of contacts) and their mapping to and from group vCards.
//!
//! A list is its own card in the store: vCard 4.0 `KIND:group` with one
//! `MEMBER:urn:uuid:<contact UID>` line per contact, like iCloud and CardDAV servers
//! store them. Apple's 3.0 form (`X-ADDRESSBOOKSERVER-KIND:group`,
//! `X-ADDRESSBOOKSERVER-MEMBER`) is read as well and written in 3.0 exports. The
//! contacts' own files never change when they are added to a list.

use vcard_lite::{escape_text, split_structured, unescape_text, Property, VCard, Version};

use crate::store::{Store, StoreError};

/// The `urn:uuid:` prefix of member references.
const URN_UUID: &str = "urn:uuid:";

/// A list of contacts (a group card).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Group {
    /// The list's own UID; it shares the store with the contacts' UIDs.
    pub uid: String,
    /// The list's name (`FN`).
    pub name: String,
    /// The contacts' UIDs, in file order, without duplicates.
    pub members: Vec<String>,
    /// Every other property of the card, kept for a lossless save.
    pub extra: Vec<Property>,
}

/// Whether a card is a list: `KIND:group` (vCard 4.0) or Apple's
/// `X-ADDRESSBOOKSERVER-KIND:group`.
pub fn is_group_card(card: &VCard) -> bool {
    card.properties.iter().any(|p| {
        (p.name == "KIND" || p.name == "X-ADDRESSBOOKSERVER-KIND")
            && p.value.trim().eq_ignore_ascii_case("group")
    })
}

/// The contact UID a member reference points to: `urn:uuid:` is dropped
/// (case-insensitive), anything else is kept as it is.
fn member_uid(value: &str) -> String {
    let value = unescape_text(value.trim());
    match value.get(..URN_UUID.len()) {
        Some(prefix) if prefix.eq_ignore_ascii_case(URN_UUID) => value[URN_UUID.len()..].to_owned(),
        _ => value,
    }
}

impl Group {
    /// A new, empty list with a fresh UID.
    pub fn new(name: &str) -> Group {
        Group {
            uid: crate::store::new_uid(),
            name: name.trim().to_owned(),
            members: Vec::new(),
            extra: Vec::new(),
        }
    }

    /// Reads a list from a group card (see [`is_group_card`]). A card without `FN`
    /// takes its name from the first part of `N`. A card without `UID` gets an
    /// empty `uid`; the store assigns one.
    pub fn from_vcard(card: &VCard) -> Group {
        let mut group = Group::default();
        let mut n_name = None;
        let mut seen_fn = false;
        let mut seen_uid = false;
        for p in &card.properties {
            let handled = match p.name.as_str() {
                "VERSION" => true,
                "KIND" | "X-ADDRESSBOOKSERVER-KIND"
                    if p.value.trim().eq_ignore_ascii_case("group") =>
                {
                    true
                }
                "FN" if !seen_fn && p.group.is_none() => {
                    seen_fn = true;
                    group.name = p.text().trim().to_owned();
                    true
                }
                "N" if n_name.is_none() && p.group.is_none() => {
                    n_name = split_structured(&p.value).into_iter().next();
                    true
                }
                "UID" if !seen_uid => {
                    seen_uid = true;
                    group.uid = p.value.trim().to_owned();
                    true
                }
                "MEMBER" | "X-ADDRESSBOOKSERVER-MEMBER" => {
                    let uid = member_uid(&p.value);
                    if !uid.is_empty() && !group.members.contains(&uid) {
                        group.members.push(uid);
                    }
                    true
                }
                _ => false,
            };
            if !handled {
                group.extra.push(p.clone());
            }
        }
        if group.name.is_empty() {
            group.name = n_name.unwrap_or_default().trim().to_owned();
        }
        group
    }

    /// The card for the store (vCard 4.0 conventions).
    pub fn to_vcard(&self) -> VCard {
        self.to_vcard_for(Version::V4)
    }

    /// The card using the conventions of `version`: `KIND:group` and `MEMBER` in
    /// 4.0; Apple's `N`, `X-ADDRESSBOOKSERVER-KIND:group` and
    /// `X-ADDRESSBOOKSERVER-MEMBER` in 3.0 (3.0 requires `N`).
    pub fn to_vcard_for(&self, version: Version) -> VCard {
        let v3 = version == Version::V3;
        let mut card = VCard::new();
        let name = escape_text(&self.name);
        if v3 {
            card.push(Property::new("N", format!("{name};;;;")));
            card.push(Property::new("FN", name));
            card.push(Property::new("X-ADDRESSBOOKSERVER-KIND", "group"));
        } else {
            card.push(Property::new("KIND", "group"));
            card.push(Property::new("FN", name));
        }
        let member_property = if v3 {
            "X-ADDRESSBOOKSERVER-MEMBER"
        } else {
            "MEMBER"
        };
        for uid in &self.members {
            card.push(Property::new(member_property, format!("{URN_UUID}{uid}")));
        }
        if !self.uid.is_empty() {
            card.push(Property::new("UID", self.uid.clone()));
        }
        card.properties.extend(self.extra.iter().cloned());
        card
    }

    /// Adds contacts that are not members yet, in the given order; returns how many
    /// were added.
    pub fn add_members<S: AsRef<str>>(&mut self, uids: &[S]) -> usize {
        let before = self.members.len();
        for uid in uids {
            let uid = uid.as_ref();
            if !uid.is_empty() && !self.members.iter().any(|m| m == uid) {
                self.members.push(uid.to_owned());
            }
        }
        self.members.len() - before
    }

    /// Removes contacts from the list; returns how many were members.
    pub fn remove_members<S: AsRef<str>>(&mut self, uids: &[S]) -> usize {
        let before = self.members.len();
        self.members
            .retain(|m| !uids.iter().any(|uid| uid.as_ref() == m));
        before - self.members.len()
    }

    /// Whether the contact is in the list.
    pub fn contains(&self, uid: &str) -> bool {
        self.members.iter().any(|m| m == uid)
    }
}

/// List operations. Each one loads the folder first, so it sees changes made by
/// other programs; members that are no longer in the store are dropped when a list
/// is saved.
impl Store {
    /// Every list, in store order, members filtered to existing contacts.
    pub fn groups(&mut self) -> Vec<Group> {
        self.load().groups
    }

    /// Creates an empty list. The name must not be blank; two lists may have the
    /// same name.
    pub fn create_group(&mut self, name: &str) -> Result<Group, StoreError> {
        let group = Group::new(name);
        if group.name.is_empty() {
            return Err(StoreError::EmptyListName);
        }
        self.load();
        self.save_group(&group)?;
        Ok(group)
    }

    /// Renames a list.
    pub fn rename_group(&mut self, uid: &str, name: &str) -> Result<Group, StoreError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(StoreError::EmptyListName);
        }
        self.update_group(uid, |g| {
            g.name = name.to_owned();
            true
        })
        .map(|(group, _)| group)
    }

    /// Deletes a list; its contacts stay.
    pub fn delete_group(&mut self, uid: &str) -> Result<(), StoreError> {
        self.load();
        if !self.is_group(uid) {
            return Err(StoreError::ListNotFound(uid.to_owned()));
        }
        self.delete(uid)
    }

    /// Adds contacts to a list; returns how many were not in it yet. Fails without
    /// changing anything if one of them is not a contact in the store.
    pub fn add_to_group<S: AsRef<str>>(
        &mut self,
        uid: &str,
        contacts: &[S],
    ) -> Result<usize, StoreError> {
        let loaded = self.load();
        if let Some(missing) = contacts
            .iter()
            .map(AsRef::as_ref)
            .find(|m| !loaded.contacts.iter().any(|c| c.uid == *m))
        {
            return Err(StoreError::NotFound(missing.to_owned()));
        }
        self.update_group(uid, |g| g.add_members(contacts) > 0)
            .map(|(_, n)| n)
    }

    /// Removes contacts from a list (the contacts stay in the store); returns how
    /// many were in it.
    pub fn remove_from_group<S: AsRef<str>>(
        &mut self,
        uid: &str,
        contacts: &[S],
    ) -> Result<usize, StoreError> {
        self.update_group(uid, |g| g.remove_members(contacts) > 0)
            .map(|(_, n)| n)
    }

    /// Applies `change` to a freshly loaded list and saves it if `change` returns
    /// true. Returns the list and the change in its member count.
    fn update_group(
        &mut self,
        uid: &str,
        change: impl FnOnce(&mut Group) -> bool,
    ) -> Result<(Group, usize), StoreError> {
        let mut group = self
            .load()
            .groups
            .into_iter()
            .find(|g| g.uid == uid)
            .ok_or_else(|| StoreError::ListNotFound(uid.to_owned()))?;
        let before = group.members.len();
        if change(&mut group) {
            self.save_group(&group)?;
        }
        let changed = group.members.len().abs_diff(before);
        Ok((group, changed))
    }

    /// Exports a list as one `.vcf` text: its contacts in store order, then the
    /// list's own card, so importing the file elsewhere rebuilds the list.
    pub fn export_group(&mut self, uid: &str, version: Version) -> Result<String, StoreError> {
        let loaded = self.load();
        let group = loaded
            .group(uid)
            .ok_or_else(|| StoreError::ListNotFound(uid.to_owned()))?;
        let mut text = crate::store::export_contacts(loaded.members(group), version);
        text.push_str(&export_groups([group], version));
        Ok(text)
    }
}

/// Writes lists as one multi-card `.vcf` text, to append to an export of their
/// contacts.
pub fn export_groups<'a>(groups: impl IntoIterator<Item = &'a Group>, version: Version) -> String {
    let cards: Vec<_> = groups
        .into_iter()
        .map(|g| g.to_vcard_for(version))
        .collect();
    vcard_lite::write_all(&cards, version)
}

#[cfg(test)]
mod tests {
    use super::*;
    use vcard_lite::parse;

    const APPLE: &str = "BEGIN:VCARD\r\nVERSION:3.0\r\nPRODID:-//Apple Inc.//macOS 15.2//EN\r\n\
        N:Familie\r\nFN:Familie\r\nX-ADDRESSBOOKSERVER-KIND:group\r\n\
        X-ADDRESSBOOKSERVER-MEMBER:urn:uuid:AAA-1\r\nX-ADDRESSBOOKSERVER-MEMBER:urn:uuid:BBB-2\r\n\
        X-ADDRESSBOOKSERVER-MEMBER:urn:uuid:AAA-1\r\nUID:GROUP-1\r\nEND:VCARD\r\n";

    fn card(text: &str) -> VCard {
        parse(text.as_bytes()).expect("parse").remove(0)
    }

    #[test]
    fn reads_apple_group() {
        let card = card(APPLE);
        assert!(is_group_card(&card));
        let group = Group::from_vcard(&card);
        assert_eq!(group.uid, "GROUP-1");
        assert_eq!(group.name, "Familie");
        assert_eq!(group.members, ["AAA-1", "BBB-2"]);
        assert_eq!(group.extra.len(), 1, "PRODID is kept");
    }

    #[test]
    fn round_trips_both_versions() {
        let mut group = Group::from_vcard(&card(APPLE));
        group.name = "Freunde, Nachbarn; usw.".into();
        for version in [Version::V4, Version::V3] {
            let text = vcard_lite::write(&group.to_vcard_for(version), version);
            let back = card(&text);
            assert!(is_group_card(&back), "{text}");
            assert_eq!(Group::from_vcard(&back), group, "{text}");
        }
        let v4 = vcard_lite::write_v4(&group.to_vcard());
        assert!(v4.contains("KIND:group\r\n"));
        assert!(v4.contains("MEMBER:urn:uuid:AAA-1\r\n"));
        assert!(!v4.contains("X-ADDRESSBOOKSERVER"));
    }

    #[test]
    fn v4_group_without_fn_and_plain_members() {
        let group = Group::from_vcard(&card(
            "BEGIN:VCARD\r\nVERSION:4.0\r\nKIND:group\r\nN:Team;;;;\r\n\
             MEMBER:URN:UUID:x-1\r\nMEMBER:mailto:a@example.org\r\nEND:VCARD\r\n",
        ));
        assert_eq!(group.name, "Team");
        assert_eq!(group.members, ["x-1", "mailto:a@example.org"]);
        assert!(group.uid.is_empty());
    }

    #[test]
    fn contacts_are_not_groups() {
        assert!(!is_group_card(&card(
            "BEGIN:VCARD\r\nVERSION:4.0\r\nKIND:org\r\nFN:ACME\r\nEND:VCARD\r\n"
        )));
        assert!(!is_group_card(&card(
            "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:A\r\nCATEGORIES:Familie\r\nEND:VCARD\r\n"
        )));
    }

    #[test]
    fn members() {
        let mut group = Group::new("  Arbeit ");
        assert_eq!(group.name, "Arbeit");
        assert_eq!(group.add_members(&["a", "b", "a", ""]), 2);
        assert_eq!(group.add_members(&["b", "c"]), 1);
        assert!(group.contains("c"));
        assert_eq!(group.remove_members(&["a", "x"]), 1);
        assert_eq!(group.members, ["b", "c"]);
    }
}
