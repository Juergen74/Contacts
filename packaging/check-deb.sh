#!/usr/bin/env bash
# Checks a built .deb: lintian (no errors; warnings are printed), the desktop file
# and the AppStream metainfo.
#
# Usage: packaging/check-deb.sh dist/contacts-linux_<version>_amd64.deb
set -euo pipefail

deb="$1"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
dpkg-deb --extract "$deb" "$tmp"

echo "== desktop-file-validate"
desktop-file-validate "$tmp"/usr/share/applications/*.desktop
echo "== appstreamcli validate"
appstreamcli validate --no-net "$tmp"/usr/share/metainfo/*.metainfo.xml
echo "== lintian"
# Exits non-zero on errors only; warnings and infos are shown.
lintian --fail-on error --display-info "$deb"
echo "All checks passed for $(basename "$deb")"
