#!/usr/bin/env bash
# The nightly release (docs/releasing.md, Nightly): when main has anything the last v* tag
# doesn't, bump the version in a PR, let the merge queue land it, tag it and push the tag,
# which starts release.yml. When nothing was merged, it does nothing.
#
#   scripts/nightly-release.sh            # what the timer runs
#   scripts/nightly-release.sh --dry-run  # say what it would do; change nothing
#
# It works in a clone of its own (GHOST_NIGHTLY_DIR, ~/.cache/ghost-nightly/ghost), never in
# a checkout someone is working in, and uses the operator's own `gh` sign-in. One run at a
# time (a lock beside the clone). A run that stops part-way is picked up by the next one: an
# open release PR is waited for, and a merged, untagged version is tagged.
set -euo pipefail

DRY=0
[[ "${1:-}" == "--dry-run" ]] && DRY=1

REPO="${GHOST_NIGHTLY_REPO:-heka-vault/ghost}"
DIR="${GHOST_NIGHTLY_DIR:-$HOME/.cache/ghost-nightly/ghost}"
WAIT_MERGE_SECS="${GHOST_NIGHTLY_WAIT:-10800}" # three hours for CI and the merge queue

say() { printf '%s nightly-release: %s\n' "$(date -Is)" "$*"; }
fail() {
  say "failed: $*"
  command -v notify-send >/dev/null &&
    notify-send --app-name=Ghost --icon=dialog-warning "Ghost's nightly release failed" "$*" || true
  exit 1
}
run() {
  if ((DRY)); then say "would run: $*"; else "$@"; fi
}

mkdir -p "$(dirname "$DIR")"
exec 9>"$DIR.lock"
flock -n 9 || { say "another run is going on"; exit 0; }

if [[ ! -d "$DIR/.git" ]]; then
  say "cloning $REPO into $DIR"
  gh repo clone "$REPO" "$DIR" -- --filter=blob:none --quiet
fi
cd "$DIR"
git fetch --quiet --prune --tags --force origin
git switch --quiet main 2>/dev/null || git switch --quiet -c main origin/main
git reset --quiet --hard origin/main
git clean -fdq

last="$(git describe --tags --abbrev=0 --match 'v*' origin/main 2>/dev/null || true)"
version="$(python3 tools/version.py next)"
current="$(python3 -c 'import tomllib; print(tomllib.load(open("pyproject.toml","rb"))["project"]["version"])')"

# A version merged but never tagged (a run cut short after the merge): tag it now.
if [[ -n "$last" && "v$current" != "$last" && "$current" == "$version" ]]; then
  say "v$current was merged but never tagged"
else
  new="$(git rev-list --count "${last:+$last..}origin/main")"
  if [[ "$new" == 0 ]]; then
    say "nothing merged since $last; nothing to do"
    exit 0
  fi
  say "$new commit(s) on main since ${last:-the start}; releasing $version"

  branch="chore/release-$version"
  pr="$(gh pr list --repo "$REPO" --head "$branch" --state open --json number --jq '.[0].number // empty')"
  if [[ -z "$pr" ]]; then
    run git switch --quiet -C "$branch" origin/main
    run python3 tools/version.py set "$version"
    run git commit --quiet -am "chore(release): $version"
    run git push --quiet --force origin "$branch"
    if ((DRY)); then
      say "would open the release PR and queue it"
      exit 0
    fi
    pr="$(gh pr create --repo "$REPO" --head "$branch" --base main \
      --title "chore(release): $version" \
      --body "The nightly release: $new commit(s) merged since ${last:-the start}. Merged by the queue once CI passes, then tagged \`v$version\` by \`scripts/nightly-release.sh\`." |
      grep -oE '[0-9]+$')"
    say "opened #$pr"
  else
    say "release PR #$pr is already open; waiting for it"
  fi
  ((DRY)) && exit 0
  gh pr merge "$pr" --repo "$REPO" --auto --merge >/dev/null 2>&1 ||
    gh pr merge "$pr" --repo "$REPO" --auto >/dev/null ||
    fail "couldn't queue #$pr"

  waited=0
  while :; do
    state="$(gh pr view "$pr" --repo "$REPO" --json state --jq .state)"
    [[ "$state" == MERGED ]] && break
    [[ "$state" == CLOSED ]] && fail "#$pr was closed without merging"
    ((waited >= WAIT_MERGE_SECS)) && fail "#$pr hasn't merged after $((waited / 60)) minutes; the next run waits for it again"
    sleep 60
    waited=$((waited + 60))
  done
  say "#$pr merged"
  git fetch --quiet --tags origin
  git switch --quiet main
  git reset --quiet --hard origin/main
  current="$(python3 -c 'import tomllib; print(tomllib.load(open("pyproject.toml","rb"))["project"]["version"])')"
fi

run python3 tools/version.py release
run git push --quiet origin "v$current"
say "pushed v$current; release.yml builds and publishes it"
command -v notify-send >/dev/null && ((!DRY)) &&
  notify-send --app-name=Ghost --icon=software-update-available "Ghost $current is building" \
    "Tonight's release is on its way; the app offers it once it is published." || true
