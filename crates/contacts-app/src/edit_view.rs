//! The card's edit mode: inline editors for every field of a [`ContactDraft`].
//!
//! The editing rules (labels, validation, what is kept) live in
//! `contacts_core::draft`; this module only builds widgets that change the draft.
//! Adding or removing a field rebuilds the whole form, which is cheap at this size.

use crate::card::label_text;
use adw::prelude::*;
use contacts_core::{
    days_in_month, label_choices, normalize_photo, phone_warning, ContactDraft, DisplayOrder,
    FieldKind, Kind, Label, PartialDate, Photo,
};
use gettextrs::gettext;
use gtk::{gdk, gio, glib};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// Size of the avatar at the top of the form.
const AVATAR_SIZE: i32 = 96;
/// Name of the action group the form installs on its container.
const ACTION_GROUP: &str = "editor";

/// Optional name fields, behind the "Add Field" menu unless they have a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NameField {
    Prefix,
    Middle,
    Suffix,
    Nickname,
}

impl NameField {
    const ALL: [NameField; 4] = [
        NameField::Prefix,
        NameField::Middle,
        NameField::Suffix,
        NameField::Nickname,
    ];

    fn id(self) -> &'static str {
        match self {
            NameField::Prefix => "prefix",
            NameField::Middle => "middle",
            NameField::Suffix => "suffix",
            NameField::Nickname => "nickname",
        }
    }

    fn title(self) -> String {
        match self {
            NameField::Prefix => gettext("Prefix"),
            NameField::Middle => gettext("Middle Name"),
            NameField::Suffix => gettext("Suffix"),
            NameField::Nickname => gettext("Nickname"),
        }
    }

    fn value(self, draft: &ContactDraft) -> &str {
        match self {
            NameField::Prefix => &draft.name.prefix,
            NameField::Middle => &draft.name.middle,
            NameField::Suffix => &draft.name.suffix,
            NameField::Nickname => &draft.nickname,
        }
    }

    fn set(self, draft: &mut ContactDraft, value: String) {
        match self {
            NameField::Prefix => draft.name.prefix = value,
            NameField::Middle => draft.name.middle = value,
            NameField::Suffix => draft.name.suffix = value,
            NameField::Nickname => draft.nickname = value,
        }
    }
}

/// Which entry gets the keyboard focus after the form is rebuilt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Focus {
    Given,
    Name(NameField),
    Field(FieldKind, usize),
}

struct Inner {
    draft: RefCell<ContactDraft>,
    container: gtk::Box,
    country_code: String,
    order: DisplayOrder,
    /// Optional name fields the user asked for (shown even while empty).
    shown: RefCell<Vec<NameField>>,
    focus: Cell<Option<Focus>>,
    /// The widget to focus after the next rebuild.
    focus_widget: RefCell<Option<gtk::Widget>>,
    avatar: RefCell<Option<adw::Avatar>>,
    remove_photo: gio::SimpleAction,
    on_change: Box<dyn Fn()>,
}

/// The edit form shown in the card pane.
pub struct Editor {
    inner: Rc<Inner>,
}

impl Editor {
    /// Builds the form for `draft` inside `container` (replacing its children).
    /// `on_change` runs after every edit, e.g. to update the Done button.
    pub fn new(
        container: &gtk::Box,
        draft: ContactDraft,
        country_code: &str,
        order: DisplayOrder,
        on_change: impl Fn() + 'static,
    ) -> Self {
        let inner = Rc::new(Inner {
            draft: RefCell::new(draft),
            container: container.clone(),
            country_code: country_code.to_owned(),
            order,
            shown: RefCell::new(Vec::new()),
            focus: Cell::new(Some(Focus::Given)),
            focus_widget: RefCell::new(None),
            avatar: RefCell::new(None),
            remove_photo: gio::SimpleAction::new("remove-photo", None),
            on_change: Box::new(on_change),
        });
        install_actions(&inner);
        rebuild(&inner);
        Self { inner }
    }

    /// A copy of the draft as edited so far.
    pub fn draft(&self) -> ContactDraft {
        self.inner.draft.borrow().clone()
    }

    /// Whether the draft is a new contact that was never saved.
    pub fn is_new(&self) -> bool {
        self.inner.draft.borrow().is_new()
    }

