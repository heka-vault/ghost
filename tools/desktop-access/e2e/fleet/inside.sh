#!/bin/bash
# One fleet shard inside the rig image (tools/desktop-access/e2e/fleet).
#
#   inside.sh SCENARIO...
#
# Standard input carries one line: the decision engine's key for a live
# run, or an empty line for the offline fixture engine. The key reaches the
# run's environment only; it is never an argument, a file or a log line.
# The payload is mounted read-only: the repository's tools at the path the
# test binary was compiled at ($GHOST_FLEET_SRC), the binaries at
# /rig/payload/bin, the rendered speech at /rig/payload/utterances and the
# compositor prefix at /rig/fx. Records go to /rig/out, scored by the
# workstation together with the other shards.
set -euo pipefail
key=
IFS= read -r key || true
src=${GHOST_FLEET_SRC:?the repository path the test binary was built at}
args=(/rig/fx --release)
if [[ -n $key ]]; then
    export TYPESAFE_API_KEY=$key
    args+=(--live)
fi
unset key
work=$(mktemp -d /tmp/ghost-rig-work.XXXXXX)
mkdir -p "$work/utterances"
cp -a /rig/payload/utterances/. "$work/utterances/"
export GHOST_E2E_UTTERANCES=$work/utterances
export GHOST_E2E_OUT=/rig/out GHOST_E2E_LEDGER=/rig/out/ledger GHOST_E2E_SCORE=0
export GHOST_E2E_TEST_BIN=/rig/payload/bin/ghostd-test GHOST_E2E_GHOSTD=/rig/payload/bin/ghostd
: "${GHOST_E2E_COMMIT:?the commit under test}"
"$src/tools/desktop-access/e2e/run.sh" "${args[@]}" --scenarios "$@"
# What the session needed: the host file's RAM limits are set from this.
echo "fleet: memory.peak $(cat /sys/fs/cgroup/memory.peak 2>/dev/null || echo unknown)"
echo "fleet: cpu $(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2- | xargs)"
# Speech rendered here for a line the payload lacked: handed back and
# counted, since audio rendered on another CPU may differ from native.
mkdir -p /rig/out/utterances
for f in "$work/utterances"/*; do
    [[ -e $f && ! -e /rig/payload/utterances/${f##*/} ]] && cp -a "$f" /rig/out/utterances/
done
exit 0
