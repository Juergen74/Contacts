# Changelog

## 0.1.0 (unreleased)

First version.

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