    /// Changes the draft from code (used by the smoke test), then rebuilds the form.
    pub fn update(&self, f: impl FnOnce(&mut ContactDraft)) {
        f(&mut self.inner.draft.borrow_mut());
        rebuild(&self.inner);
        (self.inner.on_change)();
    }

    /// Focuses the first name entry.
    pub fn focus_first(&self) {
        if let Some(widget) = self.inner.focus_widget.borrow().as_ref() {
            widget.grab_focus();
        }
    }
}

impl Drop for Editor {
    fn drop(&mut self) {
        self.inner
            .container
            .insert_action_group(ACTION_GROUP, None::<&gio::ActionGroup>);
    }
}

fn install_actions(inner: &Rc<Inner>) {
    let group = gio::SimpleActionGroup::new();
    let weak = Rc::downgrade(inner);
    let choose = gio::SimpleAction::new("choose-photo", None);
    choose.connect_activate(glib::clone!(
        #[strong]
        weak,
        move |_, _| {
            if let Some(inner) = weak.upgrade() {
                choose_photo(&inner);
            }
        }
    ));
    inner.remove_photo.connect_activate(glib::clone!(
        #[strong]
        weak,
        move |_, _| {
            if let Some(inner) = weak.upgrade() {
                set_photo(&inner, None);
            }
        }
    ));
    let show_field = gio::SimpleAction::new("show-field", Some(glib::VariantTy::STRING));
    show_field.connect_activate(move |_, param| {
        let Some(inner) = weak.upgrade() else {
            return;
        };
        let Some(id) = param.and_then(|p| p.get::<String>()) else {
            return;
        };
        if let Some(field) = NameField::ALL.into_iter().find(|f| f.id() == id) {
            inner.shown.borrow_mut().push(field);
            inner.focus.set(Some(Focus::Name(field)));
            rebuild(&inner);
        }
    });
    group.add_action(&choose);
    group.add_action(&inner.remove_photo);
    group.add_action(&show_field);
    inner
        .container
        .insert_action_group(ACTION_GROUP, Some(&group));
}

/// Changes the draft and tells the window.
fn edit(inner: &Inner, f: impl FnOnce(&mut ContactDraft)) {
    f(&mut inner.draft.borrow_mut());
    (inner.on_change)();
}

/// Rebuilds the form from the draft, then focuses the requested entry.
fn rebuild(inner: &Rc<Inner>) {
    let container = &inner.container;
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
    inner.focus_widget.replace(None);
    container.append(&header(inner));
    container.append(&name_group(inner));
    for kind in [FieldKind::Phone, FieldKind::Email, FieldKind::Url] {
        container.append(&text_group(inner, kind));
    }
    address_groups(inner);
    container.append(&dates_group(inner));
    container.append(&note_group(inner));
    if !inner.draft.borrow().is_new() {
        container.append(&delete_button());
    }

    if let Some(widget) = inner.focus_widget.borrow().clone() {
        glib::idle_add_local_once(move || {
            widget.grab_focus();
        });
    }
}

/// Remembers `widget` as the one to focus if it is the requested target.
fn offer_focus(inner: &Inner, target: Focus, widget: &impl IsA<gtk::Widget>) {
    if inner.focus.get() == Some(target) {
        inner.focus_widget.replace(Some(widget.clone().upcast()));
        inner.focus.set(Some(Focus::Given));
    }
}

fn avatar_text(draft: &ContactDraft, order: DisplayOrder) -> String {
    draft.to_contact(order).composed_name(order)
}

