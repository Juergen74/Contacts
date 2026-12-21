#!/usr/bin/env bash
# Checks packaging/apt/build-repo.sh end to end with a throwaway signing key: builds the
# repository from the given .deb files, serves it over HTTP on localhost, and lets apt
# (with its own config, no root needed) fetch it, verify the signature, find the newest
# version as install candidate and download it with a matching checksum. Also checks
# that a repository signed with another key is refused.
#
# Usage: packaging/apt/test-repo.sh DEB...
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=repo.conf
. "$here/repo.conf"
[ $# -gt 0 ] || { echo "usage: test-repo.sh DEB..." >&2; exit 1; }

work="$(mktemp -d)"
server=""
cleanup() { [ -z "$server" ] || kill "$server" 2>/dev/null || true; rm -rf "$work"; }
trap cleanup EXIT
mkdir -p "$work/debs"
newest=""
for deb in "$@"; do
    cp "$deb" "$work/debs/"
    version="$(dpkg-deb -f "$deb" Version)"
    if [ -z "$newest" ] || dpkg --compare-versions "$version" gt "$newest"; then newest="$version"; fi
done

key() {  # key NAME: writes $work/NAME.asc (secret) and $work/NAME.gpg (public)
    APT_KEYRING_FILE="$work/$1.gpg" APT_KEY_UID="Contacts test key $1" \
        "$here/new-signing-key.sh" "$work/$1.asc" > /dev/null
}
key good
key other

# Relative folders, as the workflow passes them.
(cd "$work" && APT_SIGNING_KEY="$(cat good.asc)" APT_KEYRING_FILE="$work/good.gpg" \
    "$here/build-repo.sh" debs site)
for f in index.html .nojekyll contacts-linux-archive-keyring.gpg contacts-linux-archive-keyring.asc \
    "contacts-linux_latest_$APT_ARCH.deb" "dists/$APT_SUITE/InRelease" "dists/$APT_SUITE/Release.gpg"; do
    test -e "$work/site/$f" || { echo "missing $f" >&2; exit 1; }
done
test "$(dpkg-deb -f "$work/site/contacts-linux_latest_$APT_ARCH.deb" Version)" = "$newest"
if grep -q '@[A-Z_]*@' "$work/site/index.html"; then
    echo "index.html has unreplaced placeholders" >&2
    exit 1
fi

if APT_SIGNING_KEY="$(cat "$work/other.asc")" APT_KEYRING_FILE="$work/good.gpg" \
    "$here/build-repo.sh" "$work/debs" "$work/wrong" > /dev/null 2>&1; then
    echo "build-repo.sh signed with a key that is not the published one" >&2
    exit 1
fi

port=$((20000 + RANDOM % 20000))
(cd "$work/site" && exec python3 -m http.server --bind 127.0.0.1 "$port" > /dev/null 2>&1) &
server=$!
for _ in $(seq 50); do
    curl -sf --noproxy '*' "http://127.0.0.1:$port/" > /dev/null && break
    sleep 0.1
done

apt_run() {  # apt_run KEYRING COMMAND...: apt with a private state folder
    local root="$work/apt-$(basename "$1" .gpg)"
    mkdir -p "$root/lists/partial" "$root/cache/archives/partial" "$root/etc/preferences.d" "$root/etc/sources.list.d"
    : > "$root/status"
    echo "deb [arch=$APT_ARCH signed-by=$1] http://127.0.0.1:$port $APT_SUITE $APT_COMPONENT" \
        > "$root/etc/sources.list"
    local cmd="$2"; shift 2
    "$cmd" -o Dir::Etc="$root/etc" -o Dir::Etc::sourcelist="$root/etc/sources.list" \
        -o Dir::Etc::sourceparts="$root/etc/sources.list.d" -o Dir::Etc::Trusted=/dev/null \
        -o Dir::Etc::TrustedParts="$root/etc/trusted.gpg.d" -o Dir::State::Lists="$root/lists" \
        -o Dir::State::status="$root/status" -o Dir::Cache="$root/cache" \
        -o Acquire::http::Proxy=DIRECT -o APT::Sandbox::User="$(id -un)" -o Debug::NoLocking=1 \
        "$@"
}

apt_run "$work/good.gpg" apt-get -q update 2>&1 | tee "$work/update.log"
if grep -qE '^(W|E):' "$work/update.log"; then
    echo "apt update reported problems" >&2
    exit 1
fi
candidate="$(apt_run "$work/good.gpg" apt-cache policy contacts-linux | awk '/Candidate:/ {print $2}')"
echo "Install candidate: $candidate"
test "$candidate" = "$newest"
(cd "$work" && apt_run "$work/good.gpg" apt-get -q download contacts-linux)
ls "$work"/contacts-linux_*.deb

apt_run "$work/other.gpg" apt-get -q update > "$work/bad.log" 2>&1 || true
if ! grep -q "NO_PUBKEY\|not signed\|EXPKEYSIG\|BADSIG" "$work/bad.log"; then
    cat "$work/bad.log"
    echo "apt accepted the repository with the wrong key" >&2
    exit 1
fi
echo "APT repository test passed"
