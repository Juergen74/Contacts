//! The main window: groups sidebar, searchable contact list and the contact card.

use crate::card;
use crate::card_view;
use crate::contact_object::ContactObject;
use crate::dnd;
use crate::edit_view::Editor;
use crate::lists::ListRow;
use crate::prefs;
use crate::state::WindowState;
use crate::transfer::{self, ImportFile, NewList};
use adw::prelude::*;
use adw::subclass::prelude::*;
use contacts_core::{
    Config, Contact, ContactDraft, Group, OnConflict, Paths, Query, Store, Trashed,
};
use gettextrs::{gettext, ngettext};
use gtk::{gdk, gio, glib};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

/// How long file changes are collected before the store is reloaded.
const RELOAD_DEBOUNCE: Duration = Duration::from_millis(250);

/// A delete that Undo can take back: the moved files and the My Card it cleared.
type DeleteBatch = (Rc<Vec<Trashed>>, Option<String>);

mod imp {
    use super::*;

    #[derive(Default, gtk::CompositeTemplate)]
    #[template(file = "src/ui/window.blp")]
    pub struct ContactsWindow {
        #[template_child]
        pub toast_overlay: TemplateChild<adw::ToastOverlay>,
        #[template_child]
        pub outer_split: TemplateChild<adw::OverlaySplitView>,
        #[template_child]
        pub inner_split: TemplateChild<adw::NavigationSplitView>,
        #[template_child]
        pub groups_list: TemplateChild<gtk::ListBox>,
        #[template_child]
        pub all_contacts_row: TemplateChild<gtk::ListBoxRow>,
        #[template_child]
        pub all_count_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub search_bar: TemplateChild<gtk::SearchBar>,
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
        pub multi_page: TemplateChild<adw::StatusPage>,
        #[template_child]
        pub multi_delete_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub multi_remove_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub empty_list_page: TemplateChild<adw::StatusPage>,
        #[template_child]
        pub card_scroller: TemplateChild<gtk::ScrolledWindow>,
        #[template_child]
        pub card_box: TemplateChild<gtk::Box>,
        #[template_child]
        pub list_page: TemplateChild<adw::NavigationPage>,
        #[template_child]
        pub new_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub edit_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub done_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub cancel_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub card_menu_button: TemplateChild<gtk::MenuButton>,

        pub contacts: RefCell<Option<gio::ListStore>>,
        pub sorter: RefCell<Option<gtk::Sorter>>,
        pub filter: RefCell<Option<gtk::CustomFilter>>,
        pub filtered: RefCell<Option<gtk::FilterListModel>>,
        pub selection: RefCell<Option<gtk::MultiSelection>>,
        pub query: Rc<RefCell<Option<Query>>>,
        pub config: RefCell<Config>,
        pub paths: RefCell<Option<Paths>>,
        pub store: RefCell<Option<Store>>,
        /// The last delete (moved files, My Card it cleared), for Undo.
        pub last_delete: RefCell<Option<DeleteBatch>>,
        pub store_failed: Cell<bool>,
        pub monitor: RefCell<Option<gio::FileMonitor>>,
        /// Watches the folder that holds the store, to notice the store folder
        /// being replaced (restored from a backup, synced, moved back).
        pub parent_monitor: RefCell<Option<gio::FileMonitor>>,
        /// Set when the store folder itself was replaced: the next reload watches
        /// the new folder.
        pub rewatch: Cell<bool>,
        pub reload_source: RefCell<Option<glib::SourceId>>,
        /// Set while the selection changes without a user click, so narrow layouts
        /// don't jump to the card.
        pub suppress_nav: Cell<bool>,
        /// The UID whose card is shown.
        pub shown_uid: RefCell<Option<String>>,
        /// Whether to remember the window size (off for the smoke test).
        pub save_state: Cell<bool>,
        /// The edit form while the card is in edit mode.
        pub editor: RefCell<Option<Editor>>,
        /// Set once the user agreed to close the window despite unsaved changes.
        pub close_confirmed: Cell<bool>,
        /// The format last chosen in the export dialog (index into `EXPORT_FORMATS`).
        pub export_format: Cell<u32>,
        /// Whether the lists sidebar should show when the window is wide enough
        /// (F9 or the header bar button). A narrow window overlays it on demand.
        pub sidebar_wanted: Cell<bool>,

        // ----- Lists (M12) -----
        /// The lists from the last load, sorted by name.
        pub groups: RefCell<Vec<Group>>,
        /// The sidebar rows of the lists, in `groups` order.
        pub list_rows: RefCell<Vec<ListRow>>,
        /// The UID of the list shown (None: All Contacts).
        pub current_list: RefCell<Option<String>>,
        /// The members of the list shown, for the contact list's filter.
        pub list_members: Rc<RefCell<Option<HashSet<String>>>>,
        /// The list whose name is being edited in the sidebar.
        pub renaming: RefCell<Option<String>>,
        /// The UIDs of the contacts being dragged from this window.
        pub dragging: RefCell<Vec<String>>,
        /// Set while the sidebar rows are rebuilt, so the row selection is ignored.
        pub syncing_lists: Cell<bool>,
        /// The list a new contact goes into when it is saved (the list shown when
        /// "New Contact" was started).
        pub new_in_list: RefCell<Option<String>>,
        /// The open import dialog: the dialog, "Add to a New List" and the name
        /// (for the smoke test).
        pub import_dialog:
            RefCell<Option<(adw::AlertDialog, adw::SwitchRow, Option<adw::EntryRow>)>>,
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
            klass.install_action("win.new", None, |window, _, _| {
                window.begin_new();
            });
            klass.install_action("win.edit", None, |window, _, _| {
                if window.visible_dialog().is_some() {
                    return;
                }
                if window.is_editing() {
                    window.finish_edit();
                } else {
                    window.begin_edit();
                }
            });
            klass.install_action("win.done", None, |window, _, _| {
                if window.visible_dialog().is_none() {
                    window.finish_edit();
                }
            });
            klass.install_action("win.cancel", None, |window, _, _| {
                // Escape inside a dialog belongs to the dialog.
                if window.visible_dialog().is_none() {
                    window.cancel_edit();
                }
            });
            klass.install_action("win.delete", None, |window, _, _| {
                window.confirm_delete();
            });
            klass.install_action("win.delete-key", None, |window, _, _| {
                window.delete_key();
            });
            klass.install_action("win.new-list", None, |window, _, _| {
                window.new_list();
            });
            klass.install_action("win.new-list-from-selection", None, |window, _, _| {
                window.new_list_from_selection();
            });
            klass.install_action("win.remove-from-list", None, |window, _, _| {
                window.remove_selected_from_list();
            });
            let string = Some(glib::VariantTy::STRING);
            klass.install_action("win.rename-list", string, |window, _, uid| {
                if let Some(uid) = uid.and_then(|v| v.get::<String>()) {
                    window.begin_rename(&uid);
                }
            });
            klass.install_action("win.delete-list", string, |window, _, uid| {
                if let Some(uid) = uid.and_then(|v| v.get::<String>()) {
                    window.confirm_delete_list(&uid);
                }
            });
            klass.install_action("win.export-list", string, |window, _, uid| {
                if let Some(uid) = uid.and_then(|v| v.get::<String>()) {
                    window.export_list(&uid);
                }
            });
            klass.install_action("win.add-to-list", string, |window, _, uid| {
                if let Some(uid) = uid.and_then(|v| v.get::<String>()) {
                    window.add_selected_to_list(&uid);
                }
            });
            klass.install_action("win.delete-editing", None, |window, _, _| {
                window.confirm_delete_editing();
            });
            klass.install_action("win.import", None, |window, _, _| {
                window.choose_import_files();
            });
            klass.install_action("win.export-selected", None, |window, _, _| {
                window.export_selected();
            });
            klass.install_action("win.export-all", None, |window, _, _| {
                window.export_all();
            });
            klass.install_action("win.make-me", None, |window, _, _| {
                window.make_selected_my_card();
            });
            klass.install_action("win.go-to-me", None, |window, _, _| {
                window.go_to_my_card();
            });
            klass.install_action("win.preferences", None, |window, _, _| {
                window.show_preferences();
            });
            klass.install_action("win.about", None, |window, _, _| {
                window.show_about();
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
            self.obj().setup_sidebar();
            self.obj().setup_lists();
            self.obj().setup_delete_key();
            self.obj().setup_escape();
            self.obj().setup_drop_target();
            self.obj().update_actions();
        }
    }