fn header(inner: &Rc<Inner>) -> gtk::Widget {
    let draft = inner.draft.borrow();
    let text = avatar_text(&draft, inner.order);
    let avatar = adw::Avatar::new(AVATAR_SIZE, Some(&text), true);
    set_avatar_photo(&avatar, draft.photo.as_ref());
    inner.remove_photo.set_enabled(draft.photo.is_some());
    inner.avatar.replace(Some(avatar.clone()));

    let menu = gio::Menu::new();
    menu.append(Some(&gettext("Choose Photo…")), Some("editor.choose-photo"));
    menu.append(Some(&gettext("Remove Photo")), Some("editor.remove-photo"));
    let button = gtk::MenuButton::new();
    button.set_child(Some(&avatar));
    button.set_menu_model(Some(&menu));
    button.set_halign(gtk::Align::Center);
    button.add_css_class("flat");
    button.add_css_class("circular");
    button.add_css_class("avatar-button");
    let tip = gettext("Change photo (or drop an image here)");
    button.set_tooltip_text(Some(&tip));
    button.update_property(&[gtk::accessible::Property::Label(&gettext("Photo"))]);

    // Dropping an image file on the avatar sets it as the photo.
    let drop = gtk::DropTarget::new(gio::File::static_type(), gdk::DragAction::COPY);
    let weak = Rc::downgrade(inner);
    drop.connect_drop(move |_, value, _, _| {
        let (Some(inner), Ok(file)) = (weak.upgrade(), value.get::<gio::File>()) else {
            return false;
        };
        load_photo_file(&inner, &file);
        true
    });
    button.add_controller(drop);

    let column = gtk::Box::new(gtk::Orientation::Vertical, 6);
    column.append(&button);
    let hint = gtk::Label::new(Some(&gettext("edit photo")));
    hint.add_css_class("caption");
    hint.add_css_class("dim-label");
    column.append(&hint);
    column.upcast()
}

fn set_avatar_photo(avatar: &adw::Avatar, photo: Option<&Photo>) {
    let texture = photo.and_then(|p| {
        gdk::Texture::from_bytes(&glib::Bytes::from(&p.bytes))
            .map_err(|err| tracing::warn!("cannot decode contact photo: {err}"))
            .ok()
    });
    avatar.set_custom_image(texture.as_ref());
}

fn set_photo(inner: &Inner, photo: Option<Photo>) {
    if let Some(avatar) = inner.avatar.borrow().as_ref() {
        set_avatar_photo(avatar, photo.as_ref());
    }
    inner.remove_photo.set_enabled(photo.is_some());
    edit(inner, |d| d.photo = photo);
}

fn choose_photo(inner: &Rc<Inner>) {
    let filter = gtk::FileFilter::new();
    filter.set_name(Some(&gettext("Images (JPEG, PNG)")));
    filter.add_mime_type("image/jpeg");
    filter.add_mime_type("image/png");
    let filters = gio::ListStore::new::<gtk::FileFilter>();
    filters.append(&filter);
    let dialog = gtk::FileDialog::builder()
        .title(gettext("Choose Photo"))
        .modal(true)
        .filters(&filters)
        .default_filter(&filter)
        .build();
    let parent = inner.container.root().and_downcast::<gtk::Window>();
    let weak = Rc::downgrade(inner);
    dialog.open(parent.as_ref(), gio::Cancellable::NONE, move |result| {
        let Some(inner) = weak.upgrade() else {
            return;
        };
        match result {
            Ok(file) => load_photo_file(&inner, &file),
            Err(err) if err.matches(gtk::DialogError::Dismissed) => {}
            Err(err) => tracing::warn!("photo chooser failed: {err}"),
        }
    });
}

fn load_photo_file(inner: &Rc<Inner>, file: &gio::File) {
    let weak: Weak<Inner> = Rc::downgrade(inner);
    file.load_contents_async(gio::Cancellable::NONE, move |result| {
        let Some(inner) = weak.upgrade() else {
            return;
        };
        let photo = result
            .map_err(|err| err.to_string())
            .and_then(|(bytes, _)| normalize_photo(&bytes).map_err(|err| err.to_string()));
        match photo {
            Ok(photo) => set_photo(&inner, Some(photo)),
            Err(err) => {
                tracing::warn!("cannot use the photo: {err}");
                toast(
                    &inner.container,
                    &gettext("This image cannot be used as a photo"),
                );
            }
        }
    });
}

fn toast(widget: &impl IsA<gtk::Widget>, text: &str) {
    if let Some(overlay) = widget
        .ancestor(adw::ToastOverlay::static_type())
        .and_downcast::<adw::ToastOverlay>()
    {
        overlay.add_toast(adw::Toast::new(text));
    }
}

/// An entry row bound to one text of the draft.
fn entry_row(
    inner: &Rc<Inner>,
    title: &str,
    value: &str,
    set: impl Fn(&mut ContactDraft, String) + 'static,
) -> adw::EntryRow {
    let row = adw::EntryRow::new();
    row.set_title(title);
    row.set_text(value);
    let weak = Rc::downgrade(inner);
    row.connect_changed(move |row| {
        if let Some(inner) = weak.upgrade() {
            let text = row.text().to_string();
            edit(&inner, |d| set(d, text));
            update_avatar_text(&inner);
        }
    });
    row
}

