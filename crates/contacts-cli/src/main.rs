//! `contacts-cli`: a scriptable command line tool for the contacts store.
//!
//! It works directly on the store folder (see `contacts-core`), so it is useful
//! without the window or the daemon. `lookup --bus` asks the running `contactsd`
//! instead, to test the D-Bus API from a terminal.
#![forbid(unsafe_code)]

mod bus;
mod output;

use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::{Args, Parser, Subcommand, ValueEnum};
use contacts_core::{
    export_groups, fold, join_names, sort_key, Config, Contact, Group, ImportReport, Loaded,
    OnConflict, Paths, PhoneIndex, Query, Store, Version,
};

/// Import, export, list and look up contacts in the contacts store.
#[derive(Debug, Parser)]
#[command(
    name = "contacts-cli",
    version,
    after_help = "Examples:\n  contacts-cli import ~/Downloads/Contacts.vcf\n  contacts-cli lookup \"030 555-0123\"\n  contacts-cli --store /tmp/test-store list"
)]
struct Cli {
    /// The store folder (default: $CONTACTS_STORE, else ~/.local/share/contacts)
    #[arg(long, global = true, value_name = "DIR")]
    store: Option<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Import .vcf files into the store ("-" reads stdin)
    #[command(
        after_help = "Example:\n  contacts-cli import ~/Downloads/Contacts.vcf\n  cat card.vcf | contacts-cli import -"
    )]
    Import(ImportArgs),

    /// Export contacts as one .vcf file (all of them unless --uid or --list is given)
    #[command(
        after_help = "Example:\n  contacts-cli export -o ~/Contacts-backup.vcf\n  contacts-cli export --v4 --uid 5E1A1B2C-0001-4D3E-9F00-AAAAAAAA0001\n  contacts-cli export --list Familie -o familie.vcf\n  contacts-cli export --with-lists -o ~/Contacts-backup.vcf"
    )]
    Export(ExportArgs),

    /// List all contacts, sorted like the app: uid, name and first phone
    #[command(
        after_help = "Example:\n  contacts-cli list\n  contacts-cli list --json\n  contacts-cli list --in Familie"
    )]
    List(ListArgs),

    /// Show the lists (uid, name, number of contacts), or create and change them
    #[command(
        after_help = "Example:\n  contacts-cli lists\n  contacts-cli lists create Familie\n  contacts-cli lists add Familie 5E1A1B2C-0001-4D3E-9F00-AAAAAAAA0001\n  contacts-cli lists rename Familie \"Familie Müller\""
    )]
    Lists(ListsArgs),

    /// Print the name for a phone number (exit 1 if unknown)
    #[command(
        after_help = "Example:\n  contacts-cli lookup \"030 555-0123\"\n  contacts-cli lookup --all +4930555010\n  contacts-cli lookup --bus 0151 5550101"
    )]
    Lookup(LookupArgs),

    /// Search contacts by name, company, email or phone digits (exit 1 if none)
    #[command(
        after_help = "Example:\n  contacts-cli search müller\n  contacts-cli search --limit 5 0305550"
    )]
    Search(SearchArgs),

    /// Show every field of one contact (exit 1 if the UID is unknown)
    #[command(after_help = "Example:\n  contacts-cli show 5E1A1B2C-0001-4D3E-9F00-AAAAAAAA0001")]
    Show(ShowArgs),
}

#[derive(Debug, Args)]
struct ImportArgs {
    /// The .vcf files to import; "-" reads stdin
    #[arg(required = true, value_name = "FILE")]
    files: Vec<PathBuf>,

    /// What to do with a card whose UID is already in the store
    #[arg(long, value_enum, default_value_t = ConflictArg::Replace)]
    on_conflict: ConflictArg,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ConflictArg {
    /// Overwrite the stored contact
    Replace,
    /// Keep the stored contact
    Skip,
    /// Keep both; the imported card gets a new UID
    KeepBoth,
}

impl From<ConflictArg> for OnConflict {
    fn from(arg: ConflictArg) -> Self {
        match arg {
            ConflictArg::Replace => OnConflict::Replace,
            ConflictArg::Skip => OnConflict::Skip,
            ConflictArg::KeepBoth => OnConflict::KeepBoth,
        }
    }
}

#[derive(Debug, Args)]
struct ExportArgs {
    /// Export only this contact (repeat for several)
    #[arg(long = "uid", value_name = "UID")]
    uids: Vec<String>,

    /// Write vCard 3.0 (the default; best for Apple Contacts)
    #[arg(long, conflicts_with = "v4")]
    v3: bool,

