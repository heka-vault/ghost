# Spoken words to real input

`run.sh /absolute/path/to/ghostd-library-test-binary` starts a private GNOME
Shell (headless, 800×600 virtual monitor, its own session bus, HOME, Wayland
socket and PipeWire), installs Ghost's helper extension there, opens
[fixture.py](fixture.py) with accessibility off (`GTK_A11Y=none`,
`NO_AT_BRIDGE=1`), and runs the ignored test
`desktop::coordinator::native::spoken_click_and_write_reach_the_app_without_accessibility`.
It never touches the operator's session.

The test gives the coordinator's own router the words a person would say.
`navigate` sends them through the same `Controls` path as in production.
The worker's `desktop::hands::Hands` handles them over:

- an EIS connection from Mutter's RemoteDesktop session, opened directly,
  because a headless Shell has no portal chooser;
- a PipeWire capture of that session's monitor;
- Tesseract readings of the frames (`screen::track_capture`);
- Ghost's Shell helper (`Windows`, `Where`).

The socket between coordinator and worker is not in this path. Its framing
and request matching are unit tested.

The fixture logs every click and every change to its entry. The test passes
only when:

- `write this hello world` says "Edited." and the entry reads exactly
  `Noteshello world`;
- `click Save draft` produced exactly one click, on Save draft;
- the grid commands moved the pointer where the grid said.

## Sandbox setup, and why

- Hot corners are off in the private settings. The pointer starts at (0, 0),
  inside GNOME's hot-corner barriers, and Mutter then applies only one axis
  of the first absolute motion. There it landed at (0, 300) or (399, 0)
  instead of (399, 300). The owner reports that as "That moved", as it should.
  On the workstation, a spoken move that starts in the hot corner can fail
  the same way, once.
- A fresh Shell can open in the overview. The test focuses the fixture
  through the helper's own `Focus` method, as "switch to" would.
- A headless Shell has no physical keyboard. GTK enables its text input,
  which the Shell reports as the focused field, only after a typed
  character reaches it. A lone Shift or Right does not. The fixture starts
  as `Note`, and setup types its `s`. A letter is used because Tesseract
  drops a trailing colon, and the caret then can't be placed.

## Measured (five consecutive runs, 2026-12-15)

| Step | Time |
|---|---|
| First reading of the fixture after capture starts | about 1.3 s |
| `write this hello world`, from words to verified text | 2.2 to 2.3 s, of which 0.9 s is the 80 ms per-scalar pacing |
| `click Save draft`, from words to press (move verified first) | 89 to 104 ms |
| `show grid` / `cell five` | 1 to 2 ms / 19 to 29 ms |

All five runs passed. Before the settled-caret wait was added, one run in
three said "The edit may be incomplete" while the field was in fact
complete. That was the right answer for evidence it couldn't trust.

## What this found

- **The overview.** The Shell still reported the focused window as showing,
  at its normal frame, while the screen showed it as an overview thumbnail.
  So OCR coordinates from the overview projected onto the window's real
  geometry. The overview's search box also counted as the focused text input.
  The helper now reports a window as not showing while the overview is open,
  and `Where` reports `overview`. Capture's projection, the pointer scene and
  the text field check all refuse on either signal.
- **Password fields without accessibility.** The helper reports the focused
  client's declared text-input purpose and hints, never the text. Screen
  typing takes only free-form, alpha, URL, email and name fields with no
  private, hidden-text or multiline hint.

## Unicode entry: what is true

The two probes disagree only on which program handles Ctrl+Shift+U. The
compositor and EIS just deliver keys. The receiving toolkit's input method
turns Ctrl+Shift+U, hex digits and Space into one character, or doesn't:

- GTK with `GtkIMContextSimple` (`GTK_IM_MODULE=gtk-im-context-simple`, as
  in the input probe) composes it: accented Latin, emoji and CJK.
- GTK with its default Wayland input method, which goes through
  text-input-v3 to the Shell and IBus, inserted the digits literally in both
  headless probes. No IBus was running there. On a workstation where IBus
  runs, IBus's own Ctrl+Shift+U may compose instead. That is unverified.
- Chromium and Electron handle the chord themselves. 東 and 🙂 arrived on
  Wayland and on XWayland.

So hex entry is a property of each editor, not of the seat. Ghost keeps
Unicode off (`textinput::run(.., unicode: false, ..)`, `TextMode::Direct`)
until one editor's hex entry has been verified and its Unicode can be read
back reliably. Text that needs it stays a draft. Tesseract also misreads
emoji (0 of 3 in the text-entry probe), so optical evidence can't verify
them either.
