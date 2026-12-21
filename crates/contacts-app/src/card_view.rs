//! Turns a [`Card`] into widgets for the card pane.

use crate::card::{Card, CardRow, RowAction, RowButtonKind};
use adw::prelude::*;
use contacts_core::Photo;
use gettextrs::gettext;
use gtk::{gdk, gio, glib};

/// Size of the avatar at the top of the card.
const AVATAR_SIZE: i32 = 96;

/// Replaces the content of `card_box` with the widgets for `card`; `avatar_hook`
/// can add behaviour to the avatar (dragging the contact out).
pub fn fill_card(
    card_box: &gtk::Box,
    card: &Card,
    photo: Option<&Photo>,
    avatar_hook: impl FnOnce(&adw::Avatar),
) {
    while let Some(child) = card_box.first_child() {
        card_box.remove(&child);
    }
    card_box.append(&header(card, photo, avatar_hook));
    card_box.append(&quick_actions(card));
    for section in &card.sections {
        let group = adw::PreferencesGroup::new();
        group.set_widget_name(section.id);
        for row in &section.rows {
            group.add(&row_widget(row));
        }
        card_box.append(&group);
    }
}

fn header(
    card: &Card,
    photo: Option<&Photo>,
    avatar_hook: impl FnOnce(&adw::Avatar),
) -> gtk::Widget {
    let header = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let avatar = adw::Avatar::new(AVATAR_SIZE, Some(&card.title), true);
    if let Some(photo) = photo {
        match gdk::Texture::from_bytes(&glib::Bytes::from(&photo.bytes)) {
            Ok(texture) => avatar.set_custom_image(Some(&texture)),
            Err(err) => tracing::warn!("cannot decode contact photo: {err}"),
        }
    }
    avatar.set_tooltip_text(Some(&gettext(
        "Drag to export this contact as a vCard file",
    )));
    avatar_hook(&avatar);
    header.append(&avatar);

    if card.is_me {
        let tag = gtk::Label::new(Some(&gettext("My Card")));
        tag.set_halign(gtk::Align::Center);
        tag.add_css_class("my-card-tag");
        header.append(&tag);
    }

    let name = gtk::Label::new(Some(&card.title));
    name.set_wrap(true);
    name.set_justify(gtk::Justification::Center);
    name.set_selectable(true);
    name.add_css_class("title-1");
    name.add_css_class("card-name");
    header.append(&name);

    if !card.nickname.is_empty() {
        // Translators: a nickname shown in quotes under the name.
        let nickname = gtk::Label::new(Some(&gettext("“{}”").replace("{}", &card.nickname)));
        nickname.add_css_class("dim-label");
        header.append(&nickname);
    }
    if !card.subtitle.is_empty() {
        let subtitle = gtk::Label::new(Some(&card.subtitle));
        subtitle.set_wrap(true);
        subtitle.set_justify(gtk::Justification::Center);
        subtitle.set_selectable(true);
        subtitle.add_css_class("dim-label");
        header.append(&subtitle);
    }
    header.upcast()
}

fn quick_actions(card: &Card) -> gtk::Widget {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 24);
    row.set_halign(gtk::Align::Center);
    row.append(&quick_button(
        "call-start-symbolic",
        &gettext("call"),
        card.call_uri.clone(),
        None,
    ));
    row.append(&quick_button(
        "mail-unread-symbolic",
        &gettext("mail"),
        card.mail_uri.clone(),
        None,
    ));
    row.append(&quick_button(
        "edit-copy-symbolic",
        &gettext("copy"),
        None,
        Some(card.copy_text.clone()),
    ));
    row.upcast()
}

