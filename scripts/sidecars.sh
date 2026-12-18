#!/usr/bin/env bash
# The bundle's external binary (`ghostd`), built from this workspace and copied where
# Tauri's bundler looks for it (`apps/desktop/src-tauri/binaries/ghostd-<target triple>`),
# plus the bundle's resources under `apps/desktop/src-tauri/resources/`:
# ONNX Runtime 1.24.4 (`scripts/onnxruntime.sh stage`), Silero VAD (`scripts/models.sh stage`),
# and `ghost-build.json`.
#
#   scripts/sidecars.sh            release build (or set GHOST_SIDECAR_PROFILE)
#   scripts/sidecars.sh dev-opt    fast non-LTO optimized build (stripped symbols)
#   scripts/sidecars.sh dev        debug build, for trying the bundle layout quickly
#
# Set GHOST_STRIP_SIDECARS=1 to strip the copied sidecar binary.
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
PROFILE=${1:-${GHOST_SIDECAR_PROFILE:-release}}
TRIPLE=${TAURI_ENV_TARGET_TRIPLE:-$(rustc -vV | sed -n 's/^host: //p')}
DEST="$ROOT/apps/desktop/src-tauri/binaries"
RESOURCES="$ROOT/apps/desktop/src-tauri/resources"
TARGET=${CARGO_TARGET_DIR:-$ROOT/target}
case "$PROFILE" in
  release) OUT="$TARGET/release"; FLAG=(--release) ;;
  dev-opt) OUT="$TARGET/dev-opt"; FLAG=(--profile dev-opt) ;;
  dev) OUT="$TARGET/debug"; FLAG=() ;;
  *) echo "usage: $0 [release|dev-opt|dev]" >&2; exit 2 ;;
esac
LOCKED=()
[[ -n "${CI:-}" ]] && LOCKED=(--locked)

record_build() {
  local version commit dirty record
  version=$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)
  [ -n "$version" ] || { echo "sidecars: no version under [workspace.package] in $ROOT/Cargo.toml" >&2; exit 1; }
  record="{\"kind\": \"release\""
  if commit=$(git -C "$ROOT" rev-parse HEAD 2>/dev/null); then
    dirty=false
    [ -z "$(git -C "$ROOT" status --porcelain --untracked-files=no 2>/dev/null)" ] || dirty=true
    record="$record, \"commit\": \"$commit\", \"dirty\": $dirty"
  fi
  record="$record, \"version\": \"$version\"}"
  mkdir -p "$RESOURCES"
  printf '%s\n' "$record" > "$RESOURCES/ghost-build.json"
  echo "sidecars: $RESOURCES/ghost-build.json $record" >&2
}

"$ROOT/scripts/onnxruntime.sh" stage >/dev/null
"$ROOT/scripts/models.sh" stage >/dev/null
record_build

echo "sidecars: cargo build ${FLAG[*]} ${LOCKED[*]} -p ghostd --bin ghostd" >&2
(cd "$ROOT" && cargo build "${FLAG[@]}" "${LOCKED[@]}" -p ghostd --bin ghostd)
mkdir -p "$DEST"
install -m 755 "$OUT/ghostd" "$DEST/ghostd-$TRIPLE"
if [[ "${GHOST_STRIP_SIDECARS:-0}" == "1" ]]; then
  strip --strip-unneeded "$DEST/ghostd-$TRIPLE"
fi
echo "sidecars: $DEST/ghostd-$TRIPLE ($(du -h "$DEST/ghostd-$TRIPLE" | cut -f1))" >&2
