# Plan: Rust Contacts app for Linux Mint with caller lookup API

Dec 20, 2026 · @Jonny

## Goal and scope

Build a native GTK4 contacts app in Rust for Linux Mint that looks and behaves like Apple Contacts, plus a small always-available lookup service so FritzMonitor can turn an incoming number into a name, the way it uses Apple Contacts on macOS.

- **In scope:** a three-column contacts window (groups, list, card), import of the .vcf export from Apple Contacts, vCard export, and a phone-number lookup API on D-Bus with a change signal and a CLI wrapper.
- **Later, optional:** CardDAV sync with iCloud, so Mac and Linux stay in step without re-exporting.
- **Out of scope for v1:** calling or messaging from the app, a mobile companion, and multi-user sharing.
- **Target:** Linux Mint 22.x (Ubuntu 24.04 base, Cinnamon desktop), packaged as a .deb first and Flatpak later.

## UI and features, modelled on Apple Contacts

The window copies the Apple Contacts layout: groups on the left, a searchable alphabetical list in the middle, and the selected contact’s card on the right. On a narrow window it collapses to one pane with back navigation, like Contacts on iPad.

| Apple Contacts feature | Linux version | Release |
| --- | --- | --- |
| Three-pane window (lists, contacts, card) | Nested `AdwNavigationSplitView`, collapsing below \~800 px | v1 |
| Alphabetical list with sticky letter headers | `GtkListView` with a section model (A, B, C …) | v1 |
| Instant search across name, company, phone, email | In-memory filter over all loaded contacts | v1 |
| Card with big avatar, name, company and quick buttons | Header with avatar; buttons for call (`tel:`), mail (`mailto:`), copy | v1 |
| Edit mode with labelled fields (mobile, home, work …) | One Edit button turns the card into inline `AdwEntryRow`s, add and remove field rows | v1 |
| New contact (+), delete, My Card | Same, My Card marked in the list | v1 |
| Import and export vCard, drag a card out as .vcf | Import dialog, export selection, drag source | v1 |
| Accounts (iCloud, Google) in the sidebar | CardDAV accounts, iCloud and Nextcloud tested first | v2 |
| Lists and Smart Lists | Static groups (vCard CATEGORIES), saved searches as smart lists | v2 |
| Find duplicates and merge | Match on phone key and name, merge dialog | v2 |
| Birthdays, notes, addresses with map link | Fields in v1, birthday reminders in v2 | v1 / v2 |
| Contact photos | Stored in the vCard PHOTO field, cropped on import | v1 |

Keyboard shortcuts follow the Mac where Linux allows: Ctrl+N new, Ctrl+F search, Ctrl+L edit, Delete removes, Ctrl+I import.

## Tech stack

