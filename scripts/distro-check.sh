#!/usr/bin/env bash
# The AppImage on another family of Linux (ADR 0075): run inside a clean container of that
# distribution, with the AppImage extracted at /app (read-only). The release workflow runs
# it in archlinux and fedora; on a workstation:
#
#   docker run --rm -v "$PWD/squashfs-root":/app:ro \
#     -v "$PWD/scripts/distro-check.sh":/check.sh:ro archlinux:latest bash /check.sh [commit]
#
# Installs a minimal desktop stack, then verifies: every binary in the bundle finds its
# libraries, `ghostd version` matches the commit, and `ghostd check` finds the bundle's
# ONNX Runtime and Silero VAD model files.
set -euo pipefail
COMMIT=${1:-}

. /etc/os-release
echo "== $PRETTY_NAME"
case "$ID" in
  arch)
    pacman -Syu --noconfirm --needed pipewire alsa-lib libx11 libxcb mesa libglvnd fontconfig \
      freetype2 harfbuzz fribidi wayland python >/dev/null
    ;;
  fedora)
    dnf install -y -q pipewire-libs alsa-lib libX11 libX11-xcb libxcb mesa-libEGL mesa-libGL \
      mesa-libgbm libdrm fontconfig freetype harfbuzz fribidi libwayland-client python3 \
      findutils >/dev/null
    ;;
  debian | ubuntu)
    apt-get update -qq
    DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends \
      libpipewire-0.3-0t64 libasound2t64 libx11-6 libx11-xcb1 libxcb1 libegl1 libgl1 libgbm1 \
      libdrm2 fontconfig libfreetype6 libharfbuzz0b libfribidi0 libwayland-client0 python3 \
      >/dev/null
    ;;
  *) echo "no package list for $ID" >&2; exit 2 ;;
esac

APP=/app
B=$APP/usr/bin
export HOME=/tmp/home XDG_RUNTIME_DIR=/tmp/run
mkdir -p "$HOME" "$XDG_RUNTIME_DIR" && chmod 700 "$XDG_RUNTIME_DIR"

echo "== libraries"
helpers=$(find "$APP"/usr -name 'WebKit*Process' -type f)
[ -n "$helpers" ] || { echo "no WebKit helper processes in the bundle"; exit 1; }
# shellcheck disable=SC2086
missing=$({ for f in "$B"/ghostd "$B"/heka-ghost-desktop; do
    ldd "$f"; done
  for f in $helpers; do LD_LIBRARY_PATH="$APP/usr/lib" ldd "$f"; done; } | grep "not found" | sort -u || true)
if [ -n "$missing" ]; then echo "missing libraries:"; echo "$missing"; exit 1; fi
echo "every binary finds its libraries"

echo "== version"
"$B"/ghostd version | tee /tmp/version
[ -z "$COMMIT" ] || grep -qF "release ${COMMIT:0:7}" /tmp/version

echo "== ghostd check"
out=$("$B"/ghostd check 2>&1) || true
printf '%s\n' "$out"
grep -q "onnxruntime: $APP/usr/lib/heka-ghost-desktop/onnxruntime/libonnxruntime.so.1.24.4" <<<"$out"
grep -q "silero_vad: $APP/usr/lib/heka-ghost-desktop/models/silero_vad.onnx" <<<"$out"

echo "ok: $PRETTY_NAME"
