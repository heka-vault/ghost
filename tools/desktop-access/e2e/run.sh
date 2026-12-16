#!/bin/bash
# The end-to-end proof (docs/design/ghost-north-star.md, milestone 2): a
# headless Ghost session, the seat worker attached to it, fixture apps with
# accessibility off, recorded speech through the real recognition stage.
#
#   tools/desktop-access/e2e/run.sh PREFIX [--live] [--release] [--clicks N]
#
# PREFIX is a compositor build (compositor/build PREFIX --lab). --live asks
# Jev for real, with fixture content only: the key is fetched into this
# process's environment from the vault and never printed or written.
# Without it a fixture Jev answers, offline. No microphone or speaker.
set -euo pipefail
here=$(cd "$(dirname "$0")/../../.." && pwd)
prefix=$(realpath "${1:?compositor build prefix}")
shift
live=0
profile=()
clicks=20
while (($#)); do
    case $1 in
    --live) live=1 ;;
    --release) profile=(--release) ;;
    --clicks) clicks=$2; shift ;;
    *) echo "unknown argument $1" >&2; exit 2 ;;
    esac
    shift
done
[[ -x $prefix/bin/sway ]] || { echo "no compositor build at $prefix" >&2; exit 2; }
cache=${GHOST_CACHE_DIR:-$HOME/.cache/ghost}
export GHOST_CACHE_DIR=$cache
export ORT_DYLIB_PATH=${ORT_DYLIB_PATH:-$cache/onnxruntime/1.24.4/lib/libonnxruntime.so.1.24.4}
export GHOST_E2E_PREFIX=$prefix GHOST_E2E_CLICKS=$clicks
# The seat worker's diagnostics: kinds and numbers only.
export GHOST_SEAT_DEBUG=1
export GHOST_E2E_OUT=${GHOST_E2E_OUT:-/tmp/ghost-e2e}
# The T3 stand-in runs on the cached Electron the compositor lab uses.
if [[ ! -x $prefix/electron/electron ]]; then
    zip=$(ls ~/.cache/electron/*/electron-v44.4.2-linux-x64.zip 2>/dev/null | head -1 || true)
    [[ -n $zip ]] && unzip -q "$zip" -d "$prefix/electron"
fi
[[ -x $prefix/electron/electron ]] && export GHOST_E2E_ELECTRON=$prefix/electron/electron
cd "$here"
cargo build -p ghostd --bin ghostd "${profile[@]}"
test=$(cargo test -p ghostd --lib "${profile[@]}" --no-run --message-format=json 2>/dev/null |
    python3 -c 'import json,sys
for line in sys.stdin:
    m = json.loads(line)
    if m.get("reason") == "compiler-artifact" and m["target"]["name"] == "ghostd" and m["profile"]["test"] and m.get("executable"):
        print(m["executable"])')
target=$(dirname "$(dirname "$test")")
export GHOST_E2E_GHOSTD=$target/ghostd
if ((live)); then
    export GHOST_E2E_JEV=live
    set -a
    # shellcheck disable=SC1090
    . ~/.config/heka-vault/heka-ops.env
    set +a
    TYPESAFE_API_KEY=$(curl -fsS -H "Authorization: Bearer $HEKA_VAULT_TOKEN" \
        "$HEKA_VAULT_URL/api/v1/projects/${HEKA_VAULT_PROJECT:-heka-ops}/secrets/TYPESAFE_API_KEY?env=dev&format=raw")
    export TYPESAFE_API_KEY
else
    export GHOST_E2E_JEV=fake
fi
exec "$test" desktop::coordinator::e2e::spoken_requests_travel_the_whole_loop \
    --exact --ignored --nocapture --test-threads=1