fn quick_button(icon: &str, label: &str, uri: Option<String>, copy: Option<String>) -> gtk::Widget {
    let column = gtk::Box::new(gtk::Orientation::Vertical, 4);
    column.add_css_class("quick-action");
    let button = gtk::Button::from_icon_name(icon);
    button.add_css_class("circular");
    button.add_css_class("suggested-action");
    button.set_halign(gtk::Align::Center);
    button.set_tooltip_text(Some(label));
    button.update_property(&[gtk::accessible::Property::Label(label)]);
    button.set_sensitive(uri.is_some() || copy.is_some());
    button.connect_clicked(move |button| {
        if let Some(uri) = &uri {
            launch_uri(button, uri);
        }
        if let Some(text) = &copy {
            copy_text(button, text);
        }
    });
    column.append(&button);
    let text = gtk::Label::new(Some(label));
    text.add_css_class("caption");
    column.append(&text);
    column.upcast()
}

fn row_widget(row: &CardRow) -> gtk::Widget {
    let widget = adw::ActionRow::new();
    widget.set_use_markup(false);
    widget.set_title(&row.label);
    widget.set_subtitle(&row.value);
    widget.set_subtitle_lines(0);
    widget.set_subtitle_selectable(true);
    // Label small on top, value prominent, like Apple's card.
    widget.add_css_class("property");

    if let RowAction::Open(uri) = &row.action {
        widget.set_activatable(true);
        let uri = uri.clone();
        widget.connect_activated(move |w| launch_uri(w, &uri));
    }
    if let Some(extra) = &row.button {
        let (icon, tip, name) = match extra.kind {
            RowButtonKind::Call => ("call-start-symbolic", gettext("Call"), "row-call"),
            RowButtonKind::Mail => ("mail-unread-symbolic", gettext("Send Email"), "row-mail"),
            RowButtonKind::Web => (
                // Ships with libadwaita, so it shows in every icon theme.
                "adw-external-link-symbolic",
                gettext("Open in Browser"),
                "row-web",
            ),
            RowButtonKind::Map => ("mark-location-symbolic", gettext("Show on Map"), "row-map"),
        };
        let button = gtk::Button::from_icon_name(icon);
        button.set_widget_name(name);
        button.set_valign(gtk::Align::Center);
        button.add_css_class("flat");
        button.set_tooltip_text(Some(&tip));
        button.update_property(&[gtk::accessible::Property::Label(&tip)]);
        let uri = extra.uri.clone();
        button.connect_clicked(move |b| launch_uri(b, &uri));
        widget.add_suffix(&button);
    }
    let copy = gtk::Button::from_icon_name("edit-copy-symbolic");
    copy.set_valign(gtk::Align::Center);
    copy.add_css_class("flat");
    let tip = gettext("Copy");
    copy.set_tooltip_text(Some(&tip));
    copy.update_property(&[gtk::accessible::Property::Label(&tip)]);
    let text = row.copy_text.clone();
    copy.connect_clicked(move |b| copy_text(b, &text));
    widget.add_suffix(&copy);
    widget.upcast()
}

/// Opens a URI with the desktop's handler (phone app, mail client, browser).
pub fn launch_uri(widget: &impl IsA<gtk::Widget>, uri: &str) {
    let parent = widget.root().and_downcast::<gtk::Window>();
    let launcher = gtk::UriLauncher::new(uri);
    let overlay = toast_overlay(widget);
    let uri = uri.to_owned();
    launcher.launch(parent.as_ref(), gio::Cancellable::NONE, move |result| {
        if let Err(err) = result {
            tracing::warn!("cannot open {uri}: {err}");
            if let Some(overlay) = &overlay {
                overlay.add_toast(adw::Toast::new(&gettext("No app found to open this link")));
            }
        }
    });
}

fn copy_text(widget: &impl IsA<gtk::Widget>, text: &str) {
    widget.clipboard().set_text(text);
    if let Some(overlay) = toast_overlay(widget) {
        overlay.add_toast(adw::Toast::new(&gettext("Copied to clipboard")));
    }
}

fn toast_overlay(widget: &impl IsA<gtk::Widget>) -> Option<adw::ToastOverlay> {
    widget
        .ancestor(adw::ToastOverlay::static_type())
        .and_downcast::<adw::ToastOverlay>()
}
