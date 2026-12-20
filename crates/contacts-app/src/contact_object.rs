//! `ContactObject`: a GObject wrapper around [`contacts_core::Contact`] for list models.

use contacts_core::{Config, Contact};
use gtk::glib;
use gtk::glib::subclass::prelude::*;

mod imp {
    use super::*;
    use gtk::glib::prelude::*;
    use gtk::glib::subclass::prelude::DerivedObjectProperties;
    use std::cell::RefCell;

    #[derive(Default, glib::Properties)]
    #[properties(wrapper_type = super::ContactObject)]
    pub struct ContactObject {
        /// The contact's UID.
        #[property(get)]
        pub uid: RefCell<String>,
        /// The name shown in the list and on the card.
        #[property(get)]
        pub display_name: RefCell<String>,
        /// Pango markup for the list row.
        #[property(get)]
        pub markup: RefCell<String>,
        /// The key the list is sorted by.
        #[property(get)]
        pub sort_key: RefCell<String>,
        /// The letter header the contact is listed under ("A" … "Z", "#").
        #[property(get)]
        pub section: RefCell<String>,
        /// Whether this is the user's own card.
        #[property(get)]
        pub is_me: std::cell::Cell<bool>,
        pub contact: RefCell<Contact>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ContactObject {
        const NAME: &'static str = "ContactsContactObject";
        type Type = super::ContactObject;
    }

    #[glib::derived_properties]
    impl ObjectImpl for ContactObject {}
}

glib::wrapper! {
    /// A contact in the window's list store.
    pub struct ContactObject(ObjectSubclass<imp::ContactObject>);
}

impl ContactObject {
    /// Wraps a contact, computing the list properties from the config.
    pub fn new(contact: Contact, config: &Config) -> Self {
        let object: Self = glib::Object::new();
        object.set_contact(contact, config);
        object
    }

    /// Replaces the contact and notifies every list property that changed.
    pub fn set_contact(&self, contact: Contact, config: &Config) {
        use gtk::glib::prelude::*;
        let imp = self.imp();
        let set = |cell: &std::cell::RefCell<String>, value: String, name: &str| {
            if *cell.borrow() != value {
                cell.replace(value);
                self.notify(name);
            }
        };
        set(&imp.uid, contact.uid.clone(), "uid");
        set(
            &imp.display_name,
            contact.display_name(config),
            "display-name",
        );
        set(
            &imp.markup,
            crate::card::list_markup(&contact, config),
            "markup",
        );
        set(
            &imp.sort_key,
            // GObject strings can't hold NUL, which the core uses as field separator;
            // U+0001 sorts the same way against any text.
            contacts_core::sort_key(&contact, config).replace('\0', "\u{1}"),
            "sort-key",
        );
        set(
            &imp.section,
            contacts_core::section_letter(&contact, config).to_string(),
            "section",
        );
        let is_me = config.me_uid.as_deref() == Some(contact.uid.as_str());
        if imp.is_me.get() != is_me {
            imp.is_me.set(is_me);
            self.notify("is-me");
        }
        imp.contact.replace(contact);
    }

    /// A copy of the wrapped contact.
    pub fn contact(&self) -> Contact {
        self.imp().contact.borrow().clone()
    }

    /// Runs `f` on the wrapped contact without copying it.
    pub fn with_contact<R>(&self, f: impl FnOnce(&Contact) -> R) -> R {
        f(&self.imp().contact.borrow())
    }
}
