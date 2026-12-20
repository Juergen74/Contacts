//! The main window: groups sidebar, searchable contact list and the contact card.

use crate::card;
use crate::card_view;
use crate::contact_object::ContactObject;
use crate::state::WindowState;
use adw::prelude::*;
use adw::subclass::prelude::*;
use contacts_core::{Config, Contact, Paths, Query, Store};
use gettextrs::gettext;
use gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

/// How long file changes are collected before the store is reloaded.
const RELOAD_DEBOUNCE: Duration = Duration::from_millis(250);

mod imp {
    use super::*;

    #[derive(Default, gtk::CompositeTemplate)]
    #[template(file = "src/ui/window.blp")]
    pub struct ContactsWindow {
        #[template_child]
        pub toast_overlay: TemplateChild<adw::ToastOverlay>,
        #[template_child]
        pub outer_split: TemplateChild<adw::NavigationSplitView>,
        #[template_child]
        pub inner_split: TemplateChild<adw::NavigationSplitView>,
        #[template_child]
        pub groups_list: TemplateChild<gtk::ListBox>,
        #[template_child]
        pub all_contacts_row: TemplateChild<gtk::ListBoxRow>,
        #[template_child]
        pub all_count_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub search_entry: TemplateChild<gtk::SearchEntry>,
        #[template_child]
        pub list_stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub contact_list: TemplateChild<gtk::ListView>,
        #[template_child]
        pub store_error_page: TemplateChild<adw::StatusPage>,
        #[template_child]
        pub card_page: TemplateChild<adw::NavigationPage>,
        #[template_child]
        pub card_stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub card_scroller: TemplateChild<gtk::ScrolledWindow>,
        #[template_child]
        pub card_box: TemplateChild<gtk::Box>,

        pub contacts: RefCell<Option<gio::ListStore>>,
        pub sorter: RefCell<Option<gtk::Sorter>>,
        pub filter: RefCell<Option<gtk::CustomFilter>>,
        pub filtered: RefCell<Option<gtk::FilterListModel>>,
        pub selection: RefCell<Option<gtk::SingleSelection>>,
        pub query: Rc<RefCell<Option<Query>>>,
        pub config: RefCell<Config>,
        pub paths: RefCell<Option<Paths>>,
        pub store: RefCell<Option<Store>>,
        pub store_failed: Cell<bool>,
        pub monitor: RefCell<Option<gio::FileMonitor>>,
        pub reload_source: RefCell<Option<glib::SourceId>>,
        /// Set while the selection changes without a user click, so narrow layouts
        /// don't jump to the card.
        pub suppress_nav: Cell<bool>,
        /// The UID whose card is shown.
        pub shown_uid: RefCell<Option<String>>,
        /// Whether to remember the window size (off for the smoke test).
        pub save_state: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ContactsWindow {
        const NAME: &'static str = "ContactsWindow";
        type Type = super::ContactsWindow;
        type ParentType = adw::ApplicationWindow;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.install_action("win.search", None, |window, _, _| {
                window.focus_search();
            });
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for ContactsWindow {
        fn constructed(&self) {
            self.parent_constructed();
            self.obj().setup_list();
        }
    }

    impl WidgetImpl for ContactsWindow {}

    impl WindowImpl for ContactsWindow {
        fn close_request(&self) -> glib::Propagation {
            self.obj().save_window_state();
            self.parent_close_request()
        }
    }

    impl ApplicationWindowImpl for ContactsWindow {}
    impl AdwApplicationWindowImpl for ContactsWindow {}
}

glib::wrapper! {
    /// The Contacts main window.
    pub struct ContactsWindow(ObjectSubclass<imp::ContactsWindow>)
        @extends adw::ApplicationWindow, gtk::ApplicationWindow, gtk::Window, gtk::Widget,
        @implements gio::ActionGroup, gio::ActionMap, gtk::Accessible, gtk::Buildable,
            gtk::ConstraintTarget, gtk::Native, gtk::Root, gtk::ShortcutManager;
}

impl ContactsWindow {
    /// Creates the window for the store in `paths`. With `remember_state`, the window
    /// size is restored from and saved to `window.toml`.
    pub fn new(app: &adw::Application, paths: Paths, remember_state: bool) -> Self {
        let window: Self = glib::Object::builder().property("application", app).build();
        let imp = window.imp();
        imp.save_state.set(remember_state);
        if remember_state {
            let state = WindowState::load(&paths.state_dir.join("window.toml"));
            window.set_default_size(state.width, state.height);
            if state.maximized {
                window.maximize();
            }
        }
        let config = match Config::load(&paths.config_file) {
            Ok(config) => config,
            Err(err) => {
                tracing::warn!("{err}; using default settings");
                Config::default()
            }
        };
        imp.query
            .replace(Some(Query::new("", &config.default_country_code)));
        imp.config.replace(config);
        imp.paths.replace(Some(paths));
        window.open_store();
        window
    }

