#!/usr/bin/env bash
# Fails if a translatable string has no German translation (or a fuzzy one), or if
# po/contacts.pot is out of date. Run po/update-pot.sh and update po/de.po to fix.
set -euo pipefail

repo_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

"$repo_dir/po/update-pot.sh" "$tmp/fresh.pot" 2>/dev/null

if ! msgcmp --use-untranslated "$repo_dir/po/contacts.pot" "$tmp/fresh.pot"; then
    echo "po/contacts.pot is out of date: run po/update-pot.sh" >&2
    exit 1
fi

status=0
while read -r lang; do
    [ -n "$lang" ] || continue
    po="$repo_dir/po/$lang.po"
    msgmerge --quiet --no-fuzzy-matching "$po" "$tmp/fresh.pot" -o "$tmp/$lang.po"
    stats="$(LC_ALL=C msgfmt --check --statistics -o /dev/null "$tmp/$lang.po" 2>&1)"
    echo "$lang: $stats"
    if grep -qE 'untranslated|fuzzy' <<<"$stats"; then
        echo "po/$lang.po is missing translations" >&2
        status=1
    fi
done < "$repo_dir/po/LINGUAS"
exit "$status"
