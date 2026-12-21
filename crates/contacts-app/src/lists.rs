//! Lists (Apple calls them groups) in the window (M12): the sidebar rows with their
//! counts, creating, renaming, deleting and exporting lists, dropping contacts on a
//! list, removing contacts from the list shown, and the contact list's context menu.

use crate::contact_object::ContactObject;
use crate::transfer;
use crate::window::ContactsWindow;
use adw::prelude::*;
use adw::subclass::prelude::*;
use contacts_core::Group;
use gettextrs::{gettext, ngettext};
use gtk::{gdk, gio, glib};
use std::collections::HashSet;

/// One list in the sidebar.
#[derive(Debug)]
pub struct ListRow {
    /// The list's UID.
    pub uid: String,
    /// The row in the sidebar.
    pub row: gtk::ListBoxRow,
    name: gtk::Label,
    count: gtk::Label,
    entry: gtk::Entry,
    stack: gtk::Stack,
}

impl ListRow {
    fn set(&self, group: &Group) {
        self.name.set_label(&group.name);
        self.count.set_label(&group.members.len().to_string());
        self.row
            .update_property(&[gtk::accessible::Property::Label(&group.name)]);
    }
}

/// Sorts lists by name (without case and accents), like the sidebar shows them.
pub fn sort_groups(groups: &mut [Group]) {
    groups.sort_by_cached_key(|g| (contacts_core::fold(&g.name), g.name.clone(), g.uid.clone()));
}

/// A menu item that activates `action` with the string `target`.
fn item(label: &str, action: &str, target: &str) -> gio::MenuItem {
    let item = gio::MenuItem::new(Some(label), None);
    item.set_action_and_target_value(Some(action), Some(&target.to_variant()));
    item
}

/// The right-click menu of a list in the sidebar.
fn list_menu(uid: &str) -> gio::Menu {
    let menu = gio::Menu::new();
    let section = gio::Menu::new();
    section.append_item(&item(&gettext("Rename"), "win.rename-list", uid));
    section.append_item(&item(&gettext("Export List…"), "win.export-list", uid));
    menu.append_section(None, &section);
    let section = gio::Menu::new();
    section.append_item(&item(&gettext("Delete List…"), "win.delete-list", uid));
    menu.append_section(None, &section);
    menu
}

/// Shows `popover` at (`x`, `y`) of its parent.
fn popup_at(popover: &gtk::PopoverMenu, x: f64, y: f64) {
    #[allow(clippy::cast_possible_truncation)]
    popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    popover.popup();
}

impl ContactsWindow {
    /// Connects the sidebar: picking a row shows that list, Delete on a list asks
    /// to delete it.
    pub(crate) fn setup_lists(&self) {
        let imp = self.imp();
        imp.groups_list.select_row(Some(&*imp.all_contacts_row));
        imp.groups_list.connect_row_selected(glib::clone!(
            #[weak(rename_to = window)]
            self,
            move |_, row| {
                if window.imp().syncing_lists.get() {
                    return;
                }
                let Some(row) = row else {
                    return;
                };
                let uid = window.list_uid_of_row(row);
                window.show_list(uid.as_deref());
            }
        ));
        imp.groups_list.connect_row_activated(glib::clone!(
            #[weak(rename_to = window)]
            self,
            move |_, _| window.hide_overlay_sidebar()
        ));
        let controller = gtk::ShortcutController::new();
        controller.add_shortcut(gtk::Shortcut::new(
            gtk::ShortcutTrigger::parse_string("Delete|KP_Delete"),
            Some(gtk::CallbackAction::new(glib::clone!(
                #[weak(rename_to = window)]
                self,
                #[upgrade_or]
                glib::Propagation::Proceed,
                move |_, _| {
                    let current = window.imp().current_list.borrow().clone();
                    match current {
                        Some(uid) if window.imp().renaming.borrow().is_none() => {
                            window.confirm_delete_list(&uid);
                            glib::Propagation::Stop
                        }
                        _ => glib::Propagation::Proceed,
                    }
                }
            ))),
        ));
        imp.groups_list.add_controller(controller);
    }

