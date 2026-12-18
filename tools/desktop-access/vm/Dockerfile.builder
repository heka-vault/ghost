# Pre-baked Ubuntu 24.04 builder image for Ghost desktop (.deb) packaging.
# Built and reused locally as ghost-app-builder:24.04 by tools/desktop-access/vm/build.
FROM ubuntu:24.04

ARG DEBIAN_FRONTEND=noninteractive
ARG RUST_TOOLCHAIN=1.98.1
ARG NODE_VERSION=22.22.0
ARG PNPM_SPEC=pnpm@11.10.0

ENV RUSTUP_HOME=/usr/local/rustup \
    CARGO_HOME=/usr/local/cargo \
    PATH=/usr/local/cargo/bin:/usr/local/node/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin

RUN apt-get update -qq \
    && apt-get install -y -qq --no-install-recommends \
        ca-certificates curl build-essential pkg-config \
        libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev \
        libxdo-dev libssl-dev clang libclang-dev lld patchelf libpipewire-0.3-dev \
        libspa-0.2-dev libpulse-dev libasound2-dev libespeak-ng-dev libopus-dev \
        cmake unzip xz-utils git file python3 \
    && rm -rf /var/lib/apt/lists/*

RUN curl -fsSL https://sh.rustup.rs \
        | sh -s -- -y --no-modify-path --profile minimal --default-toolchain "${RUST_TOOLCHAIN}" \
    && chmod -R a+rX "${RUSTUP_HOME}" "${CARGO_HOME}"

RUN mkdir -p /usr/local/node \
    && curl -fsSL "https://nodejs.org/dist/v${NODE_VERSION}/node-v${NODE_VERSION}-linux-x64.tar.xz" \
        | tar -xJ --strip-components=1 -C /usr/local/node \
    && npm install -g "${PNPM_SPEC}" \
    && npm cache clean --force
