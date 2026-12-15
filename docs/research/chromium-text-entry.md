# Verified keyboard entry in Chromium on Wayland

15 December 2026 · [Desktop access](../adr/0082-local-desktop-access-by-voice.md) · Ubuntu 26.04, Mutter 50.1

**Use the granted keyboard and observe the field.** A real key event reaches even the
model-backed composer. No app extension, clipboard write or debugger is needed
for delivery. Screen verification worked on large, fully visible English text
in a calibrated field. It failed on emoji. Keep unknown fields blocked and
keep the draft after uncertain delivery. This experiment does **not** establish
general unattended editing on arbitrary websites.

## Reproduce offline

Use the system Python with GI (GDK Wayland, GTK 4, IBus, AT-SPI, GStreamer),
Pillow, Mutter, XWayland, PipeWire, WirePlumber, gst-plugin-pipewire,
Tesseract with English, ibus-daemon and the unpacked Electron from the
[composer lab](../../tools/desktop-access/README.md). From the repository root, run

```sh
export ELECTRON=/tmp/ghost-electron-35/electron
probe=tools/desktop-access/textinput/probe.py
/usr/bin/python3 -IB "$probe" {chrome,electron,electron-x,gtk}-codes-screen
/usr/bin/python3 -IB "$probe" {chrome,electron,electron-x}-guarded-codes-screen
/usr/bin/python3 -IB "$probe" {chrome,electron,electron-x}-screen
/usr/bin/python3 -IB "$probe" chrome electron electron-x gtk
/usr/bin/python3 -IB "$probe" {chrome,electron,electron-x,gtk}-ibus
```

Each case starts a new headless 1280×720 Mutter display, temporary HOME,
private D-Bus session, PipeWire daemon and WirePlumber policy profile without
hardware monitors. The desktop portal front end is disabled in this bus.
The probe exercises Mutter's RemoteDesktop and ScreenCast session methods
directly. Portal consent, token restoration, EIS delivery and GNOME Shell
input-source switching require separate checks. No system input setting is
changed. The Firefox and GTK EditableText path remains available.

Chrome defaults to /opt/google/chrome/chrome. CHROME can name another
absolute executable. I also ran the cached Playwright chromium-1254
chrome-linux64 binary via a temporary wrapper adding --no-sandbox for the
offline fixture, as in the unpacked Electron lab. Both reported 158 via
navigator.userAgent. Electron 35.0.2 reported Chromium 134.0.6998.88.
The existing [fixture](../../tools/desktop-access/electron/composer.html)
runs locally, with the password control from the [web form](../../tools/desktop-access/web/form.html).
Chrome's inherited debugging pipe and Electron's stdin fixture protocol set
up known cases and supply independent ground truth. Neither injects the
keyboard actions. No listening port. In screen cases the probe never queries
AT-SPI. It compares pixels against predicted text and caret. The oracle is
printed separately. A zero exit means the experiment ran. Inspect each
`uncertain` line and the final oracle before counting successes.

## Measurements

Each cell describes a fixture observation, not a population error rate.
Chrome and the cached 158 binary agreed. The GTK column is a GTK 4 Entry.

| Route or check | Chrome 158 Wayland | Electron Wayland | Electron XWayland | GTK Wayland |
|---|---|---|---|---|
| Keycodes, visible English text | exact start, append, change | same | same | start exact after calibration, append read with extra bar |
| Ctrl+Shift+U, release, hex, Space | 東 and 🙂 | same | same | literal 6771 and space in keysym test |
| Latin-1 é, Unicode keysyms for é, 東, 🙂 on US layout | all dropped | same | same | same |
| AT-SPI select then type new over old | DOM correct, selection read wrong | same | same | correct range and value |
| AT-SPI whole value and caret after typing mixed scripts | exact | exact | exact | consistent with expected value |
| IBus commit 試🙂 | unchanged | unchanged | inserted | inserted |
| IBus surrounding and delete(-1,1) | empty, no effect | same | same | text available, removed only 🙂 |
| IBus CLEAR preedit, blur | no effect | no effect | draft persisted, Ctrl+Z removed draft | absent from buffer before and after blur |
| Mutter clipboard offer, Ctrl+V, re-offer prior text | 日本🙂 pasted | same | same | same |
| Ctrl+Z after paste | prior value | prior value | prior value | also removed preceding space |
| Browser DOM insertText primitive | 字🙂 | 字🙂 via fixture only | same | inapplicable |
| Password | password text, refused | same | same | IBus purpose 8 on blur into password |

### Keys and evidence

- A cold virtual keyboard lost the first character in the initial unpaced
  runs. The lab tapped Shift once on its private display and spaced edges
  15 ms apart. Those changes were tested together. Do not send a speculative
  warm-up key on a real seat. Require the session to be ready and verify
  the first write. Acknowledged but missing characters are uncertain.
