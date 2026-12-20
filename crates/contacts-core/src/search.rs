//! Search: accent- and case-insensitive word prefix matching plus phone digits.

use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;

use crate::model::Contact;
use crate::phone::DEFAULT_COUNTRY_CODE;

/// Lower-cases and strips diacritics: `"Größe"` → `"grosse"`, `"Ölbaum"` → `"olbaum"`.
pub fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.nfd() {
        if is_combining_mark(c) {
            continue;
        }
        match c {
            'ß' | 'ẞ' => out.push_str("ss"),
            'æ' | 'Æ' => out.push_str("ae"),
            'œ' | 'Œ' => out.push_str("oe"),
            'ø' | 'Ø' => out.push('o'),
            'đ' | 'Đ' => out.push('d'),
            'ł' | 'Ł' => out.push('l'),
            'þ' | 'Þ' => out.push_str("th"),
            'ı' => out.push('i'),
            _ => out.extend(c.to_lowercase()),
        }
    }
    out
}

/// A prepared search query.
#[derive(Debug, Clone)]
pub struct Query {
    words: Vec<Word>,
    country_code: String,
}

#[derive(Debug, Clone)]
struct Word {
    folded: String,
    /// Digits of the word, when it has at least three.
    digits: Option<String>,
}

fn digits_of(text: &str) -> String {
    text.chars().filter(char::is_ascii_digit).collect()
}

impl Query {
    /// Prepares a query; `country_code` is used to also try a leading `0` of a
    /// phone search as the country code (`030…` finds `+49 30…`).
    pub fn new(text: &str, country_code: &str) -> Query {
        let words = text
            .split_whitespace()
            .map(|w| {
                let digits = digits_of(w);
                Word {
                    folded: fold(w),
                    digits: (digits.len() >= 3).then_some(digits),
                }
            })
            .collect();
        Query {
            words,
            country_code: country_code.to_owned(),
        }
    }

    /// Whether the query has no words (matches everything).
    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    /// Whether every word of the query matches the contact: as the prefix of a word
    /// in the name, nickname, company or an email address, or (for words with at
    /// least three digits) as part of a phone number's digits.
    pub fn matches(&self, contact: &Contact) -> bool {
        if self.words.is_empty() {
            return true;
        }
        let fields: Vec<String> = [
            &contact.formatted_name,
            &contact.name.given,
            &contact.name.middle,
            &contact.name.family,
            &contact.nickname,
            &contact.organization,
        ]
        .into_iter()
        .chain(contact.emails.iter().map(|e| &e.value))
        .filter(|f| !f.is_empty())
        .map(|f| fold(f))
        .collect();
        let phones: Vec<String> = contact.phones.iter().map(|p| digits_of(&p.value)).collect();

        self.words.iter().all(|word| {
            fields.iter().any(|field| text_matches(field, &word.folded))
                || word
                    .digits
                    .as_ref()
                    .is_some_and(|digits| self.phone_matches(&phones, digits))
        })
    }

    fn phone_matches(&self, phones: &[String], digits: &str) -> bool {
        let international = digits
            .strip_prefix('0')
            .filter(|rest| !rest.starts_with('0'))
            .map(|rest| format!("{}{rest}", self.country_code));
        phones.iter().any(|phone| {
            phone.contains(digits)
                || international
                    .as_ref()
                    .is_some_and(|i| phone.contains(i.as_str()))
        })
    }
}

/// A folded query word matches a folded field if it is a prefix of the field, of a
/// whitespace-separated part, or of any alphanumeric run in it.
fn text_matches(field: &str, word: &str) -> bool {
    if word.is_empty() {
        return true;
    }
    field.starts_with(word)
        || field.split_whitespace().any(|part| part.starts_with(word))
        || field
            .split(|c: char| !c.is_alphanumeric())
            .any(|part| part.starts_with(word))
}

/// Whether a contact matches a search text, with Germany as the country.
pub fn matches(contact: &Contact, query: &str) -> bool {
    Query::new(query, DEFAULT_COUNTRY_CODE).matches(contact)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Label, Labeled};

    fn mueller() -> Contact {
        let mut c = Contact {
            formatted_name: "Jürgen Müller".into(),
            organization: "Größe & Söhne".into(),
            ..Contact::default()
        };
        c.name.given = "Jürgen".into();
        c.name.family = "Müller".into();
        c.emails.push(Labeled::new(
            Label::Home,
            "juergen.mueller@example.org".into(),
        ));
        c.phones
            .push(Labeled::new(Label::Home, "+49 30 555-0100".into()));
        c
    }

    #[test]
    fn folding() {
        assert_eq!(fold("Jürgen Müller"), "jurgen muller");
        assert_eq!(fold("Größe"), "grosse");
        assert_eq!(fold("ÖLBAUM"), "olbaum");
        assert_eq!(fold("Søren Łukasz"), "soren lukasz");
        assert_eq!(fold("Ångström"), "angstrom");
    }

    #[test]
    fn plan_cases() {
        let c = mueller();
        for query in [
            "mül",
            "muller",
            "MÜLLER",
            "jürgen mü",
            "mu ju",
            "0305550",
            "305550",
            "5550100",
            "juergen",
            "example",
            "gros",
            "",
            "  ",
        ] {
            assert!(matches(&c, query), "{query:?} should match");
        }
        for query in ["ller", "jürgen x", "0405550", "55", "muller anna", "@"] {
            assert!(!matches(&c, query), "{query:?} should not match");
        }
    }

    #[test]
    fn phone_with_other_country_code() {
        let mut c = Contact::default();
        c.phones
            .push(Labeled::new(Label::Home, "+43 1 555-0150".into()));
        assert!(Query::new("015550", "43").matches(&c));
        assert!(!Query::new("015550", "49").matches(&c));
    }
}
