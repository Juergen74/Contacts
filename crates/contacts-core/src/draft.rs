//! The edit model: a [`ContactDraft`] holds what the editor shows, and turns back into
//! a [`Contact`] that keeps everything the editor does not touch (`extra`, label
//! parameters, Apple `itemN` companions, categories).
//!
//! It has no GTK dependency, so the editing rules are tested without a display.

use crate::config::DisplayOrder;
use crate::model::{Address, Contact, Kind, Label, Labeled, Name, PartialDate, Photo};
use crate::phone::match_key;

/// The kinds of repeating fields the editor offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FieldKind {
    /// Phone numbers.
    Phone,
    /// Email addresses.
    Email,
    /// Web pages.
    Url,
    /// Postal addresses.
    Address,
    /// Other dates (anniversaries …).
    Date,
}

/// Why a draft cannot be saved.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DraftError {
    /// Nothing identifies the contact.
    #[error("a contact needs a name, a company, a phone number or an email address")]
    Empty,
}

/// The labels the editor offers for a kind of field, in Apple's order. The editor
/// adds "Custom…" itself.
pub fn label_choices(kind: FieldKind) -> Vec<Label> {
    match kind {
        FieldKind::Phone => vec![
            Label::Mobile,
            Label::Iphone,
            Label::Home,
            Label::Work,
            Label::Main,
            Label::HomeFax,
            Label::WorkFax,
            Label::Pager,
            Label::Other,
        ],
        FieldKind::Email | FieldKind::Address => vec![Label::Home, Label::Work, Label::Other],
        FieldKind::Url => vec![
            Label::Custom("_$!<HomePage>!$_".into()),
            Label::Home,
            Label::Work,
            Label::Other,
        ],
        FieldKind::Date => vec![Label::Custom("_$!<Anniversary>!$_".into()), Label::Other],
    }
}

/// The label for a newly added field: the first offered label not used yet, like
/// Apple (mobile, then iPhone, home …), or "other" when all are taken.
pub fn next_label<T>(kind: FieldKind, existing: &[Labeled<T>]) -> Label {
    label_choices(kind)
        .into_iter()
        .find(|label| !existing.iter().any(|e| &e.label == label))
        .unwrap_or(Label::Other)
}

/// Whether the editor should flag a phone number: it is not empty but has no match
/// key, so number lookups (FritzMonitor) will never find it.
pub fn phone_warning(number: &str, country_code: &str) -> bool {
    !number.trim().is_empty() && match_key(number, country_code).is_none()
}

/// The number of days in `month` (1–12); February has 29 when the year is unknown.
pub fn days_in_month(month: u8, year: Option<i32>) -> u8 {
    match month {
        4 | 6 | 9 | 11 => 30,
        2 => match year {
            Some(y) if !((y % 4 == 0 && y % 100 != 0) || y % 400 == 0) => 28,
            _ => 29,
        },
        _ => 31,
    }
}

/// A contact being edited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContactDraft {
    original: Contact,
    is_new: bool,
    /// Person or company card.
    pub kind: Kind,
    /// Name parts.
    pub name: Name,
    /// Nickname.
    pub nickname: String,
    /// Company.
    pub organization: String,
    /// Department.
    pub department: String,
    /// Job title.
    pub job_title: String,
    /// Phone numbers; change a label with [`Labeled::set_label`].
    pub phones: Vec<Labeled<String>>,
    /// Email addresses.
    pub emails: Vec<Labeled<String>>,
    /// Web pages.
    pub urls: Vec<Labeled<String>>,
    /// Postal addresses.
    pub addresses: Vec<Labeled<Address>>,
    /// Birthday, year optional.
    pub birthday: Option<PartialDate>,
    /// Other dates.
    pub dates: Vec<Labeled<PartialDate>>,
    /// Note.
    pub note: String,
    /// Photo (already normalized by the caller).
    pub photo: Option<Photo>,
}

impl ContactDraft {
    /// A draft for editing an existing contact.
    pub fn edit(contact: &Contact) -> Self {
        Self {
            original: contact.clone(),
            is_new: false,
            kind: contact.kind,
            name: contact.name.clone(),
            nickname: contact.nickname.clone(),
            organization: contact.organization.clone(),
            department: contact.department.clone(),
            job_title: contact.job_title.clone(),
            phones: contact.phones.clone(),
            emails: contact.emails.clone(),
            urls: contact.urls.clone(),
            addresses: contact.addresses.clone(),
            birthday: contact.birthday,
            dates: contact.dates.clone(),
            note: contact.note.clone(),
            photo: contact.photo.clone(),
        }
    }