    fn contacts(&self) -> gio::ListStore {
        self.imp()
            .contacts
            .borrow()
            .clone()
            .unwrap_or_else(gio::ListStore::new::<ContactObject>)
    }

    fn selection(&self) -> Option<gtk::SingleSelection> {
        self.imp().selection.borrow().clone()
    }

    fn setup_list(&self) {
        let imp = self.imp();
        let contacts = gio::ListStore::new::<ContactObject>();

        let sort_key = gtk::PropertyExpression::new(
            ContactObject::static_type(),
            gtk::Expression::NONE,
            "sort-key",
        );
        let sorter = gtk::StringSorter::new(Some(sort_key));
        // Sort keys are already folded; compare them byte for byte.
        sorter.set_ignore_case(false);
        sorter.set_collation(gtk::Collation::None);
        // Sections must come in the same order as the sort keys: A–Z, then "#".
        let section_sorter = gtk::CustomSorter::new(|a, b| {
            let rank = |o: &glib::Object| {
                let section = o
                    .downcast_ref::<ContactObject>()
                    .map(|c| c.section())
                    .unwrap_or_default();
                (section == "#", section)
            };
            rank(a).cmp(&rank(b)).into()
        });
        let sorted = gtk::SortListModel::new(Some(contacts.clone()), Some(sorter.clone()));
        sorted.set_section_sorter(Some(&section_sorter));

        let query = imp.query.clone();
        let filter = gtk::CustomFilter::new(move |object| {
            let query = query.borrow();
            let Some(query) = query.as_ref() else {
                return true;
            };
            query.is_empty()
                || object
                    .downcast_ref::<ContactObject>()
                    .is_some_and(|c| c.with_contact(|contact| query.matches(contact)))
        });
        let filtered = gtk::FilterListModel::new(Some(sorted), Some(filter.clone()));

        let selection = gtk::SingleSelection::new(Some(filtered.clone()));
        selection.set_autoselect(false);
        selection.set_can_unselect(true);

        imp.contact_list.set_model(Some(&selection));
        imp.contact_list.set_factory(Some(&row_factory()));
        imp.contact_list.set_header_factory(Some(&header_factory()));

        selection.connect_selected_item_notify(glib::clone!(
            #[weak(rename_to = window)]
            self,
            move |selection| window.on_selection_changed(selection)
        ));
        filtered.connect_items_changed(glib::clone!(
            #[weak(rename_to = window)]
            self,
            move |_, _, _, _| window.update_list_stack()
        ));
        contacts.connect_items_changed(glib::clone!(
            #[weak(rename_to = window)]
            self,
            move |store, _, _, _| {
                window
                    .imp()
                    .all_count_label
                    .set_label(&store.n_items().to_string());
                window.update_list_stack();
            }
        ));

        imp.search_entry.set_key_capture_widget(Some(self));
        imp.search_entry.set_search_delay(50);
        imp.search_entry.connect_search_changed(glib::clone!(
            #[weak(rename_to = window)]
            self,
            move |entry| window.set_search(&entry.text())
        ));
        imp.search_entry.connect_activate(glib::clone!(
            #[weak(rename_to = window)]
            self,
            move |_| window.select_position(0, true)
        ));

        imp.groups_list.select_row(Some(&*imp.all_contacts_row));
        imp.groups_list.connect_row_activated(glib::clone!(
            #[weak(rename_to = window)]
            self,
            move |_, _| window.imp().outer_split.set_show_content(true)
        ));

        // Going back to the list on a narrow window: forget the selection so that
        // tapping the same contact again opens it.
        imp.inner_split.connect_show_content_notify(glib::clone!(
            #[weak(rename_to = window)]
            self,
            move |split| {
                if split.is_collapsed() && !split.shows_content() {
                    window.select_none();
                }
            }
        ));
        // Back to a wide window: never leave the card pane empty.
        imp.inner_split.connect_collapsed_notify(glib::clone!(
            #[weak(rename_to = window)]
            self,
            move |split| {
                if !split.is_collapsed() && window.selected_uid().is_none() {
                    window.select_position(0, false);
                }
            }
        ));

        imp.contacts.replace(Some(contacts));
        imp.sorter.replace(Some(sorter.upcast()));
        imp.filter.replace(Some(filter));
        imp.filtered.replace(Some(filtered));
        imp.selection.replace(Some(selection));
    }

