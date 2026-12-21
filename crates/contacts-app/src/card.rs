//! The contact card as plain data: which rows to show, with which labels and actions.
//!
//! Everything here is a pure function of a [`Contact`] and the [`Config`], so it is
//! tested without a display. `card_view.rs` turns a [`Card`] into widgets.

use contacts_core::{Address, Config, Contact, Kind, Label, MapProvider, PartialDate};
use gettextrs::gettext;

/// What activating a row (or a quick button) does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowAction {
    /// Nothing besides copying.
    None,
    /// Open a URI: `tel:`, `mailto:` or a web page.
    Open(String),
}

/// Which button sits next to a row's value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowButtonKind {
    /// Call the phone number (`tel:`).
    Call,
    /// Write an email (`mailto:`).
    Mail,
    /// Show the address on the map chosen in Preferences.
    Map,
    /// Open a homepage or other URL in the browser.
    Web,
}

/// A button next to a row's value that opens a URI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowButton {
    /// What the button does; decides its icon and tooltip.
    pub kind: RowButtonKind,
    /// The URI it opens.
    pub uri: String,
}

impl RowButton {
    fn new(kind: RowButtonKind, uri: String) -> Self {
        Self { kind, uri }
    }
}

/// One labeled value on the card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardRow {
    /// The small label above the value ("mobile", "home", a custom label …).
    pub label: String,
    /// The value as shown; may span several lines (addresses, notes).
    pub value: String,
    /// What a click on the row does.
    pub action: RowAction,
    /// The button next to the value: Call for phones, Mail for emails, Open in
    /// Browser for URLs, Show on Map for addresses.
    pub button: Option<RowButton>,
    /// Text the copy button puts on the clipboard.
    pub copy_text: String,
}

/// A group of rows shown together in one boxed list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardSection {
    /// Stable identifier, used by tests and as the widget name.
    pub id: &'static str,
    /// Rows in card order.
    pub rows: Vec<CardRow>,
}

/// Everything the card pane shows for one contact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    /// The big name under the avatar.
    pub title: String,
    /// Job title · department · company (empty parts left out).
    pub subtitle: String,
    /// The nickname, shown in quotes under the name; empty if none.
    pub nickname: String,
    /// URI for the Call quick button (first preferred phone, else the first phone).
    pub call_uri: Option<String>,
    /// URI for the Mail quick button.
    pub mail_uri: Option<String>,
    /// Plain-text summary for the Copy quick button.
    pub copy_text: String,
    /// The labeled rows, in Apple's order: phones, emails, URLs, addresses, dates, note, categories.
    pub sections: Vec<CardSection>,
    /// This is the user's own card (`me_uid`), shown with a "My Card" tag.
    pub is_me: bool,
}

/// The translated text for a field label.
pub fn label_text(label: &Label) -> String {
    match label {
        Label::Mobile => gettext("mobile"),
        Label::Iphone => gettext("iPhone"),
        Label::Home => gettext("home"),
        Label::Work => gettext("work"),
        Label::Main => gettext("main"),
        Label::HomeFax => gettext("home fax"),
        Label::WorkFax => gettext("work fax"),
        Label::Pager => gettext("pager"),
        Label::Other => gettext("other"),
        Label::Custom(_) => match label.display().as_str() {
            "homepage" => gettext("homepage"),
            "anniversary" => gettext("anniversary"),
            other => other.to_owned(),
        },
    }
}

/// A `tel:` URI for a phone number as written on the card.
pub fn tel_uri(number: &str) -> String {
    let number = contacts_core::strip_tel_prefix(number);
    let digits: String = number
        .chars()
        .filter(|c| c.is_ascii_digit() || matches!(c, '+' | '*' | '#' | ','))
        .collect();
    format!("tel:{digits}")
}

/// A `mailto:` URI for an email address.
pub fn mailto_uri(email: &str) -> String {
    format!("mailto:{}", email.trim())
}

/// Does an email field hold a phone number instead (typed into the wrong field on
/// the Mac)? Only digits, spaces and phone punctuation, no `@`, at least 3 digits.
pub fn looks_like_phone(value: &str) -> bool {
    let value = contacts_core::strip_tel_prefix(value.trim());
    value.chars().filter(char::is_ascii_digit).count() >= 3
        && value
            .chars()
            .all(|c| c.is_ascii_digit() || " +-()./*#".contains(c))
}