    /// A draft for a new, empty contact with the given UID.
    pub fn new_contact(uid: impl Into<String>) -> Self {
        let contact = Contact {
            uid: uid.into(),
            ..Contact::default()
        };
        let mut draft = Self::edit(&contact);
        draft.is_new = true;
        draft
    }

    /// The contact's UID.
    pub fn uid(&self) -> &str {
        &self.original.uid
    }

    /// Whether the contact has never been saved.
    pub fn is_new(&self) -> bool {
        self.is_new
    }

    /// The contact as it was when editing started.
    pub fn original(&self) -> &Contact {
        &self.original
    }

    /// Adds an empty field of `kind` with the next free label; returns its index.
    pub fn add(&mut self, kind: FieldKind) -> usize {
        fn push<T: Default>(kind: FieldKind, list: &mut Vec<Labeled<T>>) -> usize {
            let label = next_label(kind, list);
            list.push(Labeled::new(label, T::default()));
            list.len() - 1
        }
        match kind {
            FieldKind::Phone => push(kind, &mut self.phones),
            FieldKind::Email => push(kind, &mut self.emails),
            FieldKind::Url => push(kind, &mut self.urls),
            FieldKind::Address => push(kind, &mut self.addresses),
            FieldKind::Date => {
                let label = next_label(kind, &self.dates);
                self.dates.push(Labeled::new(
                    label,
                    PartialDate {
                        year: None,
                        month: 1,
                        day: 1,
                    },
                ));
                self.dates.len() - 1
            }
        }
    }

    /// Removes field `index` of `kind`, if it exists.
    pub fn remove(&mut self, kind: FieldKind, index: usize) {
        fn take<T>(list: &mut Vec<T>, index: usize) {
            if index < list.len() {
                list.remove(index);
            }
        }
        match kind {
            FieldKind::Phone => take(&mut self.phones, index),
            FieldKind::Email => take(&mut self.emails, index),
            FieldKind::Url => take(&mut self.urls, index),
            FieldKind::Address => take(&mut self.addresses, index),
            FieldKind::Date => take(&mut self.dates, index),
        }
    }

    /// Changes the label of field `index` of `kind` (dropping the parameters that
    /// expressed the old label, see [`Labeled::set_label`]).
    pub fn set_label(&mut self, kind: FieldKind, index: usize, label: Label) {
        match kind {
            FieldKind::Phone => self.phones.get_mut(index).map(|f| f.set_label(label)),
            FieldKind::Email => self.emails.get_mut(index).map(|f| f.set_label(label)),
            FieldKind::Url => self.urls.get_mut(index).map(|f| f.set_label(label)),
            FieldKind::Address => self.addresses.get_mut(index).map(|f| f.set_label(label)),
            FieldKind::Date => self.dates.get_mut(index).map(|f| f.set_label(label)),
        };
    }

    /// The label of field `index` of `kind`.
    pub fn label(&self, kind: FieldKind, index: usize) -> Option<&Label> {
        match kind {
            FieldKind::Phone => self.phones.get(index).map(|f| &f.label),
            FieldKind::Email => self.emails.get(index).map(|f| &f.label),
            FieldKind::Url => self.urls.get(index).map(|f| &f.label),
            FieldKind::Address => self.addresses.get(index).map(|f| &f.label),
            FieldKind::Date => self.dates.get(index).map(|f| &f.label),
        }
    }

    /// Checks that the contact can be saved: it needs a name, a company, a phone
    /// number or an email address.
    pub fn validate(&self) -> Result<(), DraftError> {
        let has = |s: &String| !s.trim().is_empty();
        if !self.name.is_empty()
            || has(&self.organization)
            || self.phones.iter().any(|p| has(&p.value))
            || self.emails.iter().any(|e| has(&e.value))
        {
            Ok(())
        } else {
            Err(DraftError::Empty)
        }
    }