    fn list_uid_of_row(&self, row: &gtk::ListBoxRow) -> Option<String> {
        self.imp()
            .list_rows
            .borrow()
            .iter()
            .find(|r| &r.row == row)
            .map(|r| r.uid.clone())
    }

    /// Brings the sidebar in line with `groups` (from a load) and the filter in line
    /// with the members of the list shown. Returns whether the list shown changed.
    pub(crate) fn update_lists(&self, mut groups: Vec<Group>) -> bool {
        let imp = self.imp();
        sort_groups(&mut groups);
        let same_rows = {
            let rows = imp.list_rows.borrow();
            rows.len() == groups.len() && rows.iter().zip(&groups).all(|(r, g)| r.uid == g.uid)
        };
        if same_rows {
            let renaming = imp.renaming.borrow().clone();
            for (row, group) in imp.list_rows.borrow().iter().zip(&groups) {
                // Leave a name being edited alone.
                if renaming.as_deref() != Some(group.uid.as_str()) {
                    row.set(group);
                } else {
                    row.count.set_label(&group.members.len().to_string());
                }
            }
        } else {
            self.rebuild_list_rows(&groups);
        }
        imp.groups.replace(groups);

        // The list shown may be gone.
        let current = imp.current_list.borrow().clone();
        let group = current.as_deref().and_then(|uid| self.group(uid));
        if current.is_some() && group.is_none() {
            self.select_list(None);
            return true;
        }
        if let Some(group) = &group {
            imp.list_page.set_title(&group.name);
        }
        let members: Option<HashSet<String>> = group.map(|g| g.members.into_iter().collect());
        let changed = *imp.list_members.borrow() != members;
        if changed {
            imp.list_members.replace(members);
            if let Some(filter) = imp.filter.borrow().as_ref() {
                filter.changed(gtk::FilterChange::Different);
            }
        }
        changed
    }

    fn rebuild_list_rows(&self, groups: &[Group]) {
        let imp = self.imp();
        imp.syncing_lists.set(true);
        for row in imp.list_rows.take() {
            imp.groups_list.remove(&row.row);
        }
        imp.renaming.replace(None);
        let rows: Vec<ListRow> = groups.iter().map(|g| self.build_list_row(g)).collect();
        for row in &rows {
            imp.groups_list.append(&row.row);
        }
        let current = imp.current_list.borrow().clone();
        let selected = current
            .and_then(|uid| rows.iter().find(|r| r.uid == uid).map(|r| r.row.clone()))
            .unwrap_or_else(|| imp.all_contacts_row.get());
        imp.groups_list.select_row(Some(&selected));
        imp.list_rows.replace(rows);
        imp.syncing_lists.set(false);
    }

    fn build_list_row(&self, group: &Group) -> ListRow {
        let uid = group.uid.clone();
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let icon = gtk::Image::from_icon_name("view-list-symbolic");
        let name = gtk::Label::new(None);
        name.set_xalign(0.0);
        name.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let entry = gtk::Entry::new();
        entry.set_hexpand(true);
        let stack = gtk::Stack::new();
        stack.set_hexpand(true);
        stack.set_hhomogeneous(false);
        stack.add_named(&name, Some("label"));
        stack.add_named(&entry, Some("entry"));
        stack.set_visible_child_name("label");
        let count = gtk::Label::new(None);
        count.add_css_class("dim-label");
        content.append(&icon);
        content.append(&stack);
        content.append(&count);

        // Right-click: Rename, Export, Delete.
        let menu = gtk::PopoverMenu::from_model(Some(&list_menu(&uid)));
        menu.set_has_arrow(false);
        menu.set_halign(gtk::Align::Start);
        content.append(&menu);
        let right_click = gtk::GestureClick::new();
        right_click.set_button(gdk::BUTTON_SECONDARY);
        right_click.connect_pressed(glib::clone!(
            #[weak]
            menu,
            move |gesture, _, x, y| {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                popup_at(&menu, x, y);
            }
        ));
        content.add_controller(right_click);

        // Double-click renames.
        let double_click = gtk::GestureClick::new();
        double_click.connect_pressed(glib::clone!(
            #[weak(rename_to = window)]
            self,
            #[strong]
            uid,
            move |_, n, _, _| {
                if n == 2 {
                    window.begin_rename(&uid);
                }
            }
        ));
        content.add_controller(double_click);

        // Enter saves the new name, Escape keeps the old one, so does leaving the
        // field (which saves).
        entry.connect_activate(glib::clone!(
            #[weak(rename_to = window)]
            self,
            move |_| window.commit_rename()
        ));
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed(glib::clone!(
            #[weak(rename_to = window)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, _| {
                if key == gdk::Key::Escape {
                    window.cancel_rename();
                    glib::Propagation::Stop
                } else {
                    glib::Propagation::Proceed
                }
            }
        ));
        entry.add_controller(keys);
        let focus = gtk::EventControllerFocus::new();
        focus.connect_leave(glib::clone!(
            #[weak(rename_to = window)]
            self,
            move |_| {
                // Not while the window itself loses the focus (another app).
                if window.is_active() {
                    window.commit_rename();
                }
            }
        ));
        entry.add_controller(focus);