/// The URL to open for a URL field; adds `https://` when no scheme is given.
pub fn web_uri(url: &str) -> String {
    let url = url.trim();
    let has_scheme = url.split_once(':').is_some_and(|(scheme, _)| {
        !scheme.is_empty()
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
    });
    if has_scheme {
        url.to_owned()
    } else {
        format!("https://{url}")
    }
}

/// The address as display lines (street, postal code and city, region, country).
pub fn address_lines(address: &Address) -> Vec<String> {
    let city = [address.postal_code.trim(), address.locality.trim()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    [
        address.po_box.trim(),
        address.extended.trim(),
        address.street.trim(),
        city.as_str(),
        address.region.trim(),
        address.country.trim(),
    ]
    .into_iter()
    .flat_map(str::lines)
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .map(str::to_owned)
    .collect()
}

/// A map search URL for an address, on the map chosen in Preferences.
pub fn map_url(address: &Address, provider: MapProvider) -> String {
    provider.search_url(&address_lines(address).join(", "))
}

/// A localized date, e.g. "April 1, 1980", or "March 15" without a year.
pub fn format_date(date: &PartialDate) -> String {
    // A leap year, so February 29 without a year still formats.
    let year = date.year.unwrap_or(2000);
    let format = if date.year.is_some() {
        // Translators: date format with year, see GLib's g_date_time_format().
        gettext("%B %-e, %Y")
    } else {
        // Translators: date format without year (birthdays), see g_date_time_format().
        gettext("%B %-e")
    };
    gtk::glib::DateTime::from_local(year, i32::from(date.month), i32::from(date.day), 12, 0, 0.0)
        .ok()
        .and_then(|dt| dt.format(&format).ok())
        .map(|s| s.to_string())
        .unwrap_or_else(|| match date.year {
            Some(y) => format!("{y:04}-{:02}-{:02}", date.month, date.day),
            None => format!("--{:02}-{:02}", date.month, date.day),
        })
}

/// The preferred entry of a list, else the first one.
fn preferred<T>(items: &[contacts_core::Labeled<T>]) -> Option<&T> {
    items
        .iter()
        .find(|l| l.preferred)
        .or_else(|| items.first())
        .map(|l| &l.value)
}

/// Builds the card for a contact.
pub fn build_card(contact: &Contact, config: &Config) -> Card {
    let title = contact.display_name(config);
    let mut subtitle_parts = vec![contact.job_title.trim(), contact.department.trim()];
    // A company card already shows the company as its name.
    let organization = contact.organization.trim();
    if !(contact.kind == Kind::Organization && title.trim() == organization) {
        subtitle_parts.push(organization);
    }
    let subtitle = subtitle_parts
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");

    let mut sections = Vec::new();
    let mut push = |id: &'static str, rows: Vec<CardRow>| {
        if !rows.is_empty() {
            sections.push(CardSection { id, rows });
        }
    };

    push(
        "phones",
        contact
            .phones
            .iter()
            .filter(|p| !p.value.trim().is_empty())
            .map(|p| CardRow {
                label: label_text(&p.label),
                value: p.value.trim().to_owned(),
                action: RowAction::Open(tel_uri(&p.value)),
                // Like Apple: no call button for fax numbers.
                button: (!matches!(p.label, Label::HomeFax | Label::WorkFax))
                    .then(|| RowButton::new(RowButtonKind::Call, tel_uri(&p.value))),
                copy_text: p.value.trim().to_owned(),
            })
            .collect(),
    );
    push(
        "emails",
        contact
            .emails
            .iter()
            .filter(|e| !e.value.trim().is_empty())
            .map(|e| {
                // A number in an email field gets a call button, not a mail button.
                let (kind, uri) = if looks_like_phone(&e.value) {
                    (RowButtonKind::Call, tel_uri(&e.value))
                } else {
                    (RowButtonKind::Mail, mailto_uri(&e.value))
                };
                CardRow {
                    label: label_text(&e.label),
                    value: e.value.trim().to_owned(),
                    action: RowAction::Open(uri.clone()),
                    button: Some(RowButton::new(kind, uri)),
                    copy_text: e.value.trim().to_owned(),
                }
            })
            .collect(),
    );
    push(
        "urls",
        contact
            .urls
            .iter()
            .filter(|u| !u.value.trim().is_empty())
            .map(|u| CardRow {
                label: label_text(&u.label),
                value: u.value.trim().to_owned(),
                action: RowAction::Open(web_uri(&u.value)),
                button: Some(RowButton::new(RowButtonKind::Web, web_uri(&u.value))),
                copy_text: u.value.trim().to_owned(),
            })
            .collect(),
    );
    push(
        "addresses",
        contact
            .addresses
            .iter()
            .filter(|a| !a.value.is_empty())
            .map(|a| {
                let value = address_lines(&a.value).join("\n");
                CardRow {
                    label: label_text(&a.label),
                    value: value.clone(),
                    action: RowAction::None,
                    button: Some(RowButton::new(
                        RowButtonKind::Map,
                        map_url(&a.value, config.map_provider),
                    )),
                    copy_text: value,
                }
            })
            .collect(),
    );

    let mut dates = Vec::new();
    if let Some(birthday) = &contact.birthday {
        let value = format_date(birthday);
        dates.push(CardRow {
            label: gettext("birthday"),
            value: value.clone(),
            action: RowAction::None,
            button: None,
            copy_text: value,
        });
    }
    for date in &contact.dates {
        let value = format_date(&date.value);
        dates.push(CardRow {
            label: label_text(&date.label),
            value: value.clone(),
            action: RowAction::None,
            button: None,
            copy_text: value,
        });
    }
    push("dates", dates);

    let note = contact.note.trim();
    if !note.is_empty() {
        push(
            "note",
            vec![CardRow {
                label: gettext("note"),
                value: note.to_owned(),
                action: RowAction::None,
                button: None,
                copy_text: note.to_owned(),
            }],
        );
    }
    let categories: Vec<&str> = contact
        .categories
        .iter()
        .map(|c| c.trim())
        .filter(|c| !c.is_empty())
        .collect();
    if !categories.is_empty() {
        let value = categories.join(", ");
        push(
            "categories",
            vec![CardRow {
                label: gettext("categories"),
                value: value.clone(),
                action: RowAction::None,
                button: None,
                copy_text: value,
            }],
        );
    }

    let mut copy_lines = vec![title.clone()];
    if !subtitle.is_empty() {
        copy_lines.push(subtitle.clone());
    }
    for section in &sections {
        for row in &section.rows {
            copy_lines.push(format!("{}: {}", row.label, row.value.replace('\n', ", ")));
        }
    }

    Card {
        title,
        subtitle,
        nickname: contact.nickname.trim().to_owned(),
        call_uri: preferred(&contact.phones)
            .filter(|p| !p.trim().is_empty())
            .map(|p| tel_uri(p)),
        mail_uri: contact
            .emails
            .iter()
            .filter(|e| !e.value.trim().is_empty() && !looks_like_phone(&e.value))
            .min_by_key(|e| !e.preferred)
            .map(|e| mailto_uri(&e.value)),
        copy_text: copy_lines.join("\n"),
        sections,
        is_me: config.me_uid.as_deref() == Some(contact.uid.as_str()),
    }
}

