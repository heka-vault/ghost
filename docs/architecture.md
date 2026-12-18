# Ghost Architecture

Ghost is a **100% local dictation companion for Linux** built as a single Cargo + pnpm
monorepo: a Rust daemon (`ghostd`) supervised by a Tauri 2 + React desktop shell
(`heka-ghost-desktop`).

## Overview

```mermaid
flowchart LR
  subgraph Daemon["ghostd (Rust)"]
    MIC[PipeWire Capture<br/>ghost-audio] --> VAD[Silero VAD<br/>pause cuts]
    VAD --> ASR[Parakeet TDT 0.6B v3<br/>ONNX Runtime]
    ASR --> CLEAN[Cleanup -> Optional Tidy<br/>-> Voice Snippets]
    CLEAN --> DELIVER[GNOME Shell CommitText<br/>-> RemoteDesktop Typing<br/>-> Clipboard Fallback]
    CLEAN --> HIST[Text-Only History<br/>0600 JSON]
  end

  subgraph Shell["heka-ghost-desktop (Tauri + React)"]
    TRAY[System Tray<br/>rest / listening / writing]
    CLIP[Clipboard + LastDictation<br/>wl-copy / xclip / xsel]
    BUBBLE[Click-Through Floating Bubble]
    UI[Companion Window<br/>History · Words & Snippets · Settings]
  end

  Daemon <-->|Unix socket API + /events WS| Shell
```

## Workspace Layout

### Rust Crates (`crates/`)
- **`ghost-core`**: Encrypted password vault (`passwords.rs`, keyed in Secret Service keyring),
  secret redaction (`redact.rs`), `settings.env` parsing, Claude Code CLI detection, AppImage
  path checks, and complete uninstall inventory (`leftovers.rs`).
- **`ghost-audio`**: PipeWire capture (`capture.rs`), playback (`playback.rs`), chime synthesis
  (`sounds.rs`), volume ducking (`duck.rs`), `eventfd` wakeup (`wake.rs`), and live-capture
  registry (`live.rs`).
- **`ghost-infer`**: ONNX Runtime loader (`runtime.rs`, `session.rs`), Silero VAD (`silero.rs`,
  `loudness.rs`), and Parakeet TDT 0.6B v3 (`parakeet.rs`, `mel.rs`, `parakeet_fbanks.rs`).
- **`ghost-llm`**: Minimal LLM clients used exclusively by optional dictation Tidy (Claude Code
  `stream-json` subprocess and OpenAI-compatible HTTP for OpenRouter/custom providers).
- **`ghost-reports`**: Scrubbed opt-out crash/error reporting for released builds only.
- **`ghost-api`**: Axum Unix-socket HTTP + `/events` WebSocket control server, OpenAPI 3.1
  exporter (`ghost-api-export`), and typed `GhostClient`.
- **`ghostd`**: Dictation daemon, `Dictation` coordinator, XDG GlobalShortcuts + RemoteDesktop
  portal clients, GNOME Shell helper client (`dictation::shell`), AT-SPI focus guard
  (`dictation::focus`), deterministic cleanup/snippets/per-app styles, optional Tidy reviewer,
  text-only History store, speech model fetcher, MPRIS media pause/resume, and CLI.
- **`ghost-workspace-hack`**: `cargo-hakari` unified dependency feature crate.

### Desktop & Packages (`apps/`, `packages/`)
- **`apps/desktop/src-tauri`**: Tauri 2 shell supervising `ghostd`, Unix-socket bridge
  (`bridge.rs`), plain-text system tray with 3 live icon states (`tray.rs`), clipboard +
  in-memory `LastDictation` (`clipboard.rs`), X11/XWayland click-through floating bubble
  process (`floating/`), autostart (`autostart.rs`), updater (`updater.rs`), and uninstall.
- **`apps/desktop`**: React 19 + Vite UI (`Companion`, `HistoryTab`, `WordsSnippetsTab`,
  `SettingsTab`, `Onboarding`) and the floating bubble surface (`src/floating/`).
- **`apps/desktop/gnome-shell`**: Optional GNOME Shell extension (`ghost-desktop@heka.dev`) for
  native UTF-8 `CommitText`, caret anchoring, focused app ID, and sensitive-field detection.
- **`packages/api`**: Committed `openapi.json` exported from `ghost-api`.
- **`packages/client-ts`**: Generated TypeScript schema (`schema.d.ts`) and typed `GhostClient`.
- **`packages/ui`**: Shared Ghost provider, live dictation store (`dictationLive.ts`), format
  helpers, and Ghost mark/mascot (`mark.ts`, `wisp.ts`).

## Control API & Event Isolation

- `ghostd` serves its control API strictly on a `0600` local Unix socket
  (`$XDG_RUNTIME_DIR/ghost/api.sock`).
- Dictation control responses (`DictationView`, `DictationResult`) contain only closed enums
  and numeric timings — never dictated text.
- Live dictation previews and finished text travel over a dedicated `dictation_live` broadcast
  channel merged into `/events`, completely isolated from the general event bus (`state.bus`).
- Audio buffers and intermediate transcripts use `Zeroizing` and are wiped on drop.
