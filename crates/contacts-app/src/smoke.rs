//! The hidden `--smoke-test` mode used by CI: open the window on the given store,
//! select the first contact, render, and quit.
//!
//! Developer knobs (environment variables, all optional):
//! - `CONTACTS_SMOKE_SIZE=WxH`: window size, e.g. `1100x700`.
//! - `CONTACTS_SMOKE_SEARCH=text`: type a search first.
//! - `CONTACTS_SMOKE_SHOW_CARD=1`: on a narrow window, open the card (like a tap).
//! - `CONTACTS_SMOKE_SCREENSHOT=file.png`: save the window as PNG before quitting.
//! - `CONTACTS_SMOKE_SCALE=2`: render the screenshot at this scale.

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
pub fn run(app: &adw::Application, window: &ContactsWindow, ok: Rc<Cell<bool>>) {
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
                glib::timeout_add_local_once(SHOW, move || {
                    wait_for_frames(&app, &window, ok, hold);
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
        finish(&app, window, &ok);
        let _keep_alive = &hold;
        glib::ControlFlow::Break
    });
}

fn finish(app: &adw::Application, window: &ContactsWindow, ok: &Cell<bool>) {
    let count = window.contact_count();
    let card = window.card_shown();
    eprintln!(
        "smoke test: {count} contacts, card shown: {card}, size {}x{}",
        window.width(),
        window.height()
    );
    if count > 0 && !card {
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
    use super::parse_size;

    #[test]
    fn sizes() {
        assert_eq!(parse_size("1100x700"), Some((1100, 700)));
        assert_eq!(parse_size("400X800"), Some((400, 800)));
        assert_eq!(parse_size("400"), None);
    }
}
