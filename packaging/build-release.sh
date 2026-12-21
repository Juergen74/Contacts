#!/usr/bin/env bash
# Builds and tests the release .deb in an Ubuntu 24.04 container (Docker or Podman),
# so it runs on Linux Mint 22.x whatever the host is.
#
# Usage: packaging/build-release.sh [OUTPUT_DIR]       (default: dist/)
#
# Writes OUTPUT_DIR/contacts-linux_<version>_amd64.deb; the cargo build directory and
# downloaded crates stay in OUTPUT_DIR/build/ for faster rebuilds.
# Set CONTAINER_NETWORK (e.g. "host") to pass --network to the container; proxy
# variables (https_proxy, …) are passed through when set.
set -euo pipefail

repo_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
output_dir="${1:-"$repo_dir/dist"}"
image="contacts-linux-build:noble"
build_options=()
run_options=()

if command -v docker >/dev/null 2>&1; then
    container=docker
elif command -v podman >/dev/null 2>&1; then
    container=podman
    run_options+=(--userns=keep-id)
else
    echo "Docker or Podman is required to build the release package." >&2
    exit 1
fi

if [ -n "${CONTAINER_NETWORK:-}" ]; then
    build_options+=(--network "$CONTAINER_NETWORK")
    run_options+=(--network "$CONTAINER_NETWORK")
fi
for var in http_proxy https_proxy no_proxy HTTP_PROXY HTTPS_PROXY NO_PROXY; do
    if [ -n "${!var:-}" ]; then
        build_options+=(--build-arg "$var=${!var}")
        run_options+=(--env "$var=${!var}")
    fi
done

mkdir -p "$output_dir/build"
output_dir="$(cd "$output_dir" && pwd)"

"$container" build \
    "${build_options[@]}" \
    --build-arg BUILD_UID="$(id -u)" \
    --build-arg BUILD_GID="$(id -g)" \
    --file "$repo_dir/packaging/Dockerfile" \
    --tag "$image" \
    "$repo_dir/packaging"

"$container" run --rm \
    "${run_options[@]}" \
    --user "$(id -u):$(id -g)" \
    --volume "$repo_dir:/src:ro" \
    --volume "$output_dir:/output" \
    --env HOME=/tmp \
    --env CARGO_HOME=/output/build/cargo-home \
    --env CARGO_TARGET_DIR=/output/build/target \
    --env CI=1 \
    --env GSK_RENDERER=cairo \
    --workdir /src \
    "$image" \
    bash -euc '
        cargo --version
        echo "== Tests"
        dbus-run-session -- xvfb-run -a cargo test --workspace --locked
        echo "== Translations"
        po/check.sh
        echo "== Package"
        packaging/build-deb.sh /output
        echo "== Checks"
        packaging/check-deb.sh /output/contacts-linux_*_amd64.deb
    '

echo "Release package: $(ls "$output_dir"/contacts-linux_*_amd64.deb)"
