#!/bin/bash
# The end-to-end proof (docs/design/ghost-north-star.md, milestone 2): a
# headless Ghost session, the seat worker attached to it, fixture apps with
# accessibility off, recorded speech through the real recognition stage.
#
#   tools/desktop-access/e2e/run.sh PREFIX [--live] [--release|--dev-opt] [--slow] [--transcript] [--clicks N]
#   tools/desktop-access/e2e/run.sh PREFIX --release [--live] [--slow] [--transcript] [--strict] --scenarios [NAME ...]
#   tools/desktop-access/e2e/run.sh PREFIX --release [--transcript] [--live] --smoke
#   tools/desktop-access/e2e/run.sh PREFIX --release --render FILE
#
# --scenarios speaks the scenario files under tools/desktop-access/day/
# scenarios/ (all of them, or the NAMEs given) in place of the fixed
# requests, with each scenario's real fixture app, and then scores the run
# (score.py): the day-format scorecard of the real loop. Only a full
# real-audio run with no scenario names defaults to appending to
# docs/benchmarks/ledger/; named scenario, --smoke, and --transcript runs
# default to a scratch ledger inside $GHOST_E2E_OUT.
# --smoke runs a fast 5-scenario representative subset with --strict enabled.
# --transcript injects utterances directly into the coordinator (skipping
# Kokoro/Parakeet audio playback) while still exercising Desk, Jev, SwayFX,
# real apps, and OCR; marked audio=false so it never mixes with headline scores.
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
slow=${GHOST_E2E_SLOW:-0}
accessibility=${GHOST_DESKTOP_ACCESSIBILITY:-off}
case ${GHOST_E2E_TRANSCRIPT:-0} in
    1|true|TRUE|yes|YES) transcript=1 ;;
    *) transcript=0 ;;
esac
smoke=0
strict=0
min_pass_rate=""
require_all_pass=0
ledger_shots=0
profile=()
profile_name=dev
clicks=20
scenarios=()
scenario_names=()
include_heldout=()
mode=plan
print_config=0
SMOKE_SCENARIOS=(
    real-01-calculator
    ns-a2-move-other-monitor
    accept-07-checkout-cart
    writing-01-name
    trap-01-intent-adversarial
)
while (($#)); do
    case $1 in
    --live) live=1 ;;
    --slow) slow=1 ;;
    --transcript) transcript=1 ;;
    --strict) strict=1 ;;
    --min-pass-rate) min_pass_rate=$2; shift ;;
    --min-pass-rate=*) min_pass_rate=${1#*=} ;;
    --require-all-pass) require_all_pass=1 ;;
    --no-ledger-shots) ledger_shots=0 ;;
    --ledger-shots) ledger_shots=1 ;;
    --accessibility) accessibility=$2; shift ;;
    --accessibility=*) accessibility=${1#*=} ;;
    --release) profile=(--release); profile_name=release ;;
    --dev-opt)
        if grep -qE '^\[profile\.dev-opt\]' "$here/Cargo.toml" 2>/dev/null; then
            profile=(--profile dev-opt)
            profile_name=dev-opt
        else
            echo "warning: [profile.dev-opt] not in Cargo.toml; falling back to --release" >&2
            profile=(--release)
            profile_name=release
        fi
        ;;
    --clicks) clicks=$2; shift ;;
    --render) mode=render; render=$(realpath "$2"); shift ;;
    --print-config) print_config=1 ;;
    --include-heldout) include_heldout=(--include-heldout) ;;
    --smoke)
        smoke=1
        strict=1
        mode=scenarios
        scenarios=()
        scenario_names=("${SMOKE_SCENARIOS[@]}")
        for s in "${SMOKE_SCENARIOS[@]}"; do
            scenarios+=(--scenario "$s")
        done
        ;;
    --scenarios)
        mode=scenarios
        while (($# > 1)) && [[ $2 != --* ]]; do
            scenarios+=(--scenario "$2")
            scenario_names+=("$2")
            shift
        done
        ;;
    *) echo "unknown argument $1" >&2; exit 2 ;;
    esac
    shift
done
case ${accessibility,,} in
    on|1|true|yes) accessibility=on ;;
    off|0|false|no|"") accessibility=off ;;
    *) echo "invalid --accessibility value '$accessibility' (expected on or off)" >&2; exit 2 ;;
esac
export GHOST_DESKTOP_ACCESSIBILITY=$accessibility
if ((transcript)); then
    export GHOST_E2E_TRANSCRIPT=1
else
    unset GHOST_E2E_TRANSCRIPT 2>/dev/null || true
