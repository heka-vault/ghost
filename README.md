<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/lockup-dark.png">
    <img src="docs/brand/lockup-light.png" alt="Ghost" height="56">
  </picture>
</h1>

[![ci](https://github.com/heka-vault/ghost/actions/workflows/ci.yml/badge.svg)](https://github.com/heka-vault/ghost/actions/workflows/ci.yml)

**Ghost is a fast, 100% local dictation companion for Linux** ([heyghost.app](https://heyghost.app)). Hold or tap one key in any
application, speak naturally, and Ghost transcribes locally on your machine and inserts the
text directly at your cursor. Linux only, open source, MIT.

<p align="center">
  <img src="docs/screenshots/dictation-bubble.webp" alt="Ghost's floating click-through dictation bubble beside a text field">
</p>

## Highlights

- **100% local speech recognition**: PipeWire capture (`ghost-audio`), Silero VAD, and
  Parakeet TDT 0.6B v3 via ONNX Runtime (`ghost-infer`). Your microphone stays closed at rest
  and audio never leaves your computer.
- **Direct insertion at your cursor**: Instant UTF-8 insertion via the optional GNOME Shell
  helper (`apps/desktop/gnome-shell/`), Wayland keyboard typing via XDG RemoteDesktop portal,
  and automatic clipboard fallback (`wl-copy` / `xclip` / `xsel`) when an app cannot be typed
  into.
- **Zero-latency voice snippets & personal dictionary**: Expand spoken triggers into single-
  or multi-line text deterministically, and keep up to 200 custom words and spellings.
- **Optional post-pass Tidy & Per-App Styles**: Clean fillers, fix punctuation, and adapt tone
  automatically per app bucket (Code, Chat, Writing) via Claude Code or OpenRouter — or keep
  Tidy completely off for 100% offline dictation.
- **Searchable text-only History**: Browse, search, copy, or re-tidy past dictations (stored
  as `0600` JSON with configurable retention: Off, 7 days, 30 days, Forever; audio is never
  saved).
- **Floating dictation bubble & quiet companion**: Click-through floating bubble anchored near
  your caret (green listening → violet writing → cyan done, live mic meter, active style pill,
  `Esc` to cancel), a 3-tab Flow Companion (`History`, `Words & Snippets`, `Settings`) with
  3-step Interactive Sandbox Onboarding, and a plain-text system tray.
- **Protected-field safety**: Password and PIN fields (detected via AT-SPI2 `PASSWORD_TEXT`
  and GNOME Shell Clutter/IBus guards) are strictly refused — never typed into, copied, or
  recorded.

## Architecture

```text
  global hotkey (XDG GlobalShortcuts) or `ghostd dictate toggle`
          │
          ▼
  ┌───────────────────────── ghostd (Rust) ─────────────────────────┐
  │  Capture     PipeWire mic + output mute + MPRIS media pause     │
  │  Transcribe  Silero VAD pause cuts + Parakeet TDT 0.6B v3 (ORT) │
  │  Refine      Deterministic cleanup -> optional Tidy -> snippets │
  │  Deliver     GNOME Shell CommitText -> RemoteDesktop -> clip    │
  │  History     0600 text-only JSON store (when retention != off)  │
  └───────────────────────────────┬─────────────────────────────────┘
                                  │ local Unix socket ($XDG_RUNTIME_DIR/ghost/api.sock)
                                  ▼
  ┌────────────────── heka-ghost-desktop (Tauri + React) ───────────┐
  │  System tray (Start/Finish, Cancel, Copy last, Bubble, Login)   │
  │  Click-through floating dictation bubble                        │
  │  Companion window (History, Words & Snippets, Settings, Setup)  │
  └─────────────────────────────────────────────────────────────────┘
```

## Quick Start

### Install a Release

Ghost ships as a `.deb` (Ubuntu 24.04 / 26.04, Debian 13) and an x86-64 AppImage. Download
the latest release from [GitHub Releases](https://github.com/heka-vault/ghost/releases/latest), or
let your coding agent follow [docs/agent-setup.md](docs/agent-setup.md) (also served at
<https://heyghost.app/agents.md>).

For instant native UTF-8 cursor insertion and exact caret anchoring on Wayland (GNOME 48–50),
install the optional GNOME Shell helper from a checkout:

```bash
apps/desktop/gnome-shell/install.sh
# log out and back in on Wayland, then:
gnome-extensions enable ghost-desktop@heka.dev
```

### Develop from Source

```bash
make prereqs   # check system packages, Rust, Node, pnpm, and uv
make setup     # build ghostd, fetch ONNX Runtime + Silero + Parakeet, install JS deps
make dev       # run ghostd and the desktop app; Ctrl+C stops both
make dictate   # toggle dictation on the running daemon
```

Run `make ci` before pushing to run formatting, clippy, cargo-deny, nextest, OpenAPI/TS
client checks, vitest, frontend build, and Python tools tests.

## Documentation

| Document | Topic |
|---|---|
| [docs/dictation.md](docs/dictation.md) | Using dictation, hotkeys, GNOME Shell helper, Tidy, snippets, and privacy |
| [docs/architecture.md](docs/architecture.md) | Crate layout, daemon lifecycle, delivery pipeline, and Tauri shell |
| [docs/agent-setup.md](docs/agent-setup.md) | Step-by-step installation guide for coding agents |
| [docs/error-reports.md](docs/error-reports.md) | Scrubbed opt-out crash reporting for released builds |
| [docs/releasing.md](docs/releasing.md) | Versioning, bundles, updates, and cutting releases |
| [CONTRIBUTING.md](CONTRIBUTING.md) | Reporting issues, local development, and pull request workflow |
| [GLOSSARY.md](GLOSSARY.md) | Terminology used across the app and codebase |
| [CLAUDE.md](CLAUDE.md) | Agent operating manual and privacy/safety invariants |

## Uninstall

Run `ghostd uninstall` (`--dry-run` previews everything by category; your data and passwords
default to No) or use **Settings › Privacy & App › Uninstall Ghost**.

**Already removed the package?** Quit Ghost, then delete whichever paths you want gone:

- Running: `~/.config/autostart/heka-ghost-desktop.desktop`,
  `~/.local/share/gnome-shell/extensions/ghost-desktop@heka.dev`, and (from a checkout)
  `~/.config/systemd/user/ghostd.service`.
- Desktop shortcuts & CLI: `~/.local/bin/ghostd` (AppImage installs),
  `~/.local/share/applications/heka-ghost-desktop.Cancel.desktop`.
- Speech models: `~/.cache/ghost`.
- App storage: `~/.local/share/dev.heka.ghost`, `~/.cache/dev.heka.ghost`,
  `~/.config/dev.heka.ghost`, `~/.local/share/heka-ghost-desktop`,
  `~/.cache/heka-ghost-desktop`, `~/.local/state/ghost`, `$XDG_RUNTIME_DIR/ghost`.
- Your data: `~/.config/ghost`, `~/.local/share/ghost/dictation.json`,
  `~/.local/share/ghost/dictation-history.json`, `~/.local/share/ghost/debug-audio.log`,
  `~/.local/share/ghost/reports`, and the rest of `~/.local/share/ghost`.
- Your passwords: `~/.local/share/ghost/passwords.vault`,
  `~/.local/share/ghost/passwords.vault.lock`, and the keyring entry
  (`secret-tool clear application ghost ghost passwords-vault-key`).

Logs live in your user journal: `journalctl --user -t ghostd`.

## License

[MIT](LICENSE).