    fn open_store(&self) {
        let imp = self.imp();
        let Some(dir) = imp.paths.borrow().as_ref().map(|p| p.store.clone()) else {
            return;
        };
        match Store::open(&dir) {
            Ok(store) => {
                imp.store.replace(Some(store));
                imp.store_failed.set(false);
                self.reload();
                self.watch_store(&dir);
            }
            Err(err) => {
                tracing::error!("cannot open the contacts folder: {err}");
                imp.store_failed.set(true);
                imp.store_error_page.set_description(Some(&err.to_string()));
                self.update_list_stack();
            }
        }
    }

    fn watch_store(&self, dir: &std::path::Path) {
        let file = gio::File::for_path(dir);
        match file.monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE) {
            Ok(monitor) => {
                monitor.connect_changed(glib::clone!(
                    #[weak(rename_to = window)]
                    self,
                    move |_, _, _, _| window.schedule_reload()
                ));
                self.imp().monitor.replace(Some(monitor));
            }
            Err(err) => tracing::warn!("cannot watch {}: {err}", dir.display()),
        }
    }

    fn schedule_reload(&self) {
        let imp = self.imp();
        if let Some(source) = imp.reload_source.take() {
            source.remove();
        }
        let source = glib::timeout_add_local_once(
            RELOAD_DEBOUNCE,
            glib::clone!(
                #[weak(rename_to = window)]
                self,
                move || {
                    window.imp().reload_source.replace(None);
                    window.reload();
                }
            ),
        );
        imp.reload_source.replace(Some(source));
    }

    /// Reloads every contact from the store and updates the list in place, keeping the
    /// selection.
    pub fn reload(&self) {
        let imp = self.imp();
        let loaded = {
            let mut store = imp.store.borrow_mut();
            let Some(store) = store.as_mut() else {
                return;
            };
            let (contacts, errors) = store.load_all();
            for error in &errors {
                tracing::warn!("{error}");
            }
            contacts
        };
        let selected = self.selected_uid();
        let config = imp.config.borrow().clone();
        let changed = update_list_store(&self.contacts(), loaded, &config);
        if !changed {
            return;
        }
        tracing::debug!("contacts changed, {} loaded", self.contacts().n_items());
        if let Some(sorter) = imp.sorter.borrow().as_ref() {
            sorter.changed(gtk::SorterChange::Different);
        }
        if let Some(filter) = imp.filter.borrow().as_ref() {
            filter.changed(gtk::FilterChange::Different);
        }
        match selected {
            Some(uid) if self.select_uid(&uid, false) => {}
            _ if !imp.inner_split.is_collapsed() => self.select_position(0, false),
            _ => self.select_none(),
        }
        // The selection may be unchanged while the contact itself changed.
        self.show_selected_card(true);
        self.update_list_stack();
    }

    fn set_search(&self, text: &str) {
        let imp = self.imp();
        let country = imp.config.borrow().default_country_code.clone();
        imp.query.replace(Some(Query::new(text, &country)));
        if let Some(filter) = imp.filter.borrow().as_ref() {
            filter.changed(gtk::FilterChange::Different);
        }
        self.update_list_stack();
    }

    fn focus_search(&self) {
        let imp = self.imp();
        if imp.outer_split.is_collapsed() {
            imp.outer_split.set_show_content(true);
        }
        if imp.inner_split.is_collapsed() {
            imp.inner_split.set_show_content(false);
        }
        imp.search_entry.grab_focus();
    }

    fn update_list_stack(&self) {
        let imp = self.imp();
        let total = self.contacts().n_items();
        let shown = imp
            .filtered
            .borrow()
            .as_ref()
            .map_or(0, |model| model.n_items());
        let page = if imp.store_failed.get() {
            "error"
        } else if total == 0 {
            "empty"
        } else if shown == 0 {
            "no-results"
        } else {
            "list"
        };
        imp.list_stack.set_visible_child_name(page);
    }

    fn on_selection_changed(&self, selection: &gtk::SingleSelection) {
        let imp = self.imp();
        self.show_selected_card(false);
        if selection.selected_item().is_some()
            && !imp.suppress_nav.get()
            && imp.inner_split.is_collapsed()
        {
            imp.inner_split.set_show_content(true);
        }
    }

