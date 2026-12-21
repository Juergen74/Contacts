//! The hidden `--smoke-test` mode used by CI: open the window on the given store,
//! select the first contact, render, and quit.
//!
//! Developer knobs (environment variables, all optional):
//! - `CONTACTS_SMOKE_SIZE=WxH`: window size, e.g. `1100x700`.
//! - `CONTACTS_SMOKE_SEARCH=text`: type a search first.
//! - `CONTACTS_SMOKE_SHOW_CARD=1`: on a narrow window, open the card (like a tap).
//! - `CONTACTS_SMOKE_SCREENSHOT=file.png`: save the window as PNG before quitting.
//! - `CONTACTS_SMOKE_SCALE=2`: render the screenshot at this scale.
//!
//! Modes (`--smoke-test=MODE`): `view` (default), `edit` (open the first contact in
//! edit mode), `new` (start a new contact), `edit-save` (edit the first contact, set
//! its job title to `CONTACTS_SMOKE_JOB_TITLE` or "Smoke Test" and, if set, its first
//! name to `CONTACTS_SMOKE_GIVEN_NAME`, then save), `delete`
//! (move the first contact to the trash, without the confirmation dialog),
//! `import` (import the files in `CONTACTS_SMOKE_IMPORT`, separated by `:`, as if
//! picked in the file dialog; the conflict dialog shows if contacts exist), `export`
//! (export all contacts to `CONTACTS_SMOKE_EXPORT`, vCard 3.0 or, with
//! `CONTACTS_SMOKE_EXPORT_V4=1`, 4.0), `my-card` (make the first contact My Card),
//! `preferences` (open the Preferences dialog), `about` (open the About dialog),
//! `edit-delete` (open the first contact in edit mode and delete it the way the
//! form's "Delete Contact" button does, without the confirmation dialog),
//! `toggle-sidebar` (hide the lists sidebar as F9 does), `delete-many` (select the
//! first `CONTACTS_SMOKE_SELECT` contacts, default 3, and delete them the way the
//! "Delete…" button does, without the confirmation dialog; with
//! `CONTACTS_SMOKE_UNDO=1`, press Undo afterwards), `select-many` (only select them;
//! with `CONTACTS_SMOKE_ASK=1`, open the "Delete N contacts?" dialog), `new-save`
//! (start a new contact with the first name `CONTACTS_SMOKE_GIVEN_NAME`, default
//! "Smoke", and save it), `lists` (make a new list with "+", name it
//! `CONTACTS_SMOKE_LIST` or "Familie", drag the first `CONTACTS_SMOKE_SELECT`
//! contacts (default 2) onto it, show it and remove its first contact with "Remove
//! from List"; with `CONTACTS_SMOKE_ASK=1`, then press Delete on the next one, which
//! opens the "Remove from List or Delete" dialog).
//!
//! Lists and import (M12): `CONTACTS_SMOKE_OPEN_LIST=name` shows that list first.
//! In `import` mode (or with a `.vcf` file given on the command line),
//! `CONTACTS_SMOKE_ANSWER=import` (or `replace`, `skip`,
//! `keep-both`) answers the import dialog, and `CONTACTS_SMOKE_IMPORT_LIST=name`
//! turns on "Add to a New List" with that name. `CONTACTS_SMOKE_CLOSE=1` closes the
//! window at the end (as the user would) instead of quitting.
//!
//! With `--show-contact UID`, the first contact is not selected; set
//! `CONTACTS_SMOKE_EXPECT_UID` to check which contact ends up shown.
//! `CONTACTS_SMOKE_EXPECT_TITLE` checks the window title (e.g. "Kontakte" in German).

use crate::window::ContactsWindow;
use adw::prelude::*;
use gtk::{gdk, glib, graphene};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

/// Time for the window to map and apply its breakpoints before we select.
const SETTLE: Duration = Duration::from_millis(500);
/// Time for the selection to show, including the slide to the card on narrow windows.
const SHOW: Duration = Duration::from_millis(700);
/// Give up if no frame was drawn by then.
const TIMEOUT: Duration = Duration::from_secs(30);

