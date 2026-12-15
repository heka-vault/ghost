#!/usr/bin/env bash
# Drive only a compositor created here, on a fresh session bus and Wayland socket.
set -euo pipefail

if [[ $# != 1 ]]; then
    printf 'Usage: %s /path/to/prebuilt/ghostd-library-test-binary\n' "$0" >&2
    exit 2
fi
binary=$(realpath "$1")
script_dir=$(dirname "$(realpath "$0")")
scratch=$(mktemp -d /tmp/ghost-eis-probe.XXXXXX)
cleanup_scratch() {
    if mountpoint -q "$scratch/runtime/doc"; then
        fusermount3 -u "$scratch/runtime/doc"
    fi
    rm -rf -- "$scratch"
}
trap cleanup_scratch EXIT
mkdir -m 700 "$scratch/runtime" "$scratch/home"

env -i PATH=/usr/bin:/bin LANG=C.UTF-8 HOME="$scratch/home" \
    XDG_RUNTIME_DIR="$scratch/runtime" XDG_SESSION_TYPE=wayland GDK_BACKEND=wayland \
    GSETTINGS_BACKEND=memory GTK_IM_MODULE=gtk-im-context-simple GTK_A11Y=none GIO_USE_VFS=local GTK_USE_PORTAL=0 LIBGL_ALWAYS_SOFTWARE=1 \
    WAYLAND_DISPLAY=ghost-eis-probe GHOST_EIS_PROBE="$scratch" \
    GHOST_EIS_FIXTURE_READY="$scratch/ready" \
    dbus-run-session -- bash -s -- "$binary" "$script_dir" <<'INNER'
set -euo pipefail
binary=$1
script_dir=$2
cleanup() {
    for pid in ${fixture_pid:-} ${mutter_pid:-} ${pipewire_pid:-}; do
        kill "$pid" 2>/dev/null || true
        wait "$pid" 2>/dev/null || true
    done
}
trap cleanup EXIT
pipewire >"$GHOST_EIS_PROBE/pipewire.log" 2>&1 &
pipewire_pid=$!
mutter --headless --wayland --no-x11 --wayland-display "$WAYLAND_DISPLAY" \
    --virtual-monitor 800x600 >"$GHOST_EIS_PROBE/mutter.log" 2>&1 &
mutter_pid=$!
export GHOST_EIS_MUTTER_PID=$mutter_pid
for ((i=0; i<100; i++)); do
    [[ ! -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ]] || break
    kill -0 "$mutter_pid" 2>/dev/null || break
    sleep 0.05
done
if [[ ! -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ]]; then
    cat "$GHOST_EIS_PROBE/mutter.log" >&2
    exit 1
fi
python3 "$script_dir/fixture.py" >"$GHOST_EIS_PROBE/events.jsonl" &
fixture_pid=$!
for ((i=0; i<100; i++)); do
    [[ ! -f "$GHOST_EIS_FIXTURE_READY" ]] || break
    kill -0 "$fixture_pid" 2>/dev/null || break
    sleep 0.05
done
if [[ ! -f "$GHOST_EIS_FIXTURE_READY" ]]; then
    cat "$GHOST_EIS_PROBE/mutter.log" >&2
    exit 1
fi
timeout --kill-after=2 25 "$binary" --ignored --exact desktop::input::tests::native_mutter --nocapture \
    | tee "$GHOST_EIS_PROBE/test.log"
grep -Fxq 'running 1 test' "$GHOST_EIS_PROBE/test.log"
cat "$GHOST_EIS_PROBE/events.jsonl"
INNER
