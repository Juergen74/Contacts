#!/usr/bin/env bash
# Builds contacts-linux_<version>_<arch>.deb from this checkout with cargo and
# dpkg-deb. Runs on Ubuntu 24.04 / Linux Mint 22 (packaging/build-release.sh runs it
# in a container); needs cargo, the GTK/libadwaita -dev packages, blueprint-compiler,
# gettext and dpkg-dev.
#
# Usage: packaging/build-deb.sh [OUTPUT_DIR]       (default: dist/)
# Honours CARGO_TARGET_DIR.
set -euo pipefail

repo_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
output_dir="${1:-"$repo_dir/dist"}"
target_dir="${CARGO_TARGET_DIR:-"$repo_dir/target"}"
package=contacts-linux
app_id=io.github.juergen74.Contacts.App
version="$(sed -n 's/^version = "\(.*\)"/\1/p' "$repo_dir/Cargo.toml" | head -n1)"
arch="$(dpkg --print-architecture)"
maintainer="Juergen74 <j.mueller6@gmx.net>"

mkdir -p "$output_dir"
output_dir="$(cd "$output_dir" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
root="$work/root"

echo "Building $package $version ($arch)"
(cd "$repo_dir" && CONTACTS_LOCALEDIR=/usr/share/locale \
    cargo build --release --locked --workspace --bins)

# Files
install -d "$root/usr/bin"
for bin in contacts contactsd contacts-cli; do
    install -m 755 "$target_dir/release/$bin" "$root/usr/bin/$bin"
    strip --strip-unneeded --remove-section=.comment --remove-section=.note "$root/usr/bin/$bin"
done
data="$repo_dir/data"
install -D -m 644 "$data/$app_id.desktop" "$root/usr/share/applications/$app_id.desktop"
install -D -m 644 "$data/$app_id.metainfo.xml" "$root/usr/share/metainfo/$app_id.metainfo.xml"
install -D -m 644 "$data/icons/hicolor/scalable/apps/$app_id.svg" \
    "$root/usr/share/icons/hicolor/scalable/apps/$app_id.svg"
install -D -m 644 "$data/icons/hicolor/symbolic/apps/$app_id-symbolic.svg" \
    "$root/usr/share/icons/hicolor/symbolic/apps/$app_id-symbolic.svg"
# Linux Mint's Software Manager looks up the icon of a .deb by its package name
# (icon theme or /usr/share/pixmaps), not through the desktop file or AppStream.
install -D -m 644 "$data/icons/hicolor/scalable/apps/$app_id.svg" \
    "$root/usr/share/pixmaps/$package.svg"
install -D -m 644 "$data/io.github.juergen74.Contacts.service" \
    "$root/usr/share/dbus-1/services/io.github.juergen74.Contacts.service"
install -D -m 644 "$data/contactsd.service" "$root/usr/lib/systemd/user/contactsd.service"
# The APT repository (packaging/apt/, docs/APT_REPOSITORY.md): its public key, and
# maintainer scripts that add it to apt's sources, so updates come through the Update
# Manager. Left out until the key exists.
# shellcheck source=apt/repo.conf
. "$repo_dir/packaging/apt/repo.conf"
apt_keyring="$repo_dir/packaging/apt/contacts-linux-archive-keyring.gpg"
if [ -f "$apt_keyring" ]; then
    install -D -m 644 "$apt_keyring" "$root$APT_KEYRING"
fi
while read -r lang; do
    [ -n "$lang" ] || continue
    install -d "$root/usr/share/locale/$lang/LC_MESSAGES"
    msgfmt --check -o "$root/usr/share/locale/$lang/LC_MESSAGES/contacts.mo" "$repo_dir/po/$lang.po"
