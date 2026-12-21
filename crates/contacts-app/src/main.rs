//! `contacts`: the GTK4/libadwaita contacts window.
#![forbid(unsafe_code)]

mod card;
mod card_view;
mod contact_object;
mod dnd;
mod edit_view;
mod lists;
mod prefs;
mod smoke;
mod state;
mod transfer;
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
/// Where compiled translations are installed (overridable at build time, and at run
/// time with the environment variable `CONTACTS_LOCALEDIR`, which the tests use).
const LOCALEDIR: &str = match option_env!("CONTACTS_LOCALEDIR") {
    Some(dir) => dir,
    None => "/usr/share/locale",
};

fn main() -> glib::ExitCode {
    init_logging();
    init_gettext();
    gio::resources_register_include!("contacts.gresource").expect("bundled resources are valid");

    // `--smoke-test=MODE` (GOption has no optional values): remember the mode and
    // hand GApplication a plain `--smoke-test`.
    let mut smoke_mode = None;
    let args: Vec<String> = std::env::args()
        .map(|arg| match arg.strip_prefix("--smoke-test=") {
            Some(mode) => {
                smoke_mode = Some(mode.to_owned());
                "--smoke-test".to_owned()
            }
            None => arg,
        })
        .collect();
    let smoke_test = args.iter().any(|a| a == "--smoke-test");
    let smoke_mode = match smoke_mode.as_deref().map(smoke::Mode::parse) {
        None => smoke::Mode::View,
        Some(Some(mode)) => mode,
        Some(None) => {
            eprintln!("unknown --smoke-test mode; see src/smoke.rs for the list");
            return glib::ExitCode::from(2);
        }
    };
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
        "Open the window, render one frame and quit (for CI); --smoke-test=edit|new|edit-save|delete",
        None,
    );
    app.connect_startup(|app| {
        app.set_accels_for_action("win.search", &["<Control>f"]);
        app.set_accels_for_action("win.new", &["<Control>n"]);
        app.set_accels_for_action("win.new-list", &["<Control><Shift>n"]);
        app.set_accels_for_action("win.edit", &["<Control>l"]);
        app.set_accels_for_action("win.cancel", &["Escape"]);
        app.set_accels_for_action("win.import", &["<Control>i"]);
        app.set_accels_for_action("win.export-selected", &["<Control>e"]);
        app.set_accels_for_action("win.preferences", &["<Control>comma"]);
        app.set_accels_for_action("win.toggle-sidebar", &["F9"]);
        app.set_accels_for_action("win.show-help-overlay", &["<Control>question"]);
        app.set_accels_for_action("window.close", &["<Control>w"]);
        app.set_accels_for_action("app.quit", &["<Control>q"]);
        let quit = gio::ActionEntry::builder("quit")
            .activate(|app: &adw::Application, _, _| app.quit())
            .build();
        app.add_action_entries([quit]);
    });
    app.connect_shutdown(|_| dnd::clear_drag_dir());

    let smoke_ok = Rc::new(Cell::new(true));
    app.connect_command_line(glib::clone!(
        #[strong]
        smoke_ok,
        move |app, cmdline| handle_command_line(app, cmdline, &smoke_ok, smoke_mode)
    ));
    let code = app.run_with_args(&args);
    if smoke_test && !smoke_ok.get() {
        return glib::ExitCode::FAILURE;
    }
    code
}

fn handle_command_line(
    app: &adw::Application,
    cmdline: &gio::ApplicationCommandLine,
    smoke_ok: &Rc<Cell<bool>>,
    smoke_mode: smoke::Mode,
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
    // Remaining arguments are .vcf files to import (the desktop file's `%F`, e.g. a
    // double-click on a .vcf in the file manager). The first argument is the program.
    let files: Vec<gio::File> = cmdline
        .arguments()
        .iter()
        .skip(1)
        .map(|arg| cmdline.create_file_for_arg(arg))
        .collect();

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
        smoke::run(
            app,
            &window,
            smoke_ok.clone(),
            smoke_mode,
            show_contact.is_none(),
        );
    }
    window.present();
    if !files.is_empty() {
        window.import_files(files);
    }
    if let Some(uid) = show_contact {
        if window.is_editing() {
            tracing::info!("not showing {uid}: a contact is being edited");
        } else if window.show_contact(&uid) {
            tracing::info!("showing contact {uid}");
        } else {
            tracing::warn!("no contact with UID {uid}");
            window.show_toast(&gettextrs::gettext("Contact not found"));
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
    let localedir = std::env::var_os("CONTACTS_LOCALEDIR")
        .filter(|dir| !dir.is_empty())
        .map_or_else(|| PathBuf::from(LOCALEDIR), PathBuf::from);
    if let Err(err) = gettextrs::bindtextdomain(GETTEXT_DOMAIN, localedir)
        .and_then(|_| gettextrs::bind_textdomain_codeset(GETTEXT_DOMAIN, "UTF-8"))
        .and_then(|_| gettextrs::textdomain(GETTEXT_DOMAIN))
    {
        tracing::warn!("cannot set up translations: {err}");
    }
}
