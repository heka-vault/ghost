# Desktop E2E Failure Ledger

This directory holds the append-only real-audio failure ledger for Ghost's
desktop access E2E rig ([`tools/desktop-access/e2e/`](../../../tools/desktop-access/e2e/README.md)):

- `skydive-real.jsonl` — compact machine-readable failure records (one JSON
  line per failing step).
- `skydive-real.md` — human-readable append-only summary companion.

## PNG and Artifact Hygiene Policy

- **Keep compact JSONL and Markdown summaries in git.** Only full real-audio
  headline runs (`run.sh PREFIX --release --live --scenarios` without
  `--smoke` or `--transcript`) default to appending here.
- **Keep raw frame PNGs out of git.** Raw compositor captures
  (`$GHOST_E2E_OUT/<run>/frames/*.png`) and failure contact sheets belong in
  local scratch/run directories (`$GHOST_E2E_OUT`), never committed under
  `docs/benchmarks/ledger/shots/`.
  - `score.py build --no-ledger-shots` disables copying PNGs into
    `<ledger>/shots/` (and is enabled by default in `run.sh`).
  - Pass `--ledger-shots` to `run.sh` only when inspecting a local scratch
    ledger under `$GHOST_E2E_OUT/<run>/ledger`.
- **Never mix `--transcript` or `--smoke` runs into this ledger.** Both modes
  default to a scratch ledger under `$GHOST_E2E_OUT/<run>/ledger` and mark
  transcript runs with `"audio": false, "audio_source": "transcript"`.
- Historical directories under `shots/` are preserved for provenance; do not
  add new PNG directories to git.