    /// The edited contact: text trimmed, empty fields dropped, everything the editor
    /// does not show kept from the original. The formatted name (`FN`) is rebuilt from
    /// the name parts in `order` when the name, company or kind changed (always for
    /// a new contact); otherwise it is kept as it was.
    pub fn to_contact(&self, order: DisplayOrder) -> Contact {
        fn trim(s: &str) -> String {
            s.trim().to_owned()
        }
        fn texts(list: &[Labeled<String>]) -> Vec<Labeled<String>> {
            list.iter()
                .filter(|f| !f.value.trim().is_empty())
                .map(|f| Labeled {
                    value: trim(&f.value),
                    ..f.clone()
                })
                .collect()
        }
        let name = Name {
            prefix: trim(&self.name.prefix),
            given: trim(&self.name.given),
            middle: trim(&self.name.middle),
            family: trim(&self.name.family),
            suffix: trim(&self.name.suffix),
        };
        let mut contact = Contact {
            kind: self.kind,
            name,
            nickname: trim(&self.nickname),
            organization: trim(&self.organization),
            department: trim(&self.department),
            job_title: trim(&self.job_title),
            phones: texts(&self.phones),
            emails: texts(&self.emails),
            urls: texts(&self.urls),
            addresses: self
                .addresses
                .iter()
                .filter(|a| !a.value.is_empty())
                .map(|a| Labeled {
                    value: trim_address(&a.value),
                    ..a.clone()
                })
                .collect(),
            birthday: self.birthday,
            dates: self.dates.clone(),
            // A note keeps its inner line breaks; only the ends are trimmed.
            note: self.note.trim().to_owned(),
            photo: self.photo.clone(),
            ..self.original.clone()
        };
        let original = &self.original;
        let name_changed = contact.name != original.name
            || contact.organization != original.organization
            || contact.kind != original.kind;
        if self.is_new || name_changed {
            contact.update_formatted_name(order);
        }
        contact
    }

    /// Whether saving would change anything (for a new contact: whether anything was
    /// entered at all).
    pub fn has_changes(&self, order: DisplayOrder) -> bool {
        if self.is_new {
            return *self != Self::new_contact(self.uid());
        }
        self.to_contact(order) != self.original
    }
}

