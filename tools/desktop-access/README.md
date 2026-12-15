# Disposable desktop access lab

Run this from the repo root as an ordinary user.

```sh
tools/desktop-access/smoke.py
```

On Ubuntu 26.04 the prerequisites are `mutter`, `dbus-daemon` (including
`dbus-run-session`), `at-spi2-core`, `python3-gi`, `gir1.2-atspi-2.0` and
`gir1.2-gtk-4.0`. Use the executable directly so it gets system Python and
the distribution's GI bindings. The machine needs a working headless Mutter
backend. The reference run used Mutter 50.1 and GTK 4.22.4.

A successful run exits zero and prints

```text
PASS · Reviewed locally · draft survived dialog: Meet café 東京 on Tuesday. · 1 mock receipt
```

## What the probe exercises

1. Start a private session bus, native Wayland compositor with a 1280 × 720
   virtual output, GTK editor and AT-SPI client. Find the date warning.
2. Insert `café 東京 ` at character offset 5 through EditableText. Compare
   the whole draft, including both sides of the edit.
3. Match the Review draft button by role and name, find its click action by
   name and check that the status label changes.
4. Open a modal with a second Save draft button. Confirm both buttons are
   present, choose Keep editing, wait for the duplicate to disappear and
   verify the entire draft again.
5. Activate Send once. Its only effect is to increment the fixture's receipt
   count. The probe reads the count through AT-SPI.

The probe uses the PID of its own child in a private session. This cannot
establish live focus, voice recognition, real delivery or Ghost's ability to
operate an arbitrary editor. See the [workstation measurements](../../docs/benchmarks/2026-12-15-desktop-access.md)
for the limits of headless focus and coordinates.

## Isolation and failure checks

The launcher builds a clean environment, a temporary home and runtime under
`/tmp/ghost-wayland-*`, an in-memory settings backend and a fresh D-Bus session.
It disables X11 and requires the test socket for its internal commands.
It has no fallback to an existing display. No real input or messaging service
is required.

A missing executable, unavailable GI namespace, compositor failure or unmet
expectation exits nonzero. Inspect the session diagnostics on stderr.
Each observation has a five-second deadline and the session has a 30-second
limit. To check cancellation, interrupt the launcher with Ctrl+C or send it
SIGTERM while Mutter starts. It shuts down the process group and removes its
temporary home, session logs and socket. To check rejection before launch,
`tools/desktop-access/smoke.py probe` from a normal shell should fail with
instructions to invoke the script without arguments.

## Rust backend on native GTK

Run the following workstation test from the repository root. It requires
the GTK lab dependencies above, so the normal headless CI suite leaves it out.

```sh
cargo test --locked -p ghostd --lib desktop::lab::gtk_actions -- --ignored --exact --nocapture
```

The launcher hands the accessibility bus name of its own disposable app
to the Rust test executable. Rust selects Review draft and Keep editing
by role, name and verb, rechecks each target and requires evidence of the
label change or modal dismissal. While the dialog is open, only its Save
button should be available. The Python observer checks the effects again
from outside Ghost. Only the test build can use this fixture identity.

## Chromium editor

The GTK command above works independently. For the browser check use system
Python and a recent sandboxed Linux Chrome or Chromium binary (tested with
Chrome 158). The default is `/opt/google/chrome/chrome`. Set `CHROME` to an
absolute executable path for another installation. No driver, package install,
display, login or running browser is needed.

```sh
tools/desktop-access/chromium.py
```

This runs five scenarios in fresh pages. Each reads the warning, highlights
it, inserts `café 東京 ` at offset 5 in a contenteditable draft and reviews
the result. A modal interrupts the refocused editor. Both Save draft buttons
are rendered, with the background inert. Keep editing must restore focus
to the same element with the entire draft intact. Send must clear the mark
and produce exactly one request and one receipt for the edited text.

| Scenario | Additional checks |
| --- | --- |
| `accessible` | The warning text matches in the DOM and Chromium accessibility tree. |
| `canvas` | The warning is drawn only on canvas. The probe checks ink pixels, highlight and absence of the text from the accessibility tree. |
| `stale-focus` | Focus moves to Private note after selection. The stale selection fails validation. The note stays empty. |
| `destroyed-control` | A clone with the same ID replaces the editor. The old reference is disconnected. Both this case and stale focus require a fresh selection before input. |
| `delayed-receipt` | An unresolved promise holds the acknowledgement until the probe observes Pending, one request and zero receipts. Releasing it completes the original request. |

Replay one failure with the following command. A successful recovery is a pass.
Look for `selected`, `destroyed-control` with `detached` true and `ready` false,
then `reselected` before the single edit.

```sh
tools/desktop-access/chromium.py --scenario destroyed-control
```

### Reading the evidence

Stdout is one JSON object. Check the process exit code before piping it to
a formatter. Exit 0 requires `status` of `passed`. Exit 1 reports `failed`
with an error and any checkpoints reached, including for a browser startup
failure or a 30-second timeout. Browser diagnostics go to stderr. Test a
missing binary with the command below. Expect exit 2, `missing-dependency`
and no runs. Invalid command arguments also exit 2 with usage on stderr.