fi
[[ -x $prefix/bin/sway ]] || { echo "no compositor build at $prefix" >&2; exit 2; }
cache=${GHOST_CACHE_DIR:-$HOME/.cache/ghost}
export GHOST_CACHE_DIR=$cache
export ORT_DYLIB_PATH=${ORT_DYLIB_PATH:-$cache/onnxruntime/1.24.4/lib/libonnxruntime.so.1.24.4}
export GHOST_E2E_PREFIX=$prefix GHOST_E2E_CLICKS=$clicks
# The seat worker's diagnostics: kinds and numbers only.
export GHOST_SEAT_DEBUG=1
delay_source=none
if ((slow)); then
    export GHOST_E2E_SLOW=1
    export GHOST_LAB_REPLY_DELAY_MS=${GHOST_LAB_REPLY_DELAY_MS:-350}
    frame_delay_ms=${GHOST_E2E_FRAME_DELAY_MS:-${GHOST_LAB_FRAME_DELAY_MS:-1100}}
    export GHOST_E2E_FRAME_DELAY_MS=$frame_delay_ms
    export LIBGL_ALWAYS_SOFTWARE=${LIBGL_ALWAYS_SOFTWARE:-1}
    export GALLIUM_DRIVER=${GALLIUM_DRIVER:-llvmpipe}
    # Always keep the rig relay for frame delay (non-serializing, per SESSION's
    # request; the compositor's own frame knob is harsher). Use compositor reply
    # delay when the --lab compositor supports GHOST_LAB_REPLY_DELAY_MS, else
    # inject reply delay in the rig relay too.
    export GHOST_E2E_RELAY_DELAY=${GHOST_E2E_RELAY_DELAY:-1}
    if [[ -z ${GHOST_E2E_RELAY_REPLY_DELAY+x} ]]; then
        if grep -aFq GHOST_LAB_REPLY_DELAY_MS "$prefix/bin/sway" 2>/dev/null; then
            export GHOST_E2E_RELAY_REPLY_DELAY=0
            export GHOST_LAB_FRAME_DELAY_MS=0
            delay_source=compositor-reply+rig-frame
        else
            export GHOST_E2E_RELAY_REPLY_DELAY=1
            export GHOST_LAB_FRAME_DELAY_MS=$frame_delay_ms
            delay_source=rig-relay
        fi
    elif [[ $GHOST_E2E_RELAY_REPLY_DELAY == 1 ]]; then
        export GHOST_LAB_FRAME_DELAY_MS=$frame_delay_ms
        delay_source=rig-relay
    else
        export GHOST_LAB_FRAME_DELAY_MS=0
        delay_source=compositor-reply+rig-frame
    fi
fi
export GHOST_E2E_OUT=${GHOST_E2E_OUT:-/tmp/ghost-e2e}
run=$(date -u +%Y%m%dT%H%M%SZ)
if [[ $mode == scenarios ]]; then
    scenario_out=$GHOST_E2E_OUT/$run
    if (("${#scenarios[@]}" == 0)) && ((transcript == 0)) && ((smoke == 0)); then
        ledger=${GHOST_E2E_LEDGER:-docs/benchmarks/ledger}
    else
        ledger=${GHOST_E2E_LEDGER:-$scenario_out/ledger}
    fi
else
    scenario_out=$GHOST_E2E_OUT
    ledger=${GHOST_E2E_LEDGER:-}
fi
if ((transcript)); then
    audio_flag=false
    audio_source=transcript
elif [[ -n ${GHOST_E2E_AUDIO_DIR:-} ]]; then
    audio_flag=true
    audio_source=recorded
else
    audio_flag=true
    audio_source=synthetic
fi
if ((print_config)); then
    scenarios_csv=all
    if (("${#scenario_names[@]}" > 0)); then
        scenarios_csv=$(IFS=,; echo "${scenario_names[*]}")
    fi
    printf 'mode=%s\nout=%s\nledger=%s\nslow=%s\nreply_delay_ms=%s\nframe_delay_ms=%s\ndelay_source=%s\nlibgl_software=%s\ngallium_driver=%s\naudio_dir=%s\naudio_required=%s\naccessibility=%s\naccessibility_env=%s\nprofile=%s\ntranscript=%s\naudio=%s\naudio_source=%s\nsmoke=%s\nstrict=%s\nledger_shots=%s\nscenarios=%s\n' \
        "$mode" "$scenario_out" "$ledger" "$slow" \
        "${GHOST_LAB_REPLY_DELAY_MS:-0}" "${GHOST_E2E_FRAME_DELAY_MS:-${GHOST_LAB_FRAME_DELAY_MS:-0}}" \
        "$delay_source" "${LIBGL_ALWAYS_SOFTWARE:-0}" "${GALLIUM_DRIVER:-}" \
        "${GHOST_E2E_AUDIO_DIR:-}" "${GHOST_E2E_AUDIO_REQUIRED:-0}" \
        "$accessibility" "GHOST_DESKTOP_ACCESSIBILITY" \
        "$profile_name" "$transcript" "$audio_flag" "$audio_source" \
        "$smoke" "$strict" "$ledger_shots" "$scenarios_csv"
    exit 0
