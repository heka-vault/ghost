# Contributing to Ghost

Thanks for trying Ghost and helping make local Linux dictation better.

## Filing an issue

Open an issue on [GitHub](https://github.com/heka-vault/ghost/issues). Say what you did, what
you expected, and what happened, and include:

- **Your machine:** distribution and version, desktop environment (GNOME, KDE, Sway, Hyprland,
  …) and session type (Wayland or X11), CPU/RAM, and microphone.
- **The build:** `git rev-parse --short HEAD` (from a checkout) or `ghostd version` (from a
  release).
- **`ghostd check`** (or `make check` in a checkout): reports ONNX Runtime, Silero VAD,
  Parakeet model files, and basic system readiness. Never prints secrets, though review paths
  before pasting.
- **Audio capture diagnostics** (if the mic is silent or cuts out): run
  `GHOST_DEBUG_AUDIO=1 make daemon` and reproduce the issue. Review the terminal output before
  sharing and trim anything you prefer not to paste.
- **Terminal output** of `make dev` (or `journalctl --user -t ghostd`) around the failure.

Development checkouts never send crash reports; released builds send scrubbed opt-out error
reports only when enabled in **Settings › Privacy & App** ([docs/error-reports.md](docs/error-reports.md)).

## Changing Ghost

`main` is protected: every change lands through a pull request with a passing `ci` workflow.

1. Fork the repository (or work on a branch if you have write access).
2. Read [CLAUDE.md](CLAUDE.md) (product scope and privacy/safety invariants) and
   [GLOSSARY.md](GLOSSARY.md) for the area you are changing.
3. Start bug fixes with a failing test. Keep the privacy isolation tests in
   `crates/ghostd/tests/dictation.rs` passing so dictated words and audio never leak to logs,
   status APIs, notifications, or disk when History is off.
4. Run `make ci` before pushing (requires `cargo-nextest` and `cargo-deny`). It runs:
   - `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
     `cargo nextest run --workspace`, `cargo deny check`, and `cargo hakari verify`
   - OpenAPI schema diff and generated TypeScript client check (`pnpm gen:check`)
   - `pnpm typecheck`, `pnpm test`, and `pnpm build`
   - `uv run ruff check .`, `uv run ruff format --check .`, and `uv run --project tools pytest -q`
5. If you touch `apps/desktop/gnome-shell/`, also run `apps/desktop/gnome-shell/check.sh`.
6. If you touch `site/` or `docs/agent-setup.md`, run:
   ```bash
   pnpm --filter @ghost/site site:check
   pnpm --filter @ghost/site site:build
   pnpm --filter @ghost/site site:verify
   pnpm --filter @ghost/site site:budget
   ```
7. Use [conventional commits](https://www.conventionalcommits.org/) (`fix(dictation): …`,
   `feat(desktop): …`, `docs: …`) and describe what you changed, why, and how you verified it.

When behavior documented in `README.md`, `docs/`, or `site/` changes, update the documentation
in the same pull request.

## Developing without a microphone

- **Rust daemon & pipeline tests**: `cargo nextest run --workspace --locked` exercises the
  dictation coordinator, cleanup, snippets, per-app styles, AT-SPI focus guard, History store,
  and privacy isolation with synthetic inputs and no live microphone.
- **Desktop UI & floating bubble tests**: `pnpm test` runs the Vitest suite across `Companion`,
  `HistoryTab`, `WordsSnippetsTab`, `SettingsTab`, `Onboarding`, and `Floating`.
- **GNOME Shell helper tests**: `apps/desktop/gnome-shell/check.sh` runs the real GJS extension
  against stub Shell objects on a private D-Bus session.

## Licence

By contributing you agree that your contribution is licensed under the repository's
[MIT licence](LICENSE).
