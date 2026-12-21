#!/usr/bin/env bash
# Builds the signed APT repository (the GitHub Pages site) from a folder of
# contacts-linux_*.deb files.
#
# Usage: packaging/apt/build-repo.sh DEBS_DIR OUTPUT_DIR
#
# The signing key comes from $APT_SIGNING_KEY (an ASCII-armored secret key without
# passphrase, the repository secret of the same name). Its public key must be the one in
# packaging/apt/contacts-linux-archive-keyring.gpg, which the .deb installs; otherwise
# users' apt would reject the repository. For tests, APT_KEYRING_FILE names another
# public keyring to check against.
# Needs apt-ftparchive (apt-utils), gpg and dpkg-deb.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=repo.conf
. "$here/repo.conf"
debs_dir="${1:?usage: build-repo.sh DEBS_DIR OUTPUT_DIR}"
out="${2:?usage: build-repo.sh DEBS_DIR OUTPUT_DIR}"
keyring_file="${APT_KEYRING_FILE:-"$here/contacts-linux-archive-keyring.gpg"}"
package=contacts-linux

if [ -z "${APT_SIGNING_KEY:-}" ]; then
    echo "APT_SIGNING_KEY is not set: add the repository secret (docs/APT_REPOSITORY.md)." >&2
    exit 1
fi
if [ ! -f "$keyring_file" ]; then
    echo "$keyring_file is missing: run packaging/apt/new-signing-key.sh first." >&2
    exit 1
fi
shopt -s nullglob
debs=("$debs_dir"/${package}_*_"$APT_ARCH".deb)
if [ ${#debs[@]} -eq 0 ]; then
    echo "No ${package}_*_$APT_ARCH.deb in $debs_dir" >&2
    exit 1
fi

GNUPGHOME="$(mktemp -d)"
export GNUPGHOME
trap 'rm -rf "$GNUPGHOME"' EXIT
printf '%s\n' "$APT_SIGNING_KEY" | gpg --batch --quiet --import
key="$(gpg --batch --with-colons --list-secret-keys | awk -F: '/^fpr:/ {print $10; exit}')"
expected="$(gpg --batch --with-colons --show-keys "$keyring_file" | awk -F: '/^fpr:/ {print $10; exit}')"
if [ -z "$key" ] || [ "$key" != "$expected" ]; then
    echo "The signing key ($key) is not the key in $keyring_file ($expected)." >&2
    exit 1
fi

rm -rf "$out"
mkdir -p "$out/pool/$APT_COMPONENT" "$out/dists/$APT_SUITE/$APT_COMPONENT/binary-$APT_ARCH"
out="$(cd "$out" && pwd)"  # absolute: the script changes into it below
latest=""
latest_version=""
for deb in "${debs[@]}"; do
    name="$(dpkg-deb -f "$deb" Package)"
    version="$(dpkg-deb -f "$deb" Version)"
    if [ "$name" != "$package" ]; then
        echo "$deb is not a $package package" >&2
        exit 1
    fi
    cp "$deb" "$out/pool/$APT_COMPONENT/${package}_${version}_$APT_ARCH.deb"
    if [ -z "$latest" ] || dpkg --compare-versions "$version" gt "$latest_version"; then
        latest="$deb"
        latest_version="$version"
    fi
done
# A fixed link for the website: download, open, and the repository is set up.
cp "$latest" "$out/${package}_latest_$APT_ARCH.deb"

cd "$out"
binary="dists/$APT_SUITE/$APT_COMPONENT/binary-$APT_ARCH"
apt-ftparchive packages "pool/$APT_COMPONENT" > "$binary/Packages"
gzip -9nk "$binary/Packages"
xz -9k "$binary/Packages"
apt-ftparchive \
    -o "APT::FTPArchive::Release::Origin=Contacts" \
    -o "APT::FTPArchive::Release::Label=Contacts" \
    -o "APT::FTPArchive::Release::Suite=$APT_SUITE" \
    -o "APT::FTPArchive::Release::Codename=$APT_SUITE" \
    -o "APT::FTPArchive::Release::Architectures=$APT_ARCH" \
    -o "APT::FTPArchive::Release::Components=$APT_COMPONENT" \
    -o "APT::FTPArchive::Release::Description=Contacts, an address book for Linux Mint and Ubuntu" \
    release "dists/$APT_SUITE" > "dists/$APT_SUITE/Release.new"
mv "dists/$APT_SUITE/Release.new" "dists/$APT_SUITE/Release"
gpg --batch --yes --local-user "$key" --digest-algo SHA512 --clearsign \
    -o "dists/$APT_SUITE/InRelease" "dists/$APT_SUITE/Release"
gpg --batch --yes --local-user "$key" --digest-algo SHA512 --armor --detach-sign \
    -o "dists/$APT_SUITE/Release.gpg" "dists/$APT_SUITE/Release"

# Public key for people who set the repository up by hand.
cp "$keyring_file" "$out/${package}-archive-keyring.gpg"
gpg --batch --armor --export "$key" > "$out/${package}-archive-keyring.asc"
sed -e "s|@VERSION@|$latest_version|g" -e "s|@URL@|$APT_REPO_URL|g" \
    -e "s|@KEYRING@|$APT_KEYRING|g" -e "s|@SOURCE_LIST@|$APT_SOURCE_LIST|g" \
    -e "s|@SUITE@|$APT_SUITE|g" -e "s|@COMPONENT@|$APT_COMPONENT|g" \
    -e "s|@ARCH@|$APT_ARCH|g" "$here/index.html.in" > index.html
touch .nojekyll
echo "Built the APT repository in $out: ${#debs[@]} package(s), latest $latest_version, key $key"
