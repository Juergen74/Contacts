//! Text and JSON formats of the CLI.

use std::fmt::Write as _;

use contacts_core::{Address, Config, Contact, Group, ImportReport, Kind, Labeled, PartialDate};
use serde::Serialize;

/// `added 3, replaced 1, skipped 0, failed 0`, plus `, lists 2` when the file
/// had lists.
pub fn report_line(report: &ImportReport) -> String {
    let mut line = format!(
        "added {}, replaced {}, skipped {}, failed {}",
        report.added.len(),
        report.replaced.len(),
        report.skipped.len(),
        report.failed.len()
    );
    if !report.lists.is_empty() {
        line.push_str(&format!(", lists {}", report.lists.len()));
    }
    line
}

/// One line of `lists`: `uid<TAB>name<TAB>number of contacts`.
pub fn list_of_lists_line(group: &Group) -> String {
    format!(
        "{}\t{}\t{}",
        one_line(&group.uid),
        one_line(&group.name),
        group.members.len()
    )
}

/// A list in `lists --json` output.
#[derive(Debug, Serialize)]
pub struct JsonList {
    uid: String,
    name: String,
    members: Vec<String>,
}

impl JsonList {
    /// The JSON form of a list.
    pub fn new(group: &Group) -> Self {
        JsonList {
            uid: group.uid.clone(),
            name: group.name.clone(),
            members: group.members.clone(),
        }
    }
}

/// One line of `list`/`search`: `uid<TAB>display name<TAB>first phone`.
pub fn list_line(contact: &Contact, config: &Config) -> String {
    let phone = contact.phones.first().map_or("", |p| p.value.as_str());
    format!(
        "{}\t{}\t{}",
        one_line(&contact.uid),
        one_line(&contact.display_name(config)),
        one_line(phone)
    )
}

