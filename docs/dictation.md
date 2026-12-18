# Dictation

After setup, Ghost lives in the system tray with the microphone closed at rest. Press your
dictation key anywhere (or click **Start dictation** in the tray) to record, speak naturally,
and insert text directly at your cursor.

![Ghost displays live dictation beside a small microphone meter and Wisp](screenshots/dictation-bubble.webp)

## Flow Companion & Guided Onboarding

On first launch, Ghost's **3-step Interactive Sandbox Onboarding** walks you through:

1. Verifying or downloading the local Parakeet TDT 0.6B v3 speech engine.
2. Enabling your global dictation hotkey (`F9` via XDG GlobalShortcuts), auto-typing permission
   (XDG RemoteDesktop portal), Escape-to-cancel, and optional GNOME Shell helper instructions.
3. Testing live dictation directly inside the built-in sandbox input.

After onboarding, the companion window stays focused on three tabs:

- **History** — searchable text-only feed of past dictations with Copy, inline Re-tidy, Delete,
  Clear all, and retention controls.
- **Words & Snippets** — manage your personal dictionary (up to 200 custom terms) and
  zero-latency deterministic voice snippets (up to 200 triggers).
- **Settings** — four focused sections: **Dictation & Delivery**, **Microphone**, **Tidy &
  Per-App Styles**, and **Privacy & App**.

## System Tray

Ghost's tray icon mirrors live dictation state using 3 states (matching the floating bubble):

- **Rest** (`rest.png`) — idle, microphone closed
- **Listening** (`listening.png`, green) — recording dictation
- **Writing** (`writing.png`, violet) — transcribing, tidying, and inserting

Every tray switch states its current state explicitly in plain text:

- **Start dictation** *(becomes **Finish dictation** while recording)*
- **Cancel dictation** *(enabled only while dictating)*
- **Copy last dictation** *(copies the latest finished dictation from memory or History)*
- **Open History** / **Words & Snippets** / **Settings…**
- **Dictation bubble: On / Off**
- **Start at login: On / Off**
- **Quit Ghost**

## Dictating with a Global Key

Turn on **Enable dictation key** in **Settings › Dictation & Delivery**. GNOME asks once via
its XDG GlobalShortcuts portal to bind `F9` (or the next free function key); **Change key**
opens GNOME's shortcut settings.

- **Hold** the key while speaking and release to finish, or **tap** once to start and tap again
  to finish.
- Press **Escape** (after granting **Allow Escape** once) or choose **Cancel dictation** in the
  tray to abort without inserting or keeping anything. Escape belongs to your apps whenever
  Ghost is idle.

## Delivery Priority

When you finish speaking, Ghost delivers your text in this order:

1. **Protected field guard**: Before inserting, copying, or saving anything, Ghost checks both
   AT-SPI2 (`ATSPI_ROLE_PASSWORD_TEXT = 40`) and the GNOME Shell helper's Clutter/IBus
   sensitivity checks (`PASSWORD`, `PIN`, `hidden-text`, `sensitive-data`, plus locked screen
   and overview). Protected fields are strictly refused — nothing is typed, copied to
   clipboard, or written to History.
2. **Primary — Native GNOME Shell UTF-8 Commit**: When the optional GNOME Shell helper
   (`ghost-desktop@heka.dev`) is installed (`apps/desktop/gnome-shell/install.sh`, then log out
   and back in on Wayland and run `gnome-extensions enable ghost-desktop@heka.dev`), Ghost
   commits full UTF-8 text (including accents and emoji) directly at the caret via
   `Main.inputMethod.commit()` without touching your clipboard.
3. **Secondary — XDG RemoteDesktop Portal Typing**: After granting **Allow typing** once in
   Settings (restore token stored in Ghost's encrypted vault), Ghost types ASCII-normalized
   text into the focused window and verifies focus has not moved.
4. **Clipboard Fallback & History**: If neither cursor insertion path can run (e.g., typing
   permission not granted, focus moved, or characters cannot be typed), Ghost follows your
   **Clipboard policy** (`on_fallback` / `always` / `never`):
   - **Copy on fallback** (`on_fallback`, *default*): copies the text via `wl-copy` / `xclip` /
     `xsel` and shows `"On your clipboard. Press Ctrl+V."`
   - **Always copy** (`always`): always copies finished dictation text to your clipboard (even
     after typing).
   - **Manual only** (`never`): never auto-copies to clipboard; finished text is still saved in
     History when History retention is enabled.

## Cleanup, Snippets, Dictionary & Optional Tidy

- **Deterministic cleanup** runs locally on every dictation: removes control characters and
  line breaks, strips fillers (`um`, `uh`, `er`, `hmm`), and collapses triple-word stutters
  (at Tidy level `0`, fillers are preserved).
- **Optional Tidy**: Choose **Off** (100% offline), **Claude Code**, or **OpenRouter** (key
  stored write-only in Ghost's encrypted vault) in **Settings › Tidy & Per-App Styles**.
  Control how much Tidy may edit from `0` (Raw) to `100` (Rewrite), with **Per-App Style
  Buckets** (**Code**, **Chat**, **Writing**) and per-app ID overrides.
- **Words & Snippets**:
  - **Personal dictionary**: up to 200 custom terms with optional *sounds-like* hints.
  - **Voice snippets**: up to 200 deterministic trigger phrases that expand into single- or
    multi-line text with zero LLM latency.
- **History**: Searchable text-only feed (`0600` JSON) with one-click Copy, inline Re-tidy at
  any preset level, Delete, Clear all, and configurable retention (**Off**, **7 days**,
  **30 days**, **Forever**). Audio is never saved.

## Without the Portal Key (CLI / Custom Shortcuts)

On desktops without XDG GlobalShortcuts (X11, Hyprland, Sway), bind a desktop shortcut to:

```sh
ghostd dictate toggle
```

Other CLI subcommands: `ghostd dictate start`, `stop`, `cancel`, and `status`. With the
AppImage, run `ghostd command install` once so `ghostd` is on your `PATH`.

## Floating Dictation Bubble

The click-through floating bubble (`Dictation bubble: On / Off` in the tray or Settings) stays
near your caret or pointer without stealing keyboard focus, showing live partial words,
microphone level, focused app style pill, state colors (green listening → violet writing →
cyan done), and delivery outcome.

## Privacy

- Audio is processed locally with Silero VAD and Parakeet TDT 0.6B v3 via ONNX Runtime and is
  never written to disk.
- Dictated text never appears in logs, API status responses, notifications, or the general event
  bus. Ghost collects zero telemetry and sends zero error reports.
- When History retention is set to **Off**, zero dictated words touch disk.
- Protected password/PIN fields (`ATSPI_ROLE_PASSWORD_TEXT = 40` and GNOME Shell Clutter/IBus
  `PASSWORD`/`PIN`/`hidden-text`/`sensitive-data`) are never typed into, copied, or saved.