```sh
CHROME=/nonexistent/ghost-browser tools/desktop-access/chromium.py
```

Version 1 includes the browser version and an ordered `runs` array. Each
run identifies its scenario, counts hands-on interventions (zero for these
unattended runs) and lists `checkpoints` in observation order. Each step
includes DOM focus (control ID, `body` after removal or `null` if the page
lost focus), target identity and readiness for insertion,
draft and note, modal and Save button state, status, submitted texts and
receipt count. Its `events` are the focus changes, clicks and input events
since the previous step. All `elapsed_ms` values use the page's monotonic
clock from probe setup. Forced interruptions are scripted steps. The final
check rejects extra clicks or edits, including behind the modal.

### Isolation and limits

The launcher shares the GTK lab's environment allowlist and process-group
cleanup. It uses a private home, profile and runtime in `/tmp/ghost-chromium-*`,
disconnected bus addresses, headless rendering and inherited pipes for the
DevTools protocol. It disables background networking, blocks host resolution
and supplies [editor.html](editor.html) directly to a blank page. The page
policy blocks network requests. Its mock endpoint is an in-memory counter.
There is no HTTP server, debugging port, recipient account or live delivery.

[probe.js](probe.js) observes the page while [chromium.py](chromium.py)
uses Chromium's own pointer and text input commands. These checks establish
fixture behavior only. They do not test OCR, voice, AT-SPI, the compositor's
foreground window, Ghost's target selection or an installed Electron app.

## Electron composer

[electron.py](electron.py) measures what an Electron or Chromium app exposes
over AT-SPI for a T3-style rich composer. [electron/composer.js](electron/composer.js)
is a model-backed editor shaped like T3's Tiptap composer. It renders every
change again from its model, holds a non-editable mention chip, and sends on
Enter as T3 does. Two threads share one composer element and identical drafts.
Send reaches an in-memory endpoint that can hold its receipt.

Unpack Electron into its own empty directory and point `ELECTRON` at it.
The lab uses `--no-sandbox` because an unpacked helper is not setuid. The
page is a local file and every other request is cancelled.

```sh
mkdir /tmp/ghost-electron-35
unzip -q ~/.cache/electron/electron-v35.0.2-linux-x64.zip -d /tmp/ghost-electron-35
ELECTRON=/tmp/ghost-electron-35/electron tools/desktop-access/electron.py
tools/desktop-access/electron.py --chrome /opt/google/chrome/chrome
```

Each mode runs in its own headless Mutter session with a private bus.
`none` starts the app plainly. `env` sets `ACCESSIBILITY_ENABLED=1`. `flag` adds
`--force-renderer-accessibility`. `api` calls `app.setAccessibilitySupportEnabled(true)`.
`screen-reader` sets `org.a11y.Status.ScreenReaderEnabled` first. Use
`--mode` to pick one. Stdout is one JSON object. A run passes when every
observation matches `EXPECTED` in the script. `differences` names any change.
Exit 2 with `missing-dependency` means no Electron was given.

Measured on 2026-12-15 with Electron 35.0.2 (Chromium 134) and Chrome 158.
Both gave the same results:

| Observation | Result |
| --- | --- |
| Registers on AT-SPI | Only with `ACCESSIBILITY_ENABLED=1` or the screen reader flag. The flag and the Electron API alone show nothing after 12 s. |
| Web tree appears | 58 to 84 ms after a client asks a node for interfaces or attributes |
| Composer | `entry` with editable and multi-line, Text and Hypertext. No EditableText. A `<textarea>` has none either. |
| Composer text | One U+FFFC per paragraph. The characters are in each paragraph. |
| Mention chip | Reads as its visible text (`@notes.md`), not as one object |
| Caret and selection | Readable. Setting them on the paragraph moves the DOM selection exactly. |
| Thread switch | Same accessible path and same text. Only change events show it. |
| Send | Action `press`. A held receipt shows 1 request and 0 receipts, then exactly 1 receipt. |

The consequence for Ghost is in [electron.rs](../../crates/ghostd/src/desktop/electron.rs).
Ghost holds the draft itself and sends it through T3's own thread tools.
The visible composer is only read.

## Desktop reading, editing and decisions

Run the worker against disposable GTK and GNOME Text Editor instances. The
editor check also needs GNOME Text Editor installed. The image test generates
pixels with system Pillow and DejaVu Sans and uses English Tesseract.

```sh
cargo nextest run --workspace --run-ignored only \
  -E 'test(=desktop::lab::gtk_actions) | test(=desktop::atspi::editing::native_editing) | test(=desktop::capture::tests::native_screen_text)'
```

In desktop mode try “reading help”, “read selection”, “next sentence”,
“pause reading” and “resume reading”. Try “write this Meet Tuesday”,
“change Tuesday to Thursday”, “read it back” and “scratch that” in an
editable test document. Use “read screen” for optical text, or “what changed
on screen” for the last observed change. These require the [current helper](../../apps/desktop/gnome-shell/README.md)
and a [monitor grant](portal-chooser.md). Reserve live checks for the operator.

See [decision measurements](../../docs/design/desktop-decisions.md) for
the synthetic CPU pilot and [engine replay](engines/README.md) for the
experimental Jev and Terra comparisons.
