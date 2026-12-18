# The desktop rig's portable image (tools/desktop-access/e2e/fleet/README.md).
#
# `base` is what rarely changes: Ubuntu 26.04 as on the workstation the rig
# was measured on, the session's runtime packages, the fixtures' real
# applications (the GNOME calculator, terminal, text editor and file
# manager, Google Chrome at the workstation's version), the fonts and
# themes the fixtures render with, Tesseract's English data, Electron for
# the T3 stand-in, ONNX Runtime 1.24.4 and the speech models. `build` adds
# the compositor's build dependencies and is used only to compile a
# compositor prefix (compositor/build /rig/fx --lab) into a host folder.
#
# What changes per commit is not baked: ghostd, the test binary, the
# repository's tools and scenarios and the compositor prefix are a payload
# folder mounted read-only at run time (fleet prepare), so a new commit
# ships tens of megabytes over ssh instead of a new image.
#
# The context is made by `fleet image`: cache/ (models, kokoro,
# onnxruntime, desktop/dracula-gtk.tar.gz, copied from the native cache so
# the bytes are the native run's), electron-v44.4.2-linux-x64.zip,
# google-chrome-stable.deb and compositor/install/packages.
FROM ubuntu:26.04 AS base
ARG DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
        ca-certificates curl unzip procps psmisc bsdutils openssl xz-utils file \
        python3 python3-gi python3-gi-cairo python3-cairo python3-pil \
        gir1.2-gtk-4.0 gir1.2-gtk-3.0 gir1.2-glib-2.0 gir1.2-ibus-1.0 \
        libgtk-4-1 libgtk-3-0t64 libglib2.0-bin gsettings-desktop-schemas \
        dbus dbus-bin dbus-daemon dbus-user-session at-spi2-core \
        xwayland x11-utils x11-xserver-utils xkb-data xterm foot grim \
        ibus ibus-gtk3 ibus-gtk4 \
        libgl1-mesa-dri libegl-mesa0 libegl1 libgles2 libgbm1 mesa-libgallium \
        libinput10 libjson-c5 libpcre2-8-0 libevdev2 libdrm2 libpixman-1-0 \
        libxkbcommon0 libwayland-client0 libwayland-server0 libwayland-cursor0 libwayland-egl1 \
        libxcb-icccm4 libxcb-ewmh2 libxcb-composite0 libxcb-res0 libxcb-xfixes0 \
        libxcb-shape0 libxcb-render0 libxcb-xinput0 libxcb-errors0 libxcb-dri3-0 \
        libxcb-present0 libxcb-sync1 libxcb-randr0 libxcb-util1 hwdata \
        libpango-1.0-0 libpangocairo-1.0-0 libcairo2 \
        libssl3t64 libpipewire-0.3-0t64 libespeak-ng1 espeak-ng-data libasound2t64 \
        libpulse0 libsndfile1 libdbus-1-3 libx11-xcb1 libsystemd0 \
        tesseract-ocr tesseract-ocr-eng \
        gnome-calculator gnome-terminal gnome-text-editor nautilus \
        yaru-theme-gtk yaru-theme-icon adwaita-icon-theme hicolor-icon-theme \
        fonts-dejavu-core fonts-dejavu-extra fonts-dejavu-mono fonts-droid-fallback \
        fonts-freefont-ttf fonts-ipafont-gothic fonts-lato fonts-liberation \
        fonts-liberation-sans-narrow fonts-lmodern fonts-lyx fonts-noto-cjk \
        fonts-noto-color-emoji fonts-noto-core fonts-noto-mono fonts-texgyre \
        fonts-texgyre-math fonts-tlwg-loma-otf fonts-ubuntu fonts-unifont \
        fonts-urw-base35 fonts-wqy-zenhei fonts-font-awesome \
        xfonts-base xfonts-cyrillic xfonts-encodings xfonts-scalable xfonts-utils \
        shared-mime-info desktop-file-utils xdg-utils \
    && rm -rf /var/lib/apt/lists/*
# Google Chrome at the workstation's version (the rig's primary browser).
COPY google-chrome-stable.deb /tmp/
RUN apt-get update && apt-get install -y --no-install-recommends /tmp/google-chrome-stable.deb \
    && rm -rf /var/lib/apt/lists/* /tmp/google-chrome-stable.deb /etc/apt/sources.list.d/google-chrome*
# Ubuntu's firefox package is a stub that runs the snap. The workstation
# has the stub (real_apps.py sees a snap and orders Chrome first); the
# image gets the same file, unpacked without snapd.
RUN apt-get update && cd /tmp && apt-get download firefox && dpkg-deb -x firefox_*.deb / \
    && rm -rf /var/lib/apt/lists/* /tmp/firefox_*.deb
COPY electron-v44.4.2-linux-x64.zip /tmp/
RUN mkdir -p /rig/electron && unzip -q /tmp/electron-v44.4.2-linux-x64.zip -d /rig/electron \
    && rm /tmp/electron-v44.4.2-linux-x64.zip
COPY cache/ /rig/cache/
RUN chmod -R a+rX /rig && mkdir -p /rig/home && chmod 1777 /rig/home
ENV GHOST_CACHE_DIR=/rig/cache \
    ORT_DYLIB_PATH=/rig/cache/onnxruntime/1.24.4/lib/libonnxruntime.so.1.24.4 \
    DRACULA_ARCHIVE=/rig/cache/desktop/dracula-gtk.tar.gz \
    HOME=/rig/home \
    LANG=C.UTF-8
LABEL org.opencontainers.image.title="ghost-rig-base"

FROM base AS build
ARG DEBIAN_FRONTEND=noninteractive
COPY packages /tmp/packages
RUN apt-get update && grep -v '^#' /tmp/packages | xargs apt-get install -y --no-install-recommends \
    && apt-get install -y --no-install-recommends patch \
    && rm -rf /var/lib/apt/lists/* /tmp/packages
LABEL org.opencontainers.image.title="ghost-rig-build"
