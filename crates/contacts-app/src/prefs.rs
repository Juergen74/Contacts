//! The Preferences dialog: sort order, display order, the default country code,
//! the map used for addresses, the birthday calendar and the address book for
//! Thunderbird.

use adw::prelude::*;
use contacts_core::{BirthdayCalendar, Config, DisplayOrder, MapProvider, SortOrder};
use gettextrs::gettext;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Marks a string for translation without translating it (for `po/update-pot.sh`).
const fn gettext_noop(text: &'static str) -> &'static str {
    text
}

/// Countries offered in the country dropdown: (English name, calling code).
/// The dropdown ends with "Other", which leaves the code to the entry row.
pub const COUNTRIES: [(&str, &str); 10] = [
    (gettext_noop("Germany"), "49"),
    (gettext_noop("Austria"), "43"),
    (gettext_noop("Switzerland"), "41"),
    (gettext_noop("Netherlands"), "31"),
    (gettext_noop("Belgium"), "32"),
    (gettext_noop("Luxembourg"), "352"),
    (gettext_noop("France"), "33"),
    (gettext_noop("Denmark"), "45"),
    (gettext_noop("Poland"), "48"),
    (gettext_noop("Czechia"), "420"),
];

/// The dropdown position for a country code; `COUNTRIES.len()` means "Other".
pub fn country_position(code: &str) -> usize {
    COUNTRIES
        .iter()
        .position(|(_, c)| *c == code)
        .unwrap_or(COUNTRIES.len())
}

/// A typed country code cleaned up: digits only (a leading `+` or `00` dropped),
/// at most 3 digits (the longest calling codes); `None` if nothing usable is left.
pub fn clean_country_code(text: &str) -> Option<String> {
    let text = text.trim();
    let text = text
        .strip_prefix('+')
        .or_else(|| text.strip_prefix("00"))
        .unwrap_or(text);
    if text.is_empty() || text.len() > 3 || !text.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if text.starts_with('0') {
        return None;
    }
    Some(text.to_owned())
}

fn country_names() -> Vec<String> {
    COUNTRIES
        .iter()
        .map(|(name, code)| format!("{} (+{code})", gettext(*name)))
        .chain(std::iter::once(gettext("Other")))
        .collect()
}

/// Builds the dialog for `config`; `on_change` gets every changed configuration.
pub fn dialog(config: &Config, on_change: impl Fn(Config) + 'static) -> adw::PreferencesDialog {
    let current = Rc::new(RefCell::new(config.clone()));
    let on_change = Rc::new(on_change);
    let dialog = adw::PreferencesDialog::new();
    dialog.set_title(&gettext("Preferences"));
    let page = adw::PreferencesPage::new();

    let list_group = adw::PreferencesGroup::new();
    list_group.set_title(&gettext("Contact List"));
    let sort_row = adw::ComboRow::new();
    sort_row.set_title(&gettext("Sort By"));
    sort_row.set_model(Some(&gtk::StringList::new(&[
        &gettext("Last Name"),
        &gettext("First Name"),
    ])));
    sort_row.set_selected(match config.sort_order {
        SortOrder::Family => 0,
        SortOrder::Given => 1,
    });
    let display_row = adw::ComboRow::new();
    display_row.set_title(&gettext("Show Names As"));
    display_row.set_model(Some(&gtk::StringList::new(&[
        &gettext("First Last"),
        &gettext("Last First"),
    ])));
    display_row.set_selected(match config.display_order {
        DisplayOrder::GivenFirst => 0,
        DisplayOrder::FamilyFirst => 1,
    });
    list_group.add(&sort_row);
    list_group.add(&display_row);

    let phone_group = adw::PreferencesGroup::new();
    phone_group.set_title(&gettext("Phone Numbers"));
    phone_group.set_description(Some(&gettext(
        "Numbers that start with a single 0 are matched as numbers in this country.",
    )));
    let country_row = adw::ComboRow::new();
    country_row.set_title(&gettext("Country"));
    let names = country_names();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    country_row.set_model(Some(&gtk::StringList::new(&names)));
    let code_row = adw::EntryRow::new();
    code_row.set_title(&gettext("Country Calling Code"));
    code_row.set_input_purpose(gtk::InputPurpose::Digits);
    code_row.set_text(&config.default_country_code);
    country_row.set_selected(country_position(&config.default_country_code) as u32);
    phone_group.add(&country_row);
    phone_group.add(&code_row);

    let maps_group = adw::PreferencesGroup::new();
    maps_group.set_title(&gettext("Maps"));
    let map_row = adw::ComboRow::new();
    map_row.set_title(&gettext("Open Addresses In"));
    map_row.set_model(Some(&gtk::StringList::new(&[
        "OpenStreetMap",
        "Google Maps",
    ])));
    map_row.set_selected(match config.map_provider {
        MapProvider::Openstreetmap => 0,
        MapProvider::Google => 1,
    });
    maps_group.add(&map_row);

    let birthday_group = adw::PreferencesGroup::new();
    birthday_group.set_title(&gettext("Birthdays in Calendar"));
    birthday_group.set_description(Some(&gettext(
        "Shows birthdays and anniversaries in Linux Mint's Calendar. The calendar stays on this computer.",
    )));
    let birthday_row = adw::SwitchRow::new();
    birthday_row.set_title(&gettext("Show Birthdays in Calendar"));
    birthday_row.set_active(config.birthday_calendar.active());
    birthday_group.add(&birthday_row);
    let help_row = adw::ActionRow::new();
    help_row.set_title(&gettext("Add It in Calendar Once"));
    help_row.set_subtitle(&gettext(
        "In Calendar, open Calendars, choose Add a New Calendar… and CalDAV, and copy these three values there.",
    ));
    help_row.set_subtitle_lines(0);
    let url_row = copy_row(&gettext("Server URL"));
    let user_row = copy_row(&gettext("Username"));
    let password_row = copy_row(&gettext("Password"));
    let detail_rows = [
        help_row.clone(),
        url_row.clone(),
        user_row.clone(),
        password_row.clone(),
    ];
    for row in &detail_rows {
        birthday_group.add(row);
    }
    let show_details = {
        let detail_rows = detail_rows.clone();
        move |calendar: &BirthdayCalendar| {
            url_row.set_subtitle(&calendar.url());
            user_row.set_subtitle(BirthdayCalendar::USER);
            password_row.set_subtitle(&calendar.password);
            for row in &detail_rows {
                row.set_visible(calendar.active());
            }
        }
    };
    show_details(&config.birthday_calendar);

    let book_group = adw::PreferencesGroup::new();
    book_group.set_title(&gettext("Address Book in Thunderbird"));
    book_group.set_description(Some(&gettext(
        "Lets Thunderbird suggest e-mail addresses from your contacts. The address book stays on this computer and is read-only in Thunderbird.",
    )));
    let book_row = adw::SwitchRow::new();
    book_row.set_title(&gettext("Share with Thunderbird"));
    book_row.set_active(config.address_book_active());
    book_group.add(&book_row);
    let book_help_row = adw::ActionRow::new();
    book_help_row.set_title(&gettext("Add It in Thunderbird Once"));
    book_help_row.set_subtitle(&gettext(
        "In Thunderbird's Address Book, choose New Address Book, then Add CardDAV Address Book, and enter the server URL and username. Thunderbird then asks for the password.",
    ));
    book_help_row.set_subtitle_lines(0);
    let book_url_row = copy_row(&gettext("Server URL"));
    let book_user_row = copy_row(&gettext("Username"));
    let book_password_row = copy_row(&gettext("Password"));
    let book_rows = [
        book_help_row.clone(),
        book_url_row.clone(),
        book_user_row.clone(),
        book_password_row.clone(),
    ];
    for row in &book_rows {
        book_group.add(row);
    }
    let show_book_details = {
        let book_rows = book_rows.clone();
        move |config: &Config| {
            book_url_row.set_subtitle(&config.birthday_calendar.url());
            book_user_row.set_subtitle(BirthdayCalendar::USER);
            book_password_row.set_subtitle(&config.birthday_calendar.password);
            for row in &book_rows {
                row.set_visible(config.address_book_active());
            }
        }
    };
    show_book_details(config);
    let show_details = Rc::new(show_details);
    let show_book_details = Rc::new(show_book_details);

    page.add(&list_group);
    page.add(&phone_group);
    page.add(&maps_group);
    page.add(&birthday_group);
    page.add(&book_group);
    dialog.add(&page);

    let apply = {
        let current = current.clone();
        let on_change = on_change.clone();
        move |f: &dyn Fn(&mut Config)| {
            let mut config = current.borrow_mut();
            let before = config.clone();
            f(&mut config);
            if *config != before {
                on_change(config.clone());
            }
        }
    };
    let apply = Rc::new(apply);

    sort_row.connect_selected_notify({
        let apply = apply.clone();
        move |row| {
            let order = if row.selected() == 1 {
                SortOrder::Given
            } else {
                SortOrder::Family
            };
            apply(&|c| c.sort_order = order);
        }
    });
    display_row.connect_selected_notify({
        let apply = apply.clone();
        move |row| {
            let order = if row.selected() == 1 {
                DisplayOrder::FamilyFirst
            } else {
                DisplayOrder::GivenFirst
            };
            apply(&|c| c.display_order = order);
        }
    });
    birthday_row.connect_active_notify({
        let apply = apply.clone();
        let current = current.clone();
        let show_details = show_details.clone();
        let show_book_details = show_book_details.clone();
        move |row| {
            let on = row.is_active();
            apply(&|c| {
                c.birthday_calendar.enabled = on;
                if on && c.birthday_calendar.password.is_empty() {
                    c.birthday_calendar.password = BirthdayCalendar::new_password();
                }
            });
            if on {
                start_service_at_login();
            }
            show_details(&current.borrow().birthday_calendar);
            show_book_details(&current.borrow());
        }
    });
    book_row.connect_active_notify({
        let apply = apply.clone();
        let current = current.clone();
        move |row| {
            let on = row.is_active();
            apply(&|c| {
                c.address_book.enabled = on;
                // The address book shares the calendar's server and password.
                if on && c.birthday_calendar.password.is_empty() {
                    c.birthday_calendar.password = BirthdayCalendar::new_password();
                }
            });
            if on {
                start_service_at_login();
            }
            show_details(&current.borrow().birthday_calendar);
            show_book_details(&current.borrow());
        }
    });
    map_row.connect_selected_notify({
        let apply = apply.clone();
        move |row| {
            let provider = if row.selected() == 1 {
                MapProvider::Google
            } else {
                MapProvider::Openstreetmap
            };
            apply(&|c| c.map_provider = provider);
        }
    });
    // The dropdown fills the entry, the entry moves the dropdown; `syncing` stops
    // the two from feeding each other.
    let syncing = Rc::new(Cell::new(false));
    country_row.connect_selected_notify({
        let code_row = code_row.clone();
        let syncing = syncing.clone();
        move |row| {
            if syncing.get() {
                return;
            }
            if let Some((_, code)) = COUNTRIES.get(row.selected() as usize) {
                syncing.set(true);
                code_row.set_text(code);
                syncing.set(false);
            } else {
                code_row.grab_focus();
            }
        }
    });
    code_row.connect_changed({
        let country_row = country_row.clone();
        let syncing = syncing.clone();
        move |row| {
            let code = clean_country_code(&row.text());
            if code.is_some() {
                row.remove_css_class("error");
            } else {
                row.add_css_class("error");
            }
            if let Some(code) = code {
                if !syncing.get() {
                    syncing.set(true);
                    country_row.set_selected(country_position(&code) as u32);
                    syncing.set(false);
                }
                apply(&|c| c.default_country_code = code.clone());
            }
        }
    });
    dialog
}

/// A row that shows a value with a button that copies it.
fn copy_row(title: &str) -> adw::ActionRow {
    let row = adw::ActionRow::new();
    row.set_title(title);
    row.add_css_class("property");
    row.set_subtitle_selectable(true);
    let button = gtk::Button::from_icon_name("edit-copy-symbolic");
    button.set_valign(gtk::Align::Center);
    button.add_css_class("flat");
    button.set_tooltip_text(Some(&gettext("Copy")));
    button.connect_clicked({
        let row = row.clone();
        move |button| {
            button
                .clipboard()
                .set_text(&row.subtitle().unwrap_or_default());
            if let Some(dialog) = button
                .ancestor(adw::PreferencesDialog::static_type())
                .and_downcast::<adw::PreferencesDialog>()
            {
                dialog.add_toast(adw::Toast::new(&gettext("Copied")));
            }
        }
    });
    row.add_suffix(&button);
    row
}

/// Makes `contactsd`, which serves the birthday calendar and the address book, start at every login
/// and run now (`systemctl --user enable --now`). Calendar fetches the birthdays
/// on its own schedule, so the service must not wait for a D-Bus call.
fn start_service_at_login() {
    let launcher = gtk::gio::SubprocessLauncher::new(gtk::gio::SubprocessFlags::STDOUT_SILENCE);
    match launcher.spawn(&[
        std::ffi::OsStr::new("systemctl"),
        std::ffi::OsStr::new("--user"),
        std::ffi::OsStr::new("enable"),
        std::ffi::OsStr::new("--now"),
        std::ffi::OsStr::new("contactsd.service"),
    ]) {
        Ok(process) => process.wait_check_async(None::<&gtk::gio::Cancellable>, |result| {
            if let Err(err) = result {
                tracing::warn!("systemctl --user enable --now contactsd.service: {err}");
            }
        }),
        Err(err) => tracing::warn!("cannot run systemctl: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn country_codes() {
        assert_eq!(country_position("49"), 0);
        assert_eq!(country_position("43"), 1);
        assert_eq!(country_position("1"), COUNTRIES.len());
        assert_eq!(clean_country_code("49"), Some("49".into()));
        assert_eq!(clean_country_code(" +43 "), Some("43".into()));
        assert_eq!(clean_country_code("0041"), Some("41".into()));
        assert_eq!(clean_country_code("1"), Some("1".into()));
        assert_eq!(clean_country_code(""), None);
        assert_eq!(clean_country_code("4a"), None);
        assert_eq!(clean_country_code("12345"), None);
        // config.toml accepts at most 3 digits, so the dialog must too.
        assert_eq!(clean_country_code("1234"), None);
        assert_eq!(clean_country_code("0"), None);
    }
}
