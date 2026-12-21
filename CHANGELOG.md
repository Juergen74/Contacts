# Changelog

## 1.0.0 (unreleased)

First stable version.

Package (Linux Mint Software Manager):

- Listed under Office (package section `office`, was `gnome`).
- Shows the Contacts icon and a longer description with the feature list.
- Adds the Contacts APT repository (https://juergen74.github.io/Contacts/), so new
  versions come through the Update Manager; `apt purge` removes it again.

Since the first review (M9):

- MIT license; the package maintainer is Juergen74 <j.mueller6@gmx.net>.
- "Delete Contact" button at the bottom of the edit form.
- The lists sidebar can be hidden and shown (header bar button, F9); the window
  remembers it.
- Preferences: open addresses in OpenStreetMap or Google Maps.
- contactsd applies a new country code from Preferences right away, and keeps
  working when the contacts folder is deleted and created again (restore, sync).
- Phone numbers like `+43 (0)1 234` now match calls from `0043 1 234` (the "(0)" is
  dropped after any country code, not only after your own).

Delete several contacts (M10):

- "Delete…" next to "Export…" when several contacts are selected; the Delete key
  asks "Delete N contacts?" for the whole selection.
- Every delete can be undone from the toast ("Undo"). Deleted contacts wait in a
  hidden `.trash/` folder in the contacts folder and go to the desktop trash at the
  next start.

Contact card:

- A call button next to every phone number and a mail button next to every email
  address and an "Open in Browser" button next to every homepage, like "Show on
  Map" next to addresses. Fax numbers get no call button.

- **Contacts window** (GTK 4, libadwaita): list with sections and search, Apple-style
  contact card, editing with custom labels, photos and birthdays without year, new and
  delete (to the trash), My Card, multi-selection, drag and drop, keyboard shortcuts,
  Preferences (sort order, name order, country code). German translation.
- **Import and export** of vCard 2.1, 3.0 and 4.0 files, including Apple Contacts
  exports; opening a .vcf file in the file manager imports it.
- **contacts-cli**: import, export, list, lookup, search, show.
- **contactsd**: D-Bus caller-name lookup service (`io.github.juergen74.Contacts`), started
  by D-Bus activation, with a systemd user unit.
- **Packaging**: `contacts-linux` .deb for Linux Mint 22 / Ubuntu 24.04, built in a
  container; a release workflow that tests and uploads it.
