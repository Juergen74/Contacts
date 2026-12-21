# Build environment for the .deb: Ubuntu 24.04 (= Linux Mint 22.x) with the GTK and
# libadwaita headers, the packaging tools and the stable Rust toolchain.
# Used by packaging/build-release.sh.
FROM ubuntu:24.04

ENV DEBIAN_FRONTEND=noninteractive

RUN apt-get update \
    && apt-get install --no-install-recommends -y \
        adwaita-icon-theme \
        appstream \
        blueprint-compiler \
        build-essential \
        ca-certificates \
        curl \
        dbus \
        desktop-file-utils \
        dpkg-dev \
        fonts-dejavu-core \
        gettext \
        libadwaita-1-dev \
        libgtk-4-dev \
        lintian \
        locales \
        pkg-config \
        xauth \
        xvfb \
    && rm -rf /var/lib/apt/lists/* \
    && sed -i 's/^# *\(de_DE.UTF-8\)/\1/' /etc/locale.gen \
    && locale-gen

# Rust for every user: the build runs as the caller's uid (see build-release.sh), so
# the components from rust-toolchain.toml must be installed here already.
ENV RUSTUP_HOME=/opt/rustup \
    PATH=/opt/cargo/bin:$PATH
RUN arch="$(uname -m)-unknown-linux-gnu" \
    && curl --proto '=https' --tlsv1.2 -sSfo /tmp/rustup-init \
        "https://static.rust-lang.org/rustup/dist/$arch/rustup-init" \
    && chmod +x /tmp/rustup-init \
    && CARGO_HOME=/opt/cargo /tmp/rustup-init -y --no-modify-path --profile minimal \
        --default-toolchain stable --component rustfmt,clippy \
    && rm /tmp/rustup-init \
    && chmod -R a+rX /opt/rustup /opt/cargo