- The keycode probe uses US evdev positions. Production must resolve the
  active keymap. The portal API offers keycodes and keysyms, no caller-supplied
  temporary keymap. Mutter's registry exposed zwp_text_input_manager_v3
  (client side), neither zwp_input_method_manager_v2 nor
  zwp_virtual_keyboard_manager_v1. Changing the desktop layout would affect
  other clients. The hex chord requires a proven input context. A site can
  intercept it. Never guess, never terminate with Enter.
- In the three Chrome/Electron keycode runs, Tesseract matched **9/9**
  English images and **0/3** emoji images. Keysym runs gave the same
  result. The oracle showed 🙂, OCR returned © and the grid check failed.
  The caret was a one-pixel blinking column at x=236, 362, 346 and 378.
  The last position corresponds to 24 cells, while the buffer has 23 scalars.
  GTK's two-pixel fading caret sometimes survived max-compositing as a
  trailing bar. Stop on this mismatch. The fixture's cyan outline is a
  known crop locator, never a trusted indicator of identity or safety.
- With accessibility activated separately, A🙂東old! counted seven scalars.
  Setting caret 3 produced DOM offset 4. AddSelection(3,6) selected DOM
  [4,7) correctly but GetSelection reported [2,5), inconsistent even with
  the reported caret 6. GTK returned [3,6). Reject an existing selection.
  Do not compensate by a guessed offset. AT-SPI Text is useful additional
  evidence for Unicode if available and consistent. Never reconcile a
  mismatch by typing again.
- The separate rich composer trial inserted friday after Tuesday, moved
  left six, erased seven and preserved the mention and punctuation.
  All four browser configurations returned `Meet on friday. ￼` and zero
  requests. That directly tests delivery. The plain-field adapter refuses
  embedded objects. A reused composer needs a pinned thread identity too.
- **33/33 screen checks passed** in the guarded keycode cases, eleven each
  for installed Chrome and the two Electron backends. The screen oracle
  started at `Meet on Tuesday`, caret 15. The probe predicted the complete
  value and scalar caret after inserting friday, moving left six, each of
  seven Backspaces and moving right six. The final reading was
  `Meet on friday`, caret 14. No selection API was involved. This is
  stronger evidence than the shorter Shift+Left replacement trial. The
  experiment used the Python equivalent of the keyboard sequence, not
  the integrated Rust worker.

### Why the other routes rank lower

The private daemon accepted a dynamically registered IBus engine and
switched from xkb:us::eng to ghostlab and back in every engine case.
This was a **global** switch under bare Mutter with GTK_IM_MODULE=ibus.
It does not preserve another app's active source during dictation or
guarantee restoration after a crash or a concurrent user switch. The
engine had an apparent focus context even where commits did nothing.
GTK's reported surrounding cursor stayed at 7 after moving to 3 until
the first commit, then correctly reported scalar 5. Electron XWayland
persisted the partial word on blur despite CLEAR. GTK never exposed it
in the committed buffer. The probe did not establish whether the GTK
underline painted or the Shell-managed input source would switch.
Keep partial dictation inside Ghost. Never send a probe character to
learn a live field's capabilities.

Mutter's clipboard transfer via SelectionWrite worked with a synthetic
text-only owner. The experiment re-offered a known previous string.
This cannot restore a departed owner, rich formats, selection history
or a concurrent copy. Clipboard changes remain explicit Copy only.

The fixture ran document.execCommand("insertText") on a selected
textarea to test the editing primitive available to a content script.
A browser extension and native messaging host were not installed.
They need permissions, frame/document identity, and a separate review
of model-backed editors. They do not cover ordinary Electron clients.
WebDriver BiDi requires an automation session. Neither it nor a standing
debugger belongs in the operator path. No app or T3 changes are proposed.

## Integration contract

Add `pub mod textinput;` in desktop/mod.rs. No new Rust dependency or
wire variant. Keep the existing local Stop, literal edit parser and
Request::Edit. In worker/server.rs route Native::edit **before**
self.connect() so screen-only operation does not require AT-SPI.
Select one route at the outset. Keep one history per owner and route
Undo/ReadBack to its original target. Invalidate on owner loss. Preserve
the existing AT-SPI path for known EditableText editors. Do not fall
through to another writer after dispatch, even for a lost response.

```rust
use crate::desktop::textinput;

return textinput::run(
    &mut self.history, &mut keyboard, &mut evidence, &target,
    verified_hex_context, command, &cancel,
).await;
```

The worker must supply the following objects.

