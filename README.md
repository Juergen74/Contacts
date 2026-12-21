# Contacts

An address book for the Linux desktop (Linux Mint 22 / Ubuntu 24.04), modelled on
Apple Contacts, written in Rust with GTK 4 and libadwaita. German UI ("Kontakte") when
the system language is German.

![The Contacts window](docs/milestones/M5/wide.png)

- Every contact is a plain vCard file in `~/.local/share/contacts/`.
- Imports the vCard export of Apple Contacts (photos, custom labels, birthdays without
  year, umlauts, …) and exports vCard 3.0 or 4.0 again.
- Search, edit, photos, My Card, drag and drop, keyboard shortcuts (Ctrl+? lists them).
- Lists (Apple's groups) in the sidebar: make one with "+" or Ctrl+Shift+N, drag
  contacts onto it, right-click to rename, export or delete it.
- `contacts-cli` for the terminal, and `contactsd`, a D-Bus service that tells call
  monitors who is calling.

| Editing | Narrow window |
| --- | --- |
| ![Editing a contact](docs/milestones/M6/edit-wide.png) | ![Narrow window](docs/milestones/M5/narrow-card.png) |

## Install

Open <https://juergen74.github.io/Contacts/>, download
`contacts-linux_latest_amd64.deb`, open it and click **Install Package**. Or:

```sh
wget https://juergen74.github.io/Contacts/contacts-linux_latest_amd64.deb
sudo apt install ./contacts-linux_latest_amd64.deb
```

The package also adds the Contacts APT repository, so new versions come through the
Update Manager, and the app is listed in the Software Manager. "Contacts" appears in
the menu under Office. To remove it: `sudo apt purge contacts-linux` (your contacts in
`~/.local/share/contacts/` stay). Every .deb is also attached to its
[release](https://github.com/Juergen74/Contacts/releases).

## Import your contacts from Apple Contacts

1. On the Mac, open Contacts, select **All Contacts**, choose **File → Export →
   Export vCard…** and save `Contacts.vcf`. (To include notes and photos, turn on
   "Export notes in vCards" and "Export photos in vCards" in Contacts → Settings → vCard.)
2. Copy the file to the Linux machine.
3. In Contacts press **Ctrl+I** (or ☰ → Import…) and pick the file. Double-clicking a
   `.vcf` file in the file manager, or dropping it onto the window, works too.

**Bringing a Mac list (group) over:** select the group on the Mac and export it the
same way (the file holds only its contacts). When importing, turn on **Add to a New
List**; the list is named after the file, and contacts you already have just join it.

Importing the same export again replaces the contacts with the same UID, so updates
made on the Mac win. Export goes the other way: ☰ → Export All… writes vCard 3.0,
which Apple Contacts reads best.

## Command line

```sh
contacts-cli import ~/Downloads/Contacts.vcf
contacts-cli list
contacts-cli search müller
contacts-cli lookup "030 555-0100"            # prints the name, exit status 1 if unknown
contacts-cli export --v3 --with-lists -o ~/Contacts-backup.vcf
contacts-cli lists create Familie              # lists (groups), like on the Mac
contacts-cli lists add Familie <UID>...
contacts-cli list --in Familie
```

`man contacts-cli` has the details. All tools accept `--store DIR` to use another folder.

## D-Bus lookup service

`contactsd` serves the contacts on the session bus as `io.github.juergen74.Contacts`.
D-Bus starts it on the first call; to run it from login on, use
`systemctl --user enable --now contactsd`.

```sh
busctl --user call io.github.juergen74.Contacts /io/github/juergen74/Contacts \
    io.github.juergen74.Contacts1 LookupNumber s "030 555-0100"
```

The full API, matching rules and a guide for clients are in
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

The plan and the notes of each milestone are in [docs/](docs/).

### Releasing

Nothing is released yet. Before the first release:

1. Check again that no Ubuntu or Mint package is called `contacts-linux`
   (`apt-cache policy contacts-linux` on Mint, and <https://packages.ubuntu.com>).
   On 21 Dec 2026 there was none.
2. Set the version in `Cargo.toml`, `packaging/changelog` and `CHANGELOG.md`.
3. Push a tag `v<version>`; the Release workflow builds, tests and attaches the .deb,
   then publishes the APT repository with it (one-time setup:
   [docs/APT_REPOSITORY.md](docs/APT_REPOSITORY.md)).

## License

MIT, see [LICENSE](LICENSE).
