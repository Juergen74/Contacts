#!/usr/bin/env bash
# The part of packaging/test-install.sh that runs inside the fresh container (as root),
# with the .deb in /tmp/package/ and tests/fixtures in /tmp/fixtures/.
# "dbus" as the only argument runs the D-Bus check (as the test user, on its own bus).
set -euo pipefail

if [ "${1:-}" = dbus ]; then
    if busctl --user status io.github.juergen74.Contacts >/dev/null 2>&1; then
        echo "contactsd is already running before the first call" >&2
        exit 1
    fi
    reply="$(busctl --user call io.github.juergen74.Contacts /io/github/juergen74/Contacts \
        io.github.juergen74.Contacts1 LookupNumber s "030 555-0100")"
    echo "LookupNumber(\"030 555-0100\") = $reply"
    if [ "$reply" = "as 0" ] || [ -z "$reply" ]; then
        echo "no name for the number" >&2
        exit 1
    fi
    busctl --user status io.github.juergen74.Contacts | grep -E '^(PID|Comm)='
    exit 0
fi

export DEBIAN_FRONTEND=noninteractive
quiet() { "$@" > /tmp/log 2>&1 || { cat /tmp/log; return 1; }; }

echo "== apt install"
# The Docker image is minimized: dpkg would skip translations and man pages. Install
# them like a normal desktop system does.
rm -f /etc/dpkg/dpkg.cfg.d/excludes
quiet apt-get update
quiet apt-get install -y /tmp/package/*.deb
dpkg -s contacts-linux | grep -E '^(Version|Depends):'

echo "== Versions"
contacts --help > /dev/null
test -f /usr/share/locale/de/LC_MESSAGES/contacts.mo
test -f /usr/share/man/man1/contacts.1.gz
# Linux Mint's Software Manager: icon by package name, category by section.
test -f /usr/share/pixmaps/contacts-linux.svg
dpkg -s contacts-linux | grep -qx 'Section: office'
# The APT repository: key and sources entry, once the key is in packaging/apt/.
if [ -f /usr/share/keyrings/contacts-linux-archive-keyring.gpg ]; then
    grep -q '^deb \[arch=amd64 signed-by=/usr/share/keyrings/contacts-linux-archive-keyring.gpg\] https://' \
        /etc/apt/sources.list.d/contacts-linux.list
    # A turned-off entry stays off on reinstall.
    sed -i 's/^deb /# deb /' /etc/apt/sources.list.d/contacts-linux.list
    quiet apt-get install -y --reinstall /tmp/package/*.deb
    grep -q '^# deb ' /etc/apt/sources.list.d/contacts-linux.list
    echo "APT repository entry: ok"
else
    echo "APT repository entry: no key in packaging/apt/ yet, skipped"
fi
contacts-cli --version
contactsd --version

echo "== Import"
useradd --create-home tester
su tester -c "contacts-cli import /tmp/fixtures/apple-export.vcf && contacts-cli list | head -n3"

echo "== D-Bus activation"
su tester -c "dbus-run-session -- $0 dbus"

echo "== German window"
quiet apt-get install -y --no-install-recommends xvfb xauth locales
sed -i 's/^# *\(de_DE.UTF-8\)/\1/' /etc/locale.gen
quiet locale-gen
su tester -c "env LANG=de_DE.UTF-8 LANGUAGE= GSK_RENDERER=cairo GTK_A11Y=none \
    CONTACTS_SMOKE_EXPECT_TITLE=Kontakte xvfb-run -a contacts --smoke-test" 2>&1 \
    | grep 'smoke test'

echo "== Purge"
quiet apt-get purge -y contacts-linux
test ! -e /etc/apt/sources.list.d/contacts-linux.list
test ! -e /usr/bin/contacts

echo "Install test passed"
