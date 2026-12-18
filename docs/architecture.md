# Ghost Architecture

Ghost is a **100% local dictation companion for Linux** built as a single Cargo + pnpm
monorepo: a Rust daemon (`ghostd`) supervised by a Tauri 2 + React desktop shell
(`heka-ghost-desktop`).

## Overview

```mermaid
flowchart LR
  subgraph Daemon["ghostd (Rust)"]
    MIC["PipeWire Capture<br/>ghost-audio"] --> VAD["Silero VAD<br/>pause cuts"]
    VAD --> ASR["Parakeet TDT 0.6B v3<br/>ONNX Runtime"]
    ASR --> CLEAN["Cleanup -> Optional Tidy<br/>-> Voice Snippets"]
    CLEAN --> DELIVER["GNOME Shell CommitText<br/>-> RemoteDesktop Typing<br/>-> Clipboard Fallback"]
    CLEAN --> HIST["Text-Only History<br/>0600 JSON"]
  end

  subgraph Shell["heka-ghost-desktop (Tauri + React)"]
    TRAY["System Tray<br/>rest / listening / writing"]
    CLIP["Clipboard + LastDictation<br/>wl-copy / xclip / xsel"]
    BUBBLE["Click-Through Floating Bubble"]
    UI["Companion Window<br/>History · Words & Snippets · Settings"]
  end

  Daemon <-->|"Unix socket API + /events WS"| Shell
```

## Cargo Workspace (9 Members)

`Cargo.toml` defines a single workspace spanning the 8 daemon/library crates under `crates/`
and the Tauri shell crate under `apps/desktop/src-tauri`:

| Member | Path | Responsibility |
|---|---|---|
| `ghost-core` | `crates/ghost-core` | Encrypted password vault (`passwords.rs`, keyed in Secret Service keyring), secret redaction (`redact.rs`), `settings.env` parsing, Claude Code CLI detection, AppImage path checks, and complete uninstall inventory (`leftovers.rs`). |
| `ghost-audio` | `crates/ghost-audio` | PipeWire capture (`capture.rs`), output playback (`playback.rs`), chime synthesis (`sounds.rs`), volume ducking (`duck.rs`), `eventfd` wakeup (`wake.rs`), and live-capture registry (`live.rs`). |
| `ghost-infer` | `crates/ghost-infer` | Dynamic ONNX Runtime loader (`runtime.rs`, `session.rs`), Silero VAD (`silero.rs`, `loudness.rs`), and Parakeet TDT 0.6B v3 ASR (`parakeet.rs`, `mel.rs`, `parakeet_fbanks.rs`). |
| `ghost-llm` | `crates/ghost-llm` | Minimal LLM clients used exclusively by optional dictation Tidy (Claude Code `stream-json` subprocess and OpenAI-compatible HTTP for OpenRouter/custom endpoints). |
| `ghost-reports` | `crates/ghost-reports` | Scrubbed opt-out crash/error reporting for released builds only. |
| `ghost-api` | `crates/ghost-api` | Axum Unix-socket HTTP + `/events` WebSocket control server, OpenAPI 3.1 exporter (`ghost-api-export`), and typed `GhostClient`. |
| `ghostd` | `crates/ghostd` | Dictation daemon, `Dictation` coordinator, XDG GlobalShortcuts + RemoteDesktop portal clients, GNOME Shell helper client (`dictation::shell`), AT-SPI2 focus guard (`dictation::focus`), deterministic cleanup/snippets/per-app styles, optional Tidy reviewer, text-only History store, speech model fetcher, MPRIS media pause/resume, and CLI. |
| `ghost-workspace-hack` | `crates/ghost-workspace-hack` | `cargo-hakari` unified dependency feature crate. |
| `heka-ghost-desktop` | `apps/desktop/src-tauri` | Tauri 2 shell supervising `ghostd` (`supervisor/`), Unix-socket bridge (`bridge.rs`), plain-text system tray with 3 live icon states (`tray.rs`), clipboard + in-memory `LastDictation` (`clipboard.rs`), click-through floating bubble window (`floating/`), autostart (`autostart.rs`), updater (`updater.rs`), and uninstall (`uninstall.rs`). |

## Frontend, Extension, Packages & Site

- **`apps/desktop`**: React 19 + Vite UI (`Companion`, `HistoryTab`, `WordsSnippetsTab`,
  `SettingsTab`, `Onboarding`) and the floating bubble surface (`src/floating/`).
- **`apps/desktop/gnome-shell`**: Optional GNOME Shell extension (`ghost-desktop@heka.dev`)
  exporting `dev.heka.Ghost.Desktop` (`Where`, `BeginDictation`, `CommitText`,
  `CancelDictation`) for native UTF-8 insertion, exact caret anchoring, focused `app_id`
  detection, and Clutter/IBus sensitive-field guards.
- **`packages/api`**: Committed `openapi.json` exported from `ghost-api`.
- **`packages/client-ts`**: Generated TypeScript schema (`schema.d.ts`) and typed `GhostClient`.
- **`packages/ui`**: Shared Ghost provider, live dictation store (`dictationLive.ts`), format
  helpers, and Ghost mark/mascot (`mark.ts`, `wisp.ts`, `figure.ts`).
- **`site`**: Zero-JS static Astro marketing site (`https://heyghost.app`), serving
  `docs/agent-setup.md` at `/agents.md` and `llms.txt` at `/llms.txt`.
- **`tools`**: Version synchronization (`tools/version.py`), licence manifest generator
  (`tools/licences.py`), release manifest generator (`tools/release_manifest.py`), and pytest
  suite.

## Delivery Pipeline & Focus Safety

1. **Protected-field check** (`dictation::focus` + `dictation::shell`): refuses any field marked
   as AT-SPI2 `PASSWORD_TEXT` (`role = 40`) or GNOME Shell `sensitive` (Clutter/IBus
   `PASSWORD`/`PIN`/`hidden-text`/`sensitive-data`, locked screen, or overview). Refused
   dictations are never typed, copied, or saved to History.
2. **GNOME Shell `CommitText`**: commits UTF-8 text atomically against the sender-scoped,
   generation-bound focus lease started by `BeginDictation`.
3. **XDG RemoteDesktop typing**: types ASCII-normalized text via the desktop portal using a
   restore token stored in Ghost's encrypted vault, verifying focus identity before typing.
4. **Clipboard fallback & History**: `apps/desktop/src-tauri/src/clipboard.rs` writes to the
   clipboard via `wl-copy` / `xclip` / `xsel` according to the user's clipboard policy
   (`on_fallback` / `always` / `never`), keeps `LastDictation` in memory for the tray's
   **Copy last dictation**, and `ghostd` writes non-sensitive text to `0600` JSON History when
   retention is not `off`.

## Control API & Event Isolation

- `ghostd` serves its control API strictly on a `0600` local Unix socket
  (`$XDG_RUNTIME_DIR/ghost/api.sock`).
- Dictation control responses (`DictationView`, `DictationResult`) contain only closed enums
  and numeric timings — never dictated text.
- Live dictation previews and finished text travel over a dedicated `dictation_live` broadcast
  channel merged into `/events`, completely isolated from the general event bus (`state.bus`).
- Audio buffers and intermediate transcripts use `Zeroizing` and are wiped on drop.