    /// Write vCard 4.0
    #[arg(long)]
    v4: bool,

    /// Export the contacts of this list (name or UID) and the list itself
    #[arg(long, value_name = "LIST", conflicts_with = "uids")]
    list: Option<String>,

    /// Add every list to a full export (as group cards, after the contacts)
    #[arg(long, conflicts_with_all = ["uids", "list"])]
    with_lists: bool,

    /// Write to this file (mode 600) instead of stdout
    #[arg(short, long, value_name = "FILE")]
    output: Option<PathBuf>,
}

#[derive(Debug, Args)]
struct ListArgs {
    /// Print a JSON array instead of tab-separated lines
    #[arg(long)]
    json: bool,

    /// Only the contacts in this list (name or UID)
    #[arg(long = "in", value_name = "LIST")]
    in_list: Option<String>,
}

#[derive(Debug, Args)]
struct ListsArgs {
    #[command(subcommand)]
    action: Option<ListsCommand>,

    /// Print a JSON array instead of tab-separated lines
    #[arg(long)]
    json: bool,
}

/// A list is named by its name (case-insensitive) or its UID.
#[derive(Debug, Subcommand)]
enum ListsCommand {
    /// Create an empty list and print its UID
    Create {
        /// The new list's name
        name: String,
    },
    /// Rename a list
    Rename {
        /// The list (name or UID)
        list: String,
        /// The new name
        name: String,
    },
    /// Delete a list; its contacts stay
    Delete {
        /// The list (name or UID)
        list: String,
    },
    /// Add contacts to a list
    Add {
        /// The list (name or UID)
        list: String,
        /// The contacts' UIDs (see `list`)
        #[arg(required = true, value_name = "UID")]
        uids: Vec<String>,
    },
    /// Remove contacts from a list; they stay in the store
    Remove {
        /// The list (name or UID)
        list: String,
        /// The contacts' UIDs
        #[arg(required = true, value_name = "UID")]
        uids: Vec<String>,
    },
}

#[derive(Debug, Args)]
struct LookupArgs {
    /// The number as shown by the phone, e.g. "030 555-0123" or +49305550123
    #[arg(num_args = 1.., required = true, value_name = "NUMBER")]
    number: Vec<String>,

    /// Print every matching name on its own line
    #[arg(long)]
    all: bool,

    /// Ask the running contactsd over D-Bus instead of reading the store
    #[arg(long)]
    bus: bool,
}

#[derive(Debug, Args)]
struct SearchArgs {
    /// Words that must all match (name, company, email prefix, or 3+ phone digits)
    #[arg(num_args = 1.., required = true, value_name = "QUERY")]
    query: Vec<String>,

    /// Print at most N contacts
    #[arg(long, value_name = "N")]
    limit: Option<usize>,

    /// Print a JSON array instead of tab-separated lines
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Args)]
struct ShowArgs {
    /// The contact's UID (see `list`)
    uid: String,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    init_logging();
    match run(cli) {
        Ok(code) => code,
        // `contacts-cli list | head` closes the pipe early: not an error.
        Err(e) if is_broken_pipe(&e) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("contacts-cli: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn is_broken_pipe(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause
            .downcast_ref::<io::Error>()
            .is_some_and(|e| e.kind() == io::ErrorKind::BrokenPipe)
    })
}

fn init_logging() {
    let filter = tracing_subscriber::EnvFilter::try_from_env("CONTACTS_LOG")
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(io::stderr)
        .with_target(false)
        .without_time()
        .init();
}

/// The store, config and loaded contacts that most commands need.
struct Session {
    store: Store,
    config: Config,
}

impl Session {
    fn open(store_override: Option<&Path>) -> Result<Session> {
        let paths = Paths::resolve(store_override);
        let config = Config::load(&paths.config_file)?;
        let store = Store::open(&paths.store)?;
        Ok(Session { store, config })
    }

    /// Every contact in the store; files that fail to load are reported on stderr.
    fn load(&mut self) -> Vec<Contact> {
        let (contacts, errors) = self.store.load_all();
        for error in errors {
            tracing::warn!("skipped {error}");
        }
        contacts
    }

    /// Every contact and list; files that fail to load are reported on stderr.
    fn load_everything(&mut self) -> Loaded {
        let mut loaded = self.store.load();
        for error in std::mem::take(&mut loaded.errors) {
            tracing::warn!("skipped {error}");
        }
        loaded
    }

    /// Every contact, sorted like the app's list.
    fn load_sorted(&mut self) -> Vec<Contact> {
        let contacts = self.load();
        self.sorted(contacts)
    }

