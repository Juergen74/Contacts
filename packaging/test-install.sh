#!/usr/bin/env bash
# Installs the .deb in a fresh ubuntu:24.04 container (Docker or Podman) and checks
# that it works: the binaries run, contacts-cli imports the sample contacts, a D-Bus
# call starts contactsd by D-Bus activation and looks up a number, and the window's
# smoke test runs in German with the title "Kontakte".
#
# Usage: packaging/test-install.sh [DEB]   (default: the newest dist/contacts-linux_*.deb)
# CONTAINER_NETWORK and proxy variables work as in build-release.sh.
set -euo pipefail

repo_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
deb="${1:-$(ls -t "$repo_dir"/dist/contacts-linux_*.deb 2>/dev/null | head -n1)}"
if [ -z "$deb" ] || [ ! -f "$deb" ]; then
    echo "No .deb given and none in dist/: run packaging/build-release.sh first." >&2
    exit 1
fi
deb="$(cd "$(dirname "$deb")" && pwd)/$(basename "$deb")"
run_options=()

if command -v docker >/dev/null 2>&1; then
    container=docker
elif command -v podman >/dev/null 2>&1; then
    container=podman
else
    echo "Docker or Podman is required for the install test." >&2
    exit 1
fi
if [ -n "${CONTAINER_NETWORK:-}" ]; then
    run_options+=(--network "$CONTAINER_NETWORK")
fi
for var in http_proxy https_proxy no_proxy HTTP_PROXY HTTPS_PROXY NO_PROXY; do
    if [ -n "${!var:-}" ]; then
        run_options+=(--env "$var=${!var}")
    fi
done

echo "Testing $(basename "$deb") in a fresh ubuntu:24.04 container"
"$container" run --rm \
    "${run_options[@]}" \
    --volume "$deb:/tmp/package/$(basename "$deb"):ro" \
    --volume "$repo_dir/tests/fixtures:/tmp/fixtures:ro" \
    --volume "$repo_dir/packaging/test-install-inside.sh:/tmp/test-install-inside.sh:ro" \
    ubuntu:24.04 \
    /tmp/test-install-inside.sh
