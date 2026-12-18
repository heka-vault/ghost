# Glossary

Terms used across Ghost's desktop app, tray, daemon, and documentation.

| Term | Meaning |
|---|---|
| **Dictation** | Holding or tapping the global dictation key (or running `ghostd dictate toggle`), speaking, and having Ghost transcribe locally and insert the text at your active cursor (falling back to clipboard and History when cursor insertion cannot run). |
| **Cleanup** | Deterministic local rules applied to every transcribed chunk with zero LLM latency: removes control characters/newlines, strips fillers ("um", "uh", "er", "hmm"), and collapses triple-word stutters (`dictation::cleanup`). At tidy level `0` only control-character sanitization runs. |
| **Tidy** | Optional post-pass LLM refinement (`dictation::review`) via Claude Code or OpenRouter, controlled by a 0–100 level: `0` (Raw), `1–39` (Fix), `40–69` (Clean), `70–89` (Polish), `90–100` (Rewrite). Falls back to the locally transcribed text on timeout or excessive rewrite. |
| **Per-App Styles** | Automatic selection of the effective Tidy level based on the focused application's style bucket (**Code**, **Chat**, **Writing**, or **Default**), with per-app ID overrides (`dictation::styles`). |
| **Dictionary** | Up to 200 custom terms ("Words Ghost should know") with optional *sounds-like* hints sent to Tidy so domain names and jargon are spelled consistently. |
| **Snippets** | Up to 200 deterministic voice triggers (`dictation::snippets`) that expand immediately into single- or multi-line text with zero LLM latency after cleanup/Tidy. |
| **History** | Searchable text-only record of finished non-sensitive dictations stored as `0600` JSON (`dictation-history.json`). Retention is configurable (`off`, `days7`, `days30`, `forever`). Audio is never stored. |
| **Floating bubble** | Click-through overlay pill (`apps/desktop/src/floating/`) anchored near the text caret or pointer while dictating. Never steals keyboard focus. |
| **GNOME Shell helper** | Optional GNOME Shell extension (`ghost-desktop@heka.dev`) providing instant native UTF-8 `CommitText`, exact caret coordinates, focused app ID detection, and password/PIN field sensitivity checks. |
| **Protected field** | A password or PIN input detected via AT-SPI or the GNOME Shell helper. Ghost strictly refuses delivery, never copies to clipboard, and never writes to History. |
| **Vault** | Ghost's encrypted secret store (`passwords.vault`, keyed in the desktop Secret Service keyring) for API keys (e.g. `OPENROUTER_API_KEY`) and the RemoteDesktop typing restore token. Write-only over the control API. |
| **Speech models** | Local ONNX Runtime models: Silero VAD (bundled) and Parakeet TDT 0.6B v3 (downloaded once into `~/.cache/ghost/models/`). |
| **Error report** | Opt-out crash/failure diagnostic sent only by released builds (`ghost-reports`), scrubbed of all dictated text, audio, and secrets. Never sent from dev checkouts. |
| **Mark / Wisp** | Ghost's mascot and icon (`@ghost/ui` `mark.ts`). The system tray uses 3 states matching the floating bubble: `rest` (idle), `listening` (green), and `writing` (violet). |
