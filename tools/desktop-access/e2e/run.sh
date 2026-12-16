#!/bin/bash
# The end-to-end proof (docs/design/ghost-north-star.md, milestone 2): a
# headless Ghost session, the seat worker attached to it, fixture apps with
# accessibility off, recorded speech through the real recognition stage.
#
#   tools/desktop-access/e2e/run.sh PREFIX [--live] [--release] [--clicks N]
#   tools/desktop-access/e2e/run.sh PREFIX --release [--live] --scenarios [NAME ...]
#   tools/desktop-access/e2e/run.sh PREFIX --release --render FILE
#
# --scenarios speaks the scenario files under tools/desktop-access/day/
# scenarios/ (all of them, or the NAMEs given) in place of the fixed
# requests, with each scenario's real fixture app, and then scores the run
# (score.py): the day-format scorecard of the real loop and an append to
# the failure ledger under docs/benchmarks/ledger/ (issue #259).
# --render only renders FILE's lines with Kokoro into the utterance cache.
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
scenarios=()
mode=plan
while (($#)); do
    case $1 in
    --live) live=1 ;;
    --release) profile=(--release) ;;
    --clicks) clicks=$2; shift ;;
    --render) mode=render; render=$(realpath "$2"); shift ;;
    --scenarios)
        mode=scenarios
        while (($# > 1)) && [[ $2 != --* ]]; do scenarios+=(--scenario "$2"); shift; done
        ;;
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
# On SwayFX the demo session wears Dracula; its GTK theme comes from this
# pinned archive (checked by SHA-256 in compositor/themes/dracula/prepare).
dracula=$cache/desktop/dracula-gtk.tar.gz
if [[ ! -f $dracula ]]; then
    mkdir -p "$(dirname "$dracula")"
    curl --retry 2 -fsSLo "$dracula.part" \
        https://codeload.github.com/dracula/gtk/tar.gz/71640b9456110f3bac2130d0b387a3154a9fb4d2
    mv "$dracula.part" "$dracula"
fi
export DRACULA_ARCHIVE=$dracula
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
name=desktop::coordinator::e2e::spoken_requests_travel_the_whole_loop
if [[ $mode == render ]]; then
    GHOST_E2E_RENDER=$render exec "$test" "$name" --exact --ignored --nocapture --test-threads=1
fi
if [[ $mode == plan ]]; then
    exec "$test" "$name" --exact --ignored --nocapture --test-threads=1
fi
# The scenario feed: a fresh run directory, the plan, the run, the score.
run=$(date -u +%Y%m%dT%H%M%SZ)
export GHOST_E2E_OUT=$GHOST_E2E_OUT/$run
export GHOST_SEAT_DEBUG_FRAMES=$GHOST_E2E_OUT/frames
mkdir -p "$GHOST_SEAT_DEBUG_FRAMES"
python3 -B tools/desktop-access/e2e/score.py plan "$GHOST_E2E_OUT/plan.json" "${scenarios[@]}"
export GHOST_E2E_PLAN=$GHOST_E2E_OUT/plan.json
commit=$(git rev-parse HEAD)
python3 -c 'import json,sys; json.dump(dict(date=sys.argv[1], commit=sys.argv[2], jev=sys.argv[3],
    driver="real loop: Kokoro speech, Parakeet, the coordinator seat loop, the seat worker on SwayFX"), open(sys.argv[4], "w"))' \
    "$(date -u +%F)" "$commit" "$([[ $live == 1 ]] && echo "live (TypeSafe direct)" || echo fixture)" "$GHOST_E2E_OUT/run.json"
"$test" "$name" --exact --ignored --nocapture --test-threads=1 || echo "the run ended with status $?" >&2
python3 -B tools/desktop-access/e2e/score.py build "$GHOST_E2E_OUT" --commit "$commit" \
    --ledger "${GHOST_E2E_LEDGER:-docs/benchmarks/ledger}" --card "$GHOST_E2E_OUT/scorecard.md"
if (("${#scenarios[@]}" == 0)); then
    python3 -B tools/desktop-access/e2e/rough_edges.py \
        --scorecard "$GHOST_E2E_OUT/scorecard.md" \
        --ledger "${GHOST_E2E_LEDGER:-docs/benchmarks/ledger}/skydive-real.jsonl"
fi