/// Keeps tabs and newlines out of tab-separated output.
fn one_line(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// A labeled phone number in `--json` output.
#[derive(Debug, Serialize)]
pub struct JsonPhone {
    label: String,
    number: String,
}

/// A labeled email address in `--json` output.
#[derive(Debug, Serialize)]
pub struct JsonEmail {
    label: String,
    address: String,
}

/// A contact in `--json` output. Labels use the D-Bus API names (`mobile`,
/// `home_fax`, … or the custom text).
#[derive(Debug, Serialize)]
pub struct JsonContact {
    uid: String,
    name: String,
    organization: String,
    phones: Vec<JsonPhone>,
    emails: Vec<JsonEmail>,
}

impl JsonContact {
    /// The JSON form of a contact.
    pub fn new(contact: &Contact, config: &Config) -> Self {
        JsonContact {
            uid: contact.uid.clone(),
            name: contact.display_name(config),
            organization: contact.organization.clone(),
            phones: contact
                .phones
                .iter()
                .map(|p| JsonPhone {
                    label: p.label.api_name(),
                    number: p.value.clone(),
                })
                .collect(),
            emails: contact
                .emails
                .iter()
                .map(|e| JsonEmail {
                    label: e.label.api_name(),
                    address: e.value.clone(),
                })
                .collect(),
        }
    }
}

/// Width of the field names in `show`.
const KEY_WIDTH: usize = 12;

/// Collects `show` lines: `Key:        value`, continuation lines indented.
struct Sheet {
    out: String,
}

impl Sheet {
    fn field(&mut self, key: &str, value: &str) {
        let value = value.trim();
        if value.is_empty() {
            return;
        }
        let mut lines = value.lines();
        let first = lines.next().unwrap_or_default();
        let _ = writeln!(self.out, "{:<KEY_WIDTH$}{first}", format!("{key}:"));
        for line in lines {
            let _ = writeln!(self.out, "{:<KEY_WIDTH$}{line}", "");
        }
    }

    /// A heading followed by `  label   value` rows.
    fn list<T>(&mut self, key: &str, items: &[Labeled<T>], value: impl Fn(&T) -> String) {
        if items.is_empty() {
            return;
        }
        let _ = writeln!(self.out, "{key}:");
        let labels: Vec<String> = items.iter().map(|i| i.label.display()).collect();
        let width = labels.iter().map(|l| l.chars().count()).max().unwrap_or(0) + 2;
        for (item, label) in items.iter().zip(&labels) {
            let text = value(&item.value);
            let mut lines = text.lines();
            let first = lines.next().unwrap_or_default();
            let pad = width - label.chars().count();
            let preferred = if item.preferred { " (preferred)" } else { "" };
            let _ = writeln!(self.out, "  {label}{:pad$}{first}{preferred}", "");
            for line in lines {
                let _ = writeln!(self.out, "  {:width$}{line}", "");
            }
        }
    }
}

fn date_text(date: &PartialDate) -> String {
    match date.year {
        Some(year) => format!("{year:04}-{:02}-{:02}", date.month, date.day),
        None => format!("--{:02}-{:02} (no year)", date.month, date.day),
    }
}

/// An address as lines: street, `postal code locality`, region, country.
fn address_text(a: &Address) -> String {
    let city = [a.postal_code.trim(), a.locality.trim()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let po_box = if a.po_box.trim().is_empty() {
        String::new()
    } else {
        format!("PO Box {}", a.po_box.trim())
    };
    [
        po_box.as_str(),
        a.extended.trim(),
        a.street.trim(),
        &city,
        a.region.trim(),
        a.country.trim(),
    ]
    .into_iter()
    .flat_map(str::lines)
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join("\n")
}

/// Every field of a contact, for `show`.
pub fn show(contact: &Contact, config: &Config) -> String {
    let mut sheet = Sheet { out: String::new() };
    let n = &contact.name;
    sheet.field("Name", &contact.display_name(config));
    if contact.kind == Kind::Organization {
        sheet.field("Kind", "company");
    }
    sheet.field("Prefix", &n.prefix);
    sheet.field("Given", &n.given);
    sheet.field("Middle", &n.middle);
    sheet.field("Family", &n.family);
    sheet.field("Suffix", &n.suffix);
    sheet.field("Nickname", &contact.nickname);
    sheet.field("Job title", &contact.job_title);
    sheet.field("Department", &contact.department);
    sheet.field("Company", &contact.organization);
    sheet.list("Phones", &contact.phones, Clone::clone);
    sheet.list("Emails", &contact.emails, Clone::clone);
    sheet.list("URLs", &contact.urls, Clone::clone);
    sheet.list("Addresses", &contact.addresses, address_text);
    if let Some(birthday) = &contact.birthday {
        sheet.field("Birthday", &date_text(birthday));
    }
    sheet.list("Dates", &contact.dates, date_text);
    sheet.field("Note", &contact.note);
    sheet.field("Categories", &contact.categories.join(", "));
    if let Some(photo) = &contact.photo {
        let mime = if photo.mime.is_empty() {
            "image"
        } else {
            &photo.mime
        };
        sheet.field("Photo", &format!("{mime}, {} bytes", photo.bytes.len()));
    }
    if !contact.extra.is_empty() {
        let mut names: Vec<&str> = contact.extra.iter().map(|p| p.name.as_str()).collect();
        names.dedup();
        sheet.field("Other", &names.join(", "));
    }
    sheet.field("UID", &contact.uid);
    sheet.out
}

#[cfg(test)]
mod tests {
    use super::*;
    use contacts_core::Label;

    #[test]
    fn address_lines_skip_empty_parts() {
        let a = Address {
            street: "Musterstr. 1".into(),
            locality: "Berlin".into(),
            postal_code: "10115".into(),
            country: "Deutschland".into(),
            ..Address::default()
        };
        assert_eq!(address_text(&a), "Musterstr. 1\n10115 Berlin\nDeutschland");
    }

    #[test]
    fn dates_without_year() {
        let d = PartialDate {
            year: None,
            month: 3,
            day: 15,
        };
        assert_eq!(date_text(&d), "--03-15 (no year)");
    }

    #[test]
    fn list_line_has_three_columns_without_control_chars() {
        let mut c = Contact {
            uid: "u1".into(),
            formatted_name: "A\tB".into(),
            ..Contact::default()
        };
        c.phones.push(Labeled::new(Label::Mobile, "0151 1".into()));
        assert_eq!(list_line(&c, &Config::default()), "u1\tA B\t0151 1");
    }

    #[test]
    fn show_aligns_multiline_values() {
        let c = Contact {
            uid: "u1".into(),
            formatted_name: "Anna".into(),
            note: "line one\nline two".into(),
            ..Contact::default()
        };
        let text = show(&c, &Config::default());
        assert!(
            text.contains("Note:       line one\n            line two\n"),
            "{text}"
        );
    }
}
