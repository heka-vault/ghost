#!/usr/bin/env bash
# The model files Ghost loads for local dictation, each fetched once into Ghost's cache
# and pinned by SHA-256.
#
# Silero VAD (MIT, snakers4/silero-vad v6.0): bundled under apps/desktop/src-tauri/resources/models/
# and cached for `cargo nextest`, `make dev`, and `ghostd` outside the bundle.
#
# Parakeet TDT 0.6B v3 at full precision (CC-BY-4.0, istupakov/parakeet-tdt-0.6b-v3-onnx):
# five files (2.5 GB) into models/parakeet-tdt-0.6b-v3/ as plain files (ONNX Runtime refuses
# symlinked external data). Never staged in the bundle; downloaded on first run or via
# `ghostd models fetch` / `scripts/models.sh parakeet`.
#
#   scripts/models.sh          ensure Silero VAD; print the models folder on stdout
#   scripts/models.sh parakeet ensure Parakeet's files; print their folder on stdout
#   scripts/models.sh stage    ensure Silero VAD and stage it (+ license) for the bundle
#   scripts/models.sh --help   this
#
# Cache: ${GHOST_CACHE_DIR:-$HOME/.cache/ghost}/models/{silero_vad.onnx, LICENSE.silero-vad,
# parakeet-tdt-0.6b-v3/}. Nothing is fetched for a file that is already present.
# A file that does not match its pin is refused and deleted.
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
CACHE="${GHOST_CACHE_DIR:-$HOME/.cache/ghost}/models"
STAGE="$ROOT/apps/desktop/src-tauri/resources/models"

SILERO_TAG=v6.0

# name|url|sha256|size|mode
FILES=(
  "silero_vad.onnx|https://raw.githubusercontent.com/snakers4/silero-vad/$SILERO_TAG/src/silero_vad/data/silero_vad.onnx|597d30b3ec076608d059477bb14cfeffdf951bf5cae370d38f65d33bbfe82004|2327524|644"
  "LICENSE.silero-vad|https://raw.githubusercontent.com/snakers4/silero-vad/$SILERO_TAG/LICENSE|2e63e9a38b6e8fc0c7bc37ce174caca1862870856c6daf5697cfb785e925520b|1075|644"
)

PARAKEET_REV=8f23f0c03c8761650bdb5b40aaf3e40d2c15f1ce
PARAKEET_FOLDER=parakeet-tdt-0.6b-v3
PARAKEET_URL="https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx/resolve/$PARAKEET_REV"
PARAKEET_SNAPSHOT="${HF_HOME:-$HOME/.cache/huggingface}/hub/models--istupakov--parakeet-tdt-0.6b-v3-onnx/snapshots/$PARAKEET_REV"
PARAKEET_FILES=(
  "encoder-model.onnx|$PARAKEET_URL/encoder-model.onnx|98a74b21b4cc0017c1e7030319a4a96f4a9506e50f0708f3a516d02a77c96bb1|41770866|644"
  "encoder-model.onnx.data|$PARAKEET_URL/encoder-model.onnx.data|9a22d372c51455c34f13405da2520baefb7125bd16981397561423ed32d24f36|2435420160|644"
  "decoder_joint-model.onnx|$PARAKEET_URL/decoder_joint-model.onnx|e978ddf6688527182c10fde2eb4b83068421648985ef23f7a86be732be8706c1|72520893|644"
  "vocab.txt|$PARAKEET_URL/vocab.txt|d58544679ea4bc6ac563d1f545eb7d474bd6cfa467f0a6e2c1dc1c7d37e3c35d|93939|644"
  "config.json|$PARAKEET_URL/config.json|666903c76b9798caf2c210afd4f6cd60b08a8dbf9800ec8d7a3bc0d2148ac466|97|644"
)

usage() {
  sed -n '/^# The model files/,/^set -euo/p' "$0" | sed '$d' | sed 's/^# \{0,1\}//'
}

mode="${1:-}"
case "$mode" in
  "" | stage | parakeet) ;;
  -h | --help | help) usage; exit 0 ;;
  *) echo "usage: $0 [stage|parakeet|--help]" >&2; exit 2 ;;
esac

mkdir -p "$CACHE"
TMP=$(mktemp -d "$CACHE/.fetch.XXXXXX")
trap 'rm -rf "$TMP"' EXIT

matches() { [ "$(sha256sum "$1" | cut -d' ' -f1)" = "$2" ]; }

place() {
  local name=$1 url=$2 sha256=$3 size=$4 mode=$5 dir=$6 snapshot=${7:-}
  if [ -n "$snapshot" ] && [ -e "$snapshot/$name" ] && matches "$snapshot/$name" "$sha256"; then
    echo "models: copying $snapshot/$name" >&2
    cp -L "$snapshot/$name" "$TMP/$name"
  else
    echo "models: fetching $url" >&2
    curl -fsSL --retry 3 -o "$TMP/$name" "$url"
  fi
  if ! matches "$TMP/$name" "$sha256"; then
    echo "models: $name does not match the pinned SHA-256" >&2
    echo "  expected $sha256" >&2
    echo "  got      $(sha256sum "$TMP/$name" | cut -d' ' -f1) ($(stat -c %s "$TMP/$name") bytes; $size expected)" >&2
    echo "  the file is not used; check the release and the pin in $0" >&2
    exit 1
  fi
  mkdir -p "$dir"
  chmod "$mode" "$TMP/$name"
  mv "$TMP/$name" "$dir/$name"
  echo "models: $dir/$name ($(du -h "$dir/$name" | cut -f1))" >&2
}

if [ "$mode" = parakeet ]; then
  dir="$CACHE/$PARAKEET_FOLDER"
  for entry in "${PARAKEET_FILES[@]}"; do
    IFS='|' read -r name url sha256 size perm <<<"$entry"
    if [ ! -f "$dir/$name" ]; then
      place "$name" "$url" "$sha256" "$size" "$perm" "$dir" "$PARAKEET_SNAPSHOT"
    fi
  done
  echo "$dir"
  exit 0
fi

for entry in "${FILES[@]}"; do
  IFS='|' read -r name url sha256 size perm <<<"$entry"
  if [ ! -f "$CACHE/$name" ]; then
    place "$name" "$url" "$sha256" "$size" "$perm" "$CACHE"
  fi
done

if [ "$mode" = stage ]; then
  mkdir -p "$STAGE"
  for entry in "${FILES[@]}"; do
    IFS='|' read -r name _ _ _ perm <<<"$entry"
    install -m "$perm" "$CACHE/$name" "$STAGE/$name"
  done
  echo "models: staged ${#FILES[@]} files under $STAGE for the bundle" >&2
fi

echo "$CACHE"
