# Changelog

All notable changes to Contacts. Versions follow [Semantic Versioning](https://semver.org/).

## Unreleased

- Birthdays in Calendar: Preferences can show the birthdays and anniversaries of
  your contacts in Linux Mint's Calendar (and the panel clock). `contactsd` serves
  them as a read-only CalDAV calendar on `127.0.0.1`, protected by a password, and
  asks Calendar to refresh after every change. See
  [docs/BIRTHDAY_CALENDAR.md](docs/BIRTHDAY_CALENDAR.md).
- Address book in Thunderbird: Preferences can share your contacts with
  Thunderbird. The same local server offers them as read-only CardDAV address
  books (all contacts, and one per list), with sync tokens so Thunderbird fetches
  only what changed. See [docs/THUNDERBIRD.md](docs/THUNDERBIRD.md).
- Thunderbird keeps syncing after `contactsd` or the computer restarts. (An address
  book added before this fix must be removed and added again once.)
- Contacts without a saved name no longer show up as a blank entry in Thunderbird.
- Updating the package restarts a running `contactsd`, so new features work without
  logging in again.

## 1.0.0 (21 December 2026)

The first stable release. (0.1.0 was a test build and was never published.)

### Contacts window

- GTK 4 and libadwaita, modelled on Apple Contacts: lists sidebar, contact list with
  letter sections and instant search, and the contact card. Collapses to one pane in
  a narrow window. German translation ("Kontakte").
- Apple-style card: call, mail and copy buttons under the name; a call button next
  to every phone number (not fax numbers), a mail button next to every email
  address, "Open in Browser" next to homepages and "Show on Map" next to addresses.
- Editing with custom labels, photos and birthdays (with or without a year);
  "Delete Contact" at the bottom of the edit form.
- New contact, My Card, multi-selection, drag and drop (contacts out as .vcf, files
  in to import) and keyboard shortcuts (Ctrl+? lists them).
- Lists (Apple's groups) in the sidebar: create, rename, delete and export them, drag
  contacts onto them, remove contacts from a list or delete them. The sidebar can be
  hidden and shown (header bar button, F9); the window remembers it.
- Delete one or several contacts ("Delete N contacts?"), with Undo in the toast.
  Deleted contacts wait in a hidden `.trash/` folder in the contacts folder and go to
  the desktop trash at the next start.
- Preferences: sort order, name order, country code for phone numbers, and
  OpenStreetMap or Google Maps for addresses.

### Import and export

- vCard 2.1, 3.0 and 4.0, including the export of Apple Contacts (photos, custom
  labels, birthdays with or without a year, groups).
- Importing a Mac group's export can put its contacts in a new list.
- Opening a .vcf file in the file manager, or dropping it onto the window, imports it.

### Command line and D-Bus

- `contacts-cli`: import, export, list, search, show, lookup, and lists.
- `contactsd`: D-Bus caller-name lookup service (`io.github.juergen74.Contacts`, API
  version 1, see [docs/DBUS_API.md](docs/DBUS_API.md)), started by D-Bus activation,
  with a systemd user unit. It notices changes to the contacts folder and to the
  country code in Preferences right away, and keeps working when the folder is
  deleted and created again (restore, sync).
- Phone numbers like `+43 (0)1 234` match calls from `0043 1 234` (the "(0)" is
  dropped after any country code).

### Package

- `contacts-linux` .deb for Linux Mint 22 / Ubuntu 24.04, built and tested in a
  container; a release workflow builds it and attaches it to the GitHub release.
- Listed under Office in Linux Mint's Software Manager, with the Contacts icon and
  a description of the features.
- Own APT repository at <https://juergen74.github.io/Contacts/>: installing the .deb
  once adds it (with its signing key), so new versions come through the Update
  Manager. `apt purge contacts-linux` removes the entry again.
- Man pages for `contacts`, `contacts-cli` and `contactsd`.
- MIT license.