    /// Shows the card of the selected contact; with `force`, rebuilds it even if the
    /// same contact is already shown.
    fn show_selected_card(&self, force: bool) {
        let imp = self.imp();
        let item = self
            .selection()
            .and_then(|s| s.selected_item())
            .and_downcast::<ContactObject>();
        let Some(item) = item else {
            imp.shown_uid.replace(None);
            imp.card_stack.set_visible_child_name("none");
            imp.card_page.set_title(&gettext("Contact"));
            return;
        };
        let uid = item.uid();
        if !force && imp.shown_uid.borrow().as_deref() == Some(uid.as_str()) {
            return;
        }
        let card = item.with_contact(|contact| card::build_card(contact, &imp.config.borrow()));
        item.with_contact(|contact| {
            card_view::fill_card(&imp.card_box, &card, contact.photo.as_ref());
        });
        imp.card_page.set_title(&card.title);
        imp.card_stack.set_visible_child_name("card");
        if imp.shown_uid.borrow().as_deref() != Some(uid.as_str()) {
            imp.card_scroller.vadjustment().set_value(0.0);
        }
        imp.shown_uid.replace(Some(uid));
    }

    /// The UID of the selected contact.
    pub fn selected_uid(&self) -> Option<String> {
        self.selection()
            .and_then(|s| s.selected_item())
            .and_downcast::<ContactObject>()
            .map(|c| c.uid())
    }

    fn with_suppressed_nav(&self, navigate: bool, f: impl FnOnce()) {
        let imp = self.imp();
        let old = imp.suppress_nav.replace(!navigate);
        f();
        imp.suppress_nav.set(old);
    }

    fn select_none(&self) {
        if let Some(selection) = self.selection() {
            self.with_suppressed_nav(false, || {
                selection.set_selected(gtk::INVALID_LIST_POSITION);
            });
        }
    }

    /// Selects the item at `position` of the visible list; with `navigate`, a narrow
    /// window shows its card.
    pub fn select_position(&self, position: u32, navigate: bool) {
        let Some(selection) = self.selection() else {
            return;
        };
        if position >= selection.n_items() {
            return;
        }
        self.with_suppressed_nav(navigate, || selection.set_selected(position));
        self.imp()
            .contact_list
            .scroll_to(position, gtk::ListScrollFlags::NONE, None);
    }

    /// Selects the contact with `uid` if it is in the visible list.
    fn select_uid(&self, uid: &str, navigate: bool) -> bool {
        let Some(selection) = self.selection() else {
            return false;
        };
        let position = (0..selection.n_items()).find(|i| {
            selection
                .item(*i)
                .and_downcast::<ContactObject>()
                .is_some_and(|c| c.uid() == uid)
        });
        match position {
            Some(position) => {
                if selection.selected() == position {
                    // Already selected: still navigate if asked.
                    if navigate && self.imp().inner_split.is_collapsed() {
                        self.imp().inner_split.set_show_content(true);
                    }
                } else {
                    self.select_position(position, navigate);
                }
                true
            }
            None => false,
        }
    }

    /// Shows the card of the contact with `uid`, clearing the search if it hides it.
    /// Returns false if no such contact exists.
    pub fn show_contact(&self, uid: &str) -> bool {
        if self.select_uid(uid, true) {
            return true;
        }
        let exists = (0..self.contacts().n_items()).any(|i| {
            self.contacts()
                .item(i)
                .and_downcast::<ContactObject>()
                .is_some_and(|c| c.uid() == uid)
        });
        if exists {
            self.imp().search_entry.set_text("");
            self.set_search("");
            return self.select_uid(uid, true);
        }
        false
    }

    /// The number of contacts loaded.
    pub fn contact_count(&self) -> u32 {
        self.contacts().n_items()
    }

    /// Whether a contact card (not the placeholder) is shown.
    pub fn card_shown(&self) -> bool {
        self.imp().shown_uid.borrow().is_some()
    }

    /// Sets the search text as if typed.
    pub fn search_for(&self, text: &str) {
        self.imp().search_entry.set_text(text);
        self.set_search(text);
    }

