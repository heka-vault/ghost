# GNOME EIS input

`reis` 0.7.1 implements the EI sender protocol over the portal's owned socket.
The [upstream repository](https://github.com/ids1024/reis) is active (last push
2026-08-19 when checked). Its MIT license is allowed by this workspace. The
locked change adds only `reis`. Parsing a compositor keymap uses the stable
`libxkbcommon.so.0` runtime already installed on GNOME, with no libei headers
or Cargo build script.

## Integration

- Add `pub mod input;` to `crates/ghostd/src/desktop/mod.rs`. Keep the existing
  portal grant and worker channel. The input supervisor needs
  `EisInput::connect(session: portal::Session, stop: CancellationToken)
  -> Result<EisInput, pointer::Failure>` after Start. It consumes the session,
  including on failure, and uses its existing `remote_desktop()` and
  `ended()` methods. The portal implementation already exposes what EIS
  needs. Use one EIS connection per session generation and reserve Notify
  for separately opened sessions using that transport.
- At the successful `open` arm in `portal/channel.rs::serve`, retain the
  existing `Update::Active` token handoff. Run `native::announce(&session)`,
  snapshot `session.sources()`, and call `Capture::start(&session)` before
  moving the session into the supervisor, so PipeWire is taken once. Extract
  the existing body of `screen::track` after capture initialization into
  `pub(super) async fn track_capture(capture: Capture, sources:
  Vec<portal::Source>, tx: Publisher)`. Call it with the prepared capture
  and sources. The existing `track` wrapper can continue to use it for
  screen-only sessions. Keep capture and input on the same generation.
- Install `pointer::Owner::new(input.pointer_seat(Arc<PointerGuard>))` in the
  local supervisor. The guard has signature `Fn(pointer::Target, bool) ->
  bool + Send + Sync`. Read current, age-bounded Shell evidence and compare
  scene revision, window, source and pointer when required. The guard must be
  synchronous and bounded. Use `input.region(node: u32, shell_stage:
  pointer::Rect) -> Option<pointer::Region>` to build each scene.
  Resolve crop-local pixels with the existing `pointer::landmark` helper,
  which calls `Capture::project`. A source needs a unique mapping ID and
  matching logical extent. Keep region/canvas revisions across focus and
  topology changes. Re-observe the actual pointer after relative movement
  because Mutter applies acceleration. Absolute motion can also report
  subpixel rounding through Wayland.
- Keep Stop, cancellation and worker EOF on the priority path. Call the
  pointer owner's `interrupt` before other cleanup. Call `input.stop()`
  on a terminal interrupt, or cancel its token from a worker/socket lifetime
  guard. The transport watchdog is independent of that worker. Select on
  `input.ended().await` to clear pending pointer actions, overlay and capture,
  then rebuild from a new portal generation only after explicit re-arm. The
  owner consumes command IDs using the existing pointer contract.
- Route explicit `press(ExplicitKey, focused)`, `keycode(code: u32, down:
  bool, focused)`, and `type_text(value: &str, mode: TextMode, focused).await`
  only after local intent and current focus validation. Keep literal edit
  handling before generic pointer parsing. Select the text mode from verified
  input behavior for that surface. The focus function returns `bool` and is
  checked immediately before submission and between text scalars. Relative
  motion is `relative(target: pointer::Target, delta: [f64; 2], guard:
  &PointerGuard)`. Keep transport failures terminal and treat
  `Failure::Uncertain` as possible partial application.

The watchdog expires a hold at 500 ms and checks every 10 ms. The pacing
budget allows 250 charged frames per second, with a burst of 32. Key and
button releases can bypass that budget. Each submit is limited to 24 frames,
and text paces complete scalars 80 ms apart. A blocked or failed flush closes
the socket immediately. Pause, removal and session loss close the socket so
the compositor retires its virtual devices. EIS submission and the receiving
app's focus are asynchronous. A cancelled or uncertain edit can leave a
committed prefix or IM preedit.

## Text coverage

GNOME 50.1 advertises keycode input with an XKB keymap. Its EIS seat lacks
`ei_text`. Direct mode reverse-maps the current group with no modifier or
with Shift. A physical evdev keycode uses the corresponding XKB keycode
minus eight. Direct mode rejects the entire string before dispatch when
any character needs another group, AltGr, Compose or an input method and
has no supported direct mapping.

GTK Unicode mode falls back to Ctrl+Shift+U, lowercase hexadecimal digits,
and Space, one complete scalar at a time. Use it on a verified
`GtkIMContextSimple` editor. The active map must provide Shift, Control,
shifted U, Space, and the required unshifted hexadecimal digits. The
prototype verified accented Latin, an emoji and CJK there. The default
GTK input context in the headless probe inserted literal hexadecimal digits
until the fixture explicitly selected the simple IM. Chromium and Electron
need separate editor verification or a different text commit channel.

Both modes reject C0/C1 controls (including Enter, Tab and Escape), U+2028,
U+2029 and Unicode noncharacters. Rust strings already exclude surrogates.
Each command accepts 1–128 scalars and up to 1024 UTF-8 bytes. Text also
requires a neutral modifier state and no held input. Enter, Tab and Escape
have separate explicit operations.

## Disposable native probe

After the coordinator builds the library test binary, run
`tools/desktop-access/input/run.sh /absolute/path/to/ghostd-library-test-binary`.
It creates a headless Mutter session with an 800×600 virtual monitor, a private
session bus, Wayland socket, HOME and PipeWire process, then starts a GTK
fixture and runs the ignored test. The test checks the compositor PID and its
runtime directory before requesting input. It uses Mutter RemoteDesktop's
ConnectToEIS method directly so the fixture needs no portal chooser. It reports
monotonic command-to-event times and records motion, click edges, wheel
direction, key edges and text changes. The portal-facing D-Bus call and
mixed-scale/negative-origin mode still need integrated native verification.

One disposable Mutter 50.1 run using a standalone libei sender measured
0.40 ms to absolute motion, 5.31 ms to relative motion, 1.47/1.59 ms to click
down/up, 0.27 ms to a wheel event, and 0.74–5.98 ms from each key sequence
to its text change. The fixture ended with `aé🙂中文`. Those measurements
cover the compositor and GTK fixture. Measure the Rust sender and the
recognition-to-event path in separate runs.