fn trim_address(a: &Address) -> Address {
    Address {
        po_box: a.po_box.trim().to_owned(),
        extended: a.extended.trim().to_owned(),
        street: a.street.trim().to_owned(),
        locality: a.locality.trim().to_owned(),
        region: a.region.trim().to_owned(),
        postal_code: a.postal_code.trim().to_owned(),
        country: a.country.trim().to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Contact {
        let mut phone = Labeled::new(Label::Mobile, "+49 151 555-0101".to_owned());
        phone.preferred = true;
        Contact {
            uid: "u1".into(),
            formatted_name: "Dr. Anna Beispiel".into(),
            name: Name {
                prefix: "Dr.".into(),
                given: "Anna".into(),
                family: "Beispiel".into(),
                ..Name::default()
            },
            phones: vec![phone],
            categories: vec!["Family".into()],
            extra: vec![vcard_lite::Property {
                group: None,
                name: "X-ABUID".into(),
                params: vec![],
                value: "ABC:ABPerson".into(),
            }],
            ..Contact::default()
        }
    }

    #[test]
    fn unchanged_draft_gives_back_the_contact() {
        let contact = sample();
        let draft = ContactDraft::edit(&contact);
        assert_eq!(draft.to_contact(DisplayOrder::GivenFirst), contact);
        assert!(!draft.has_changes(DisplayOrder::GivenFirst));
        assert!(!draft.is_new());
        assert_eq!(draft.uid(), "u1");
    }

    #[test]
    fn editing_keeps_extra_and_rebuilds_fn_only_after_name_changes() {
        let contact = sample();
        let mut draft = ContactDraft::edit(&contact);
        draft.job_title = "  Ärztin ".into();
        let edited = draft.to_contact(DisplayOrder::GivenFirst);
        assert_eq!(edited.job_title, "Ärztin");
        assert_eq!(edited.formatted_name, "Dr. Anna Beispiel");
        assert_eq!(edited.extra, contact.extra);
        assert_eq!(edited.categories, contact.categories);
        assert!(draft.has_changes(DisplayOrder::GivenFirst));

        draft.name.family = "Muster".into();
        let edited = draft.to_contact(DisplayOrder::GivenFirst);
        assert_eq!(edited.formatted_name, "Dr. Anna Muster");
        let edited = draft.to_contact(DisplayOrder::FamilyFirst);
        assert_eq!(edited.formatted_name, "Dr. Muster Anna");
    }

    #[test]
    fn empty_fields_are_dropped_and_values_trimmed() {
        let mut draft = ContactDraft::edit(&sample());
        let i = draft.add(FieldKind::Phone);
        assert_eq!(draft.phones[i].label, Label::Iphone);
        draft.phones[i].value = "   ".into();
        let e = draft.add(FieldKind::Email);
        draft.emails[e].value = " a@example.org ".into();
        draft.add(FieldKind::Address);
        let u = draft.add(FieldKind::Url);
        assert_eq!(
            draft.urls[u].label,
            Label::Custom("_$!<HomePage>!$_".into())
        );
        let c = draft.to_contact(DisplayOrder::GivenFirst);
        assert_eq!(c.phones.len(), 1);
        assert_eq!(c.emails.len(), 1);
        assert_eq!(c.emails[0].value, "a@example.org");
        assert_eq!(c.emails[0].label, Label::Home);
        assert!(c.addresses.is_empty());
        assert!(c.urls.is_empty());
    }

    #[test]
    fn labels_add_remove() {
        let mut draft = ContactDraft::edit(&sample());
        draft.set_label(FieldKind::Phone, 0, Label::Custom("Ferienhaus".into()));
        assert_eq!(
            draft.label(FieldKind::Phone, 0),
            Some(&Label::Custom("Ferienhaus".into()))
        );
        assert!(draft.phones[0].preferred, "pref survives a label change");
        let d = draft.add(FieldKind::Date);
        assert_eq!(
            draft.dates[d].label,
            Label::Custom("_$!<Anniversary>!$_".into())
        );
        draft.remove(FieldKind::Date, d);
        draft.remove(FieldKind::Date, 7);
        assert!(draft.dates.is_empty());
        draft.remove(FieldKind::Phone, 0);
        assert!(draft.phones.is_empty());
        // Every phone label taken: "other".
        for _ in 0..12 {
            draft.add(FieldKind::Phone);
        }
        assert_eq!(draft.phones.last().map(|p| &p.label), Some(&Label::Other));
    }

    #[test]
    fn validation() {
        let mut draft = ContactDraft::new_contact("n1");
        assert!(draft.is_new());
        assert_eq!(draft.validate(), Err(DraftError::Empty));
        assert!(!draft.has_changes(DisplayOrder::GivenFirst));
        draft.note = "only a note".into();
        assert_eq!(draft.validate(), Err(DraftError::Empty));
        assert!(draft.has_changes(DisplayOrder::GivenFirst));
        for set in [
            |d: &mut ContactDraft| d.name.given = "Anna".into(),
            |d: &mut ContactDraft| d.organization = "ACME".into(),
            |d: &mut ContactDraft| {
                let i = d.add(FieldKind::Phone);
                d.phones[i].value = "**610".into();
            },
            |d: &mut ContactDraft| {
                let i = d.add(FieldKind::Email);
                d.emails[i].value = "a@example.org".into();
            },
        ] {
            let mut d = ContactDraft::new_contact("n1");
            set(&mut d);
            assert_eq!(d.validate(), Ok(()));
        }
        draft.name.given = "  ".into();
        assert_eq!(draft.validate(), Err(DraftError::Empty));
    }

    #[test]
    fn new_contact_gets_a_formatted_name() {
        let mut draft = ContactDraft::new_contact("n1");
        draft.name.given = "Anna".into();
        draft.name.family = "Beispiel".into();
        assert_eq!(
            draft.to_contact(DisplayOrder::GivenFirst).formatted_name,
            "Anna Beispiel"
        );
        let mut company = ContactDraft::new_contact("n2");
        company.kind = Kind::Organization;
        company.organization = "ACME GmbH".into();
        company.name.given = "Anna".into();
        let c = company.to_contact(DisplayOrder::GivenFirst);
        assert_eq!(c.formatted_name, "ACME GmbH");
        assert_eq!(c.uid, "n2");
    }

    #[test]
    fn phone_warnings() {
        assert!(!phone_warning("030 555-0123", "49"));
        assert!(!phone_warning("", "49"));
        assert!(phone_warning("**610", "49"));
        assert!(phone_warning("call me", "49"));
    }

    #[test]
    fn month_lengths() {
        assert_eq!(days_in_month(2, None), 29);
        assert_eq!(days_in_month(2, Some(2023)), 28);
        assert_eq!(days_in_month(2, Some(2024)), 29);
        assert_eq!(days_in_month(2, Some(1900)), 28);
        assert_eq!(days_in_month(4, None), 30);
        assert_eq!(days_in_month(12, None), 31);
    }
}
