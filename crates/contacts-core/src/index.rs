//! The phone number index used for caller lookups.

use std::collections::{BTreeMap, HashMap};

use crate::model::{Contact, Label};
use crate::phone::match_key;

/// One contact that owns a number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    /// The contact's UID.
    pub uid: String,
    /// The contact's [`Contact::lookup_name`].
    pub name: String,
    /// The contact's company.
    pub organization: String,
    /// The label of the matching number.
    pub label: Label,
}

/// Every number of every contact, by match key.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PhoneIndex {
    country_code: String,
    entries: BTreeMap<String, Vec<Match>>,
}

impl PhoneIndex {
    /// Builds the index. Contacts must be in store order (by file name); the
    /// matches of a key keep that order, then the order of the numbers on a card.
    /// Contacts with an empty lookup name are left out, and a name already listed
    /// for a key is not added again (both like FritzMonitor).
    pub fn build<'a>(contacts: impl IntoIterator<Item = &'a Contact>, country_code: &str) -> Self {
        let mut entries: BTreeMap<String, Vec<Match>> = BTreeMap::new();
        for contact in contacts {
            let name = contact.lookup_name();
            if name.is_empty() {
                continue;
            }
            for phone in &contact.phones {
                let Some(key) = match_key(&phone.value, country_code) else {
                    continue;
                };
                let matches = entries.entry(key).or_default();
                if matches.iter().any(|m| m.name == name) {
                    continue;
                }
                matches.push(Match {
                    uid: contact.uid.clone(),
                    name: name.clone(),
                    organization: contact.organization.clone(),
                    label: phone.label.clone(),
                });
            }
        }
        Self {
            country_code: country_code.to_owned(),
            entries,
        }
    }

    /// The country code the index was built with.
    pub fn country_code(&self) -> &str {
        &self.country_code
    }

    /// The matches for a number as dialled or shown by the phone; empty if unknown
    /// or unmatchable.
    pub fn lookup(&self, number: &str) -> &[Match] {
        match_key(number, &self.country_code)
            .and_then(|key| self.entries.get(&key))
            .map_or(&[], Vec::as_slice)
    }

    /// The names for a number, in order (see [`crate::join_names`] to show them).
    pub fn names(&self, number: &str) -> Vec<String> {
        self.lookup(number).iter().map(|m| m.name.clone()).collect()
    }

    /// The matches for an already computed key.
    pub fn get(&self, key: &str) -> &[Match] {
        self.entries.get(key).map_or(&[], Vec::as_slice)
    }

    /// Every key with its matches, sorted by key.
    pub fn entries(&self) -> &BTreeMap<String, Vec<Match>> {
        &self.entries
    }

    /// Key → names, exactly what the D-Bus method `GetAllNumbers` returns.
    pub fn names_by_key(&self) -> HashMap<String, Vec<String>> {
        self.entries
            .iter()
            .map(|(key, matches)| {
                (
                    key.clone(),
                    matches.iter().map(|m| m.name.clone()).collect(),
                )
            })
            .collect()
    }

    /// Number of distinct keys.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no number is indexed.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Labeled;

    fn contact(uid: &str, name: &str, phones: &[&str]) -> Contact {
        Contact {
            uid: uid.into(),
            formatted_name: name.into(),
            phones: phones
                .iter()
                .map(|p| Labeled::new(Label::Home, (*p).to_owned()))
                .collect(),
            ..Contact::default()
        }
    }

    #[test]
    fn shared_numbers_keep_order_and_dedupe() {
        let contacts = [
            contact("1", "Jürgen", &["030 555-0100", "+49 151 555-0101"]),
            contact("2", "Anna", &["+49 30 555-0100"]),
            contact("3", "Jürgen", &["0049 30 5550100"]),
            contact("4", "", &["030 555-0100"]),
            contact("5", "Mailbox", &["**610"]),
        ];
        let index = PhoneIndex::build(&contacts, "49");
        assert_eq!(index.names("(030) 555 0100"), ["Jürgen", "Anna"]);
        assert_eq!(index.lookup("030 5550100")[1].uid, "2");
        assert_eq!(index.names("0151 5550101"), ["Jürgen"]);
        assert!(index.names("**610").is_empty());
        assert!(index.names("anonymous").is_empty());
        assert_eq!(index.len(), 2);
        let all = index.names_by_key();
        assert_eq!(all["+49305550100"], ["Jürgen", "Anna"]);
        assert_eq!(index.get("+491515550101")[0].label, Label::Home);
    }
}
