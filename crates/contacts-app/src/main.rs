//! `contacts`: the GTK4/libadwaita contacts window.
#![forbid(unsafe_code)]

mod card;
mod card_view;
mod contact_object;
mod smoke;
mod state;
mod window;

use adw::prelude::*;
use contacts_core::Paths;
use gtk::{gio, glib};
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use window::ContactsWindow;

/// The GTK application ID (the D-Bus name `io.github.juergen74.Contacts` belongs to `contactsd`).
pub const APP_ID: &str = "io.github.juergen74.Contacts.App";
/// The gettext domain.
const GETTEXT_DOMAIN: &str = "contacts";
/// Where compiled translations are installed (overridable at build time).
const LOCALEDIR: &str = match option_env!("CONTACTS_LOCALEDIR") {
    Some(dir) => dir,
    None => "/usr/share/locale",
};

fn main() -> glib::ExitCode {
    init_logging();
    init_gettext();
    gio::resources_register_include!("contacts.gresource").expect("bundled resources are valid");

    let smoke_test = std::env::args().any(|a| a == "--smoke-test");
    let mut flags = gio::ApplicationFlags::HANDLES_COMMAND_LINE;
    if smoke_test {
        // Never hand the smoke test over to a running instance (or need a session bus).
        flags |= gio::ApplicationFlags::NON_UNIQUE;
    }
    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(flags)
        .build();
    app.add_main_option(
        "store",
        glib::Char::from(0),
        glib::OptionFlags::NONE,
        glib::OptionArg::Filename,
        "Use the contacts folder DIR",
        Some("DIR"),
    );
    app.add_main_option(
        "show-contact",
        glib::Char::from(0),
        glib::OptionFlags::NONE,
        glib::OptionArg::String,
        "Show the contact with this UID",
        Some("UID"),
    );
    app.add_main_option(
        "smoke-test",
        glib::Char::from(0),
        glib::OptionFlags::HIDDEN,
        glib::OptionArg::None,
        "Open the window, render one frame and quit (for CI)",
        None,
    );
    app.connect_startup(|app| {
        app.set_accels_for_action("win.search", &["<Control>f"]);
        app.set_accels_for_action("window.close", &["<Control>w"]);
        app.set_accels_for_action("app.quit", &["<Control>q"]);
        let quit = gio::ActionEntry::builder("quit")
            .activate(|app: &adw::Application, _, _| app.quit())
            .build();
        app.add_action_entries([quit]);
    });

    let smoke_ok = Rc::new(Cell::new(true));
    app.connect_command_line(glib::clone!(
        #[strong]
        smoke_ok,
        move |app, cmdline| handle_command_line(app, cmdline, &smoke_ok)
    ));
    let code = app.run();
    if smoke_test && !smoke_ok.get() {
        return glib::ExitCode::FAILURE;
    }
    code
}

fn handle_command_line(
    app: &adw::Application,
    cmdline: &gio::ApplicationCommandLine,
    smoke_ok: &Rc<Cell<bool>>,
) -> glib::ExitCode {
    let options = cmdline.options_dict();
    let store = options
        .lookup::<PathBuf>("store")
        .ok()
        .flatten()
        .map(|p| match cmdline.cwd() {
            Some(cwd) if p.is_relative() => cwd.join(p),
            _ => p,
        });
    let show_contact = options.lookup::<String>("show-contact").ok().flatten();
    let smoke_test = options.contains("smoke-test");

    let window = match app.active_window().and_downcast::<ContactsWindow>() {
        Some(window) => {
            if store.is_some() {
                tracing::warn!("Contacts is already running; --store is ignored");
            }
            window
        }
        None => ContactsWindow::new(app, Paths::resolve(store.as_deref()), !smoke_test),
    };
    if smoke_test {
        smoke::run(app, &window, smoke_ok.clone());
    }
    window.present();
    if let Some(uid) = show_contact {
        if !window.show_contact(&uid) {
            tracing::error!("no contact with UID {uid}");
            return glib::ExitCode::FAILURE;
        }
    }
    glib::ExitCode::SUCCESS
}

fn init_logging() {
    let filter = tracing_subscriber::EnvFilter::try_from_env("CONTACTS_LOG")
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .init();
}

fn init_gettext() {
    // GTK calls setlocale() itself when it initializes.
    if let Err(err) = gettextrs::bindtextdomain(GETTEXT_DOMAIN, LOCALEDIR)
        .and_then(|_| gettextrs::bind_textdomain_codeset(GETTEXT_DOMAIN, "UTF-8"))
        .and_then(|_| gettextrs::textdomain(GETTEXT_DOMAIN))
    {
        tracing::warn!("cannot set up translations: {err}");
    }
}
