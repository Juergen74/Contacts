//! `contactsd`: D-Bus caller-name lookup service for the Contacts app.
#![forbid(unsafe_code)]

use std::path::PathBuf;

use anyhow::Context as _;
use clap::Parser;
use contacts_core::Paths;
use contactsd::{claim_name, serve, Settings, BUS_NAME};
use futures_util::StreamExt as _;
use tokio::signal::unix::{signal, SignalKind};
use tracing::{info, warn};
use tracing_subscriber::EnvFilter;

/// Serves caller-name lookups for the contacts store on D-Bus
/// (name io.github.juergen74.Contacts, interface io.github.juergen74.Contacts1).
///
/// Example: contactsd --store ~/.local/share/contacts
#[derive(Parser, Debug)]
#[command(version)]
struct Args {
    /// Contacts store folder (default: $CONTACTS_STORE, else ~/.local/share/contacts).
    #[arg(long, value_name = "DIR")]
    store: Option<PathBuf>,
    /// Connect to the session bus (the default).
    #[arg(long, conflicts_with = "address")]
    session: bool,
    /// Connect to the bus at this D-Bus address instead of the session bus.
    #[arg(long, value_name = "ADDR")]
    address: Option<String>,
    /// Take over the bus name from a running instance.
    #[arg(long)]
    replace: bool,
    /// Log more (-v debug, -vv trace); CONTACTS_LOG overrides this.
    #[arg(short, long, action = clap::ArgAction::Count)]
    verbose: u8,
}

/// Where compiled translations are installed (the app's, for the titles of the
/// birthday calendar); `CONTACTS_LOCALEDIR` overrides it, as for the app.
const LOCALEDIR: &str = match option_env!("CONTACTS_LOCALEDIR") {
    Some(dir) => dir,
    None => "/usr/share/locale",
};

fn main() -> std::process::ExitCode {
    let args = Args::parse();
    let default_level = match args.verbose {
        0 => "info",
        1 => "debug",
        _ => "trace",
    };
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_env("CONTACTS_LOG")
                .unwrap_or_else(|_| EnvFilter::new(default_level)),
        )
        .with_writer(std::io::stderr)
        .init();
    let localedir = std::env::var_os("CONTACTS_LOCALEDIR")
        .filter(|dir| !dir.is_empty())
        .map_or_else(|| PathBuf::from(LOCALEDIR), PathBuf::from);
    contactsd::i18n::init(&localedir);
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => {
            eprintln!("contactsd: cannot start the runtime: {e}");
            return std::process::ExitCode::FAILURE;
        }
    };
    match runtime.block_on(run(args)) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("contactsd: {e:#}");
            std::process::ExitCode::FAILURE
        }
    }
}

async fn run(args: Args) -> anyhow::Result<()> {
    let paths = Paths::resolve(args.store.as_deref());
    let settings = Settings {
        store_dir: paths.store,
        config_file: Some(paths.config_file),
        photo_cache: paths.photo_cache,
        state_dir: paths.state_dir,
        app_bin: None,
    };

    let builder = match &args.address {
        Some(address) => zbus::connection::Builder::address(address.as_str()),
        None => zbus::connection::Builder::session(),
    };
    let conn = builder.build().await.context("connecting to D-Bus")?;

    // Subscribe before claiming the name so a quick takeover isn't missed.
    let mut name_lost = zbus::fdo::DBusProxy::new(&conn)
        .await?
        .receive_name_lost()
        .await?;
    let daemon = serve(&conn, settings).await?;
    claim_name(&conn, args.replace).await?;
    let mut watcher = daemon.watch()?;
    info!("serving {BUS_NAME}");

    let mut sighup = signal(SignalKind::hangup())?;
    let mut sigterm = signal(SignalKind::terminate())?;
    let mut sigint = signal(SignalKind::interrupt())?;
    loop {
        tokio::select! {
            _ = sighup.recv() => {
                info!("SIGHUP: reloading");
                // Watch again, in case the store folder was replaced.
                match daemon.watch() {
                    Ok(new) => watcher = new,
                    Err(e) => warn!("cannot watch the store again: {e:#}"),
                }
                if let Err(e) = daemon.reload().await {
                    warn!("reload failed: {e:#}");
                }
            }
            _ = sigterm.recv() => { info!("SIGTERM: exiting"); break; }
            _ = sigint.recv() => { info!("SIGINT: exiting"); break; }
            lost = name_lost.next() => {
                let ours = lost
                    .as_ref()
                    .and_then(|s| s.args().ok())
                    .is_none_or(|a| a.name.as_str() == BUS_NAME);
                if ours {
                    info!("lost the bus name {BUS_NAME} (replaced?): exiting");
                    break;
                }
            }
        }
    }
    drop(watcher);
    Ok(())
}