        let row = gtk::ListBoxRow::new();
        row.set_child(Some(&content));

        // Dropping contacts dragged from the list adds them to this list.
        let target = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        target.connect_accept(glib::clone!(
            #[weak(rename_to = window)]
            self,
            #[upgrade_or]
            false,
            move |_, drop| drop.drag().is_some() && !window.imp().dragging.borrow().is_empty()
        ));
        target.connect_drop(glib::clone!(
            #[weak(rename_to = window)]
            self,
            #[strong]
            uid,
            #[upgrade_or]
            false,
            move |_, _, _, _| window.drop_dragged_on_list(&uid)
        ));
        row.add_controller(target);

        let list_row = ListRow {
            uid,
            row,
            name,
            count,
            entry,
            stack,
        };
        list_row.set(group);
        list_row
    }

    /// The list with this UID (from the last load).
    pub fn group(&self, uid: &str) -> Option<Group> {
        self.imp()
            .groups
            .borrow()
            .iter()
            .find(|g| g.uid == uid)
            .cloned()
    }

    /// Every list, sorted by name (from the last load).
    pub fn groups(&self) -> Vec<Group> {
        self.imp().groups.borrow().clone()
    }

    /// The UID of the list shown (None: All Contacts).
    pub fn current_list(&self) -> Option<String> {
        self.imp().current_list.borrow().clone()
    }

    /// Whether a list is shown that has no contacts.
    pub(crate) fn current_list_is_empty(&self) -> bool {
        self.imp()
            .list_members
            .borrow()
            .as_ref()
            .is_some_and(HashSet::is_empty)
    }

    /// Shows the list `uid` (None: All Contacts) and selects its row in the sidebar.
    pub fn select_list(&self, uid: Option<&str>) {
        let imp = self.imp();
        let row = match uid {
            Some(uid) => imp
                .list_rows
                .borrow()
                .iter()
                .find(|r| r.uid == uid)
                .map(|r| r.row.clone()),
            None => Some(imp.all_contacts_row.get()),
        };
        let Some(row) = row else {
            return;
        };
        imp.syncing_lists.set(true);
        imp.groups_list.select_row(Some(&row));
        imp.syncing_lists.set(false);
        self.show_list(uid);
    }

    /// Filters the contact list to the list `uid` (None: every contact). The
    /// selection stays if it is in the list, else the first contact is selected.
    fn show_list(&self, uid: Option<&str>) {
        let imp = self.imp();
        let group = uid.and_then(|uid| self.group(uid));
        let uid = group.as_ref().map(|g| g.uid.clone());
        if *imp.current_list.borrow() == uid && uid.is_some() == imp.list_members.borrow().is_some()
        {
            return;
        }
        if imp.renaming.borrow().is_some() {
            self.commit_rename();
        }
        let selected = self.selected_uids();
        let title = group
            .as_ref()
            .map_or_else(|| gettext("All Contacts"), |g| g.name.clone());
        imp.list_page.set_title(&title);
        imp.current_list.replace(uid);
        imp.list_members
            .replace(group.map(|g| g.members.into_iter().collect()));
        if let Some(filter) = imp.filter.borrow().as_ref() {
            filter.changed(gtk::FilterChange::Different);
        }
        self.restore_selection(&selected);
        self.show_selected_card(true);
        self.update_list_stack();
        self.update_actions();
    }

    /// Shows the list named `name` (case and accents ignored). Returns false if
    /// there is none (for the smoke test).
    pub fn select_list_named(&self, name: &str) -> bool {
        let folded = contacts_core::fold(name);
        let uid = self
            .groups()
            .into_iter()
            .find(|g| contacts_core::fold(&g.name) == folded)
            .map(|g| g.uid);
        match uid {
            Some(uid) => {
                self.select_list(Some(&uid));
                true
            }
            None => false,
        }
    }

    fn list_names(&self) -> Vec<String> {
        self.imp()
            .groups
            .borrow()
            .iter()
            .map(|g| g.name.clone())
            .collect()
    }

    /// Creates a list without asking. Returns its UID.
    fn create_list(&self, name: &str) -> Option<String> {
        let name = transfer::unique_list_name(&self.list_names(), name);
        let created = self.imp().store.borrow_mut().as_mut()?.create_group(&name);
        match created {
            Ok(group) => {
                tracing::info!("created list {} ({})", group.uid, group.name);
                self.reload();
                Some(group.uid)
            }
            Err(err) => {
                tracing::error!("cannot create the list {name}: {err}");
                self.toast(&gettext("The list could not be created"));
                None
            }
        }
    }

    /// "New List" (Ctrl+Shift+N, the "+" below the sidebar): a list named
    /// "Untitled List", shown, with its name ready to type. Returns its UID.
    pub fn new_list(&self) -> Option<String> {
        if self.is_editing() {
            return None;
        }
        self.set_sidebar_wanted(true);
        if self.imp().outer_split.is_collapsed() {
            self.imp().outer_split.set_show_sidebar(true);
        }
        let uid = self.create_list(&gettext("Untitled List"))?;
        self.select_list(Some(&uid));
        self.begin_rename(&uid);
        Some(uid)
    }

    /// "New List from Selection": a new list with the selected contacts, with its
    /// name ready to type.
    pub fn new_list_from_selection(&self) -> Option<String> {
        let uids = self.selected_uids();
        if uids.is_empty() || self.is_editing() {
            return None;
        }
        let uid = self.create_list(&gettext("Untitled List"))?;
        self.add_to_list_quietly(&uid, &uids);
        self.reload();
        self.select_list(Some(&uid));
        self.select_uids(&uids);
        self.begin_rename(&uid);
        Some(uid)
    }

    /// Shows the name field of the list `uid` in the sidebar.
    pub fn begin_rename(&self, uid: &str) {
        let imp = self.imp();
        if self.is_editing() {
            return;
        }
        if imp.renaming.borrow().as_deref() == Some(uid) {
            return;
        }
        if imp.renaming.borrow().is_some() {
            self.commit_rename();
        }
        let rows = imp.list_rows.borrow();
        let Some(row) = rows.iter().find(|r| r.uid == uid) else {
            return;
        };
        imp.renaming.replace(Some(uid.to_owned()));
        row.entry.set_text(&row.name.label());
        row.stack.set_visible_child_name("entry");
        row.entry.grab_focus();
        row.entry.select_region(0, -1);
    }

    /// The UID of the list whose name is being edited (for the smoke test).
    pub fn renaming_list(&self) -> Option<String> {
        self.imp().renaming.borrow().clone()
    }

    /// Types `text` into the name field being edited (for the smoke test).
    pub fn set_rename_text(&self, text: &str) {
        let uid = self.renaming_list();
        if let Some(row) = self
            .imp()
            .list_rows
            .borrow()
            .iter()
            .find(|r| Some(&r.uid) == uid.as_ref())
        {
            row.entry.set_text(text);
        }
    }

    /// Closes the name field without saving.
    pub fn cancel_rename(&self) {
        let imp = self.imp();
        let Some(uid) = imp.renaming.take() else {
            return;
        };
        if let Some(row) = imp.list_rows.borrow().iter().find(|r| r.uid == uid) {
            row.stack.set_visible_child_name("label");
            row.row.grab_focus();
        }
    }

    /// Saves the name typed in the name field. A blank name keeps the old one; so
    /// does a name another list has (with a toast).
    pub fn commit_rename(&self) {
        let imp = self.imp();
        let Some(uid) = imp.renaming.take() else {
            return;
        };
        let (text, old) = {
            let rows = imp.list_rows.borrow();
            let Some(row) = rows.iter().find(|r| r.uid == uid) else {
                return;
            };
            row.stack.set_visible_child_name("label");
            (
                row.entry.text().trim().to_owned(),
                row.name.label().to_string(),
            )
        };
        if text.is_empty() || text == old {
            return;
        }
        let folded = contacts_core::fold(&text);
        let taken = imp
            .groups
            .borrow()
            .iter()
            .any(|g| g.uid != uid && contacts_core::fold(&g.name) == folded);
        if taken {
            // Translators: {} is a list name.
            self.toast(&gettext("There is already a list named “{}”").replace("{}", &text));
            return;
        }
        let renamed = match imp.store.borrow_mut().as_mut() {
            Some(store) => store.rename_group(&uid, &text),
            None => return,
        };
        match renamed {
            Ok(group) => tracing::info!("renamed list {} to {}", group.uid, group.name),
            Err(err) => {
                tracing::error!("cannot rename the list {uid}: {err}");
                self.toast(&gettext("The list could not be renamed"));
            }
        }
        self.reload();
    }

    /// Asks before deleting the list `uid` (its contacts stay).
    pub fn confirm_delete_list(&self, uid: &str) {
        if self.is_editing() {
            return;
        }
        let Some(group) = self.group(uid) else {
            return;
        };
        // Translators: {} is a list name.
        let heading = gettext("Delete the List “{}”?").replace("{}", &group.name);
        let dialog = adw::AlertDialog::new(
            Some(&heading),
            Some(&gettext("Its contacts stay in All Contacts.")),
        );
        dialog.add_responses(&[
            ("cancel", &gettext("Cancel")),
            ("delete", &gettext("Delete")),
        ]);
        dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let uid = uid.to_owned();
        dialog.connect_response(
            None,
            glib::clone!(
                #[weak(rename_to = window)]
                self,
                move |_, response| {
                    if response == "delete" {
                        window.delete_list_now(&uid);
                    }
                }
            ),
        );
        dialog.present(Some(self));
    }

    /// Deletes the list `uid` without asking; a toast offers Undo.
    pub fn delete_list_now(&self, uid: &str) -> bool {
        let imp = self.imp();
        let Some(group) = self.group(uid) else {
            return false;
        };
        let deleted = match imp.store.borrow_mut().as_mut() {
            Some(store) => store.delete_group(uid),
            None => return false,
        };
        if let Err(err) = deleted {
            tracing::error!("cannot delete the list {uid}: {err}");
            self.toast(&gettext("The list could not be deleted"));
            return false;
        }
        tracing::info!("deleted list {uid} ({})", group.name);
        if imp.current_list.borrow().as_deref() == Some(uid) {
            self.select_list(None);
        }
        self.reload();
        // Translators: {} is a list name.
        let toast = adw::Toast::new(&gettext("List “{}” deleted").replace("{}", &group.name));
        toast.set_button_label(Some(&gettext("Undo")));
        toast.set_timeout(10);
        toast.connect_button_clicked(glib::clone!(
            #[weak(rename_to = window)]
            self,
            move |_| {
                let saved = match window.imp().store.borrow_mut().as_mut() {
                    Some(store) => store.save_group(&group),
                    None => return,
                };
                match saved {
                    Ok(_) => {
                        window.reload();
                        window.select_list(Some(&group.uid));
                    }
                    Err(err) => {
                        tracing::error!("cannot restore the list {}: {err}", group.uid);
                        window.toast(&gettext("The list could not be restored"));
                    }
                }
            }
        ));
        imp.toast_overlay.add_toast(toast);
        true
    }

    /// "Export List…": the list's contacts, in list order, optionally with the
    /// list's own card.
    pub fn export_list(&self, uid: &str) {
        let Some(group) = self.group(uid) else {
            return;
        };
        let members: HashSet<&str> = group.members.iter().map(String::as_str).collect();
        let Some(sorted) = self
            .imp()
            .filtered
            .borrow()
            .as_ref()
            .and_then(gtk::FilterListModel::model)
        else {
            return;
        };
        let items: Vec<ContactObject> = (0..sorted.n_items())
            .filter_map(|i| sorted.item(i).and_downcast::<ContactObject>())
            .filter(|c| members.contains(c.uid().as_str()))
            .collect();
        if items.is_empty() {
            self.toast(&gettext("This list has no contacts"));
            return;
        }
        self.export_dialog(items, Some(group));
    }

    /// Adds contacts to a list without a toast. Returns how many were added.
    pub(crate) fn add_to_list_quietly(&self, list: &str, uids: &[String]) -> Option<usize> {
        let added = self
            .imp()
            .store
            .borrow_mut()
            .as_mut()?
            .add_to_group(list, uids);
        match added {
            Ok(n) => {
                tracing::info!("added {n} contacts to list {list}");
                Some(n)
            }
            Err(err) => {
                tracing::error!("cannot add to the list {list}: {err}");
                self.toast(&gettext("The contacts could not be added to the list"));
                None
            }
        }
    }

    /// Adds contacts to the list `list` and says so in a toast.
    pub fn add_to_list(&self, list: &str, uids: &[String]) -> bool {
        let Some(group) = self.group(list) else {
            return false;
        };
        if uids.is_empty() {
            return false;
        }
        let Some(added) = self.add_to_list_quietly(list, uids) else {
            return false;
        };
        self.reload();
        let text = match (added, uids) {
            (0, _) => {
                // Translators: {} is a list name.
                gettext("Already in “{}”").replace("{}", &group.name)
            }
            (1, [uid]) => {
                let name = self
                    .find_item(uid)
                    .map(|c| c.display_name())
                    .unwrap_or_default();
                // Translators: {name} is a contact's name, {list} a list name.
                gettext("{name} added to “{list}”")
                    .replace("{name}", &name)
                    .replace("{list}", &group.name)
            }
            (n, _) => {
                let count = u32::try_from(n).unwrap_or(u32::MAX);
                // Translators: {n} is a number of contacts, {list} a list name.
                ngettext(
                    "{n} contact added to “{list}”",
                    "{n} contacts added to “{list}”",
                    count,
                )
                .replace("{n}", &n.to_string())
                .replace("{list}", &group.name)
            }
        };
        self.toast(&text);
        true
    }

    /// "Add to List" in the context menu: the selected contacts.
    pub fn add_selected_to_list(&self, list: &str) -> bool {
        let uids = self.selected_uids();
        self.add_to_list(list, &uids)
    }

    /// A drop of contacts dragged from this window on the list `list`.
    pub fn drop_dragged_on_list(&self, list: &str) -> bool {
        let uids = self.imp().dragging.take();
        if self.is_editing() {
            return false;
        }
        self.add_to_list(list, &uids)
    }

    /// Drags the selected contacts (as from a row) and drops them on `list`, as the
    /// mouse would (for the smoke test).
    pub fn drag_selected_to_list(&self, list: &str) -> bool {
        let Some(first) = self.selected_uids().into_iter().next() else {
            return false;
        };
        let (contacts, _) = self.drag_contacts(&first);
        eprintln!("smoke test: dragging {} contacts", contacts.len());
        self.drop_dragged_on_list(list)
    }

    /// "Remove from List": takes the selected contacts out of the list shown (they
    /// stay in All Contacts); a toast offers Undo.
    pub fn remove_selected_from_list(&self) -> bool {
        let imp = self.imp();
        let Some(list) = imp.current_list.borrow().clone() else {
            return false;
        };
        let Some(group) = self.group(&list) else {
            return false;
        };
        let uids = self.selected_uids();
        if uids.is_empty() || self.is_editing() {
            return false;
        }
        let names: Vec<String> = uids
            .iter()
            .filter_map(|uid| self.find_item(uid))
            .map(|c| c.display_name())
            .collect();
        let position = self
            .selection()
            .map(|s| s.selection())
            .filter(|set| !set.is_empty())
            .map(|set| set.minimum());
        let removed = match imp.store.borrow_mut().as_mut() {
            Some(store) => store.remove_from_group(&list, &uids),
            None => return false,
        };
        if let Err(err) = removed {
            tracing::error!("cannot remove from the list {list}: {err}");
            self.toast(&gettext("The contacts could not be removed from the list"));
            return false;
        }
        tracing::info!("removed {} contacts from list {list}", uids.len());
        self.select_none();
        self.reload();
        if let Some(position) = position {
            let count = self.visible_count();
            if count > 0 && !imp.inner_split.is_collapsed() {
                self.select_position(position.min(count - 1), false);
            }
        }
        self.show_selected_card(true);
        self.update_actions();

        let text = match names.as_slice() {
            // Translators: {name} is a contact's name, {list} a list name.
            [name] => gettext("{name} removed from “{list}”").replace("{name}", name),
            _ => {
                let count = u32::try_from(uids.len()).unwrap_or(u32::MAX);
                // Translators: {n} is a number of contacts, {list} a list name.
                ngettext(
                    "{n} contact removed from “{list}”",
                    "{n} contacts removed from “{list}”",
                    count,
                )
                .replace("{n}", &uids.len().to_string())
            }
        }
        .replace("{list}", &group.name);
        let toast = adw::Toast::new(&text);
        toast.set_button_label(Some(&gettext("Undo")));
        toast.set_timeout(10);
        toast.connect_button_clicked(glib::clone!(
            #[weak(rename_to = window)]
            self,
            move |_| {
                if window.add_to_list_quietly(&list, &uids).is_some() {
                    window.reload();
                    window.select_uids(&uids);
                    window.show_selected_card(true);
                }
            }
        ));
        imp.toast_overlay.add_toast(toast);
        true
    }

    /// The Delete key: inside a list it asks "Remove from List" or "Delete";
    /// in All Contacts it asks to delete.
    pub fn delete_key(&self) {
        if self.is_editing() {
            return;
        }
        let list = self.current_list().and_then(|uid| self.group(&uid));
        let Some(group) = list else {
            self.confirm_delete();
            return;
        };
        let items = self.selected_items();
        let heading = match items.as_slice() {
            [] => return,
            // Translators: {name} is a contact's name, {list} a list name.
            [item] => {
                gettext("Remove “{name}” from “{list}”?").replace("{name}", &item.display_name())
            }
            items => {
                let n = u32::try_from(items.len()).unwrap_or(u32::MAX);
                // Translators: {n} is a number of contacts (2 or more), {list} a list name.
                ngettext(
                    "Remove {n} contact from “{list}”?",
                    "Remove {n} contacts from “{list}”?",
                    n,
                )
                .replace("{n}", &items.len().to_string())
            }
        }
        .replace("{list}", &group.name);
        let n = u32::try_from(items.len()).unwrap_or(u32::MAX);
        let body = ngettext(
            "Remove from List keeps the contact in All Contacts. Delete removes it from Contacts and every list.",
            "Remove from List keeps the contacts in All Contacts. Delete removes them from Contacts and every list.",
            n,
        );
        let dialog = adw::AlertDialog::new(Some(&heading), Some(&body));
        dialog.add_responses(&[
            ("cancel", &gettext("Cancel")),
            ("delete", &gettext("Delete")),
            ("remove", &gettext("Remove from List")),
        ]);
        dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
        dialog.set_response_appearance("remove", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("remove"));
        dialog.set_close_response("cancel");
        let uids: Vec<String> = items.iter().map(ContactObject::uid).collect();
        dialog.connect_response(
            None,
            glib::clone!(
                #[weak(rename_to = window)]
                self,
                move |_, response| match response {
                    "remove" => {
                        window.remove_selected_from_list();
                    }
                    "delete" => {
                        window.delete_contacts_now(&uids, false);
                    }
                    _ => {}
                }
            ),
        );
        dialog.present(Some(self));
    }

    /// The right-click menu of the contact `uid` in the list. A click on a contact
    /// outside the selection selects it first.
    pub(crate) fn contact_menu(&self, uid: &str) -> gio::Menu {
        if !self.selected_uids().iter().any(|u| u == uid) {
            self.select_uid(uid, false);
        }
        let count = self.selected_uids().len();
        let menu = gio::Menu::new();
        let current = self.current_list();
        let lists = gio::Menu::new();
        for group in self.imp().groups.borrow().iter() {
            if current.as_deref() != Some(group.uid.as_str()) {
                lists.append_item(&item(&group.name, "win.add-to-list", &group.uid));
            }
        }
        let section = gio::Menu::new();
        if lists.n_items() > 0 {
            section.append_submenu(Some(&gettext("Add to List")), &lists);
        }
        section.append(
            Some(&gettext("New List from Selection")),
            Some("win.new-list-from-selection"),
        );
        if current.is_some() {
            section.append(
                Some(&gettext("Remove from List")),
                Some("win.remove-from-list"),
            );
        }
        menu.append_section(None, &section);
        let section = gio::Menu::new();
        section.append(Some(&gettext("Export vCard…")), Some("win.export-selected"));
        menu.append_section(None, &section);
        let section = gio::Menu::new();
        let delete = if count > 1 {
            gettext("Delete Contacts…")
        } else {
            gettext("Delete Contact…")
        };
        section.append(Some(&delete), Some("win.delete"));
        menu.append_section(None, &section);
        menu
    }
}