    fn save_window_state(&self) {
        let imp = self.imp();
        if !imp.save_state.get() {
            return;
        }
        let Some(dir) = imp.paths.borrow().as_ref().map(|p| p.state_dir.clone()) else {
            return;
        };
        let (width, height) = self.default_size();
        let state = WindowState {
            width,
            height,
            maximized: self.is_maximized(),
        };
        if let Err(err) = state.save(&dir.join("window.toml")) {
            tracing::warn!("cannot save the window state: {err}");
        }
    }
}

/// Brings the list store in line with `loaded`: changed contacts are updated in place,
/// removed ones dropped, new ones appended. Returns whether anything changed.
fn update_list_store(store: &gio::ListStore, loaded: Vec<Contact>, config: &Config) -> bool {
    let mut index: HashMap<String, usize> = HashMap::with_capacity(loaded.len());
    for (i, contact) in loaded.iter().enumerate() {
        index.insert(contact.uid.clone(), i);
    }
    let mut loaded: Vec<Option<Contact>> = loaded.into_iter().map(Some).collect();
    let mut changed = false;
    let mut position = store.n_items();
    while position > 0 {
        position -= 1;
        let Some(object) = store.item(position).and_downcast::<ContactObject>() else {
            continue;
        };
        let fresh = index
            .get(&object.uid())
            .and_then(|i| loaded.get_mut(*i))
            .and_then(Option::take);
        match fresh {
            Some(contact) => {
                if object.with_contact(|old| *old != contact) {
                    object.set_contact(contact, config);
                    changed = true;
                }
            }
            None => {
                store.remove(position);
                changed = true;
            }
        }
    }
    let new: Vec<ContactObject> = loaded
        .into_iter()
        .flatten()
        .map(|contact| ContactObject::new(contact, config))
        .collect();
    if !new.is_empty() {
        store.extend_from_slice(&new);
        changed = true;
    }
    changed
}

fn row_factory() -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        row.add_css_class("contact-row");
        let name = gtk::Label::new(None);
        name.set_use_markup(true);
        name.set_xalign(0.0);
        name.set_hexpand(true);
        name.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let me = gtk::Label::new(Some(&gettext("me")));
        me.add_css_class("me-tag");
        me.set_valign(gtk::Align::Center);
        row.append(&name);
        row.append(&me);

        let contact = item.property_expression("item");
        contact
            .chain_property::<ContactObject>("markup")
            .bind(&name, "label", gtk::Widget::NONE);
        contact
            .chain_property::<ContactObject>("is-me")
            .bind(&me, "visible", gtk::Widget::NONE);
        item.set_child(Some(&row));
    });
    factory
}

fn header_factory() -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, header| {
        let Some(header) = header.downcast_ref::<gtk::ListHeader>() else {
            return;
        };
        let label = gtk::Label::new(None);
        label.set_xalign(0.0);
        label.add_css_class("section-header");
        label.add_css_class("dim-label");
        header
            .property_expression("item")
            .chain_property::<ContactObject>("section")
            .bind(&label, "label", gtk::Widget::NONE);
        header.set_child(Some(&label));
    });
    factory
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contact(uid: &str, name: &str) -> Contact {
        Contact {
            uid: uid.into(),
            formatted_name: name.into(),
            ..Default::default()
        }
    }

    fn names(store: &gio::ListStore) -> Vec<String> {
        (0..store.n_items())
            .filter_map(|i| store.item(i).and_downcast::<ContactObject>())
            .map(|c| c.display_name())
            .collect()
    }

    #[test]
    fn list_store_updates_in_place() {
        let config = Config::default();
        let store = gio::ListStore::new::<ContactObject>();
        assert!(update_list_store(
            &store,
            vec![contact("a", "Anna"), contact("b", "Bert")],
            &config
        ));
        assert_eq!(names(&store), ["Anna", "Bert"]);
        let anna = store.item(0).and_downcast::<ContactObject>();

        // Same data: nothing changes.
        assert!(!update_list_store(
            &store,
            vec![contact("a", "Anna"), contact("b", "Bert")],
            &config
        ));

        // Anna renamed (same object), Bert removed, Carl added.
        assert!(update_list_store(
            &store,
            vec![contact("c", "Carl"), contact("a", "Anne")],
            &config
        ));
        assert_eq!(names(&store), ["Anne", "Carl"]);
        assert_eq!(store.item(0).and_downcast::<ContactObject>(), anna);
        assert!(update_list_store(&store, vec![], &config));
        assert_eq!(store.n_items(), 0);
    }

    #[test]
    fn contact_object_properties() {
        let config = Config {
            me_uid: Some("me".into()),
            ..Config::default()
        };
        let mut me = contact("me", "Jürgen Müller");
        me.name.family = "Müller".into();
        me.name.given = "Jürgen".into();
        let object = ContactObject::new(me, &config);
        assert!(object.is_me());
        assert_eq!(object.section(), "M");
        assert_eq!(object.markup(), "Jürgen <b>Müller</b>");
        assert!(!object.sort_key().contains('\0'));
        let other = ContactObject::new(contact("x", "123 Taxi"), &config);
        assert!(!other.is_me());
        assert_eq!(other.section(), "#");
    }
}