1. Pin edit::Target **before** the command, including session, window,
   modal, field and document generation. Use role 61 or 79 only for known
   public editable text. For visual identity, the existing Node is just
   an equality key. Use a separate synthetic namespace and opaque identity,
   never a visible label or location alone. Never send that key to AT-SPI.
   The same visible field can serve two different threads. Block unknown
   identity or protection even if the crop looks like a text field.
2. Implement `textinput::Evidence::read(&mut self, target: &edit::Target)
   -> Result<edit::Snapshot, edit::Outcome>` asynchronously. Require current
   focus, no selection, no composition, no masking, no scroll, clipping,
   overlay or hidden text. Check protection **before** reading any crop
   or accessible value. For calibrated single-line dark-on-light monospace
   text call `textinput::screen::Grid { width, height, origin, advance }
   .read(&a, &b).await` on two fresh tightly packed grayscale field crops
   from opposite caret phases. The result is Option<(Zeroizing<String>,
   usize)>. The fixture used origin 2 and advance 15.64 px at 26 px font.
   Recheck the scene and field after OCR. Never infer an empty value from
   missing OCR. Preserve an epoch across unchanged observations, bump on
   field changes and invalidate on blur. A disagreement with optional Text
   evidence blocks. In a separate known plain field with reliable Text,
   reuse the state, attributes and composition checks in atspi/editing.rs
   with Text alone and require a matching screen anchor. Do not loosen
   the existing EditableText writer. Unsupported Unicode or ambiguous
   screen-only text must keep the draft. Enabling hex requires tested
   context **and** reliable Unicode readback.
3. Implement the three keyboard methods on an exclusive session lease.
   With the current sibling EIS interface, extend input::ExplicitKey and
   its keysym match with `Left => 0xff51`, `Right => 0xff53` and
   `Backspace => 0xff08`. Map only these three variants. The adapter
   below assumes complete down/up batches, the EIS text lease that retires
   on partial dispatch, and a synchronous fresh focus and Stop check.
   Use the same verified_hex_context flag for mode selection and run.

```rust
struct Keys<'a> {
    eis: &'a input::EisInput,
    focused: &'a dyn Fn() -> bool,
    mode: input::TextMode, // Direct or, only after calibration, GtkUnicode
    uncertain: bool, // initially false
}

impl textinput::Keyboard for Keys<'_> {
    async fn type_text(&mut self, literal: &str) -> bool {
        self.uncertain = true;
        self.uncertain = self.eis.type_text(literal, self.mode, self.focused).await.is_err();
        !self.uncertain
    }
    async fn press(&mut self, key: textinput::Key) -> bool {
        let key = match key {
            textinput::Key::Left => input::ExplicitKey::Left,
            textinput::Key::Right => input::ExplicitKey::Right,
            textinput::Key::Backspace => input::ExplicitKey::Backspace,
        };
        self.uncertain = self.eis.press(key, self.focused).is_err();
        !self.uncertain
    }
    fn release_all(&mut self) {
        if self.uncertain { self.eis.stop(); }
    }
}
```

The keymap planner must support shifted punctuation and uppercase, or
decline before dispatch. Check that the sibling implementation resolves
them on the chosen layout. Wire the owner Stop token to the session too.
Every completed batch above has already released its keys. Retire the
session on any Uncertain outcome. For optical edits use a separate
deadline in worker/mod.rs, e.g. `.submit(Request::Edit(command),
Duration::from_secs(21))` around the adapter's 20 s cap. The current
3 s perform deadline cannot cover repeated blink pairs. Keep Stop
independent and do not extend unrelated action deadlines.

The adapter accepts at most 128 scalar input characters and a 256-scalar
intermediate field, with a restrictive one-arrow-per-scalar repertoire.
No tabs, newlines, arbitrary combining sequences, bidi, selection or
embedded objects. It uses History's insert-first correction and verified
inverse for Undo. It checks the predicted whole field and caret after
motion, each ASCII run, each Unicode scalar and every Backspace. A
mismatch stops immediately. It cannot roll back a partial edit. A seat
focus race between observation and dispatch remains possible.

## Workstation checks still required

- Run the integrated worker tests, then a private test page through the
  actual portal and EIS seat. Check first key, punctuation, capitals,
  keyboard groups, held modifiers, repeated arrows and Stop mid-composition.
- Check native Shell-managed IME, real app shortcuts, emoji, mixed scripts,
  unmounted editors, zoom, proportional fonts, wrapping, scrolling, dark
  mode, disabled blink, password and PIN refusal, and focus loss mid-edit.
- Confirm elapsed time against the edit deadline, no sends, no changes to
  clipboard or input sources and deliberate recovery after uncertain edits.
  Use synthetic drafts and test destinations. No real conversation is a
  probe target.