    fn sorted(&self, contacts: Vec<Contact>) -> Vec<Contact> {
        let mut keyed: Vec<(String, Contact)> = contacts
            .into_iter()
            .map(|c| (sort_key(&c, &self.config), c))
            .collect();
        keyed.sort_by(|a, b| a.0.cmp(&b.0));
        keyed.into_iter().map(|(_, c)| c).collect()
    }
}

fn run(cli: Cli) -> Result<ExitCode> {
    let store = cli.store.as_deref();
    match cli.command {
        Command::Import(args) => import(store, args),
        Command::Export(args) => export(store, args),
        Command::List(args) => {
            let mut session = Session::open(store)?;
            let contacts = match &args.in_list {
                None => session.load_sorted(),
                Some(list) => {
                    let loaded = session.load_everything();
                    let group = find_group(&loaded.groups, list)?;
                    let members = loaded.members(group).cloned().collect();
                    session.sorted(members)
                }
            };
            print_contacts(&contacts, &session.config, args.json)?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Lists(args) => lists(store, args),
        Command::Lookup(args) => lookup(store, args),
        Command::Search(args) => search(store, args),
        Command::Show(args) => {
            let mut session = Session::open(store)?;
            let loaded = session.load_everything();
            match loaded.contacts.iter().find(|c| c.uid == args.uid) {
                Some(contact) => {
                    let mut text = output::show(contact, &session.config);
                    let lists: Vec<&str> = loaded
                        .groups_of(&contact.uid)
                        .map(|g| g.name.as_str())
                        .collect();
                    if !lists.is_empty() {
                        text.push_str(&format!("{:<12}{}\n", "Lists:", lists.join(", ")));
                    }
                    io::stdout().lock().write_all(text.as_bytes())?;
                    Ok(ExitCode::SUCCESS)
                }
                None => {
                    eprintln!("contacts-cli: no contact with UID {:?}", args.uid);
                    Ok(ExitCode::FAILURE)
                }
            }
        }
    }
}

fn import(store: Option<&Path>, args: ImportArgs) -> Result<ExitCode> {
    let mut session = Session::open(store)?;
    let mut total = ImportReport::default();
    for file in &args.files {
        let name = file.display().to_string();
        let bytes = match read_input(file) {
            Ok(bytes) => bytes,
            Err(e) => {
                total.failed.push(format!("{name}: {e:#}"));
                continue;
            }
        };
        let report = session.store.import(&bytes, args.on_conflict.into());
        if args.files.len() > 1 {
            println!("{name}: {}", output::report_line(&report));
        }
        total
            .failed
            .extend(report.failed.iter().map(|m| format!("{name}: {m}")));
        total.added.extend(report.added);
        total.replaced.extend(report.replaced);
        total.skipped.extend(report.skipped);
        total.lists.extend(report.lists);
    }
    println!("{}", output::report_line(&total));
    for message in &total.failed {
        eprintln!("failed: {message}");
    }
    Ok(if total.failed.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

fn read_input(path: &Path) -> Result<Vec<u8>> {
    if path.as_os_str() == "-" {
        let mut bytes = Vec::new();
        io::stdin()
            .read_to_end(&mut bytes)
            .context("reading stdin")?;
        Ok(bytes)
    } else {
        fs::read(path).with_context(|| format!("reading {}", path.display()))
    }
}

fn export(store: Option<&Path>, args: ExportArgs) -> Result<ExitCode> {
    let mut session = Session::open(store)?;
    let version = if args.v4 { Version::V4 } else { Version::V3 };
    let text = match &args.list {
        Some(list) => {
            let uid = find_group(&session.load_everything().groups, list)?
                .uid
                .clone();
            session.store.export_group(&uid, version)?
        }
        None if args.with_lists => {
            let loaded = session.load_everything();
            let mut text = session.store.export(&[], version)?;
            text.push_str(&export_groups(&loaded.groups, version));
            text
        }
        None => session.store.export(&args.uids, version)?,
    };
    match &args.output {
        Some(path) => {
            // Contact data is private: create the file with mode 600.
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(path)
                .with_context(|| format!("creating {}", path.display()))?;
            file.write_all(text.as_bytes())
                .with_context(|| format!("writing {}", path.display()))?;
        }
        None => io::stdout().lock().write_all(text.as_bytes())?,
    }
    Ok(ExitCode::SUCCESS)
}

/// The list named `wanted`: its UID, else its name (case- and accent-sensitive
/// matches first, then folded). Two lists with that name are an error.
fn find_group<'a>(groups: &'a [Group], wanted: &str) -> Result<&'a Group> {
    if let Some(group) = groups.iter().find(|g| g.uid == wanted) {
        return Ok(group);
    }
    let exact: Vec<&Group> = groups.iter().filter(|g| g.name == wanted.trim()).collect();
    let found = if exact.is_empty() {
        let folded = fold(wanted.trim());
        groups.iter().filter(|g| fold(&g.name) == folded).collect()
    } else {
        exact
    };
    match found.as_slice() {
        [group] => Ok(group),
        [] => anyhow::bail!("no list called {wanted:?} (see `contacts-cli lists`)"),
        several => anyhow::bail!(
            "{} lists are called {wanted:?}; use a UID: {}",
            several.len(),
            several
                .iter()
                .map(|g| g.uid.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

fn lists(store: Option<&Path>, args: ListsArgs) -> Result<ExitCode> {
    let mut session = Session::open(store)?;
    let loaded = session.load_everything();
    let Some(action) = args.action else {
        let mut groups: Vec<&Group> = loaded.groups.iter().collect();
        groups.sort_by_cached_key(|g| (fold(&g.name), g.uid.clone()));
        let mut out = io::stdout().lock();
        if args.json {
            let items: Vec<_> = groups.iter().map(|g| output::JsonList::new(g)).collect();
            serde_json::to_writer_pretty(&mut out, &items).map_err(io::Error::from)?;
            writeln!(out)?;
        } else {
            for group in groups {
                writeln!(out, "{}", output::list_of_lists_line(group))?;
            }
        }
        return Ok(ExitCode::SUCCESS);
    };
    let store = &mut session.store;
    match action {
        ListsCommand::Create { name } => {
            let name = name.trim();
            if loaded.groups.iter().any(|g| fold(&g.name) == fold(name)) {
                anyhow::bail!("a list called {name:?} already exists");
            }
            let group = store.create_group(name)?;
            println!("{}", group.uid);
        }
        ListsCommand::Rename { list, name } => {
            let uid = find_group(&loaded.groups, &list)?.uid.clone();
            let name = name.trim();
            if loaded
                .groups
                .iter()
                .any(|g| g.uid != uid && fold(&g.name) == fold(name))
            {
                anyhow::bail!("a list called {name:?} already exists");
            }
            store.rename_group(&uid, name)?;
        }
        ListsCommand::Delete { list } => {
            let uid = find_group(&loaded.groups, &list)?.uid.clone();
            store.delete_group(&uid)?;
        }
        ListsCommand::Add { list, uids } => {
            let uid = find_group(&loaded.groups, &list)?.uid.clone();
            let added = store.add_to_group(&uid, &uids)?;
            println!("added {added}");
        }
        ListsCommand::Remove { list, uids } => {
            let uid = find_group(&loaded.groups, &list)?.uid.clone();
            let removed = store.remove_from_group(&uid, &uids)?;
            println!("removed {removed}");
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn lookup(store: Option<&Path>, args: LookupArgs) -> Result<ExitCode> {
    let number = args.number.join(" ");
    let names = if args.bus {
        bus::lookup_number(&number)?
    } else {
        let mut session = Session::open(store)?;
        let contacts = session.load();
        PhoneIndex::build(&contacts, &session.config.default_country_code).names(&number)
    };
    if names.is_empty() {
        return Ok(ExitCode::FAILURE);
    }
    let mut out = io::stdout().lock();
    if args.all {
        for name in &names {
            writeln!(out, "{name}")?;
        }
    } else {
        writeln!(out, "{}", join_names(&names))?;
    }
    Ok(ExitCode::SUCCESS)
}

fn search(store: Option<&Path>, args: SearchArgs) -> Result<ExitCode> {
    let mut session = Session::open(store)?;
    let query = Query::new(&args.query.join(" "), &session.config.default_country_code);
    let found: Vec<Contact> = session
        .load_sorted()
        .into_iter()
        .filter(|c| query.matches(c))
        .take(args.limit.unwrap_or(usize::MAX))
        .collect();
    print_contacts(&found, &session.config, args.json)?;
    // Like grep: exit 1 when nothing matched.
    Ok(if found.is_empty() {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

fn print_contacts(contacts: &[Contact], config: &Config, json: bool) -> Result<()> {
    let mut out = io::stdout().lock();
    if json {
        let items: Vec<_> = contacts
            .iter()
            .map(|c| output::JsonContact::new(c, config))
            .collect();
        serde_json::to_writer_pretty(&mut out, &items).map_err(io::Error::from)?;
        writeln!(out)?;
    } else {
        for contact in contacts {
            writeln!(out, "{}", output::list_line(contact, config))?;
        }
    }
    Ok(())
}
