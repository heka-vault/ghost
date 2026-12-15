#!/usr/bin/env bash
# Spoken "write this" and "click <label>" to real input, in a GNOME Shell
# created here on a fresh session bus, Wayland socket, HOME and PipeWire.
# The fixture runs with accessibility off. Never the operator's session.
set -euo pipefail

if [[ $# != 1 ]]; then
    printf 'Usage: %s /path/to/prebuilt/ghostd-library-test-binary\n' "$0" >&2
    exit 2
fi
binary=$(realpath "$1")
script_dir=$(dirname "$(realpath "$0")")
extension=$(realpath "$script_dir/../../../apps/desktop/gnome-shell/ghost-desktop@heka.dev")
scratch=$(mktemp -d /tmp/ghost-hands-probe.XXXXXX)
cleanup_scratch() {
    if mountpoint -q "$scratch/runtime/doc"; then
        fusermount3 -u "$scratch/runtime/doc" || true
    fi
    rm -rf -- "$scratch"
}
trap cleanup_scratch EXIT
mkdir -m 700 "$scratch/runtime" "$scratch/home"
mkdir -p "$scratch/home/.local/share/gnome-shell/extensions" "$scratch/home/.config/glib-2.0/settings"
cp -r "$extension" "$scratch/home/.local/share/gnome-shell/extensions/"
cat >"$scratch/home/.config/glib-2.0/settings/keyfile" <<'KEYFILE'
[org/gnome/shell]
enabled-extensions=['ghost-desktop@heka.dev']
disable-user-extensions=false

[org/gnome/desktop/interface]
enable-hot-corners=false
KEYFILE

env -i PATH=/usr/bin:/bin LANG=C.UTF-8 HOME="$scratch/home" \
    XDG_RUNTIME_DIR="$scratch/runtime" XDG_SESSION_TYPE=wayland GDK_BACKEND=wayland \
    GSETTINGS_BACKEND=keyfile GTK_A11Y=none NO_AT_BRIDGE=1 GIO_USE_VFS=local GTK_USE_PORTAL=0 \
    GDK_DEBUG=no-portals LIBGL_ALWAYS_SOFTWARE=1 GSK_RENDERER=cairo \
    WAYLAND_DISPLAY=ghost-hands-probe GHOST_HANDS_PROBE="$scratch" \
    GHOST_HANDS_FIXTURE_READY="$scratch/ready" \
    dbus-run-session -- bash -s -- "$binary" "$script_dir" <<'INNER'
set -euo pipefail
binary=$1
script_dir=$2
cleanup() {
    for pid in ${fixture_pid:-} ${shell_pid:-} ${wireplumber_pid:-} ${pipewire_pid:-}; do
        kill "$pid" 2>/dev/null || true
        wait "$pid" 2>/dev/null || true
    done
}
trap cleanup EXIT
pipewire >"$GHOST_HANDS_PROBE/pipewire.log" 2>&1 &
pipewire_pid=$!
if command -v wireplumber >/dev/null; then
    wireplumber >"$GHOST_HANDS_PROBE/wireplumber.log" 2>&1 &
    wireplumber_pid=$!
fi
gnome-shell --headless --wayland --no-x11 --virtual-monitor 800x600 \
    --wayland-display "$WAYLAND_DISPLAY" >"$GHOST_HANDS_PROBE/shell.log" 2>&1 &
shell_pid=$!
export GHOST_HANDS_SHELL_PID=$shell_pid
for ((i=0; i<200; i++)); do
    gdbus call --session -d dev.heka.Ghost.Desktop -o /dev/heka/Ghost/Desktop \
        -m dev.heka.Ghost.Desktop.Where >/dev/null 2>&1 && break
    kill -0 "$shell_pid" 2>/dev/null || break
    sleep 0.05
done
if ! gdbus call --session -d dev.heka.Ghost.Desktop -o /dev/heka/Ghost/Desktop \
        -m dev.heka.Ghost.Desktop.Where >/dev/null 2>&1; then
    tail -40 "$GHOST_HANDS_PROBE/shell.log" >&2
    exit 1
fi
python3 "$script_dir/fixture.py" >"$GHOST_HANDS_PROBE/events.jsonl" 2>"$GHOST_HANDS_PROBE/fixture.log" &
fixture_pid=$!
for ((i=0; i<200; i++)); do
    [[ ! -f "$GHOST_HANDS_FIXTURE_READY" ]] || break
    kill -0 "$fixture_pid" 2>/dev/null || break
    sleep 0.05
done
if [[ ! -f "$GHOST_HANDS_FIXTURE_READY" ]]; then
    cat "$GHOST_HANDS_PROBE/fixture.log" >&2
    exit 1
fi
status=0
timeout --kill-after=2 90 "$binary" --ignored --exact \
    desktop::coordinator::native::spoken_click_and_write_reach_the_app_without_accessibility \
    --nocapture | tee "$GHOST_HANDS_PROBE/test.log" || status=$?
grep -Fxq 'running 1 test' "$GHOST_HANDS_PROBE/test.log"
exit "$status"
INNER