/// Adds the right-click menu to a row of the contact list; `uid()` names the
/// row's contact.
pub fn add_contact_menu(
    row: &gtk::Box,
    window: glib::WeakRef<ContactsWindow>,
    uid: impl Fn() -> Option<String> + 'static,
) {
    let popover = gtk::PopoverMenu::from_model(None::<&gio::MenuModel>);
    popover.set_has_arrow(false);
    popover.set_halign(gtk::Align::Start);
    row.append(&popover);
    let click = gtk::GestureClick::new();
    click.set_button(gdk::BUTTON_SECONDARY);
    click.connect_pressed(glib::clone!(
        #[weak]
        popover,
        move |gesture, _, x, y| {
            let (Some(window), Some(uid)) = (window.upgrade(), uid()) else {
                return;
            };
            if window.is_editing() {
                return;
            }
            gesture.set_state(gtk::EventSequenceState::Claimed);
            popover.set_menu_model(Some(&window.contact_menu(&uid)));
            popup_at(&popover, x, y);
        }
    ));
    row.add_controller(click);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_sort_by_name_without_case_and_accents() {
        let mut groups: Vec<Group> = ["arbeit", "Ärzte", "Familie", "Zoo", "Bekannte"]
            .iter()
            .map(|n| Group::new(n))
            .collect();
        sort_groups(&mut groups);
        let names: Vec<&str> = groups.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(names, ["arbeit", "Ärzte", "Bekannte", "Familie", "Zoo"]);
    }

    #[test]
    fn list_menu_targets_the_list() {
        let menu = list_menu("u1");
        assert_eq!(menu.n_items(), 2);
        let first = menu.item_link(0, gio::MENU_LINK_SECTION).expect("section");
        let target = first
            .item_attribute_value(0, gio::MENU_ATTRIBUTE_TARGET, None)
            .and_then(|v| v.get::<String>());
        assert_eq!(target.as_deref(), Some("u1"));
    }
}