fn update_avatar_text(inner: &Inner) {
    if let Some(avatar) = inner.avatar.borrow().as_ref() {
        avatar.set_text(Some(&avatar_text(&inner.draft.borrow(), inner.order)));
    }
}

fn name_group(inner: &Rc<Inner>) -> gtk::Widget {
    let group = adw::PreferencesGroup::new();
    group.set_widget_name("edit-name");
    let draft = inner.draft.borrow().clone();
    let shown = |field: NameField| {
        !field.value(&draft).trim().is_empty() || inner.shown.borrow().contains(&field)
    };
    let optional = |group: &adw::PreferencesGroup, field: NameField| {
        if shown(field) {
            let row = entry_row(inner, &field.title(), field.value(&draft), move |d, v| {
                field.set(d, v)
            });
            offer_focus(inner, Focus::Name(field), &row);
            group.add(&row);
        }
    };

    optional(&group, NameField::Prefix);
    let given = entry_row(inner, &gettext("First Name"), &draft.name.given, |d, v| {
        d.name.given = v
    });
    offer_focus(inner, Focus::Given, &given);
    group.add(&given);
    optional(&group, NameField::Middle);
    group.add(&entry_row(
        inner,
        &gettext("Last Name"),
        &draft.name.family,
        |d, v| d.name.family = v,
    ));
    optional(&group, NameField::Suffix);
    optional(&group, NameField::Nickname);
    group.add(&entry_row(
        inner,
        &gettext("Company"),
        &draft.organization,
        |d, v| d.organization = v,
    ));
    group.add(&entry_row(
        inner,
        &gettext("Department"),
        &draft.department,
        |d, v| d.department = v,
    ));
    group.add(&entry_row(
        inner,
        &gettext("Job Title"),
        &draft.job_title,
        |d, v| d.job_title = v,
    ));

    let company = adw::SwitchRow::new();
    company.set_title(&gettext("Company Card"));
    company.set_subtitle(&gettext("Show the company name instead of the person"));
    company.set_active(draft.kind == Kind::Organization);
    let weak = Rc::downgrade(inner);
    company.connect_active_notify(move |row| {
        if let Some(inner) = weak.upgrade() {
            let kind = if row.is_active() {
                Kind::Organization
            } else {
                Kind::Person
            };
            edit(&inner, |d| d.kind = kind);
        }
    });
    group.add(&company);

    // "Add Field" menu with the optional name fields that are hidden.
    let menu = gio::Menu::new();
    for field in NameField::ALL {
        if !shown(field) {
            let item = gio::MenuItem::new(Some(&field.title()), None);
            item.set_action_and_target_value(
                Some("editor.show-field"),
                Some(&field.id().to_variant()),
            );
            menu.append_item(&item);
        }
    }
    if menu.n_items() > 0 {
        let add = gtk::MenuButton::new();
        add.set_icon_name("list-add-symbolic");
        add.set_menu_model(Some(&menu));
        add.add_css_class("flat");
        add.set_valign(gtk::Align::Center);
        let tip = gettext("Add Field");
        add.set_tooltip_text(Some(&tip));
        add.update_property(&[gtk::accessible::Property::Label(&tip)]);
        group.set_header_suffix(Some(&add));
    }
    group.set_title(&gettext("Name"));
    group.upcast()
}

fn kind_texts(kind: FieldKind) -> (String, String) {
    match kind {
        FieldKind::Phone => (gettext("Phone"), gettext("add phone")),
        FieldKind::Email => (gettext("Email"), gettext("add email")),
        FieldKind::Url => (gettext("URL"), gettext("add URL")),
        FieldKind::Address => (gettext("Address"), gettext("add address")),
        FieldKind::Date => (gettext("Dates"), gettext("add date")),
    }
}

fn text_list(
    draft: &mut ContactDraft,
    kind: FieldKind,
) -> &mut Vec<contacts_core::Labeled<String>> {
    match kind {
        FieldKind::Email => &mut draft.emails,
        FieldKind::Url => &mut draft.urls,
        _ => &mut draft.phones,
    }
}