fi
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
if [[ -n ${GHOST_E2E_TEST_BIN:-} ]]; then
    # Prebuilt (the fleet's container, tools/desktop-access/e2e/fleet): the
    # test binary and ghostd come with the payload; nothing is compiled.
    test=$GHOST_E2E_TEST_BIN
    : "${GHOST_E2E_GHOSTD:?GHOST_E2E_TEST_BIN needs GHOST_E2E_GHOSTD}"
    [[ -x $test && -x $GHOST_E2E_GHOSTD ]] || { echo "prebuilt binaries missing" >&2; exit 2; }
else
    cargo build -p ghostd --bin ghostd "${profile[@]}"
    test=$(cargo test -p ghostd --lib "${profile[@]}" --no-run --message-format=json 2>/dev/null |
        python3 -c 'import json,sys
for line in sys.stdin:
    m = json.loads(line)
    if m.get("reason") == "compiler-artifact" and m["target"]["name"] == "ghostd" and m["profile"]["test"] and m.get("executable"):
        print(m["executable"])')
    target=$(dirname "$(dirname "$test")")
    export GHOST_E2E_GHOSTD=$target/ghostd
fi
if ((live)) && [[ -n ${TYPESAFE_API_KEY:-} ]]; then
    # Handed in for this run only (the fleet passes it on the container's
    # standard input); never fetched, printed or written here.
    export GHOST_E2E_JEV=live TYPESAFE_API_KEY
elif ((live)); then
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
export GHOST_E2E_OUT=$scenario_out
export GHOST_SEAT_DEBUG_FRAMES=$GHOST_E2E_OUT/frames
mkdir -p "$GHOST_SEAT_DEBUG_FRAMES"
python3 -B tools/desktop-access/e2e/score.py plan "$GHOST_E2E_OUT/plan.json" "${include_heldout[@]}" "${scenarios[@]}"
export GHOST_E2E_PLAN=$GHOST_E2E_OUT/plan.json
commit=${GHOST_E2E_COMMIT:-$(git rev-parse HEAD)}
if ((transcript)); then
    run_source="transcript loop (skip-audio)"
    run_driver="transcript loop: direct utterance injection, the coordinator seat loop, the seat worker on SwayFX"
else
    run_source="real loop"
    run_driver="real loop: Kokoro speech, Parakeet, the coordinator seat loop, the seat worker on SwayFX"
fi
python3 -c 'import json,sys; json.dump(dict(
    date=sys.argv[1],
    commit=sys.argv[2],
    jev=sys.argv[3],
    accessibility=sys.argv[4],
    accessibility_env="GHOST_DESKTOP_ACCESSIBILITY",
    audio=(sys.argv[5] == "true"),
    audio_source=sys.argv[6],
    source=sys.argv[7],
    smoke=(sys.argv[8] == "1"),
    driver=sys.argv[9],
), open(sys.argv[10], "w"))' \
    "$(date -u +%F)" "$commit" \
    "$([[ $live == 1 ]] && echo "live (TypeSafe direct)" || echo fixture)" \
    "$accessibility" "$audio_flag" "$audio_source" "$run_source" "$smoke" "$run_driver" \
    "$GHOST_E2E_OUT/run.json"
rig_exit=0
"$test" "$name" --exact --ignored --nocapture --test-threads=1 || rig_exit=$?
if ((rig_exit != 0)); then
    echo "the run ended with status $rig_exit" >&2
fi
# A fleet shard leaves its records for the workstation to score together.
[[ ${GHOST_E2E_SCORE:-1} == 0 ]] && exit "$rig_exit"
score_args=(
    build "$GHOST_E2E_OUT"
    --commit "$commit"
    "${include_heldout[@]}"
    --ledger "$ledger"
    --card "$GHOST_E2E_OUT/scorecard.md"
    --rig-exit "$rig_exit"
)
if ((strict)); then
    score_args+=(--strict)
fi
if [[ -n $min_pass_rate ]]; then
    score_args+=(--min-pass-rate "$min_pass_rate")
fi
if ((require_all_pass)); then
    score_args+=(--require-all-pass)
fi
if ((ledger_shots == 0)); then
    score_args+=(--no-ledger-shots)
fi
score_exit=0
python3 -B tools/desktop-access/e2e/score.py "${score_args[@]}" || score_exit=$?
if (("${#scenarios[@]}" == 0)) && ((transcript == 0)) && ((smoke == 0)) && [[ -f $GHOST_E2E_OUT/scorecard.md ]]; then
    python3 -B tools/desktop-access/e2e/rough_edges.py \
        "${include_heldout[@]}" \
        --scorecard "$GHOST_E2E_OUT/scorecard.md" \
        --ledger "$ledger/skydive-real.jsonl"
fi
if ((score_exit != 0)); then
    exit "$score_exit"
fi
exit "$rig_exit"