done < "$repo_dir/po/LINGUAS"
for page in "$repo_dir"/packaging/man/*.1; do
    install -d "$root/usr/share/man/man1"
    gzip -9n < "$page" > "$root/usr/share/man/man1/$(basename "$page").gz"
done
doc="$root/usr/share/doc/$package"
install -D -m 644 "$repo_dir/packaging/copyright" "$doc/copyright"
gzip -9n < "$repo_dir/packaging/changelog" > "$doc/changelog.gz"
chmod 644 "$doc/changelog.gz" "$root"/usr/share/man/man1/*.gz

# Control file: library dependencies from dpkg-shlibdeps, plus the minimum GTK and
# libadwaita versions the app is built for (features v4_14 and v1_5).
mkdir -p "$work/shlibs/debian"
printf 'Source: %s\n\nPackage: %s\nArchitecture: any\n' "$package" "$package" \
    > "$work/shlibs/debian/control"
shlibs="$(cd "$work/shlibs" && dpkg-shlibdeps -O "$root"/usr/bin/* 2>/dev/null \
    | sed -n 's/^shlibs:Depends=//p')"
depends="$(printf '%s\n' "$shlibs" | tr ',' '\n' | sed 's/^ *//; s/ *$//' \
    | grep -v -E '^(libgtk-4-1|libadwaita-1-0)( |$)' | LC_ALL=C sort -u | paste -sd, - | sed 's/,/, /g')"
depends="libadwaita-1-0 (>= 1.5), libgtk-4-1 (>= 4.14), $depends, default-dbus-session-bus | dbus-session-bus"
installed_size="$(du -sk --apparent-size "$root" | cut -f1)"

install -d "$root/DEBIAN"
cat > "$root/DEBIAN/control" <<CONTROL
Package: $package
Version: $version
Architecture: $arch
Maintainer: $maintainer
Installed-Size: $installed_size
Depends: $depends
Section: office
Priority: optional
Homepage: https://github.com/Juergen74/Contacts
Description: address book for the Linux desktop, modelled on Apple Contacts
 Contacts keeps the names, phone numbers, email and postal addresses, birthdays
 and photos of the people you know. It looks and works like Apple Contacts: a
 list of names with search, a contact card, and lists (groups) in a sidebar.
 .
 Features:
  * imports the vCard export of Apple Contacts (vCard 2.1, 3.0 and 4.0) and
    exports contacts again; opening a .vcf file in the file manager imports it
  * edit contacts with custom labels, photos and birthdays without a year
  * buttons to call, write an email, open a homepage or show an address on
    a map (OpenStreetMap or Google Maps)
  * birthdays in Linux Mint's Calendar, address book in Thunderbird
  * lists, My Card, multi-selection, undoable deletes, keyboard shortcuts
  * English and German
 .
 Every contact is a plain .vcf file in ~/.local/share/contacts, so other
 programs and backups can read them too.
 .
 The package contains the window (contacts), a command line tool
 (contacts-cli) and a D-Bus service (contactsd) that tells call monitors such
 as FritzMonitor the name for a phone number. The service starts on first use.
CONTROL
if [ -f "$apt_keyring" ]; then
    apt_line="deb [arch=$APT_ARCH signed-by=$APT_KEYRING] $APT_REPO_URL $APT_SUITE $APT_COMPONENT"
    for script in postinst postrm; do
        sed -e "s|@APT_LINE@|$apt_line|g" -e "s|@SOURCE_LIST@|$APT_SOURCE_LIST|g" \
            "$repo_dir/packaging/apt/$script.in" > "$root/DEBIAN/$script"
        chmod 755 "$root/DEBIAN/$script"
    done
fi
(cd "$root" && find usr -type f | LC_ALL=C sort \
    | xargs md5sum > DEBIAN/md5sums)
chmod 644 "$root/DEBIAN/control" "$root/DEBIAN/md5sums"
find "$root" -type d -exec chmod 755 {} +

deb="$output_dir/${package}_${version}_${arch}.deb"
dpkg-deb --root-owner-group -Zxz --build "$root" "$deb"
echo "Wrote $deb"