/// Phones, emails or URLs: one entry row per value, then an "add …" row.
fn text_group(inner: &Rc<Inner>, kind: FieldKind) -> gtk::Widget {
    let (title, add_text) = kind_texts(kind);
    let group = adw::PreferencesGroup::new();
    group.set_title(&title);
    group.set_widget_name(match kind {
        FieldKind::Email => "edit-emails",
        FieldKind::Url => "edit-urls",
        _ => "edit-phones",
    });
    let values: Vec<String> = text_list(&mut inner.draft.borrow_mut(), kind)
        .iter()
        .map(|f| f.value.clone())
        .collect();
    for (index, value) in values.iter().enumerate() {
        let row = adw::EntryRow::new();
        row.set_title(&title);
        row.set_text(value);
        row.set_input_purpose(match kind {
            FieldKind::Phone => gtk::InputPurpose::Phone,
            FieldKind::Email => gtk::InputPurpose::Email,
            _ => gtk::InputPurpose::Url,
        });
        row.add_prefix(&label_dropdown(inner, kind, index));

        let warning = gtk::Image::from_icon_name("dialog-warning-symbolic");
        warning.add_css_class("warning");
        let tip = gettext("This number cannot be matched to incoming calls");
        warning.set_tooltip_text(Some(&tip));
        warning.update_property(&[gtk::accessible::Property::Label(&tip)]);
        warning.set_visible(kind == FieldKind::Phone && phone_warning(value, &inner.country_code));
        row.add_suffix(&warning);
        row.add_suffix(&remove_button(inner, kind, index));

        let weak = Rc::downgrade(inner);
        row.connect_changed(move |row| {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            let text = row.text().to_string();
            if kind == FieldKind::Phone {
                warning.set_visible(phone_warning(&text, &inner.country_code));
            }
            edit(&inner, |d| {
                if let Some(field) = text_list(d, kind).get_mut(index) {
                    field.value = text;
                }
            });
        });
        offer_focus(inner, Focus::Field(kind, index), &row);
        group.add(&row);
    }
    group.add(&add_row(inner, kind, &add_text));
    group.upcast()
}

fn add_row(inner: &Rc<Inner>, kind: FieldKind, text: &str) -> adw::ActionRow {
    let row = adw::ActionRow::new();
    row.set_title(text);
    row.set_activatable(true);
    row.add_css_class("add-field-row");
    let icon = gtk::Image::from_icon_name("list-add-symbolic");
    icon.add_css_class("success");
    row.add_prefix(&icon);
    let weak = Rc::downgrade(inner);
    row.connect_activated(move |_| {
        if let Some(inner) = weak.upgrade() {
            let index = inner.draft.borrow_mut().add(kind);
            (inner.on_change)();
            inner.focus.set(Some(Focus::Field(kind, index)));
            rebuild(&inner);
        }
    });
    row
}

fn remove_button(inner: &Rc<Inner>, kind: FieldKind, index: usize) -> gtk::Button {
    let button = gtk::Button::from_icon_name("list-remove-symbolic");
    button.set_valign(gtk::Align::Center);
    button.add_css_class("flat");
    button.add_css_class("circular");
    button.add_css_class("error");
    let tip = gettext("Remove");
    button.set_tooltip_text(Some(&tip));
    button.update_property(&[gtk::accessible::Property::Label(&tip)]);
    let weak = Rc::downgrade(inner);
    button.connect_clicked(move |_| {
        if let Some(inner) = weak.upgrade() {
            inner.draft.borrow_mut().remove(kind, index);
            (inner.on_change)();
            rebuild(&inner);
        }
    });
    button
}

/// The label picker of a field: the labels for its kind, the current custom label,
/// and "Custom…", which asks for a text.
fn label_dropdown(inner: &Rc<Inner>, kind: FieldKind, index: usize) -> gtk::DropDown {
    let mut choices = label_choices(kind);
    let current = inner
        .draft
        .borrow()
        .label(kind, index)
        .cloned()
        .unwrap_or_default();
    if !choices.contains(&current) {
        choices.push(current.clone());
    }
    let mut names: Vec<String> = choices.iter().map(label_text).collect();
    names.push(gettext("Custom…"));
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let dropdown = gtk::DropDown::from_strings(&names);
    dropdown.set_valign(gtk::Align::Center);
    dropdown.add_css_class("flat");
    dropdown.add_css_class("label-dropdown");
    dropdown.update_property(&[gtk::accessible::Property::Label(&gettext("Label"))]);
    let selected = choices.iter().position(|l| *l == current).unwrap_or(0);
    dropdown.set_selected(selected as u32);

    let custom_index = choices.len() as u32;
    let previous = Rc::new(Cell::new(selected as u32));
    let weak = Rc::downgrade(inner);
    dropdown.connect_selected_notify(move |dropdown| {
        let Some(inner) = weak.upgrade() else {
            return;
        };
        let chosen = dropdown.selected();
        if chosen == previous.get() {
            return;
        }
        if chosen == custom_index {
            ask_custom_label(&inner, dropdown, kind, index, previous.clone());
        } else if let Some(label) = choices.get(chosen as usize) {
            previous.set(chosen);
            let label = label.clone();
            edit(&inner, |d| d.set_label(kind, index, label));
        }
    });
    dropdown
}

