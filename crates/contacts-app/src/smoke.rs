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
//! (move the first contact to the trash, without the confirmation dialog).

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
            _ => None,
        }
    }
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

/// Parses `WxH`.
fn parse_size(text: &str) -> Option<(i32, i32)> {
    let (w, h) = text.split_once(['x', 'X'])?;
    Some((w.trim().parse().ok()?, h.trim().parse().ok()?))
}

/// Arms the smoke test for `window`; the app quits when it is done, and `ok` is false
/// if it failed.
pub fn run(app: &adw::Application, window: &ContactsWindow, ok: Rc<Cell<bool>>, mode: Mode) {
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
                if let Some(text) = env("CONTACTS_SMOKE_SEARCH") {
                    window.search_for(&text);
                }
                window.select_position(0, env("CONTACTS_SMOKE_SHOW_CARD").is_some());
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
                glib::timeout_add_local_once(SHOW, move || {
                    wait_for_frames(&app, &window, ok, hold, mode);
                });
            }
        ),
    );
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
    let expect_editing = matches!(mode, Mode::Edit | Mode::New);
    if editing != expect_editing && (count > 0 || mode == Mode::New) {
        eprintln!("smoke test: edit mode is {editing}, expected {expect_editing}");
        ok.set(false);
    }
    if count > 0 && !card && !editing {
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
    app.quit();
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
        assert_eq!(Mode::parse("bogus"), None);
    }

    #[test]
    fn sizes() {
        assert_eq!(parse_size("1100x700"), Some((1100, 700)));
        assert_eq!(parse_size("400X800"), Some((400, 800)));
        assert_eq!(parse_size("400"), None);
    }
}
