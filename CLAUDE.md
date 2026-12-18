# Ghost: Agent Operating Manual

Ghost is a **local dictation companion for Linux** — fast, private, offline-first speech-to-text that types directly into the focused app.

## Product Scope

Ghost focuses 100% on local dictation:
- **Local speech stack**: PipeWire capture (`ghost-audio`), Silero VAD + Parakeet TDT 0.6B v3 via ONNX Runtime (`ghost-infer`).
- **Trigger & cancel**: Hold-or-tap global dictation hotkey via XDG GlobalShortcuts portal (`dictation::portal`, `dictation::key`), Escape cancel via a scoped GlobalShortcuts session (`dictation::desk::PortalEscape`), and CLI/API triggers (`ghostd dictate start|stop|toggle|cancel|status`).
- **Delivery**: Direct Wayland keyboard typing via XDG RemoteDesktop portal (`dictation::typing`, restore token stored in the encrypted vault), X11/XWayland clipboard fallback (`dictation::clipboard`), and private tray draft composer mode (`into: ghost`).
- **Cleanup & optional Tidy**: Deterministic filler/repeat/control-char cleanup (`dictation::cleanup`), personal dictionary (up to 200 terms), and optional post-pass tidying (`dictation::review`) via Claude Code (`stream-json`) or OpenRouter/OpenAI-compatible HTTP (`ghost-llm`).
- **Desktop integration**: Output sink muting + chime (`SinkMute`), MPRIS media pause/resume (`players.rs`), floating click-through dictation bubble (`apps/desktop/src/floating/`, `apps/desktop/src-tauri/src/floating/`), system tray, encrypted Secret Service vault (`ghost-core::passwords`), scrubbed error reporting (`ghost-reports`), and complete local uninstall (`ghost-core::leftovers`, `ghostd::uninstall`).

## Privacy & Safety Invariants

1. **Dictated words stay private**: Dictated text is never written to logs, API status responses, notifications, or error reports. Draft text for the composer (`into: ghost`) goes only over the dedicated private `dictation_composer` channel, never the public event stream. Keep `dictated_words_reach_only_the_composer` isolated in [crates/ghostd/tests/dictation.rs](crates/ghostd/tests/dictation.rs).
2. **Vault & redaction**: Secrets live in Ghost's encrypted vault (keyed in the desktop Secret Service keyring), never in plain config files or logs. Always redact secrets (`ghost_core::redact`) before emitting diagnostics or error reports.
3. **No background data loss**: Dictation settings persist atomically in `~/.local/share/ghost/dictation.json`. Uninstalling or upgrading `.deb` packages never deletes user data silently.

## Repository Layout

- `crates/ghost-audio` — PipeWire capture, output playback, sink muting, volume ducking, live-capture registry.
- `crates/ghost-infer` — ONNX Runtime loader, Silero VAD, Parakeet TDT 0.6B v3 ASR.
- `crates/ghost-core` — Encrypted password vault, redaction, settings/env loading, listening switch, leftovers inventory, AppImage & Claude Code detection.
- `crates/ghost-llm` — Minimal LLM clients used by dictation Tidy (Claude Code `stream-json` & OpenAI-compatible HTTP).
- `crates/ghost-reports` — Scrubbed opt-out error reporting.
- `crates/ghost-api` — Unix socket control API (`axum`), OpenAPI export (`ghost-api-export`), and typed Rust client.
- `crates/ghostd` — Dictation daemon, coordinator, portal/typing/clipboard/cleanup/review pipeline, speech model fetcher, CLI.
- `crates/ghost-workspace-hack` — `cargo-hakari` unified feature crate.
- `apps/desktop/src-tauri` — Tauri desktop shell, daemon supervisor, tray, click-through floating bubble window, updater.
- `apps/desktop` — React + Vite desktop UI and floating dictation bubble.
- `packages/api`, `packages/client-ts`, `packages/ui` — OpenAPI contract, generated TypeScript client, shared UI primitives and Ghost mark.
- `tools/` — Version sync (`tools/version.py`), licence manifest (`tools/licences.py`), release manifest, and pytest suite.

## Development & Verification

- Use a persistent incremental `CARGO_TARGET_DIR` (with `RUSTC_WRAPPER=sccache` when installed) for active iteration; remove any disposable temporary target dir when finished.
- Never run a blanket `git clean`. Check `git status --short` and `git worktree list` before handing back.
- Regenerate the API contract after changing `crates/ghost-api` types: `make api-schema`.
- Keep `crates/ghost-workspace-hack` in sync after changing `Cargo.toml` dependencies: `cargo hakari generate && cargo hakari manage-deps -y && cargo hakari verify`.

Standard verification commands:
```bash
moon --log warn query projects
cargo fmt --all --check
cargo hakari verify
cargo deny check
cargo clippy --workspace --locked --all-targets -- -D warnings
cargo nextest run --workspace --locked
cargo run -q -p ghost-api --bin ghost-api-export --locked | diff -u packages/api/openapi.json -
pnpm gen:check && pnpm typecheck && pnpm test && pnpm build
uv run ruff check . && uv run ruff format --check . && uv run --project tools pytest -q
python3 tools/version.py check
```