/// Pango markup for a list row: the part the list is sorted by in bold, like Apple
/// ("Jürgen **Müller**"); company cards entirely bold.
pub fn list_markup(contact: &Contact, config: &Config) -> String {
    let name = contact.display_name(config);
    let bold_all = || format!("<b>{}</b>", escape_markup(&name));
    if contact.kind == Kind::Organization {
        return bold_all();
    }
    let key_part = match config.sort_order {
        contacts_core::SortOrder::Family => contact.name.family.trim(),
        contacts_core::SortOrder::Given => contact.name.given.trim(),
    };
    let key_part = if key_part.is_empty() {
        // Sorted by the other name part or the display name: nothing to single out.
        return escape_markup(&name);
    } else {
        key_part
    };
    match name.rfind(key_part) {
        Some(start) => {
            let end = start + key_part.len();
            format!(
                "{}<b>{}</b>{}",
                escape_markup(&name[..start]),
                escape_markup(&name[start..end]),
                escape_markup(&name[end..])
            )
        }
        None => escape_markup(&name),
    }
}

/// Escapes text for Pango markup.
pub fn escape_markup(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use contacts_core::Labeled;

    fn sample() -> Contact {
        let mut c = Contact {
            uid: "u1".into(),
            formatted_name: "Jürgen Müller".into(),
            ..Default::default()
        };
        c.name.given = "Jürgen".into();
        c.name.family = "Müller".into();
        c.job_title = "Leiter".into();
        c.organization = "Beispiel GmbH".into();
        let mut mobile = Labeled::new(Label::Mobile, "+49 151 555-0101".to_owned());
        mobile.preferred = false;
        let mut home = Labeled::new(Label::Home, "030 555-0100".to_owned());
        home.preferred = true;
        c.phones = vec![mobile, home];
        c.emails = vec![Labeled::new(Label::Work, "j@example.org".to_owned())];
        c.urls = vec![Labeled::new(
            Label::Custom("_$!<HomePage>!$_".into()),
            "beispiel.example".to_owned(),
        )];
        c.addresses = vec![Labeled::new(
            Label::Custom("Ferienhaus".into()),
            Address {
                street: "Musterstr. 1\nHaus B".into(),
                locality: "Berlin".into(),
                postal_code: "10115".into(),
                country: "Deutschland".into(),
                ..Default::default()
            },
        )];
        c.birthday = Some(PartialDate {
            year: None,
            month: 3,
            day: 15,
        });
        c.note = "Line 1\nLine 2".into();
        c.categories = vec!["Familie".into(), "Freunde".into()];
        c
    }

    #[test]
    fn card_rows_in_apple_order() {
        let card = build_card(&sample(), &Config::default());
        assert_eq!(card.title, "Jürgen Müller");
        assert_eq!(card.subtitle, "Leiter · Beispiel GmbH");
        let ids: Vec<_> = card.sections.iter().map(|s| s.id).collect();
        assert_eq!(
            ids,
            [
                "phones",
                "emails",
                "urls",
                "addresses",
                "dates",
                "note",
                "categories"
            ]
        );
        let phones = &card.sections[0].rows;
        assert_eq!(phones[0].label, "mobile");
        assert_eq!(
            phones[0].action,
            RowAction::Open("tel:+491515550101".into())
        );
        assert_eq!(
            phones[0].button,
            Some(RowButton {
                kind: RowButtonKind::Call,
                uri: "tel:+491515550101".into()
            })
        );
        assert_eq!(phones[1].label, "home");
        assert_eq!(
            card.sections[1].rows[0].button,
            Some(RowButton {
                kind: RowButtonKind::Mail,
                uri: "mailto:j@example.org".into()
            })
        );
        // Dates, note and categories get no extra button.
        for section in &card.sections[4..] {
            assert!(section.rows.iter().all(|r| r.button.is_none()));
        }
        assert_eq!(
            card.sections[2].rows[0].button,
            Some(RowButton {
                kind: RowButtonKind::Web,
                uri: "https://beispiel.example".into()
            })
        );
        // The preferred phone wins for the Call button.
        assert_eq!(card.call_uri.as_deref(), Some("tel:0305550100"));
        let mut fax = sample();
        fax.phones[0].label = Label::WorkFax;
        assert_eq!(
            build_card(&fax, &Config::default()).sections[0].rows[0].button,
            None
        );
        assert_eq!(card.mail_uri.as_deref(), Some("mailto:j@example.org"));
        let url = &card.sections[2].rows[0];
        assert_eq!(url.label, "homepage");
        assert_eq!(
            url.action,
            RowAction::Open("https://beispiel.example".into())
        );
        let address = &card.sections[3].rows[0];
        assert_eq!(address.label, "Ferienhaus");
        assert_eq!(
            address.value,
            "Musterstr. 1\nHaus B\n10115 Berlin\nDeutschland"
        );
        assert_eq!(
            address.button.as_ref().map(|b| (b.kind, b.uri.as_str())),
            Some((RowButtonKind::Map, "https://www.openstreetmap.org/search?query=Musterstr.%201%2C%20Haus%20B%2C%2010115%20Berlin%2C%20Deutschland"))
        );
        let google = Config {
            map_provider: MapProvider::Google,
            ..Config::default()
        };
        assert_eq!(
            build_card(&sample(), &google).sections[3].rows[0]
                .button
                .as_ref()
                .map(|b| b.uri.as_str()),
            Some("https://www.google.com/maps/search/?api=1&query=Musterstr.%201%2C%20Haus%20B%2C%2010115%20Berlin%2C%20Deutschland")
        );
        let birthday = &card.sections[4].rows[0];
        assert_eq!(birthday.label, "birthday");
        assert_eq!(birthday.value, "March 15");
        assert_eq!(card.sections[5].rows[0].value, "Line 1\nLine 2");
        assert_eq!(card.sections[6].rows[0].value, "Familie, Freunde");
        assert!(card
            .copy_text
            .starts_with("Jürgen Müller\nLeiter · Beispiel GmbH\nmobile: +49 151 555-0101"));
        assert!(card
            .copy_text
            .contains("Ferienhaus: Musterstr. 1, Haus B, 10115 Berlin, Deutschland"));
    }

    #[test]
    fn empty_contact_has_no_sections_or_buttons() {
        let card = build_card(&Contact::default(), &Config::default());
        assert_eq!(card.title, "No Name");
        assert!(card.sections.is_empty());
        assert_eq!(card.call_uri, None);
        assert_eq!(card.mail_uri, None);
    }

    #[test]
    fn company_card_does_not_repeat_company() {
        let contact = Contact {
            kind: Kind::Organization,
            formatted_name: "Beispiel GmbH".into(),
            organization: "Beispiel GmbH".into(),
            department: "Vertrieb".into(),
            ..Default::default()
        };
        let card = build_card(&contact, &Config::default());
        assert_eq!(card.subtitle, "Vertrieb");
        assert_eq!(
            list_markup(&contact, &Config::default()),
            "<b>Beispiel GmbH</b>"
        );
    }

    #[test]
    fn dates_with_year() {
        let date = PartialDate {
            year: Some(1980),
            month: 4,
            day: 1,
        };
        assert_eq!(format_date(&date), "April 1, 1980");
        let leap = PartialDate {
            year: None,
            month: 2,
            day: 29,
        };
        assert_eq!(format_date(&leap), "February 29");
    }

    #[test]
    fn phone_number_in_email_field_gets_call_button() {
        let mut c = sample();
        c.emails
            .push(Labeled::new(Label::Home, "+39 012 345 678".to_owned()));
        let card = build_card(&c, &Config::default());
        let row = &card.sections[1].rows[1];
        assert_eq!(
            row.button,
            Some(RowButton {
                kind: RowButtonKind::Call,
                uri: "tel:+39012345678".into()
            })
        );
        assert_eq!(row.action, RowAction::Open("tel:+39012345678".into()));
        // Real emails keep their mail button.
        assert_eq!(
            card.sections[1].rows[0].button.as_ref().map(|b| b.kind),
            Some(RowButtonKind::Mail)
        );
        // The Mail quick button skips a number, even a preferred one.
        let mut first = Labeled::new(Label::Home, "+39 012 345 678".to_owned());
        first.preferred = true;
        c.emails.insert(0, first);
        assert_eq!(
            build_card(&c, &Config::default()).mail_uri.as_deref(),
            Some("mailto:j@example.org")
        );
        assert!(looks_like_phone("(030) 555-0100"));
        assert!(!looks_like_phone("a@b.example"));
        assert!(!looks_like_phone("12"));
        assert!(!looks_like_phone("room 101"));
    }

    #[test]
    fn uris() {
        assert_eq!(tel_uri("tel:+49 (30) 555-01"), "tel:+493055501");
        assert_eq!(tel_uri("**610"), "tel:**610");
        assert_eq!(web_uri("http://x.example"), "http://x.example");
        assert_eq!(web_uri("www.x.example/a:b"), "https://www.x.example/a:b");
        assert_eq!(mailto_uri(" a@b.example "), "mailto:a@b.example");
    }

    #[test]
    fn markup_bolds_sort_name_and_escapes() {
        let config = Config::default();
        assert_eq!(list_markup(&sample(), &config), "Jürgen <b>Müller</b>");
        let given_first = Config {
            sort_order: contacts_core::SortOrder::Given,
            ..Config::default()
        };
        assert_eq!(list_markup(&sample(), &given_first), "<b>Jürgen</b> Müller");
        let mut odd = sample();
        odd.formatted_name = "Tom & <Jerry>".into();
        odd.name.family = "Jerry".into();
        assert_eq!(list_markup(&odd, &config), "Tom &amp; &lt;<b>Jerry</b>&gt;");
        odd.name.family = String::new();
        odd.name.given = String::new();
        assert_eq!(list_markup(&odd, &config), "Tom &amp; &lt;Jerry&gt;");
    }
}