fn ask_custom_label(
    inner: &Rc<Inner>,
    dropdown: &gtk::DropDown,
    kind: FieldKind,
    index: usize,
    previous: Rc<Cell<u32>>,
) {
    let dialog = adw::AlertDialog::new(Some(&gettext("Custom Label")), None);
    let entry = gtk::Entry::new();
    entry.set_activates_default(true);
    entry.set_placeholder_text(Some(&gettext("e.g. holiday home")));
    if let Some(Label::Custom(text)) = inner.draft.borrow().label(kind, index) {
        if !text.starts_with("_$!<") {
            entry.set_text(text);
        }
    }
    dialog.set_extra_child(Some(&entry));
    dialog.add_responses(&[
        ("cancel", &gettext("Cancel")),
        ("set", &gettext("Set Label")),
    ]);
    dialog.set_response_appearance("set", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("set"));
    dialog.set_close_response("cancel");
    let weak = Rc::downgrade(inner);
    let dropdown = dropdown.clone();
    dialog.connect_response(None, move |_, response| {
        let Some(inner) = weak.upgrade() else {
            return;
        };
        let text = entry.text().trim().to_owned();
        if response == "set" && !text.is_empty() {
            inner
                .draft
                .borrow_mut()
                .set_label(kind, index, Label::Custom(text));
            (inner.on_change)();
            rebuild(&inner);
        } else {
            // Back to the label that was selected before.
            dropdown.set_selected(previous.get());
        }
    });
    dialog.present(Some(&inner.container));
}

/// One boxed group per address (label and remove button in the group header), then
/// a group with the "add address" row.
fn address_groups(inner: &Rc<Inner>) {
    let (title, add_text) = kind_texts(FieldKind::Address);
    let addresses: Vec<contacts_core::Address> = inner
        .draft
        .borrow()
        .addresses
        .iter()
        .map(|a| a.value.clone())
        .collect();
    type Setter = fn(&mut contacts_core::Address, String);
    for (index, address) in addresses.iter().enumerate() {
        let group = adw::PreferencesGroup::new();
        group.set_title(&title);
        group.set_widget_name("edit-address");
        let suffix = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        suffix.append(&label_dropdown(inner, FieldKind::Address, index));
        suffix.append(&remove_button(inner, FieldKind::Address, index));
        group.set_header_suffix(Some(&suffix));
        let fields: [(String, &str, Setter); 6] = [
            (gettext("Street"), &address.street, |a, v| a.street = v),
            (gettext("Postal Code"), &address.postal_code, |a, v| {
                a.postal_code = v
            }),
            (gettext("City"), &address.locality, |a, v| a.locality = v),
            (gettext("Region"), &address.region, |a, v| a.region = v),
            (gettext("Country"), &address.country, |a, v| a.country = v),
            (gettext("PO Box"), &address.po_box, |a, v| a.po_box = v),
        ];
        for (position, (label, value, set)) in fields.into_iter().enumerate() {
            // The PO box only shows when it has a value (rare outside imports).
            if position == 5 && value.trim().is_empty() {
                continue;
            }
            let row = entry_row(inner, &label, value, move |d, v| {
                if let Some(a) = d.addresses.get_mut(index) {
                    set(&mut a.value, v);
                }
            });
            if position == 0 {
                offer_focus(inner, Focus::Field(FieldKind::Address, index), &row);
            }
            group.add(&row);
        }
        inner.container.append(&group);
    }
    let group = adw::PreferencesGroup::new();
    if addresses.is_empty() {
        group.set_title(&title);
    }
    group.add(&add_row(inner, FieldKind::Address, &add_text));
    inner.container.append(&group);
}

