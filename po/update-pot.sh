#!/usr/bin/env bash
# Extracts the translatable strings of the GTK app (and the few of contactsd,
# marked with i18n::tr) into po/contacts.pot.
#
# Usage: po/update-pot.sh [OUTPUT.pot]
#
# gettext 0.21 (Ubuntu 24.04) has no Rust parser; its C parser handles our
# gettext("…") calls (it warns about Rust lifetimes, which is harmless).
# Blueprint files use _("…") and C_("context", "…"), also read as C.
set -euo pipefail

repo_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
output="${1:-"$repo_dir/po/contacts.pot"}"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' "$repo_dir/Cargo.toml" | head -n1)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

cd "$repo_dir"
mapfile -t code < <({ find crates/contacts-app/src -name '*.rs' -o -name '*.blp'; echo crates/contactsd/src/lib.rs; } | LC_ALL=C sort)
mapfile -t builder < <(find crates/contacts-app/data -name '*.ui' | LC_ALL=C sort)

common=(--from-code=UTF-8 --add-comments=Translators --sort-by-file
        --package-name=contacts --package-version="$version"
        --msgid-bugs-address=https://github.com/Juergen74/Contacts/issues)

xgettext "${common[@]}" --language=C \
    --keyword=gettext --keyword=ngettext:1,2 --keyword=pgettext:1c,2 \
    --keyword=gettext_noop --keyword=_ --keyword=C_:1c,2 \
    --keyword=part:2,3 --keyword=tr \
    -o "$tmp/contacts.pot" "${code[@]}" 2> >(grep -v 'unterminated character constant' >&2)
xgettext "${common[@]}" --language=Glade --join-existing -o "$tmp/contacts.pot" "${builder[@]}" \
    2> >(grep -v 'fallback ITS rule' >&2)
cp "$tmp/contacts.pot" "$output"
# A stable header: no creation date, so the file only changes when strings do.
sed -i '/^"POT-Creation-Date:/d' "$output"
echo "$(grep -c '^msgid ' "$output") entries written to $output" >&2
