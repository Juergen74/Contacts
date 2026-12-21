#!/usr/bin/env bash
# Creates the signing key of the APT repository. Run it once, on your own computer.
#
# Usage: packaging/apt/new-signing-key.sh PRIVATE_KEY_FILE
#
# Writes the secret key (ASCII-armored, no passphrase, so the release workflow can sign
# without asking) to PRIVATE_KEY_FILE, and the public key to
# packaging/apt/contacts-linux-archive-keyring.gpg, which goes into the repository and
# into the .deb. Put the content of PRIVATE_KEY_FILE into the repository secret
# APT_SIGNING_KEY, keep a backup of it somewhere safe, then delete it.
# A lost secret key means a new key, and every user would have to install the .deb
# with the new public key once by hand.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
private="${1:?usage: new-signing-key.sh PRIVATE_KEY_FILE}"
public="${APT_KEYRING_FILE:-"$here/contacts-linux-archive-keyring.gpg"}"
uid="${APT_KEY_UID:-Contacts APT repository (github.com/Juergen74/Contacts)}"

if [ -e "$private" ]; then
    echo "$private exists already; not overwriting it." >&2
    exit 1
fi
GNUPGHOME="$(mktemp -d)"
export GNUPGHOME
trap 'rm -rf "$GNUPGHOME"' EXIT
gpg --batch --quiet --passphrase '' --quick-gen-key "$uid" ed25519 sign never
fpr="$(gpg --batch --with-colons --list-secret-keys | awk -F: '/^fpr:/ {print $10; exit}')"
(umask 077 && gpg --batch --armor --export-secret-keys "$fpr" > "$private")
gpg --batch --export "$fpr" > "$public"
echo "Key $fpr"
echo "Secret key: $private (goes into the APT_SIGNING_KEY secret)"
echo "Public key: $public (commit it)"