fn dates_group(inner: &Rc<Inner>) -> gtk::Widget {
    let (title, add_text) = kind_texts(FieldKind::Date);
    let group = adw::PreferencesGroup::new();
    group.set_title(&title);
    group.set_widget_name("edit-dates");
    let (birthday, dates) = {
        let draft = inner.draft.borrow();
        (draft.birthday, draft.dates.clone())
    };

    match birthday {
        Some(date) => {
            let row = adw::ActionRow::new();
            row.set_title(&gettext("birthday"));
            let weak = Rc::downgrade(inner);
            row.add_suffix(&date_picker(date, move |date| {
                if let Some(inner) = weak.upgrade() {
                    edit(&inner, |d| d.birthday = Some(date));
                }
            }));
            let remove = gtk::Button::from_icon_name("list-remove-symbolic");
            remove.set_valign(gtk::Align::Center);
            remove.add_css_class("flat");
            remove.add_css_class("circular");
            remove.add_css_class("error");
            let tip = gettext("Remove");
            remove.set_tooltip_text(Some(&tip));
            remove.update_property(&[gtk::accessible::Property::Label(&tip)]);
            let weak = Rc::downgrade(inner);
            remove.connect_clicked(move |_| {
                if let Some(inner) = weak.upgrade() {
                    edit(&inner, |d| d.birthday = None);
                    rebuild(&inner);
                }
            });
            row.add_suffix(&remove);
            group.add(&row);
        }
        None => {
            let row = adw::ActionRow::new();
            row.set_title(&gettext("add birthday"));
            row.set_activatable(true);
            row.add_css_class("add-field-row");
            let icon = gtk::Image::from_icon_name("list-add-symbolic");
            icon.add_css_class("success");
            row.add_prefix(&icon);
            let weak = Rc::downgrade(inner);
            row.connect_activated(move |_| {
                if let Some(inner) = weak.upgrade() {
                    edit(&inner, |d| {
                        d.birthday = Some(PartialDate {
                            year: None,
                            month: 1,
                            day: 1,
                        })
                    });
                    rebuild(&inner);
                }
            });
            group.add(&row);
        }
    }

    for (index, labeled) in dates.iter().enumerate() {
        let row = adw::ActionRow::new();
        row.add_prefix(&label_dropdown(inner, FieldKind::Date, index));
        let weak = Rc::downgrade(inner);
        row.add_suffix(&date_picker(labeled.value, move |date| {
            if let Some(inner) = weak.upgrade() {
                edit(&inner, |d| {
                    if let Some(field) = d.dates.get_mut(index) {
                        field.value = date;
                    }
                });
            }
        }));
        row.add_suffix(&remove_button(inner, FieldKind::Date, index));
        group.add(&row);
    }
    group.add(&add_row(inner, FieldKind::Date, &add_text));
    group.upcast()
}