    impl WidgetImpl for ContactsWindow {}

    impl WindowImpl for ContactsWindow {
        fn close_request(&self) -> glib::Propagation {
            let window = self.obj();
            if !self.close_confirmed.get() && window.has_unsaved_changes() {
                window.confirm_close();
                return glib::Propagation::Stop;
            }
            window.save_window_state();
            // Deleted contacts that weren't undone go to the desktop's trash now
            // (Undo ends with the window).
            window.empty_store_trash();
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
            window.set_sidebar_wanted(state.sidebar);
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

    pub(crate) fn contacts(&self) -> gio::ListStore {
        self.imp()
            .contacts
            .borrow()
            .clone()
            .unwrap_or_else(gio::ListStore::new::<ContactObject>)
    }

    /// The lists sidebar: `win.toggle-sidebar` (F9, header bar button) shows and
    /// hides it. On a wide window the choice is remembered; on a narrow one the
    /// sidebar overlays the list and closes again after a pick.
    fn setup_sidebar(&self) {
        let imp = self.imp();
        imp.sidebar_wanted.set(true);
        let action = gio::PropertyAction::new("toggle-sidebar", &*imp.outer_split, "show-sidebar");
        self.add_action(&action);
        imp.outer_split.connect_show_sidebar_notify(glib::clone!(
            #[weak(rename_to = window)]
            self,
            move |split| {
                if !split.is_collapsed() {
                    window.imp().sidebar_wanted.set(split.shows_sidebar());
                }
            }
        ));
        imp.outer_split.connect_collapsed_notify(glib::clone!(
            #[weak(rename_to = window)]
            self,
            move |split| {
                let wanted = window.imp().sidebar_wanted.get();
                split.set_show_sidebar(!split.is_collapsed() && wanted);
            }
        ));
    }

    /// Shows or hides the lists sidebar on a wide window (and remembers it).
    pub fn set_sidebar_wanted(&self, shown: bool) {
        let imp = self.imp();
        imp.sidebar_wanted.set(shown);
        if !imp.outer_split.is_collapsed() {
            imp.outer_split.set_show_sidebar(shown);
        }
    }

    /// Closes the sidebar when it overlays the list on a narrow window.
    pub(crate) fn hide_overlay_sidebar(&self) {
        let split = &self.imp().outer_split;
        if split.is_collapsed() {
            split.set_show_sidebar(false);
        }
    }

    pub(crate) fn selection(&self) -> Option<gtk::MultiSelection> {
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
        let members = imp.list_members.clone();
        let filter = gtk::CustomFilter::new(move |object| {
            let Some(contact) = object.downcast_ref::<ContactObject>() else {
                return false;
            };
            // Inside a list only its members show.
            if let Some(members) = members.borrow().as_ref() {
                if !members.contains(&contact.uid()) {
                    return false;
                }
            }
            let query = query.borrow();
            let Some(query) = query.as_ref() else {
                return true;
            };
            query.is_empty() || contact.with_contact(|contact| query.matches(contact))
        });
        let filtered = gtk::FilterListModel::new(Some(sorted), Some(filter.clone()));

        // Ctrl/Shift click selects several contacts (for export).
        let selection = gtk::MultiSelection::new(Some(filtered.clone()));

        imp.contact_list.set_model(Some(&selection));
        imp.contact_list.set_factory(Some(&row_factory(self)));
        imp.contact_list.set_header_factory(Some(&header_factory()));

        selection.connect_selection_changed(glib::clone!(
            #[weak(rename_to = window)]
            self,
            move |_, _, _| window.on_selection_changed()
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
                self.empty_store_trash();
                self.reload();
                self.watch_store(&dir);
                // reload() only updates the actions when something was loaded.
                self.update_actions();
            }
            Err(err) => {
                tracing::error!("cannot open the contacts folder: {err}");
                imp.store_failed.set(true);
                imp.store_error_page.set_description(Some(&err.to_string()));
                self.update_list_stack();
            }
        }
    }

    /// Watches the store folder for changes, and its parent folder for the store
    /// folder being replaced (then the new folder is watched and loaded).
    fn watch_store(&self, dir: &std::path::Path) {
        let imp = self.imp();
        let file = gio::File::for_path(dir);
        match file.monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE) {
            Ok(monitor) => {
                monitor.connect_changed(glib::clone!(
                    #[weak(rename_to = window)]
                    self,
                    move |_, _, _, _| window.schedule_reload()
                ));
                imp.monitor.replace(Some(monitor));
            }
            Err(err) => {
                imp.monitor.replace(None);
                tracing::warn!("cannot watch {}: {err}", dir.display());
            }
        }
        if imp.parent_monitor.borrow().is_some() {
            return;
        }
        let (Some(parent), Some(name)) = (dir.parent(), dir.file_name()) else {
            return;
        };
        let name = name.to_owned();
        let parent = gio::File::for_path(parent);
        match parent.monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE) {
            Ok(monitor) => {
                monitor.connect_changed(glib::clone!(
                    #[weak(rename_to = window)]
                    self,
                    move |_, file, other, _| {
                        let is_store = |f: Option<&gio::File>| {
                            f.and_then(gio::File::basename)
                                .is_some_and(|b| b.as_os_str() == name.as_os_str())
                        };
                        if is_store(Some(file)) || is_store(other) {
                            window.imp().rewatch.set(true);
                            window.schedule_reload();
                        }
                    }
                ));
                imp.parent_monitor.replace(Some(monitor));
            }
            Err(err) => tracing::warn!("cannot watch {}: {err}", parent.uri()),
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
                    window.rewatch_if_replaced();
                    window.reload();
                }
            ),
        );
        imp.reload_source.replace(Some(source));
    }

    /// After the store folder was replaced: watches the new folder (once it
    /// exists; until then the contacts shown stay).
    fn rewatch_if_replaced(&self) {
        let imp = self.imp();
        if !imp.rewatch.get() {
            return;
        }
        let Some(dir) = imp.paths.borrow().as_ref().map(|p| p.store.clone()) else {
            return;
        };
        if !dir.is_dir() {
            return;
        }
        imp.rewatch.set(false);
        tracing::info!("the contacts folder was replaced; loading it again");
        self.watch_store(&dir);
    }

    /// Reloads every contact from the store and updates the list in place, keeping the
    /// selection. While the store folder is missing (being replaced), nothing changes.
    pub fn reload(&self) {
        let imp = self.imp();
        let loaded = {
            let mut store = imp.store.borrow_mut();
            let Some(store) = store.as_mut() else {
                return;
            };
            if !store.dir().is_dir() {
                tracing::info!("the contacts folder is missing; keeping the contacts shown");
                return;
            }
            store.load()
        };
        for error in &loaded.errors {
            tracing::warn!("{error}");
        }
        let selected = self.selected_uids();
        let config = imp.config.borrow().clone();
        let changed = update_list_store(&self.contacts(), loaded.contacts, &config);
        let lists_changed = self.update_lists(loaded.groups);
        if !changed && !lists_changed {
            return;
        }
        tracing::debug!("contacts changed, {} loaded", self.contacts().n_items());
        if let Some(sorter) = imp.sorter.borrow().as_ref() {
            sorter.changed(gtk::SorterChange::Different);
        }
        if let Some(filter) = imp.filter.borrow().as_ref() {
            filter.changed(gtk::FilterChange::Different);
        }
        self.restore_selection(&selected);
        // The selection may be unchanged while the contact itself changed.
        self.show_selected_card(true);
        self.update_list_stack();
    }

    /// Selects `uids` again after the list changed; if none is left, the first
    /// contact on a wide window, nothing on a narrow one.
    pub(crate) fn restore_selection(&self, uids: &[String]) {
        let imp = self.imp();
        let selected = match uids {
            [] => false,
            [uid] => self.select_uid(uid, false),
            uids => self.select_uids(uids),
        };
        if !selected {
            if imp.inner_split.is_collapsed() {
                self.select_none();
            } else {
                self.select_position(0, false);
            }
        }
    }

    /// Re-applies the configuration to every list item (after a settings change).
    fn refresh_items(&self) {
        let imp = self.imp();
        let selected = self.selected_uids();
        let config = imp.config.borrow().clone();
        let contacts = self.contacts();
        for i in 0..contacts.n_items() {
            if let Some(object) = contacts.item(i).and_downcast::<ContactObject>() {
                object.set_contact(object.contact(), &config);
            }
        }
        if let Some(sorter) = imp.sorter.borrow().as_ref() {
            sorter.changed(gtk::SorterChange::Different);
        }
        let country = config.default_country_code.clone();
        let text = imp.search_entry.text();
        imp.query.replace(Some(Query::new(&text, &country)));
        if let Some(filter) = imp.filter.borrow().as_ref() {
            filter.changed(gtk::FilterChange::Different);
        }
        self.restore_selection(&selected);
        self.show_selected_card(true);
        self.update_list_stack();
        self.update_actions();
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
        self.hide_overlay_sidebar();
        if imp.inner_split.is_collapsed() {
            imp.inner_split.set_show_content(false);
        }
        imp.search_entry.grab_focus();
    }

    pub(crate) fn update_list_stack(&self) {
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
        } else if shown == 0 && self.current_list_is_empty() {
            "empty-list"
        } else if shown == 0 {
            "no-results"
        } else {
            "list"
        };
        imp.list_stack.set_visible_child_name(page);
    }

    fn on_selection_changed(&self) {
        let imp = self.imp();
        self.show_selected_card(false);
        self.update_actions();
        if self.selected_count() > 0 && !imp.suppress_nav.get() && imp.inner_split.is_collapsed() {
            imp.inner_split.set_show_content(true);
        }
    }

    /// The selected list item when exactly one contact is selected.
    fn selected_item(&self) -> Option<ContactObject> {
        let selection = self.selection()?;
        let set = selection.selection();
        if set.size() != 1 {
            return None;
        }
        selection.item(set.nth(0)).and_downcast::<ContactObject>()
    }

    /// The selected list items, in list order.
    pub(crate) fn selected_items(&self) -> Vec<ContactObject> {
        let Some(selection) = self.selection() else {
            return Vec::new();
        };
        let set = selection.selection();
        let size = u32::try_from(set.size()).unwrap_or(u32::MAX);
        (0..size)
            .filter_map(|i| selection.item(set.nth(i)).and_downcast::<ContactObject>())
            .collect()
    }

    /// The UIDs of every selected contact, in list order.
    pub fn selected_uids(&self) -> Vec<String> {
        self.selected_items()
            .iter()
            .map(ContactObject::uid)
            .collect()
    }

    pub(crate) fn selected_count(&self) -> u64 {
        self.selection().map_or(0, |s| s.selection().size())
    }

    /// Shows the card of the selected contact; with `force`, rebuilds it even if the
    /// same contact is already shown.
    pub(crate) fn show_selected_card(&self, force: bool) {
        let imp = self.imp();
        if self.is_editing() {
            // The edit form stays until Done or Cancel.
            return;
        }
        let count = self.selected_count();
        let Some(item) = self.selected_item() else {
            imp.shown_uid.replace(None);
            if count > 1 {
                let n = u32::try_from(count).unwrap_or(u32::MAX);
                // Translators: {} is a number of selected contacts.
                let title = ngettext("{} Contact Selected", "{} Contacts Selected", n)
                    .replace("{}", &count.to_string());
                imp.multi_page.set_title(&title);
                imp.card_stack.set_visible_child_name("multi");
                imp.card_page.set_title(&title);
            } else {
                imp.card_stack.set_visible_child_name("none");
                imp.card_page.set_title(&gettext("Contact"));
            }
            return;
        };
        let uid = item.uid();
        if !force && imp.shown_uid.borrow().as_deref() == Some(uid.as_str()) {
            return;
        }
        let card = item.with_contact(|contact| card::build_card(contact, &imp.config.borrow()));
        item.with_contact(|contact| {
            card_view::fill_card(&imp.card_box, &card, contact.photo.as_ref(), |avatar| {
                let item = item.downgrade();
                dnd::add_drag_source(avatar, move || match item.upgrade() {
                    Some(item) => (vec![item.contact()], vec![item.display_name()]),
                    None => (Vec::new(), Vec::new()),
                });
            });
        });
        imp.card_page.set_title(&card.title);
        imp.card_stack.set_visible_child_name("card");
        if imp.shown_uid.borrow().as_deref() != Some(uid.as_str()) {
            imp.card_scroller.vadjustment().set_value(0.0);
        }
        imp.shown_uid.replace(Some(uid));
    }

    /// The UID of the selected contact (only when exactly one is selected).
    pub fn selected_uid(&self) -> Option<String> {
        self.selected_item().map(|c| c.uid())
    }

    pub(crate) fn with_suppressed_nav(&self, navigate: bool, f: impl FnOnce()) {
        let imp = self.imp();
        let old = imp.suppress_nav.replace(!navigate);
        f();
        imp.suppress_nav.set(old);
    }

    pub(crate) fn select_none(&self) {
        if let Some(selection) = self.selection() {
            self.with_suppressed_nav(false, || {
                selection.unselect_all();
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
        self.with_suppressed_nav(navigate, || {
            selection.select_item(position, true);
        });
        self.imp()
            .contact_list
            .scroll_to(position, gtk::ListScrollFlags::NONE, None);
    }

    /// Selects the contact with `uid` if it is in the visible list.
    pub(crate) fn select_uid(&self, uid: &str, navigate: bool) -> bool {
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
                if selection.is_selected(position) && selection.selection().size() == 1 {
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

    /// Selects every contact in `uids` that is in the visible list (without
    /// navigating). Returns whether any was found.
    pub(crate) fn select_uids(&self, uids: &[String]) -> bool {
        let Some(selection) = self.selection() else {
            return false;
        };
        let wanted: std::collections::HashSet<&str> = uids.iter().map(String::as_str).collect();
        let set = gtk::Bitset::new_empty();
        for i in 0..selection.n_items() {
            if selection
                .item(i)
                .and_downcast::<ContactObject>()
                .is_some_and(|c| wanted.contains(c.uid().as_str()))
            {
                set.add(i);
            }
        }
        if set.is_empty() {
            return false;
        }
        let mask = gtk::Bitset::new_range(0, selection.n_items());
        self.with_suppressed_nav(false, || {
            selection.set_selection(&set, &mask);
        });
        true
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
            if self.select_uid(uid, true) {
                return true;
            }
            // Not in the list shown: go to All Contacts.
            self.select_list(None);
            return self.select_uid(uid, true);
        }
        false
    }

    /// The number of contacts loaded.
    pub fn contact_count(&self) -> u32 {
        self.contacts().n_items()
    }

    /// The number of contacts in the visible list (search and list applied).
    pub fn visible_count(&self) -> u32 {
        self.selection().map_or(0, |s| s.n_items())
    }

    /// Whether a contact card (not the placeholder) is shown.
    pub fn card_shown(&self) -> bool {
        self.imp().shown_uid.borrow().is_some()
    }

    /// Whether the lists sidebar is visible (for the smoke test).
    pub fn sidebar_shown(&self) -> bool {
        self.imp().outer_split.shows_sidebar()
    }

    /// Whether the "N Contacts Selected" page shows with a usable "Delete…" button
    /// (for the smoke test).
    pub fn multi_delete_available(&self) -> bool {
        let imp = self.imp();
        imp.card_stack.visible_child_name().as_deref() == Some("multi")
            && imp.multi_delete_button.is_sensitive()
    }

    /// Whether the edit form shows its "Delete Contact" button (for the smoke test).
    pub fn edit_form_has_delete_button(&self) -> bool {
        let mut child = self.imp().card_box.first_child();
        while let Some(widget) = child {
            if widget.widget_name() == "edit-delete" {
                return true;
            }
            child = widget.next_sibling();
        }
        false
    }

    /// Sets the search text as if typed.
    pub fn search_for(&self, text: &str) {
        self.imp().search_entry.set_text(text);
        self.set_search(text);
    }

    // ----- Editing (M6) -----

    /// Whether the card is in edit mode.
    pub fn is_editing(&self) -> bool {
        self.imp().editor.borrow().is_some()
    }

    fn has_unsaved_changes(&self) -> bool {
        let order = self.imp().config.borrow().display_order;
        self.imp()
            .editor
            .borrow()
            .as_ref()
            .is_some_and(|e| e.draft().has_changes(order))
    }

    /// Enables the actions that fit the current state.
    pub(crate) fn update_actions(&self) {
        let imp = self.imp();
        let editing = self.is_editing();
        let store_open = imp.store.borrow().is_some();
        let selected = self.selected_uid().is_some();
        self.action_set_enabled("win.new", store_open && !editing);
        self.action_set_enabled("win.edit", store_open && (editing || selected));
        let any_selected = self.selected_count() > 0;
        self.action_set_enabled("win.delete", store_open && any_selected && !editing);
        self.action_set_enabled("win.delete-key", store_open && any_selected && !editing);
        let in_list = imp.current_list.borrow().is_some();
        self.action_set_enabled(
            "win.remove-from-list",
            store_open && in_list && any_selected && !editing,
        );
        imp.multi_remove_button.set_visible(in_list);
        for action in [
            "win.new-list",
            "win.rename-list",
            "win.delete-list",
            "win.export-list",
        ] {
            self.action_set_enabled(action, store_open && !editing);
        }
        self.action_set_enabled("win.add-to-list", store_open && any_selected && !editing);
        self.action_set_enabled(
            "win.new-list-from-selection",
            store_open && any_selected && !editing,
        );
        let editing_saved = imp.editor.borrow().as_ref().is_some_and(|e| !e.is_new());
        self.action_set_enabled("win.delete-editing", store_open && editing_saved);
        let has_contacts = self.contacts().n_items() > 0;
        self.action_set_enabled("win.import", store_open && !editing);
        self.action_set_enabled(
            "win.export-selected",
            store_open && any_selected && !editing,
        );
        self.action_set_enabled("win.export-all", store_open && has_contacts && !editing);
        let me = imp.config.borrow().me_uid.clone();
        let selected_is_me = me.is_some() && me == self.selected_uid();
        self.action_set_enabled(
            "win.make-me",
            store_open && selected && !editing && !selected_is_me,
        );
        let me_exists = me.as_deref().is_some_and(|uid| self.contact_exists(uid));
        self.action_set_enabled("win.go-to-me", me_exists && !editing);
        self.action_set_enabled("win.preferences", !editing);
        self.action_set_enabled("win.cancel", editing);
        self.action_set_enabled("win.done", editing && self.draft_is_valid());
        imp.edit_button.set_visible(!editing);
        imp.card_menu_button.set_visible(!editing);
        imp.done_button.set_visible(editing);
        imp.cancel_button.set_visible(editing);
    }

    fn draft_is_valid(&self) -> bool {
        self.imp()
            .editor
            .borrow()
            .as_ref()
            .is_some_and(|e| e.draft().validate().is_ok())
    }

    /// The Delete key asks to delete the selected contacts (one or several), but
    /// only while the list, the card or the "N Contacts Selected" page has the focus
    /// (never while typing in the search entry).
    fn setup_delete_key(&self) {
        let imp = self.imp();
        for widget in [
            imp.contact_list.upcast_ref::<gtk::Widget>(),
            imp.card_scroller.upcast_ref::<gtk::Widget>(),
            imp.multi_page.upcast_ref::<gtk::Widget>(),
        ] {
            let controller = gtk::ShortcutController::new();
            controller.add_shortcut(gtk::Shortcut::new(
                gtk::ShortcutTrigger::parse_string("Delete|KP_Delete"),
                Some(gtk::NamedAction::new("win.delete-key")),
            ));
            widget.add_controller(controller);
        }
    }

    /// Opens the selected contact in edit mode.
    pub fn begin_edit(&self) {
        if self.is_editing() {
            return;
        }
        let Some(item) = self.selected_item() else {
            return;
        };
        let draft = item.with_contact(ContactDraft::edit);
        self.enter_edit(draft);
    }

    /// Starts a new, empty contact in edit mode.
    pub fn begin_new(&self) {
        if self.is_editing() || self.imp().store.borrow().is_none() {
            return;
        }
        let list = self.imp().current_list.borrow().clone();
        self.imp().new_in_list.replace(list);
        self.enter_edit(ContactDraft::new_contact(contacts_core::new_uid()));
    }

    fn enter_edit(&self, draft: ContactDraft) {
        let imp = self.imp();
        let title = if draft.is_new() {
            gettext("New Contact")
        } else {
            draft.original().display_name(&imp.config.borrow())
        };
        let (country, order) = {
            let config = imp.config.borrow();
            (config.default_country_code.clone(), config.display_order)
        };
        let editor = Editor::new(
            &imp.card_box,
            draft,
            &country,
            order,
            glib::clone!(
                #[weak(rename_to = window)]
                self,
                move || window.update_actions()
            ),
        );
        imp.editor.replace(Some(editor));
        imp.card_page.set_title(&title);
        imp.card_stack.set_visible_child_name("card");
        imp.card_scroller.vadjustment().set_value(0.0);
        // While editing, the list and the lists sidebar wait.
        imp.list_page.set_sensitive(false);
        imp.groups_list.set_sensitive(false);
        imp.card_page.set_can_pop(false);
        if imp.inner_split.is_collapsed() {
            imp.inner_split.set_show_content(true);
        }
        self.hide_overlay_sidebar();
        self.update_actions();
        if let Some(editor) = imp.editor.borrow().as_ref() {
            editor.focus_first();
        }
    }

    /// Leaves edit mode without saving and shows the selected card again.
    fn leave_edit(&self) {
        let imp = self.imp();
        imp.editor.replace(None);
        imp.new_in_list.replace(None);
        imp.list_page.set_sensitive(true);
        imp.groups_list.set_sensitive(true);
        imp.card_page.set_can_pop(true);
        imp.shown_uid.replace(None);
        self.show_selected_card(true);
        if imp.inner_split.is_collapsed() && self.selected_uid().is_none() {
            imp.inner_split.set_show_content(false);
        }
        self.update_actions();
    }

    /// Saves the edit form ("Done"). Returns whether edit mode ended.
    pub fn finish_edit(&self) -> bool {
        let imp = self.imp();
        let Some(draft) = imp.editor.borrow().as_ref().map(Editor::draft) else {
            return false;
        };
        if let Err(err) = draft.validate() {
            tracing::info!("not saved: {err}");
            self.toast(&gettext(
                "A contact needs a name, a company, a phone number or an email address",
            ));
            return false;
        }
        let order = imp.config.borrow().display_order;
        if !draft.has_changes(order) {
            self.leave_edit();
            return true;
        }
        let contact = draft.to_contact(order);
        let saved = match imp.store.borrow_mut().as_mut() {
            Some(store) => store.save(&contact),
            None => return false,
        };
        if let Err(err) = saved {
            tracing::error!("cannot save {}: {err}", contact.uid);
            self.toast(&gettext("The contact could not be saved"));
            return false;
        }
        tracing::info!("saved contact {}", contact.uid);
        if draft.is_new() {
            // Like the Mac: a new contact made inside a list goes into it.
            if let Some(list) = imp.new_in_list.take() {
                self.add_to_list_quietly(&list, std::slice::from_ref(&contact.uid));
            }
        }
        imp.editor.replace(None);
        self.reload();
        self.show_contact(&contact.uid);
        self.leave_edit();
        true
    }

    /// Cancels edit mode, asking first if there are unsaved changes.
    pub fn cancel_edit(&self) {
        if !self.is_editing() {
            return;
        }
        if !self.has_unsaved_changes() {
            self.leave_edit();
            return;
        }
        let dialog = adw::AlertDialog::new(
            Some(&gettext("Discard Changes?")),
            Some(&gettext("Your changes to this contact will be lost.")),
        );
        dialog.add_responses(&[
            ("keep", &gettext("Keep Editing")),
            ("discard", &gettext("Discard")),
        ]);
        dialog.set_response_appearance("discard", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("keep"));
        dialog.set_close_response("keep");
        dialog.connect_response(
            None,
            glib::clone!(
                #[weak(rename_to = window)]
                self,
                move |_, response| {
                    if response == "discard" {
                        window.leave_edit();
                    }
                }
            ),
        );
        dialog.present(Some(self));
    }

    /// Asks what to do with unsaved changes when the window is closed.
    fn confirm_close(&self) {
        let dialog = adw::AlertDialog::new(
            Some(&gettext("Save Changes?")),
            Some(&gettext("The contact you are editing has unsaved changes.")),
        );
        dialog.add_responses(&[
            ("cancel", &gettext("Cancel")),
            ("discard", &gettext("Discard")),
            ("save", &gettext("Save")),
        ]);
        dialog.set_response_appearance("discard", adw::ResponseAppearance::Destructive);
        dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("save"));
        dialog.set_close_response("cancel");
        dialog.connect_response(
            None,
            glib::clone!(
                #[weak(rename_to = window)]
                self,
                move |_, response| {
                    let close = match response {
                        "discard" => true,
                        "save" => window.finish_edit(),
                        _ => false,
                    };
                    if close {
                        window.imp().close_confirmed.set(true);
                        window.close();
                    }
                }
            ),
        );
        dialog.present(Some(self));
    }

    /// Asks before deleting the selected contacts: "Delete NAME?" for one,
    /// "Delete N contacts?" for several.
    pub fn confirm_delete(&self) {
        if self.is_editing() {
            return;
        }
        let items = self.selected_items();
        match items.as_slice() {
            [] => {}
            [item] => self.ask_delete(vec![item.uid()], &item.display_name(), false),
            items => {
                let n = u32::try_from(items.len()).unwrap_or(u32::MAX);
                // Translators: {} is a number of contacts (always 2 or more).
                let heading = ngettext("Delete {} contact?", "Delete {} contacts?", n)
                    .replace("{}", &items.len().to_string());
                let uids = items.iter().map(ContactObject::uid).collect();
                self.ask_delete_with_heading(uids, &heading, false);
            }
        }
    }

    /// Asks whether to delete the contact being edited (the edit form's
    /// "Delete Contact" button); yes discards the edits and deletes it.
    pub fn confirm_delete_editing(&self) {
        let Some(draft) = self.imp().editor.borrow().as_ref().map(Editor::draft) else {
            return;
        };
        if draft.is_new() {
            return;
        }
        let original = draft.original();
        let name = original.display_name(&self.imp().config.borrow());
        self.ask_delete(vec![original.uid.clone()], &name, true);
    }

    /// The "Delete NAME?" dialog. With `editing`, edit mode ends before the delete.
    fn ask_delete(&self, uids: Vec<String>, name: &str, editing: bool) {
        // Translators: {} is the contact's name.
        let heading = gettext("Delete {}?").replace("{}", name);
        self.ask_delete_with_heading(uids, &heading, editing);
    }

    /// The delete confirmation; "Delete" deletes `uids`.
    fn ask_delete_with_heading(&self, uids: Vec<String>, heading: &str, editing: bool) {
        let dialog = adw::AlertDialog::new(
            Some(heading),
            Some(&gettext("You can undo this right after deleting.")),
        );
        dialog.add_responses(&[
            ("cancel", &gettext("Cancel")),
            ("delete", &gettext("Delete")),
        ]);
        dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        dialog.connect_response(
            None,
            glib::clone!(
                #[weak(rename_to = window)]
                self,
                move |_, response| {
                    if response == "delete" {
                        window.delete_contacts_now(&uids, editing);
                    }
                }
            ),
        );
        dialog.present(Some(self));
    }

    /// Deletes without asking; with `editing`, leaves edit mode first (the edits
    /// are dropped). Used by the dialog and the smoke test.
    pub fn delete_contacts_now(&self, uids: &[String], editing: bool) -> bool {
        if editing && self.is_editing() {
            self.leave_edit();
        }
        self.delete_contacts(uids)
    }

    /// Deletes one contact without asking (the smoke test).
    pub fn delete_contact_now(&self, uid: &str, editing: bool) -> bool {
        self.delete_contacts_now(&[uid.to_owned()], editing)
    }

    /// Deletes one contact without asking (the smoke test).
    pub fn delete_contact(&self, uid: &str) -> bool {
        self.delete_contacts(&[uid.to_owned()])
    }

    /// Moves contacts into the store's hidden `.trash/` folder, selects the
    /// neighbour and shows a toast with Undo. If My Card is among them, it is
    /// cleared (and set again on Undo). Returns whether at least one was deleted.
    pub fn delete_contacts(&self, uids: &[String]) -> bool {
        let imp = self.imp();
        if uids.is_empty() {
            return false;
        }
        let names: Vec<String> = uids
            .iter()
            .filter_map(|uid| self.find_item(uid))
            .map(|item| item.display_name())
            .collect();
        let position = self
            .selection()
            .map(|s| s.selection())
            .filter(|set| !set.is_empty())
            .map(|set| set.minimum());
        let (trashed, failed) = {
            let mut store = imp.store.borrow_mut();
            let Some(store) = store.as_mut() else {
                return false;
            };
            store.delete_many(uids)
        };
        for (uid, err) in &failed {
            tracing::error!("cannot delete {uid}: {err}");
        }
        if trashed.is_empty() {
            self.toast(&gettext("The contacts could not be deleted"));
            return false;
        }
        for item in &trashed {
            tracing::info!("deleted contact {}", item.uid);
        }
        let me = imp.config.borrow().me_uid.clone();
        let cleared_me = me.filter(|me| trashed.iter().any(|t| &t.uid == me));
        if cleared_me.is_some() {
            let mut config = imp.config.borrow().clone();
            config.me_uid = None;
            self.apply_config(config);
        }
        self.select_none();
        self.reload();
        if let Some(position) = position.filter(|p| *p != gtk::INVALID_LIST_POSITION) {
            let count = self.selection().map_or(0, |s| s.n_items());
            if count > 0 && !imp.inner_split.is_collapsed() {
                self.select_position(position.min(count - 1), false);
            }
        }
        if imp.inner_split.is_collapsed() {
            imp.inner_split.set_show_content(false);
        }
        self.show_selected_card(true);
        self.update_actions();

        let text = match (trashed.len(), names.as_slice()) {
            // Translators: {} is the contact's name.
            (1, [name]) => gettext("{} deleted").replace("{}", name),
            (n, _) => {
                let count = u32::try_from(n).unwrap_or(u32::MAX);
                // Translators: {} is a number of contacts.
                ngettext("{} contact deleted", "{} contacts deleted", count)
                    .replace("{}", &n.to_string())
            }
        };
        let toast = adw::Toast::new(&text);
        toast.set_button_label(Some(&gettext("Undo")));
        toast.set_timeout(10);
        let trashed = Rc::new(trashed);
        imp.last_delete
            .replace(Some((trashed.clone(), cleared_me.clone())));
        toast.connect_button_clicked(glib::clone!(
            #[weak(rename_to = window)]
            self,
            move |_| {
                window.undo_delete(&trashed, cleared_me.clone());
            }
        ));
        imp.toast_overlay.add_toast(toast);
        if !failed.is_empty() {
            self.toast(&gettext("Some contacts could not be deleted"));
        }
        true
    }

    /// Undo of [`ContactsWindow::delete_contacts`]: moves the files back, sets My
    /// Card again if it was cleared (and nothing else was made My Card since) and
    /// selects the restored contacts.
    pub fn undo_delete(&self, trashed: &[Trashed], me: Option<String>) -> bool {
        let imp = self.imp();
        imp.last_delete.replace(None);
        let (restored, failed) = {
            let mut store = imp.store.borrow_mut();
            let Some(store) = store.as_mut() else {
                return false;
            };
            store.restore(trashed)
        };
        for (uid, err) in &failed {
            tracing::error!("cannot restore {uid}: {err}");
        }
        tracing::info!("restored {} contacts", restored.len());
        if let Some(me) = me.filter(|me| restored.contains(me)) {
            if imp.config.borrow().me_uid.is_none() {
                let mut config = imp.config.borrow().clone();
                config.me_uid = Some(me);
                self.apply_config(config);
            }
        }
        self.reload();
        match restored.as_slice() {
            [] => {}
            [uid] => {
                self.select_uid(uid, false);
            }
            uids => {
                self.select_uids(uids);
            }
        }
        self.show_selected_card(true);
        self.update_actions();
        if !failed.is_empty() {
            self.toast(&gettext("Some contacts could not be restored"));
        }
        !restored.is_empty()
    }

    /// Undoes the last delete, like the toast's Undo button (the smoke test).
    pub fn undo_last_delete(&self) -> bool {
        let last = self.imp().last_delete.borrow().clone();
        last.is_some_and(|(trashed, me)| self.undo_delete(&trashed, me))
    }

    /// How many contacts are selected (for the smoke test).
    pub fn selection_size(&self) -> u64 {
        self.selected_count()
    }

    /// Selects the first `n` contacts of the list (the smoke test).
    pub fn select_first(&self, n: u32) {
        if let Some(selection) = self.selection() {
            let n = n.min(selection.n_items());
            if n > 0 {
                self.with_suppressed_nav(false, || {
                    selection.select_range(0, n, true);
                });
            }
        }
    }

    /// Clears the store's hidden `.trash/` folder at startup: deleted contacts that
    /// were not undone go to the desktop's trash (or are removed if there is none).
    fn empty_store_trash(&self) {
        let files = match self.imp().store.borrow().as_ref() {
            Some(store) => store.trash_files(),
            None => return,
        };
        for file in files {
            let result = gio::File::for_path(&file)
                .trash(gio::Cancellable::NONE)
                .map_err(|e| e.to_string())
                .or_else(|_| std::fs::remove_file(&file).map_err(|e| e.to_string()));
            if let Err(err) = result {
                tracing::warn!("cannot empty {}: {err}", file.display());
            }
        }
    }

    // ----- Import, export, My Card, settings (M7) -----

    /// Escape in the search entry or the list clears the search (and keeps the
    /// search bar, which would otherwise hide itself).
    fn setup_escape(&self) {
        let imp = self.imp();
        imp.search_entry.connect_stop_search(glib::clone!(
            #[weak(rename_to = window)]
            self,
            move |_| window.clear_search()
        ));
        let controller = gtk::ShortcutController::new();
        controller.add_shortcut(gtk::Shortcut::new(
            gtk::ShortcutTrigger::parse_string("Escape"),
            Some(gtk::CallbackAction::new(glib::clone!(
                #[weak(rename_to = window)]
                self,
                #[upgrade_or]
                glib::Propagation::Proceed,
                move |_, _| {
                    if window.imp().search_entry.text().is_empty() {
                        glib::Propagation::Proceed
                    } else {
                        window.clear_search();
                        glib::Propagation::Stop
                    }
                }
            ))),
        ));
        imp.contact_list.add_controller(controller);
    }

    /// Empties the search field and shows every contact.
    pub fn clear_search(&self) {
        let imp = self.imp();
        imp.search_bar.set_search_mode(true);
        if !imp.search_entry.text().is_empty() {
            imp.search_entry.set_text("");
            self.set_search("");
        }
    }

    /// Dropping `.vcf` files onto the window imports them (drags that start in this
    /// window are ignored, so dragging a contact around never re-imports it).
    fn setup_drop_target(&self) {
        let target = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        target.connect_accept(|_, drop| {
            drop.drag().is_none() && drop.formats().contains_type(gdk::FileList::static_type())
        });
        target.connect_drop(glib::clone!(
            #[weak(rename_to = window)]
            self,
            #[upgrade_or]
            false,
            move |_, value, _, _| {
                let Ok(list) = value.get::<gdk::FileList>() else {
                    return false;
                };
                window.import_gio_files(list.files());
                true
            }
        ));
        self.imp().toast_overlay.add_controller(target);
    }

    /// Opens the file chooser for `.vcf` files to import.
    pub fn choose_import_files(&self) {
        if self.is_editing() || self.imp().store.borrow().is_none() {
            return;
        }
        let filter = gtk::FileFilter::new();
        filter.set_name(Some(&gettext("vCard Files")));
        filter.add_mime_type("text/vcard");
        filter.add_mime_type("text/x-vcard");
        filter.add_mime_type("text/directory");
        filter.add_suffix("vcf");
        filter.add_suffix("vcard");
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        let dialog = gtk::FileDialog::builder()
            .title(gettext("Import Contacts"))
            .accept_label(gettext("Import"))
            .modal(true)
            .filters(&filters)
            .default_filter(&filter)
            .build();
        dialog.open_multiple(
            Some(self),
            gio::Cancellable::NONE,
            glib::clone!(
                #[weak(rename_to = window)]
                self,
                move |result| match result {
                    Ok(model) => {
                        let files = (0..model.n_items())
                            .filter_map(|i| model.item(i).and_downcast::<gio::File>())
                            .collect();
                        window.import_gio_files(files);
                    }
                    Err(err) => {
                        if !err.matches(gtk::DialogError::Dismissed) {
                            tracing::warn!("file dialog failed: {err}");
                        }
                    }
                }
            ),
        );
    }

    /// Imports `files` given on the command line (as from a double-click on a .vcf),
    /// asking first if some of their contacts exist already. Ignored while editing.
    pub fn import_files(&self, files: Vec<gio::File>) {
        if self.is_editing() || self.imp().store.borrow().is_none() {
            tracing::warn!("not importing {} file(s) now", files.len());
            return;
        }
        self.import_gio_files(files);
    }

    /// Reads the given files and imports them.
    fn import_gio_files(&self, files: Vec<gio::File>) {
        let mut read = Vec::new();
        let mut failed = Vec::new();
        for file in files {
            let name = file
                .basename()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| file.uri().to_string());
            match file.load_contents(gio::Cancellable::NONE) {
                Ok((bytes, _)) => read.push(ImportFile {
                    name,
                    bytes: bytes.to_vec(),
                }),
                Err(err) => failed.push(format!("{name}: {err}")),
            }
        }
        self.start_import(read, failed);
    }

    /// Imports `files` after asking: "Import N Contacts?", with the option to put
    /// them into a new list and, if some exist already, what to do with those.
    /// `failed` lists files that could not be read.
    pub fn start_import(&self, files: Vec<ImportFile>, failed: Vec<String>) {
        if self.is_editing() {
            return;
        }
        let conflicts = {
            let mut store = self.imp().store.borrow_mut();
            let Some(store) = store.as_mut() else {
                return;
            };
            transfer::count_conflicts(store, &files)
        };
        let count = transfer::count_contacts(&files);
        if count == 0 {
            // Nothing to ask about: report the failures (or import lists only).
            self.import_now(&files, OnConflict::Replace, &NewList::None, failed);
            return;
        }
        let n = u32::try_from(count).unwrap_or(u32::MAX);
        // Translators: {} is a number of contacts.
        let heading = ngettext("Import {} Contact?", "Import {} Contacts?", n)
            .replace("{}", &count.to_string());
        let body = (conflicts > 0).then(|| {
            let c = u32::try_from(conflicts).unwrap_or(u32::MAX);
            ngettext(
                "One of the imported contacts is already in Contacts. Replace it with the imported version?",
                "{} of the imported contacts are already in Contacts. Replace them with the imported versions?",
                c,
            )
            .replace("{}", &conflicts.to_string())
        });
        let dialog = adw::AlertDialog::new(Some(&heading), body.as_deref());

        let switch = adw::SwitchRow::new();
        switch.set_title(&gettext("Add to a New List"));
        let list = gtk::ListBox::new();
        list.set_selection_mode(gtk::SelectionMode::None);
        list.add_css_class("boxed-list");
        list.append(&switch);
        let name_row = match files.as_slice() {
            [file] => {
                let row = adw::EntryRow::new();
                row.set_title(&gettext("List Name"));
                row.set_text(&transfer::list_name_for_file(&file.name));
                switch
                    .bind_property("active", &row, "sensitive")
                    .sync_create()
                    .build();
                list.append(&row);
                Some(row)
            }
            _ => {
                switch.set_subtitle(&gettext("One list per file, named after the file"));
                None
            }
        };
        dialog.set_extra_child(Some(&list));

        if conflicts > 0 {
            dialog.add_responses(&[
                ("cancel", &gettext("Cancel")),
                ("keep-both", &gettext("Keep Both")),
                ("skip", &gettext("Skip")),
                ("replace", &gettext("Replace")),
            ]);
            dialog.set_response_appearance("replace", adw::ResponseAppearance::Suggested);
            dialog.set_default_response(Some("replace"));
        } else {
            dialog.add_responses(&[
                ("cancel", &gettext("Cancel")),
                ("import", &gettext("Import")),
            ]);
            dialog.set_response_appearance("import", adw::ResponseAppearance::Suggested);
            dialog.set_default_response(Some("import"));
        }
        dialog.set_close_response("cancel");
        dialog.connect_response(
            None,
            glib::clone!(
                #[weak(rename_to = window)]
                self,
                #[weak]
                switch,
                #[strong]
                name_row,
                move |_, response| {
                    window.imp().import_dialog.replace(None);
                    let on_conflict = match response {
                        "replace" | "import" => OnConflict::Replace,
                        "skip" => OnConflict::Skip,
                        "keep-both" => OnConflict::KeepBoth,
                        _ => return,
                    };
                    let new_list = if !switch.is_active() {
                        NewList::None
                    } else if let Some(row) = &name_row {
                        let name = row.text().trim().to_owned();
                        if name.is_empty() {
                            NewList::Named(gettext("Imported Contacts"))
                        } else {
                            NewList::Named(name)
                        }
                    } else {
                        NewList::PerFile
                    };
                    window.import_now(&files, on_conflict, &new_list, failed.clone());
                }
            ),
        );
        self.imp()
            .import_dialog
            .replace(Some((dialog.clone(), switch, name_row)));
        dialog.present(Some(self));
    }

    /// Answers the open import dialog as if clicked: `list` turns on "Add to a New
    /// List" with that name (for the smoke test). Returns false if none is open.
    pub fn answer_import_dialog(&self, response: &str, list: Option<&str>) -> bool {
        let Some((dialog, switch, name_row)) = self.imp().import_dialog.borrow().clone() else {
            return false;
        };
        if let Some(name) = list {
            switch.set_active(true);
            if let Some(row) = &name_row {
                row.set_text(name);
            }
        }
        dialog.emit_by_name::<()>("response", &[&response]);
        dialog.force_close();
        true
    }

    /// Imports without asking, reloads, selects the first imported contact (and the
    /// new list, if one was made) and shows the report as a toast.
    pub fn import_now(
        &self,
        files: &[ImportFile],
        on_conflict: OnConflict,
        new_list: &NewList,
        failed: Vec<String>,
    ) {
        let mut report = {
            let mut store = self.imp().store.borrow_mut();
            let Some(store) = store.as_mut() else {
                return;
            };
            transfer::import_files(store, files, on_conflict, new_list)
        };
        report.failed.extend(failed);
        tracing::info!(
            "imported: {} added, {} replaced, {} skipped, {} failed, {} lists",
            report.added.len(),
            report.replaced.len(),
            report.skipped.len(),
            report.failed.len(),
            report.lists.len()
        );
        for failure in &report.failed {
            tracing::warn!("import failed: {failure}");
        }
        self.reload();
        if *new_list != NewList::None {
            if let Some(list) = report.lists.last() {
                self.select_list(Some(list));
            }
        }
        if let Some(uid) = transfer::first_imported(&report) {
            self.show_contact(uid);
        }
        let toast = adw::Toast::new(&transfer::report_summary(&report));
        if !report.failed.is_empty() {
            toast.set_button_label(Some(&gettext("Details")));
            toast.set_timeout(10);
            let details = transfer::report_details(&report);
            toast.connect_button_clicked(glib::clone!(
                #[weak(rename_to = window)]
                self,
                move |_| window.show_import_details(&details)
            ));
        }
        self.imp().toast_overlay.add_toast(toast);
        self.update_actions();
    }

    fn show_import_details(&self, details: &str) {
        let dialog = adw::AlertDialog::new(Some(&gettext("Import Problems")), None);
        let view = gtk::TextView::new();
        view.set_editable(false);
        view.set_cursor_visible(false);
        view.set_wrap_mode(gtk::WrapMode::WordChar);
        view.set_monospace(true);
        view.buffer().set_text(details);
        let scroller = gtk::ScrolledWindow::builder()
            .child(&view)
            .min_content_height(120)
            .max_content_height(300)
            .propagate_natural_height(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        scroller.add_css_class("card");
        dialog.set_extra_child(Some(&scroller));
        dialog.add_response("close", &gettext("Close"));
        dialog.present(Some(self));
    }

    /// The contacts and names to drag when the row of `uid` is dragged: the whole
    /// selection if that row is part of it, else only that contact.
    /// They are also remembered, so a drop on a list in the sidebar knows them.
    pub(crate) fn drag_contacts(&self, uid: &str) -> (Vec<Contact>, Vec<String>) {
        let selected = self.selected_items();
        let items: Vec<ContactObject> = if selected.iter().any(|c| c.uid() == uid) {
            selected
        } else {
            self.find_item(uid).into_iter().collect()
        };
        self.imp()
            .dragging
            .replace(items.iter().map(ContactObject::uid).collect());
        (
            items.iter().map(ContactObject::contact).collect(),
            items.iter().map(ContactObject::display_name).collect(),
        )
    }

    pub(crate) fn find_item(&self, uid: &str) -> Option<ContactObject> {
        let contacts = self.contacts();
        (0..contacts.n_items())
            .filter_map(|i| contacts.item(i).and_downcast::<ContactObject>())
            .find(|c| c.uid() == uid)
    }

    fn contact_exists(&self, uid: &str) -> bool {
        self.find_item(uid).is_some()
    }

    /// "Export Selected…": the selected contacts.
    pub fn export_selected(&self) {
        let items = self.selected_items();
        if !items.is_empty() {
            self.export_dialog(items, None);
        }
    }

    /// "Export All…": every contact, in list order.
    pub fn export_all(&self) {
        let Some(sorted) = self
            .imp()
            .filtered
            .borrow()
            .as_ref()
            .and_then(|f| f.model())
        else {
            return;
        };
        let items: Vec<ContactObject> = (0..sorted.n_items())
            .filter_map(|i| sorted.item(i).and_downcast::<ContactObject>())
            .collect();
        if !items.is_empty() {
            self.export_dialog(items, None);
        }
    }

    /// Exports every contact to `file` without dialogs (for the smoke test).
    pub fn export_all_to(&self, file: &gio::File, version: contacts_core::Version) {
        let contacts: Vec<Contact> = {
            let contacts = self.contacts();
            (0..contacts.n_items())
                .filter_map(|i| contacts.item(i).and_downcast::<ContactObject>())
                .map(|c| c.contact())
                .collect()
        };
        self.write_export(file, &contacts, version, None);
    }

    /// Asks for the format, then for the file, then writes it. With `group` (a list
    /// exported from the sidebar), the dialog offers to add the list's own card.
    pub(crate) fn export_dialog(&self, items: Vec<ContactObject>, group: Option<Group>) {
        if self.is_editing() {
            return;
        }
        let imp = self.imp();
        let dialog = adw::AlertDialog::new(Some(&transfer::export_heading(items.len())), None);
        // A list's file is named after the list.
        let name = group
            .as_ref()
            .map(|g| format!("{}.vcf", transfer::sanitize_file_stem(&g.name)))
            .filter(|n| n != ".vcf");
        let formats: Vec<String> = transfer::EXPORT_FORMATS
            .iter()
            .map(|v| transfer::format_label(*v))
            .collect();
        let formats: Vec<&str> = formats.iter().map(String::as_str).collect();
        let format_row = adw::ComboRow::new();
        format_row.set_title(&gettext("Format"));
        format_row.set_model(Some(&gtk::StringList::new(&formats)));
        format_row.set_selected(imp.export_format.get());
        let list = gtk::ListBox::new();
        list.set_selection_mode(gtk::SelectionMode::None);
        list.add_css_class("boxed-list");
        list.append(&format_row);
        let with_list = adw::SwitchRow::new();
        with_list.set_title(&gettext("Include the List"));
        with_list.set_subtitle(&gettext(
            "Lets Contacts rebuild the list on import. Other apps may show it as an empty contact.",
        ));
        if group.is_some() {
            list.append(&with_list);
        }
        dialog.set_extra_child(Some(&list));
        dialog.add_responses(&[
            ("cancel", &gettext("Cancel")),
            ("export", &gettext("Export…")),
        ]);
        dialog.set_response_appearance("export", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("export"));
        dialog.set_close_response("cancel");
        dialog.connect_response(
            None,
            glib::clone!(
                #[weak(rename_to = window)]
                self,
                #[weak]
                format_row,
                #[weak]
                with_list,
                move |_, response| {
                    if response != "export" {
                        return;
                    }
                    let index = format_row.selected();
                    window.imp().export_format.set(index);
                    let version = transfer::EXPORT_FORMATS
                        .get(index as usize)
                        .copied()
                        .unwrap_or(contacts_core::Version::V3);
                    let group = group.clone().filter(|_| with_list.is_active());
                    window.choose_export_file(&items, version, group, name.clone());
                }
            ),
        );
        dialog.present(Some(self));
    }

    fn choose_export_file(
        &self,
        items: &[ContactObject],
        version: contacts_core::Version,
        group: Option<Group>,
        file_name: Option<String>,
    ) {
        let names: Vec<String> = items.iter().map(ContactObject::display_name).collect();
        let contacts: Vec<Contact> = items.iter().map(ContactObject::contact).collect();
        let dialog = gtk::FileDialog::builder()
            .title(gettext("Export Contacts"))
            .accept_label(gettext("Export"))
            .modal(true)
            .initial_name(file_name.unwrap_or_else(|| transfer::export_file_name(&names)))
            .build();
        dialog.save(
            Some(self),
            gio::Cancellable::NONE,
            glib::clone!(
                #[weak(rename_to = window)]
                self,
                move |result| match result {
                    Ok(file) => window.write_export(&file, &contacts, version, group.as_ref()),
                    Err(err) => {
                        if !err.matches(gtk::DialogError::Dismissed) {
                            tracing::warn!("file dialog failed: {err}");
                        }
                    }
                }
            ),
        );
    }

    /// Writes `contacts` (and the card of `group`, if given) to `file` and reports
    /// the result as a toast.
    pub fn write_export(
        &self,
        file: &gio::File,
        contacts: &[Contact],
        version: contacts_core::Version,
        group: Option<&Group>,
    ) {
        let mut text = contacts_core::export_contacts(contacts, version);
        if let Some(group) = group {
            text.push_str(&contacts_core::export_groups([group], version));
        }
        let result = file.replace_contents(
            text.as_bytes(),
            None,
            false,
            gio::FileCreateFlags::PRIVATE | gio::FileCreateFlags::REPLACE_DESTINATION,
            gio::Cancellable::NONE,
        );
        match result {
            Ok(_) => {
                let n = u32::try_from(contacts.len()).unwrap_or(u32::MAX);
                tracing::info!("exported {} contacts to {}", contacts.len(), file.uri());
                // Translators: {} is a number of contacts.
                self.toast(
                    &ngettext("{} contact exported", "{} contacts exported", n)
                        .replace("{}", &contacts.len().to_string()),
                );
            }
            Err(err) => {
                tracing::error!("cannot export to {}: {err}", file.uri());
                self.toast(&gettext("The contacts could not be exported"));
            }
        }
    }

    /// "Make This My Card".
    pub fn make_selected_my_card(&self) {
        let Some(uid) = self.selected_uid() else {
            return;
        };
        let mut config = self.imp().config.borrow().clone();
        config.me_uid = Some(uid);
        self.apply_config(config);
    }

    /// "Go to My Card".
    pub fn go_to_my_card(&self) {
        let me = self.imp().config.borrow().me_uid.clone();
        if !me.is_some_and(|uid| self.show_contact(&uid)) {
            self.toast(&gettext("Contact not found"));
        }
    }

    /// The current settings.
    pub fn config(&self) -> Config {
        self.imp().config.borrow().clone()
    }

    /// Saves `config` to `config.toml` and applies it to the window.
    pub fn apply_config(&self, config: Config) {
        let imp = self.imp();
        if let Some(path) = imp.paths.borrow().as_ref().map(|p| p.config_file.clone()) {
            if let Err(err) = config.save(&path) {
                tracing::error!("cannot save settings: {err}");
                self.toast(&gettext("The settings could not be saved"));
            }
        }
        imp.config.replace(config);
        self.refresh_items();
    }

    /// Opens the Preferences dialog.
    pub fn show_preferences(&self) {
        if self.is_editing() {
            return;
        }
        let dialog = prefs::dialog(
            &self.imp().config.borrow(),
            glib::clone!(
                #[weak(rename_to = window)]
                self,
                move |config| {
                    // Keep a My Card set elsewhere meanwhile.
                    let me = window.imp().config.borrow().me_uid.clone();
                    window.apply_config(Config {
                        me_uid: me,
                        ..config
                    });
                }
            ),
        );
        dialog.present(Some(self));
    }

    /// Opens the About dialog.
    pub fn show_about(&self) {
        let dialog = adw::AboutDialog::builder()
            .application_name(gettext("Contacts"))
            .application_icon(crate::APP_ID)
            .version(env!("CARGO_PKG_VERSION"))
            .developer_name("Juergen74")
            .developers(["Juergen74", "Claude"])
            .comments(gettext(
                "Your address book, modelled on Apple Contacts. It also tells the FritzMonitor call monitor who is calling.",
            ))
            .website("https://github.com/Juergen74/Contacts")
            .issue_url("https://github.com/Juergen74/Contacts/issues")
            .translator_credits(gettext("translator-credits"))
            .license_type(gtk::License::MitX11)
            .build();
        dialog.present(Some(self));
    }

    /// Shows a toast (for the smoke test and messages from the command line).
    pub fn show_toast(&self, text: &str) {
        self.toast(text);
    }

    /// Changes the draft in edit mode (for the smoke test).
    pub fn update_draft(&self, f: impl FnOnce(&mut ContactDraft)) {
        if let Some(editor) = self.imp().editor.borrow().as_ref() {
            editor.update(f);
        }
    }

    pub(crate) fn toast(&self, text: &str) {
        self.imp().toast_overlay.add_toast(adw::Toast::new(text));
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
            sidebar: imp.sidebar_wanted.get(),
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

fn row_factory(window: &ContactsWindow) -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    let window = window.downgrade();
    factory.connect_setup(move |_, item| {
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

        // Right-click: Add to List, Remove from List, Export, Delete.
        let menu_item = item.downgrade();
        crate::lists::add_contact_menu(&row, window.clone(), move || {
            menu_item
                .upgrade()
                .and_then(|i| i.item())
                .and_downcast::<ContactObject>()
                .map(|c| c.uid())
        });

        // Dragging a row gives a .vcf file (the whole selection if the row is in it).
        let weak_item = item.downgrade();
        let window = window.clone();
        dnd::add_drag_source(&row, move || {
            let uid = weak_item
                .upgrade()
                .and_then(|i| i.item())
                .and_downcast::<ContactObject>()
                .map(|c| c.uid());
            match (window.upgrade(), uid) {
                (Some(window), Some(uid)) => window.drag_contacts(&uid),
                _ => (Vec::new(), Vec::new()),
            }
        });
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
