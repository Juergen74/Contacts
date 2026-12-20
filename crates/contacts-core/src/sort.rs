//! Sorting and the letter sections of the contact list.

use crate::config::{Config, SortOrder};
use crate::model::{Contact, Kind};
use crate::search::fold;

/// The (unfolded) primary and secondary sort texts of a contact.
fn sort_parts(contact: &Contact, config: &Config) -> (String, String) {
    let name = &contact.name;
    let (first, second) = match config.sort_order {
        SortOrder::Family => (&name.family, &name.given),
        SortOrder::Given => (&name.given, &name.family),
    };
    if contact.kind == Kind::Person {
        if !first.trim().is_empty() {
            return (first.trim().to_owned(), second.trim().to_owned());
        }
        if !second.trim().is_empty() {
            return (second.trim().to_owned(), String::new());
        }
    } else if !contact.organization.trim().is_empty() {
        return (contact.organization.trim().to_owned(), String::new());
    }
    (contact.display_name(config), String::new())
}

/// Whether a folded text starts with a letter `a`–`z` (sorted before `#`).
fn starts_with_letter(folded: &str) -> bool {
    folded
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_lowercase())
}

/// The key the list sorts by, per `sort_order`: family name then given name (or the
/// reverse), company cards by company name, folded, ties broken by UID. Names that
/// don't start with a letter sort last, like Apple's `#` section.
pub fn sort_key(contact: &Contact, config: &Config) -> String {
    let (primary, secondary) = sort_parts(contact, config);
    let primary = fold(&primary);
    let bucket = if starts_with_letter(&primary) {
        '0'
    } else {
        '1'
    };
    format!(
        "{bucket}{primary}\u{0}{}\u{0}{}",
        fold(&secondary),
        contact.uid
    )
}

/// The section header letter: the first letter of the sort name after folding,
/// upper-cased, `A`–`Z`; anything else is `#`.
pub fn section_letter(contact: &Contact, config: &Config) -> char {
    let (primary, _) = sort_parts(contact, config);
    match fold(&primary).chars().next() {
        Some(c) if c.is_ascii_lowercase() => c.to_ascii_uppercase(),
        _ => '#',
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(given: &str, family: &str, uid: &str) -> Contact {
        let mut c = Contact {
            uid: uid.into(),
            ..Contact::default()
        };
        c.name.given = given.into();
        c.name.family = family.into();
        c
    }

    #[test]
    fn sections() {
        let config = Config::default();
        assert_eq!(section_letter(&person("Lars", "Ölbaum", "1"), &config), 'O');
        let taxi = Contact {
            formatted_name: "123 Taxi".into(),
            ..Contact::default()
        };
        assert_eq!(section_letter(&taxi, &config), '#');
        let company = Contact {
            kind: Kind::Organization,
            organization: "Beispiel GmbH".into(),
            ..person("Jörg", "Größe", "2")
        };
        assert_eq!(section_letter(&company, &config), 'B');
        assert_eq!(section_letter(&Contact::default(), &config), 'N'); // "No Name"
        let given = Config {
            sort_order: SortOrder::Given,
            ..Config::default()
        };
        assert_eq!(section_letter(&person("Lars", "Ölbaum", "1"), &given), 'L');
        assert_eq!(section_letter(&person("", "Ölbaum", "1"), &given), 'O');
    }

    #[test]
    fn ordering() {
        let config = Config::default();
        let taxi = Contact {
            uid: "t".into(),
            formatted_name: "123 Taxi".into(),
            ..Contact::default()
        };
        let mut list = [
            taxi,
            person("Anna", "Müller", "b"),
            person("Jürgen", "Müller", "a"),
            person("Zoe", "Mullerson", "c"),
            person("Lars", "Ölbaum", "d"),
            person("Anna", "Müller", "0"),
            person("Erika", "Mustermann", "e"),
        ];
        list.sort_by_key(|c| sort_key(c, &config));
        let uids: Vec<&str> = list.iter().map(|c| c.uid.as_str()).collect();
        assert_eq!(uids, ["0", "b", "a", "c", "e", "d", "t"]);
    }
}