/// A button showing the date; its popover has day, month and an optional year (an
/// empty year means "no year"). Compact enough for a phone-sized window.
fn date_picker(date: PartialDate, on_change: impl Fn(PartialDate) + 'static) -> gtk::Widget {
    let button = gtk::MenuButton::new();
    button.set_valign(gtk::Align::Center);
    button.set_label(&crate::card::format_date(&date));
    button.add_css_class("flat");
    button.add_css_class("date-picker");
    button.set_tooltip_text(Some(&gettext("Change date")));

    let grid = gtk::Grid::new();
    grid.set_row_spacing(6);
    grid.set_column_spacing(12);
    grid.set_margin_top(6);
    grid.set_margin_bottom(6);
    grid.set_margin_start(6);
    grid.set_margin_end(6);
    let caption = |text: &str| {
        let label = gtk::Label::new(Some(text));
        label.set_xalign(1.0);
        label.add_css_class("dim-label");
        label
    };

    let day = gtk::SpinButton::with_range(1.0, 31.0, 1.0);
    day.set_value(f64::from(date.day));
    day.set_numeric(true);
    day.update_property(&[gtk::accessible::Property::Label(&gettext("Day"))]);

    let months: Vec<String> = (1..=12).map(month_name).collect();
    let months: Vec<&str> = months.iter().map(String::as_str).collect();
    let month = gtk::DropDown::from_strings(&months);
    month.set_selected(u32::from(date.month.clamp(1, 12)) - 1);
    month.update_property(&[gtk::accessible::Property::Label(&gettext("Month"))]);

    let year = gtk::Entry::new();
    year.set_placeholder_text(Some(&gettext("no year")));
    year.set_width_chars(6);
    year.set_max_length(4);
    year.set_input_purpose(gtk::InputPurpose::Digits);
    year.set_tooltip_text(Some(&gettext("Leave empty for a date without year")));
    year.update_property(&[gtk::accessible::Property::Label(&gettext("Year"))]);
    if let Some(y) = date.year {
        year.set_text(&y.to_string());
    }

    grid.attach(&caption(&gettext("Day")), 0, 0, 1, 1);
    grid.attach(&day, 1, 0, 1, 1);
    grid.attach(&caption(&gettext("Month")), 0, 1, 1, 1);
    grid.attach(&month, 1, 1, 1, 1);
    grid.attach(&caption(&gettext("Year")), 0, 2, 1, 1);
    grid.attach(&year, 1, 2, 1, 1);
    let popover = gtk::Popover::new();
    popover.set_child(Some(&grid));
    button.set_popover(Some(&popover));

    let update = Rc::new(glib::clone!(
        #[weak]
        button,
        #[weak]
        day,
        #[weak]
        month,
        #[weak]
        year,
        move || {
            let year_value = year.text().trim().parse::<i32>().ok().filter(|y| *y > 0);
            year.remove_css_class("error");
            if !year.text().trim().is_empty() && year_value.is_none() {
                year.add_css_class("error");
            }
            let month_value = (month.selected().min(11) + 1) as u8;
            let max = days_in_month(month_value, year_value);
            if day.value() > f64::from(max) {
                day.set_value(f64::from(max));
            }
            let date = PartialDate {
                year: year_value,
                month: month_value,
                day: day.value().clamp(1.0, f64::from(max)) as u8,
            };
            button.set_label(&crate::card::format_date(&date));
            on_change(date);
        }
    ));
    let u = update.clone();
    day.connect_value_changed(move |_| u());
    let u = update.clone();
    month.connect_selected_notify(move |_| u());
    year.connect_changed(move |_| update());
    button.upcast()
}

/// The localized name of a month (1–12).
fn month_name(month: u32) -> String {
    glib::DateTime::from_local(2000, month as i32, 1, 12, 0, 0.0)
        .ok()
        .and_then(|dt| dt.format("%B").ok())
        .map(|s| s.to_string())
        .unwrap_or_else(|| month.to_string())
}

/// "Delete Contact" at the bottom of the form (not for a new, unsaved contact).
/// It runs `win.delete-editing`, which asks first, like the card menu's delete.
fn delete_button() -> gtk::Widget {
    let button = gtk::Button::with_label(&gettext("Delete Contact"));
    button.set_widget_name("edit-delete");
    button.set_action_name(Some("win.delete-editing"));
    button.set_halign(gtk::Align::Center);
    button.set_margin_top(12);
    button.add_css_class("pill");
    button.add_css_class("destructive-action");
    button.upcast()
}

fn note_group(inner: &Rc<Inner>) -> gtk::Widget {
    let group = adw::PreferencesGroup::new();
    group.set_title(&gettext("Note"));
    group.set_widget_name("edit-note");
    let view = gtk::TextView::new();
    view.set_wrap_mode(gtk::WrapMode::WordChar);
    view.set_top_margin(12);
    view.set_bottom_margin(12);
    view.set_left_margin(12);
    view.set_right_margin(12);
    view.set_accepts_tab(false);
    view.add_css_class("note-view");
    view.update_property(&[gtk::accessible::Property::Label(&gettext("Note"))]);
    view.buffer().set_text(&inner.draft.borrow().note);
    let weak = Rc::downgrade(inner);
    view.buffer().connect_changed(move |buffer| {
        if let Some(inner) = weak.upgrade() {
            let (start, end) = buffer.bounds();
            let text = buffer.text(&start, &end, false).to_string();
            edit(&inner, |d| d.note = text);
        }
    });
    let frame = gtk::Frame::new(None);
    frame.add_css_class("view");
    frame.set_child(Some(&view));
    frame.set_size_request(-1, 100);
    group.add(&frame);
    group.upcast()
}
