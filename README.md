# Contacts

An address book for the Linux desktop (Linux Mint 22 / Ubuntu 24.04), modelled on
Apple Contacts, written in Rust with GTK 4 and libadwaita. The window is in German
("Kontakte") when the system language is German.

![The Contacts window with the lists sidebar](docs/milestones/M12/sidebar.png)

## Features

- **Your contacts stay yours.** Every contact is a plain vCard file in
  `~/.local/share/contacts/`, readable by any other program and easy to back up.
- **Comes over from the Mac.** Imports the vCard export of Apple Contacts (photos,
  custom labels, birthdays, also ones saved without a year, umlauts, …) and exports
  vCard 3.0 or 4.0 again.
- **Apple-style card.** Call, mail and copy buttons under the name; a call button
  next to every phone number, a mail button next to every email address, "Open in
  Browser" next to homepages and "Show on Map" next to addresses (OpenStreetMap or
  Google Maps).
- **Search, edit, photos, My Card,** drag and drop, and keyboard shortcuts for
  everything (Ctrl+? lists them).
- **Lists** (Apple's groups) in the sidebar: make one with "+" or Ctrl+Shift+N, drag
  contacts onto it, right-click to rename, export or delete it.
- **Delete with Undo.** Delete one contact or a whole selection; the toast offers
  "Undo".
- **Birthdays in Calendar.** Shows birthdays and anniversaries in Linux Mint's
  Calendar and the panel clock, like Apple does; switch it on in Preferences
  ([how it works](docs/BIRTHDAY_CALENDAR.md)). It stays on your computer.
- **Address book in Thunderbird.** Thunderbird can use your contacts as a
  read-only CardDAV address book and suggest e-mail addresses from them, with one
  extra address book per list ([setup](docs/THUNDERBIRD.md)). It stays on your
  computer too.
- **For the terminal and other programs:** `contacts-cli`, and `contactsd`, a D-Bus
  service that tells call monitors such as FritzMonitor who is calling.

| Editing | Narrow window |
| --- | --- |
| ![Editing a contact](docs/milestones/M6/edit-wide.png) | ![Narrow window](docs/milestones/M5/narrow-card.png) |

## Install

Open <https://juergen74.github.io/Contacts/>, download
`contacts-linux_latest_amd64.deb`, open it and click **Install Package**. Or in a
terminal:

```sh
wget https://juergen74.github.io/Contacts/contacts-linux_latest_amd64.deb
sudo apt install ./contacts-linux_latest_amd64.deb
```

"Contacts" then appears in the menu under Office. If Linux Mint's Software Manager
doesn't list it under "Installed applications" yet, choose **Refresh the list of
packages** in its menu; it caches that list for up to a week.

**Update:** the package adds the Contacts APT repository (and its signing key), so
new versions come through the Update Manager like any other update. Every .deb is
also attached to its [release](https://github.com/Juergen74/Contacts/releases).

**Remove:** `sudo apt purge contacts-linux` removes the app and the repository entry
(`sudo apt remove` keeps the entry). Your contacts in `~/.local/share/contacts/` and
your settings stay; delete those folders by hand if you want them gone (see
[Where your data lives](#where-your-data-lives)).

## Import your contacts from Apple Contacts

1. On the Mac, open Contacts, select **All Contacts**, choose **File → Export →
   Export vCard…** and save `Contacts.vcf`. To include notes and photos, first turn
   on "Export notes in vCards" and "Export photos in vCards" in Contacts → Settings →
   vCard.
2. Copy the file to the Linux machine.
3. In Contacts press **Ctrl+I** (or ☰ → Import…) and pick the file. Double-clicking a
   `.vcf` file in the file manager, or dropping it onto the window, works too.

**Bringing a Mac list (group) over:** select the group on the Mac and export it the
same way (the file then holds only its contacts). When importing, turn on **Add to a
New List**; the list is named after the file, and contacts you already have just
join it.

**Importing again** replaces the contacts that have the same UID, so changes made on
the Mac win. **Export** goes the other way: ☰ → Export All… writes vCard 3.0, which
Apple Contacts reads best. Ctrl+E exports just the selected contacts.

## Using Contacts

| Shortcut | Does |
| --- | --- |
| Ctrl+N | New contact |
| Ctrl+Shift+N | New list |
| Ctrl+L | Edit the contact / done editing |
| Delete | Delete the selected contacts (with Undo) |
| Escape | Cancel editing, or clear the search |
| Ctrl+F | Search |
| Ctrl+I / Ctrl+E | Import vCard files / export the selected contacts |
| F9 | Show or hide the lists sidebar |
| Ctrl+, | Preferences |
| Ctrl+? | All keyboard shortcuts |
| Ctrl+W / Ctrl+Q | Close the window / quit |

**My Card:** select your own contact and choose ⋮ (top right of the card) → Make
This My Card.

**Preferences** (Ctrl+,): sort the list by first or last name, show names first-last
or last-first, the map service for addresses, and the country code used to read
phone numbers without one (49, Germany, by default).

**Call buttons** open whatever handles `tel:` links on your system. Linux Mint has
none out of the box, so you may see "No app found to open this link" until you
install a softphone or another app that handles phone links.

### Where your data lives

| What | Where |
| --- | --- |
| Contacts, one `.vcf` file each | `~/.local/share/contacts/` |
| Lists | `~/.local/share/contacts/` as group cards, also plain vCard files |
| Deleted contacts, until the next start | `~/.local/share/contacts/.trash/`, then the desktop trash |
| Settings | `~/.config/contacts/config.toml` |
| Photos for other programs (contactsd) | `~/.cache/contacts/photos/` |

To back up, copy `~/.local/share/contacts/`, or run
`contacts-cli export --v3 --with-lists -o ~/Contacts-backup.vcf`.

## Command line

```sh
contacts-cli import ~/Downloads/Contacts.vcf
contacts-cli list
contacts-cli search müller
contacts-cli show <UID>
contacts-cli lookup "030 555-0100"            # prints the name, exit status 1 if unknown
contacts-cli export --v3 --with-lists -o ~/Contacts-backup.vcf
contacts-cli lists create Familie              # lists (groups), like on the Mac
contacts-cli lists add Familie <UID>...
contacts-cli list --in Familie
```

`man contacts-cli` has the details (`man contacts` and `man contactsd` too). All
tools accept `--store DIR`, or the `CONTACTS_STORE` environment variable, to use
another folder.

## D-Bus lookup service

`contactsd` serves the contacts on the session bus as `io.github.juergen74.Contacts`
and answers "whose number is this?" from memory, in milliseconds. D-Bus starts it on
the first call; to run it from login on, use `systemctl --user enable --now contactsd`.

```sh
busctl --user call io.github.juergen74.Contacts /io/github/juergen74/Contacts \
    io.github.juergen74.Contacts1 LookupNumber s "030 555-0100"
```

The full API, the number matching rules and a guide for clients are in
[docs/DBUS_API.md](docs/DBUS_API.md).

**FritzMonitor:** using this service for caller names in FritzMonitor is a planned
follow-up. Until then, FritzMonitor can keep importing a .vcf file, for example one
written by `contacts-cli export --v3 -o contacts.vcf`.

## Build from source

The release .deb is built in an Ubuntu 24.04 container (Docker or Podman), which runs
the tests, builds the package and checks it with lintian:

```sh
packaging/build-release.sh          # writes dist/contacts-linux_<version>_amd64.deb
packaging/test-install.sh           # installs it in a fresh container and tries it out
```

To build and run without a container on Ubuntu 24.04 / Mint 22:

```sh
sudo apt install libgtk-4-dev libadwaita-1-dev blueprint-compiler gettext dpkg-dev
# plus Rust from https://rustup.rs
cargo run -p contacts-app            # the window
packaging/build-deb.sh               # the .deb, into dist/
```

Tests: `dbus-run-session -- xvfb-run -a cargo test --workspace` (needs `xvfb` and
`dbus`). Translations: `po/update-pot.sh` extracts the strings, `po/check.sh` checks
that `po/de.po` translates all of them.

The code is a Cargo workspace:

| Crate | What it is |
| --- | --- |
| `crates/vcard-lite` | Small vCard 2.1/3.0/4.0 reader and writer |
| `crates/contacts-core` | Contact model, phone number keys, the folder store, search, config |
| `crates/contacts-cli` | `contacts-cli` |
| `crates/contactsd` | The D-Bus lookup service |
| `crates/contacts-app` | The GTK window (`contacts`) |

The original plan and the notes of each development milestone are in
[docs/](docs/README.md).

### Releasing

1. Check again that no Ubuntu or Mint package is called `contacts-linux`
   (`apt-cache policy contacts-linux` on Mint, and <https://packages.ubuntu.com>).
   On 21 Dec 2026 there was none.
2. Set the version in `Cargo.toml`, `packaging/changelog`, `CHANGELOG.md` and the
   `<releases>` of `data/io.github.juergen74.Contacts.App.metainfo.xml`.
3. Push a tag `v<version>`; the Release workflow builds, tests and attaches the .deb
   to the GitHub release, then publishes the APT repository with it (one-time setup:
   [docs/APT_REPOSITORY.md](docs/APT_REPOSITORY.md)).

## License

MIT, see [LICENSE](LICENSE).