/// What the smoke test does after selecting the first contact.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Only show the card.
    View,
    /// Open the card in edit mode.
    Edit,
    /// Start a new contact.
    New,
    /// Edit, change the job title and save.
    EditSave,
    /// Delete the first contact.
    Delete,
    /// Import files.
    Import,
    /// Export all contacts to a file.
    Export,
    /// Make the first contact My Card.
    MyCard,
    /// Open the Preferences dialog.
    Preferences,
    /// Open the About dialog.
    About,
    /// Delete the first contact from its edit form.
    EditDelete,
    /// Toggle the lists sidebar (F9).
    ToggleSidebar,
    /// Select several contacts and delete them (optionally Undo).
    DeleteMany,
    /// Select several contacts (optionally open the delete dialog).
    SelectMany,
    /// Make a new contact and save it.
    NewSave,
    /// Make a list, drag contacts onto it, remove one.
    Lists,
}

impl Mode {
    /// Parses a mode name.
    pub fn parse(text: &str) -> Option<Mode> {
        match text {
            "" | "view" => Some(Mode::View),
            "edit" => Some(Mode::Edit),
            "new" => Some(Mode::New),
            "edit-save" => Some(Mode::EditSave),
            "delete" => Some(Mode::Delete),
            "import" => Some(Mode::Import),
            "export" => Some(Mode::Export),
            "my-card" => Some(Mode::MyCard),
            "preferences" => Some(Mode::Preferences),
            "about" => Some(Mode::About),
            "edit-delete" => Some(Mode::EditDelete),
            "toggle-sidebar" => Some(Mode::ToggleSidebar),
            "delete-many" => Some(Mode::DeleteMany),
            "select-many" => Some(Mode::SelectMany),
            "new-save" => Some(Mode::NewSave),
            "lists" => Some(Mode::Lists),
            _ => None,
        }
    }
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

/// `CONTACTS_SMOKE_SELECT`: how many contacts the `*-many` modes select (default 3).
fn smoke_select_count() -> u32 {
    env("CONTACTS_SMOKE_SELECT")
        .and_then(|n| n.parse().ok())
        .unwrap_or(3)
}

/// Parses `WxH`.
fn parse_size(text: &str) -> Option<(i32, i32)> {
    let (w, h) = text.split_once(['x', 'X'])?;
    Some((w.trim().parse().ok()?, h.trim().parse().ok()?))
}

/// Arms the smoke test for `window`; the app quits when it is done, and `ok` is false
/// if it failed.
pub fn run(
    app: &adw::Application,
    window: &ContactsWindow,
    ok: Rc<Cell<bool>>,
    mode: Mode,
    select_first: bool,
) {
    if let Some((w, h)) = env("CONTACTS_SMOKE_SIZE").as_deref().and_then(parse_size) {
        window.set_default_size(w, h);
    }
    let hold = app.hold();
    glib::timeout_add_local_once(
        TIMEOUT,
        glib::clone!(
            #[weak]
            app,
            #[strong]
            ok,
            move || {
                eprintln!("smoke test: timed out waiting for a frame");
                ok.set(false);
                app.quit();
            }
        ),
    );
    glib::timeout_add_local_once(
        SETTLE,
        glib::clone!(
            #[weak]
            app,
            #[weak]
            window,
            move || {
                if let Some(name) = env("CONTACTS_SMOKE_OPEN_LIST") {
                    if !window.select_list_named(&name) {
                        eprintln!("smoke test: no list named {name}");
                        ok.set(false);
                    }
                }
                if let Some(text) = env("CONTACTS_SMOKE_SEARCH") {
                    window.search_for(&text);
                }
                if select_first {
                    window.select_position(0, env("CONTACTS_SMOKE_SHOW_CARD").is_some());
                }
                match mode {
                    Mode::View => {}
                    Mode::Edit => window.begin_edit(),
                    Mode::New => window.begin_new(),
                    Mode::EditSave => {
                        window.begin_edit();
                        let title = env("CONTACTS_SMOKE_JOB_TITLE")
                            .unwrap_or_else(|| "Smoke Test".to_owned());
                        let given = env("CONTACTS_SMOKE_GIVEN_NAME");
                        window.update_draft(|draft| {
                            draft.job_title = title;
                            if let Some(given) = given {
                                draft.name.given = given;
                            }
                        });
                        if !window.finish_edit() {
                            eprintln!("smoke test: saving failed");
                            ok.set(false);
                        }
                    }
                    Mode::Import => {
                        let mut files = Vec::new();
                        for path in env("CONTACTS_SMOKE_IMPORT").unwrap_or_default().split(':') {
                            match std::fs::read(path) {
                                Ok(bytes) => files.push(crate::transfer::ImportFile {
                                    name: path.rsplit('/').next().unwrap_or(path).to_owned(),
                                    bytes,
                                }),
                                Err(err) => {
                                    eprintln!("smoke test: cannot read {path}: {err}");
                                    ok.set(false);
                                }
                            }
                        }
                        window.start_import(files, Vec::new());
                    }
                    Mode::Export => match env("CONTACTS_SMOKE_EXPORT") {
                        Some(path) => {
                            let version = if env("CONTACTS_SMOKE_EXPORT_V4").is_some() {
                                contacts_core::Version::V4
                            } else {
                                contacts_core::Version::V3
                            };
                            window.export_all_to(&gtk::gio::File::for_path(path), version);
                        }
                        None => {
                            eprintln!("smoke test: CONTACTS_SMOKE_EXPORT is not set");
                            ok.set(false);
                        }
                    },
                    Mode::MyCard => window.make_selected_my_card(),
                    Mode::Preferences => window.show_preferences(),
                    Mode::About => window.show_about(),
                    Mode::ToggleSidebar => {
                        if let Err(err) =
                            WidgetExt::activate_action(&window, "win.toggle-sidebar", None)
                        {
                            eprintln!("smoke test: {err}");
                            ok.set(false);
                        }
                    }
                    Mode::EditDelete => {
                        window.begin_edit();
                        let has_button = window.edit_form_has_delete_button();
                        eprintln!("smoke test: edit form delete button: {has_button}");
                        let deleted = has_button
                            && window
                                .selected_uid()
                                .is_some_and(|uid| window.delete_contact_now(&uid, true));
                        if !deleted {
                            eprintln!("smoke test: deleting from the edit form failed");
                            ok.set(false);
                        }
                    }
                    Mode::SelectMany => {
                        window.select_first(smoke_select_count());
                        if env("CONTACTS_SMOKE_ASK").is_some() {
                            window.confirm_delete();
                        }
                    }
                    Mode::DeleteMany => {
                        window.select_first(smoke_select_count());
                        let uids = window.selected_uids();
                        eprintln!(
                            "smoke test: {} selected, multi delete button: {}",
                            uids.len(),
                            window.multi_delete_available()
                        );
                        let deleted = window.delete_contacts_now(&uids, false);
                        eprintln!(
                            "smoke test: after delete {} contacts",
                            window.contact_count()
                        );
                        if !deleted {
                            eprintln!("smoke test: deleting failed");
                            ok.set(false);
                        } else if env("CONTACTS_SMOKE_UNDO").is_some() && !window.undo_last_delete()
                        {
                            eprintln!("smoke test: undo failed");
                            ok.set(false);
                        }
                    }
                    Mode::NewSave => {
                        window.begin_new();
                        let given =
                            env("CONTACTS_SMOKE_GIVEN_NAME").unwrap_or_else(|| "Smoke".to_owned());
                        window.update_draft(|draft| draft.name.given = given);
                        if !window.finish_edit() {
                            eprintln!("smoke test: saving the new contact failed");
                            ok.set(false);
                        }
                    }
                    Mode::Lists => {
                        if !lists(&window) {
                            ok.set(false);
                        }
                    }
                    Mode::Delete => {
                        let deleted = window
                            .selected_uid()
                            .is_some_and(|uid| window.delete_contact(&uid));
                        if !deleted {
                            eprintln!("smoke test: deleting failed");
                            ok.set(false);
                        }
                    }
                }
                // The import dialog of `import` mode or of a file given on the
                // command line.
                if let Some(answer) = env("CONTACTS_SMOKE_ANSWER") {
                    let list = env("CONTACTS_SMOKE_IMPORT_LIST");
                    if !window.answer_import_dialog(&answer, list.as_deref()) {
                        eprintln!("smoke test: no import dialog to answer");
                        ok.set(false);
                    }
                }
                glib::timeout_add_local_once(SHOW, move || {
                    wait_for_frames(&app, &window, ok, hold, mode);
                });
            }
        ),
    );
}

/// The `lists` mode; returns false if a step failed.
fn lists(window: &ContactsWindow) -> bool {
    let name = env("CONTACTS_SMOKE_LIST").unwrap_or_else(|| "Familie".to_owned());
    if let Err(err) = WidgetExt::activate_action(window, "win.new-list", None) {
        eprintln!("smoke test: {err}");
        return false;
    }
    let Some(uid) = window.renaming_list() else {
        eprintln!("smoke test: the new list is not in rename mode");
        return false;
    };
    eprintln!(
        "smoke test: new list {:?}",
        window.group(&uid).map(|g| g.name)
    );
    window.set_rename_text(&name);
    window.commit_rename();
    // Drag from All Contacts.
    window.select_list(None);
    let count = env("CONTACTS_SMOKE_SELECT")
        .and_then(|n| n.parse().ok())
        .unwrap_or(2);
    window.select_first(count);
    if !window.drag_selected_to_list(&uid) {
        eprintln!("smoke test: dropping on the list failed");
        return false;
    }
    window.select_list(Some(&uid));
    eprintln!("smoke test: in the list {} shown", window.visible_count());
    window.select_position(0, false);
    if !window.remove_selected_from_list() {
        eprintln!("smoke test: removing from the list failed");
        return false;
    }
    eprintln!("smoke test: after remove {} shown", window.visible_count());
    if env("CONTACTS_SMOKE_ASK").is_some() {
        window.select_position(0, false);
        window.delete_key();
    }
    true
}

/// Quits after the next drawn frames.
fn wait_for_frames(
    app: &adw::Application,
    window: &ContactsWindow,
    ok: Rc<Cell<bool>>,
    hold: gtk::gio::ApplicationHoldGuard,
    mode: Mode,
) {
    let app = app.clone();
    let frames = Cell::new(0);
    window.add_tick_callback(move |window, _| {
        // A few ticks, so at least one frame is drawn after the selection.
        frames.set(frames.get() + 1);
        if frames.get() < 3 {
            window.queue_draw();
            return glib::ControlFlow::Continue;
        }
        finish(&app, window, &ok, mode);
        let _keep_alive = &hold;
        glib::ControlFlow::Break
    });
}

fn finish(app: &adw::Application, window: &ContactsWindow, ok: &Cell<bool>, mode: Mode) {
    let count = window.contact_count();
    let card = window.card_shown();
    let editing = window.is_editing();
    eprintln!(
        "smoke test: {count} contacts, card shown: {card}, editing: {editing}, size {}x{}",
        window.width(),
        window.height()
    );
    eprintln!(
        "smoke test: sidebar shown: {}, delete button: {}",
        window.sidebar_shown(),
        window.edit_form_has_delete_button()
    );
    eprintln!("smoke test: selection size {}", window.selection_size());
    let lists: Vec<String> = window
        .groups()
        .iter()
        .map(|g| format!("{} ({})", g.name, g.members.len()))
        .collect();
    let current = window
        .current_list()
        .and_then(|uid| window.group(&uid))
        .map(|g| g.name);
    eprintln!(
        "smoke test: lists [{}], shown list {current:?}, {} shown",
        lists.join(", "),
        window.visible_count()
    );
    let help = window.help_overlay().is_some();
    let me = window.config().me_uid;
    eprintln!(
        "smoke test: selected {:?}, my card {me:?}, help overlay: {help}",
        window.selected_uid()
    );
    if !help {
        eprintln!("smoke test: the keyboard shortcuts window is missing");
        ok.set(false);
    }
    if let Some(expected) = env("CONTACTS_SMOKE_EXPECT_UID") {
        if window.selected_uid().as_deref() != Some(expected.as_str()) {
            eprintln!("smoke test: expected {expected} to be shown");
            ok.set(false);
        }
    }
    if let Some(expected) = env("CONTACTS_SMOKE_EXPECT_TITLE") {
        let title = window.title().unwrap_or_default();
        eprintln!("smoke test: window title {title:?}");
        if title != expected {
            eprintln!("smoke test: expected the window title {expected:?}");
            ok.set(false);
        }
    }
    if mode == Mode::MyCard && (me.is_none() || me != window.selected_uid()) {
        eprintln!("smoke test: My Card was not set");
        ok.set(false);
    }
    let expect_editing = matches!(mode, Mode::Edit | Mode::New);
    if editing != expect_editing && (count > 0 || mode == Mode::New) {
        eprintln!("smoke test: edit mode is {editing}, expected {expect_editing}");
        ok.set(false);
    }
    let several = window.selection_size() > 1;
    if window.visible_count() > 0 && !card && !editing && !several {
        eprintln!("smoke test: no card shown for the first contact");
        ok.set(false);
    }
    if let Some(path) = env("CONTACTS_SMOKE_SCREENSHOT") {
        let scale = env("CONTACTS_SMOKE_SCALE")
            .and_then(|s| s.parse::<f32>().ok())
            .unwrap_or(1.0);
        if let Err(err) = screenshot(window, &path, scale) {
            eprintln!("smoke test: screenshot failed: {err}");
            ok.set(false);
        }
    }
    if env("CONTACTS_SMOKE_CLOSE").is_some() {
        window.close();
    } else {
        app.quit();
    }
}

fn screenshot(window: &ContactsWindow, path: &str, scale: f32) -> anyhow::Result<()> {
    let (width, height) = (window.width(), window.height());
    let paintable = gtk::WidgetPaintable::new(Some(window));
    let snapshot = gtk::Snapshot::new();
    snapshot.scale(scale, scale);
    // An opaque background like the window's, so the PNG has no transparent corners.
    snapshot.append_color(
        &gdk::RGBA::new(0.98, 0.98, 0.98, 1.0),
        &graphene::Rect::new(0.0, 0.0, width as f32, height as f32),
    );
    paintable.snapshot(&snapshot, f64::from(width), f64::from(height));
    let node = snapshot
        .to_node()
        .ok_or_else(|| anyhow::anyhow!("nothing was drawn"))?;
    let renderer = window
        .renderer()
        .ok_or_else(|| anyhow::anyhow!("the window has no renderer"))?;
    let texture = renderer.render_texture(&node, None);
    texture.save_to_png(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{parse_size, Mode};

    #[test]
    fn modes() {
        assert_eq!(Mode::parse(""), Some(Mode::View));
        assert_eq!(Mode::parse("edit"), Some(Mode::Edit));
        assert_eq!(Mode::parse("new"), Some(Mode::New));
        assert_eq!(Mode::parse("edit-save"), Some(Mode::EditSave));
        assert_eq!(Mode::parse("delete"), Some(Mode::Delete));
        assert_eq!(Mode::parse("import"), Some(Mode::Import));
        assert_eq!(Mode::parse("preferences"), Some(Mode::Preferences));
        assert_eq!(Mode::parse("edit-delete"), Some(Mode::EditDelete));
        assert_eq!(Mode::parse("toggle-sidebar"), Some(Mode::ToggleSidebar));
        assert_eq!(Mode::parse("delete-many"), Some(Mode::DeleteMany));
        assert_eq!(Mode::parse("select-many"), Some(Mode::SelectMany));
        assert_eq!(Mode::parse("new-save"), Some(Mode::NewSave));
        assert_eq!(Mode::parse("lists"), Some(Mode::Lists));
        assert_eq!(Mode::parse("bogus"), None);
    }

    #[test]
    fn sizes() {
        assert_eq!(parse_size("1100x700"), Some((1100, 700)));
        assert_eq!(parse_size("400X800"), Some((400, 800)));
        assert_eq!(parse_size("400"), None);
    }
}