Use GTK4 with libadwaita through gtk-rs, because it is the only Rust toolkit that looks native on Linux Mint and gives Apple-like split views out of the box. Mint ships libAdapta, its theme-aware fork of libadwaita, so a libadwaita app follows the Mint theme automatically ([OSnews](https://www.osnews.com/story/142412/linux-mint-forks-gnomes-libadwaita-to-add-theme-support/)).

| Layer | Choice | Why |
| --- | --- | --- |
| UI toolkit | `gtk4` + `libadwaita` crates, feature `v1_5` | Mint 22 is built on Ubuntu 24.04, which ships GTK 4.14 and libadwaita 1.5; targeting 1.5 means no Flatpak is needed to run it |
| UI structure | Composite templates written in Blueprint | Keeps layout out of Rust code; Relm4 is the alternative if you prefer an Elm-style model |
| Storage | A folder of vCard files, one `<uid>.vcf` per contact in `~/.local/share/contacts/`, all loaded into memory | A few thousand contacts load in well under a second; files are readable, easy to back up, and match the vdir layout CardDAV tools use. Writes go to a temp file and are renamed into place, so a crash never leaves half a contact. SQLite’s indexes add nothing at this size |
| vCard parsing | Own small crate, `vcard-lite` | Reads vCard 3.0 and 4.0, writes 4.0; handles folded lines, Apple’s `item1.TEL` + `X-ABLabel` labels and base64 photos; rules ported from FritzMonitor’s `VCardContacts` parser |
| Phone numbers | Port of FritzMonitor’s `germanMatchKey` in `contacts-core`, `phonenumber` crate later for other countries | Same keys as FritzMonitor, so Mac and Linux show the same names |
| D-Bus | `zbus` | Pure Rust, async, generates the interface from a trait |
| File watching | `notify` crate | The daemon reloads when the app or a sync tool changes a file |
| Sync (later, optional) | CardDAV client, or vdirsyncer on the same folder | iCloud, Nextcloud and Google all speak CardDAV |
| Async runtime | `glib` main loop in the UI, `tokio` only in the daemon | Avoids mixing runtimes inside GTK |

Rejected: iced or libcosmic (not native-looking on Cinnamon), Slint (no split-view or list widgets of this kind), and building on Evolution Data Server directly (heavy C API from Rust, and EDS does not run by default on Cinnamon).

## Architecture

One Cargo workspace builds four parts that share a core library: the window, a lookup daemon, a CLI, and `contacts-core`. The daemon is what FritzMonitor talks to, so caller names work even when the window is closed.

*Diagram: FritzMonitor caches names from a D-Bus service that watches the app's folder (architecture · app, lookup service, store, sync)*

- **contacts-core:** contact model, folder store (load, atomic save, delete), phone-key normalization, built on the `vcard-lite` crate. No GTK, fully unit-tested.
- **contactsd:** owns the D-Bus name, holds every contact and a map from phone key to names in memory, watches the folder and emits `ContactsChanged` after any change.
- **contacts (window):** reads and writes .vcf files in the folder directly; the daemon sees the change through its file watch, so v1 needs no D-Bus API for editing.
- **contacts-cli:** `import`, `export`, `lookup`, `list`, useful for scripts and for testing the API.
- **Data location:** `~/.local/share/contacts/`, readable only by you (folder mode 700, files 600), as FritzMonitor already does for its .vcf copy.

## Lookup API for FritzMonitor

FritzMonitor fetches the whole number-to-name table once at start, keeps it in memory, and fetches it again whenever the service sends `ContactsChanged`, exactly as the Mac build caches Apple Contacts. When a call comes in, the name comes from a plain memory lookup with no process round trip, so the notification appears as soon as the FRITZ!Box reports the call. The Linux build already links `dbus-1` for its tray icon, so this needs no new dependency.

**Bus name and object:** `io.github.juergen74.Contacts` at `/io/github/juergen74/Contacts`, interface `io.github.juergen74.Contacts1`. A D-Bus service file starts the daemon on the first call, so lookups work even when the Contacts window is closed.

| Member | Signature | Returns |
| --- | --- | --- |
| `GetAllNumbers()` | → `a{sas}` | Every phone key with all its names, in contact order; what FritzMonitor caches |
| `ContactsChanged` | signal, `t` | Sent after any edit, import or sync, with a generation counter; FritzMonitor refetches on it |
| `LookupNumber(number)` | `s` → `as` | All names for one number, for scripts and other tools |
| `LookupNumberDetailed(number)` | `s` → `aa{sv}` | Per match: `uid`, `name`, `organization`, `label` (mobile, work …), `photo_path` |
| `Search(query, limit)` | `su` → `aa{sv}` | Name, company or number search |
| `ShowContact(uid)` | `s` → nothing | Opens the Contacts window on that card (click on the call notification) |
| `Version` | property `u` | API version, starts at 1 |

Matching rules, kept identical to FritzMonitor’s `PhoneNumber::germanMatchKey` so results match the Mac build:

1. Strip spaces, dashes, dots, slashes and an optional `(0)` after `+49` or `0049`.
2. Turn `00` into `+`; turn a national `0` prefix into `+49` (the default region is a setting, Germany by default).
3. Compare the resulting E.164 keys exactly; numbers with other characters, such as internal FRITZ!Box numbers like \*\*610, never match.
4. A number shared by several contacts returns every name, and FritzMonitor joins them with `CallPresentation::joinContactNames` as it does on macOS.

Try it from a terminal:

```
busctl --user call io.github.juergen74.Contacts /io/github/juergen74/Contacts io.github.juergen74.Contacts1 LookupNumber s "030 1234567"
# as 1 "Erika Mustermann"

contacts-cli lookup 0301234567
```

**FritzMonitor change:** add a `LinuxContactsSource` next to `VCardContacts` that calls `GetAllNumbers` at start and on each `ContactsChanged`, and answers `nameForNumber` from its in-memory map. If the service is not installed, it keeps using the imported .vcf copy, so nothing breaks for users without the app. A refetch for a few thousand contacts is one message of a few hundred KB and runs off the call path.

## Milestones

The lookup service comes first, because it is what FritzMonitor needs and it proves the data model before any UI exists.

1. **Core and lookup (M1):** Cargo workspace; `vcard-lite` crate tested against your real Apple Contacts export; `contacts-core` with the folder store and phone keys; `contactsd` with `GetAllNumbers`, `LookupNumber`, `ContactsChanged` and D-Bus activation; `contacts-cli import / lookup / list`. Done when `busctl` returns the right name for numbers from your export.
2. **FritzMonitor integration (M2):** `LinuxContactsSource` with in-memory cache, refresh on `ContactsChanged`, .vcf fallback, plus tests against a fake bus. Done when a real call on Mint shows the name.
3. **Read-only window (M3):** three-pane layout, letter headers, search, contact card with avatar and quick buttons.
4. **Editing (M4):** edit mode, new and delete, photos, import and export, My Card.
5. **Packaging (M5):** .deb with desktop file, icon, D-Bus service file and systemd user unit, built in the same Docker setup FritzMonitor uses for its Linux release.
6. **Later, optional:** CardDAV sync with iCloud, groups and smart lists, duplicate merge, Flatpak.

## Open questions

- [ ] Should the app also read the FRITZ!Box phone book over TR-064, so numbers saved on the box show up too?
- [ ] App name and ID: is `io.github.juergen74.Contacts` fine, and should the code live in a new GitHub repository next to FritzMonitor?
- [ ] Is Germany the right default region for numbers without a country code?
