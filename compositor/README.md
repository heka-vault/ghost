# Ghost seat for disposable sessions

The default is SwayFX 0.6.1 with SceneFX 0.5 and wlroots 0.20.2,
using GLES2 on a Mesa render node. Dracula is the desktop theme.
`GHOST_BASE=sway` builds Sway 1.11 with wlroots 0.19.2 and pixman.
The following instructions build the disposable headless/Wayland lab. It has no DRM, logind or physical input
backend. Keep it off the login screen. The patches and the local C
files form one ABI. Never load a distribution wlroots into this Sway.

## Run the paired lab

On the Ubuntu 26.04 amd64 development host use the prerequisites of the
[earlier lab](../tools/desktop-access/stack/README.md), Xwayland, IBus GI,
ibus-daemon, the GTK IBus modules, GLib, Cairo, Pango and XCB development
headers, Meson, Ninja, libdrm, libevdev, json-c and PCRE2. The native
fixture driver needs system Python Pillow and Tesseract with English data. X11 verification also needs xprop. The following
adds the missing tools to a temporary prefix on that host. It assumes a
trusted, already cached Electron archive. All commands start at the repo
root. The build downloads the pinned source archives, checks SHA-256 before
unpacking, applies the patches without fuzz, then removes the source trees.

```bash
set -eu
p=$(mktemp -d)
trap 'rm -rf "$p"' EXIT
(
    cd "$p"
    apt download libgbm-dev libgbm1 libegl-dev libgles-dev meson ninja-build libinput-dev python3-gi-cairo python3-cairo \
        libdrm-dev libjson-c-dev libpcre2-dev libevdev-dev libudev-dev \
        libxcb-icccm4-dev libxcb-ewmh-dev libxcb-ewmh2 libxcb-composite0-dev \
        libxcb-res0-dev libxcb-xfixes0-dev libxcb-shape0-dev libxcb-render0-dev \
        libxcb-res0 libxcb-composite0 grim xterm libutempter0 foot libfcft4t64 libutf8proc3
    for a in *.deb; do dpkg-deb -x "$a" .; done
    sed -i "s|^prefix=/usr$|prefix=$p/usr|" usr/lib/x86_64-linux-gnu/pkgconfig/*.pc
    unzip -q ~/.cache/electron/*/electron-v44.4.2-linux-x64.zip -d electron
)
(
    export PATH="$p/usr/bin:$PATH" PYTHONPATH="$p/usr/lib/python3/dist-packages"
    export LD_LIBRARY_PATH="$p/usr/lib/x86_64-linux-gnu" LIBRARY_PATH="$p/usr/lib/x86_64-linux-gnu"
    export PKG_CONFIG_PATH="$p/usr/lib/x86_64-linux-gnu/pkgconfig"
    export C_INCLUDE_PATH="$p/usr/include/json-c:/usr/include/xcb:$p/usr/include"
    compositor/build "$p" --lab
)
compositor/session --x-ime "$p" /usr/bin/python3 -IBu \
    "$PWD/tools/desktop-access/stack/seat.py" "$p" --lab
compositor/session "$p" /usr/bin/python3 -IBu "$PWD/tools/desktop-access/stack/recovery.py"
/usr/bin/python3 -IB tools/desktop-access/day/native/run.py "$p"
```

Only the **lab build** exposes screencopy and xdg-output for the independent
grim oracle. It also enables four fixed output mutations for recovery.py.
Skip recovery.py and omit both `--lab` arguments for normal isolation. The launcher
creates its own HOME, runtime directory, displays and application profiles.
The Electron fixture disables its sandbox on generated local content only.
The optional X input method runs on a private disposable IBus daemon.
The separate ibus-x11 process alone loads xim-locale.so to initialize
LC_CTYPE before Xlib starts. It exports no hooks and clears LD_PRELOAD. Set
`GTK_IM_MODULE=ibus GDK_BACKEND=x11 XMODIFIERS=@im=ibus` only for those
X clients. For native Ozone use `--enable-wayland-ime --wayland-text-input-version=3`.
The field must be focused and actually enable text input. The IM has no
application plugin, clipboard access, paste chord or hex fallback.

To run a different owner, use `compositor/session PREFIX /absolute/owner args...`.
`--keep-env NAME` (repeatable) passes one variable through to the owner only.
Use `--nested` before PREFIX only from a disposable Wayland parent. The owner
gets the new WAYLAND_DISPLAY and DISPLAY. Mark all four owner descriptors
close-on-exec before launching any app. An ordinary owner exit ends the fixture.
On a fatal signal the launcher waits for revocation and restarts the same
owner executable once with GHOST_REPLACEMENT=1. The launcher alone holds
the peer of compositor FD 85. It passes four new endpoints via SCM_RIGHTS.
The replacement must discard old work, attach, reconcile HEARTBEAT and
inspect a fresh committed scene. After a new local voice grant only, call
Client::reauthorize(&image) and acquire a new image. AUTHORIZE (16) changes
epoch. The session ends on a second crash. No action is replayed by Sway.

For latency alone pass --speed after the seat.py prefix argument. For
an unpaced headless ceiling add --immediate before the session prefix.
That mode omits simulated scanout waits and can consume a full core during
animation. Normal runs keep output pacing. Use --x-only with --x-ime for
just the X11 GTK and xterm clients. No speed or X11 trial needs lab globals.

## Private protocol v2

[protocol.h](protocol.h) defines the little-endian Linux records. The owner
inherits four private FDs per process. There is no listening socket or
public Ghost global.
Sway IPC is disabled and privileged Wayland globals are filtered. The
launcher consumes a 128-byte display-name greeting before passing control
to the owner. There is one outstanding request and one reply at a time.

| FD | Owner endpoint | Semantics |
|---|---|---|
| 80 | Unix seqpacket | Nine 64-bit request words and four 16-bit box words (80 bytes) followed by up to 4,000 bytes for TEXT or DRAW. Reply has 12 words and up to 128 surface records in scene traversal order, bottom to top. |
| 81 | Unix seqpacket | Nonblocking producer. FRAME, PRESENT and REMOVED are 32 words each. Join feedback by output and commit, including failed presentation. |
| 82 | nonblocking eventfd | Write a native u64 one for Stop independently of control or frame queues. HEARTBEAT returns cancellation generation, last submitted serial and uncertain release status. |
| 83 | read-only memfd | Four sparse 36 MiB slots followed by four optional plain slots. Each begins with an 8-byte sequence, then XRGB8888 or ARGB8888 rows, then a separate ARGB cursor at SPRITE. |
| 84 | compositor and optional X bridge only | Private seqpacket carrying XID, monotonic deadline and literal. Never passed to Ghost or apps. |
| 85 | compositor and launcher only | Revocation acknowledgment and replacement descriptors. |

A FRAME with commit zero is an early clean sample while display submission
is pending. It has no matching PRESENT. The compositor accepts only unheld
absolute motion from this image among input operations. Wait for a new
nonzero commit for presses, typing, drags and reauthorization. FRAME words
26–28 (zero based) contain the most recent scene damage, composition start
and export completion in monotonic ns. Damage can predate a requested sample.
These words keep their original feedback meanings on PRESENT.

A frame records global sequence, monotonic ns, output identity, logical
origin, buffer dimensions, scale in thousandths, Wayland transform, stride,
DRM format, buffer damage extents, pointer in thousandths of a logical unit,
hotspot and sprite dimensions. Read the same nonzero sequence before and
after copying pixels and sprite. Discard overwritten slots. Every successful
export is a full baseline. Reset incremental evidence on sequence gaps,
changed skip count, removal or generation change. FX reads back the composed texture before publishing. The client only reads CPU pixels.

SAMPLE schedules new frames. INSPECT checks an exact frame and returns
opaque surface identities, commit serials, logical bounds, visible region
extents, actual hit, pointer focus and keyboard destination. Extents may
contain holes. Sway hit testing is authoritative. MARK takes buffer x,y and
replaces one red square. DRAW (15) replaces the entire list for one output
in one request. CLEAR removes all drawings. Each of 1–64 strokes starts
with four bytes (brush, point count, number, label byte length), then
1–128 little-endian u16 x,y pairs in buffer pixels and literal UTF-8.
Unused fields are zero. Brush 1 draws a badge (one point, number 1–255),
2 a rectangle between corners, 3 a circle from center to rim, 4 an arrow
from tail to tip, 5 ink through at least two points, 6 a label (one point,
1–255 bytes), 7 the Ghost cursor and its recent path oldest first.
The owner supplies the trail from observed positions. No interpolation
or pointer injection follows from a drawing. Use
`Client::draw(&image, &[Drawing::Number([100, 100], 1)])` or `Client::hide()`.
The green dot indicates observation.
Presentation copies the clean swapchain into a separate buffer on every
repaint and damages the whole presented output. Cursor-only movement can
therefore be observed even when no client repaints.

For input, echo the observed output, sequence, epoch and generation. Send
a strictly increasing permit, consumed even on refusal. The named export
need not be the newest ("Fresh evidence" below). Word 8 binds the input to the surface the request resolved to,
and the box words give its target in buffer pixels of the output (v2,
"Bound input" below). MOVE takes buffer pixels, RELATIVE logical deltas, BUTTON and KEY
Linux codes and a down bit, CLICK and TAP a single code, WHEEL and AXIS
an orientation (0 vertical, 1 horizontal) and signed steps or continuous
delta. Zero ends a continuous axis. TEXT appends literal bytes to the header.
The seat checks again on its event loop. Send a new permit after hover.
HEARTBEAT at least every 200 ms while active. Expiry is 500 ms, counted
from the last request processed. It revokes the seat only while Ghost
holds a key, a button, an axis or a drag, and never with a request waiting
in the queue: a loop held up by a slow render is not a dead owner, and
with nothing held there is nothing to release (16 December).

Status 0 means submitted, 1 changed, 2 unavailable, 3 uncertain. Inspect
the application after submission. A late reply retires its request, never
the connection: the compositor answers every request once, in order, so
the client drops each owed reply before sending again and reports the
late request as uncertain. A reply that does not parse, or a peer that
hangs up, ends the connection.
Never replay on timeout, on uncertain release or after reconnect. A release
can finish a drop. Already queued events cannot be withdrawn. The X bridge
checks X focus and a 50 ms deadline, but cannot prove IM context ownership.
All accepted X submissions return uncertain. Restrict them to synthetic
fields. Protected inputs are reported, never typed into, and their pixels
are never read or sent ("Bound input"); production confinement is not
claimed.

The Rust client consumes the four FDs with `desktop::compositor::attach`.
Run its synchronous channel on the dedicated supervisor thread. Keep
`Stop` on the independent local cancellation path. Read `Observer::receive`
on the capture thread. Inspect and verify a fresh image before giving
`Permit::arm` to the sole action owner. The adapter implements
`pointer::Seat` and `textinput::Keyboard`. The in-memory capture and overlay
implementations in this branch are concrete GNOME types. The private client
exposes `Image`, `Client::draw`, `Client::mark` and `Client::hide` directly.
Integrating them requires a worker backend selection and a shared frame/overlay interface.

## Bound input (protocol v2, 16 December)

Every input names the surface it resolved to, and the compositor checks
it in the same permit as the input, on its own event loop, and refuses
(status 1, nothing delivered) rather than redirect:

- TEXT, KEY and TAP need `surface` equal to the keyboard destination
  (INSPECT word 5). Zero is refused. In the first real scenario run
  "Write a launch note in the Typefully draft" typed into the Gmail reply
  that had focus; now the worker resolves the named window, brings it to
  the front, and the text can reach only its surface.
- BUTTON, CLICK, WHEEL and AXIS need `surface` equal to the hit and the
  pointer focus. A press (CLICK, BUTTON down) also needs the pointer
  inside `box`.
- MOVE with a nonzero `surface` moves only when that surface is at the
  destination. DRAG and SCAN bind to their own surface word.

The epoch is the scene's structure: which surfaces, where, stacked how,
keyboard and pointer focus, grabs and the outputs, and the window list
without titles. A client's commit (a caret blink, a repaint answering a
plain view) and the pointer's own motion no longer move it; the binding,
the hit and the target's damage are checked with every input instead.
Pending damage refuses a pointer input only where it overlaps `box` (any
damage when the box is empty), and never refuses TEXT, KEY or TAP, which
go to the keyboard destination by identity.

PAIRED with output zero pairs every output in one request: the next
committed frame of each carries its plain twin (one pending pair per
output slot).

FIELDS (26) checks an exact export like INSPECT and answers one 112-byte
record per surface in INSPECT's order: surface, flags (1 an enabled text
input, 2 a protected input: purpose password or PIN, hint hidden text or
sensitive data, 4 a password manager by application identity), purpose,
hint, buffer scale in thousandths, a reserved word, visible extents
(global logical left, top, right, bottom) and the editor's cursor
rectangle (global logical x, y, width, height). The plain slot of every
paired frame carries the flagged records of that frame at `FIELDS_AT`
(`GEOMETRY + 64 * 80`): a count word, then the records, under the same
sequence as the pixels. Ghost masks those rectangles before OCR and never
sends them to a decision engine
([perception/protect.rs](../crates/ghostd/src/desktop/perception/protect.rs)
adds what the protocol cannot say: rows of bullets and fields of labels
naming a secret).

## Ghost on the seat (joined 15 December)

The launcher marks its owner with `GHOST_SEAT=1`. `ghostd` adopts 80–83
first thing in `main` (`compositor::adopt`, close-on-exec, the marker
removed), keeps its own copy of the Stop eventfd for the coordinator, and
starts `ghostd --desktop-worker --seat` with one copy of the four
descriptors placed at 80–83 of the child and nothing else inherited
(`Worker::start_seat`). The worker attaches (`worker/desk.rs`), feeds the
clean exports into `Capture::from_seat` and the evidence recorder, and is
the sole action owner. The coordinator's seat loop
(`coordinator/desk.rs`) hears partial words, asks Jev, and sends one
`seat::Request` at a time. Stop writes the eventfd from the coordinator
before anything else. Each channel's permit counter starts at the
monotonic clock, so a replacement worker is above every permit before it.
A reply has 2 s at first and twice the slowest reply seen after (at most
6 s); a later one retires that request only (`wire::Channel`). A worker
whose connection ended exits after its reply, and the owner starts the
next one on new endpoints from the session supervisor ("Renewal" below),
never on a copy of the old connection. A refusal with nothing sent
(`Changed`, as while a caret's damage is pending) is armed again on a
newer export within 600 ms. The proof is
`tools/desktop-access/e2e/run.sh` ([results](../docs/benchmarks/2026-12-15-end-to-end.md)).

## Fresh evidence (16 December)

The VM round of 16 December refused clicks, typing, tiling and launching
as "the screen changed" on a still screen: an input had to name the
output's newest export, under 100 ms old, so any repaint between the look
and the press (Ghost's own pair requests every 150 ms, a caret elsewhere,
a software renderer's slow frames) refused it. Each output now keeps its
last 16 exports and the damage that reached the output since each
(`exports` in ghost.c: the frame's buffer damage and the ring's pending
damage, unioned into every earlier record before anything can fail). An
input, INSPECT, FIELDS, WINDOWS, LIST_MARKS or WORK_AREA may name any of
them while the epoch and generation hold; a pointer input also needs no
damage inside its box since that export (any damage with an empty box),
and TEXT, KEY and TAP go by identity as before. A record is trusted for
10 s at most. OVERLAY_RENDER still needs the exact presented frame. A frame
rendered without an export forgets the output's records.

## Renewal (descriptor ABI 2, 16 December)

The owner also gets a seqpacket line to the session supervisor at 84,
named by `GHOST_SEAT_RENEWAL=84`. Before starting a replacement worker the
owner shuts its control socket down (Sway revokes the seat and says `D`
on FD 85) and sends `N` with its Stop eventfd. The supervisor builds new
control, frames and pixel endpoints around that same eventfd, hands Sway
its ends with `R`, and answers `R` with the owner's four, or `F`. Every
Stop handle the owner gave out still reaches Sway. Sway withdraws its
input grant on a reconnect, so the new worker reconciles HEARTBEAT and
sends AUTHORIZE on a committed export; it starts only for the operator's
own spoken request. `compositor/session`, `session.d/try` and the
packaged `install/launch.py` serve the line. `ghostd desktop-session-abi`
prints 2 and the packaged supervisor refuses any other answer with a
sentence in the session log. An owner without the line (an older
launcher) falls back to copying the adopted descriptors.

## Live desktop model (17 December)

Ghost never starts from a blank canvas: the compositor tells it what the
desktop is. [world.inc](world.inc) keeps a digest of the window list
(WINDOWS' records with titles and app ids), every output's geometry,
scale, usable area and full-screen window, the focused output, the
keyboard destination and that surface's FIELDS flags. It checks the digest
on the loop's next turn after every render, every control request, every
focus or grab change and every output layout change, and every 250 ms for
titles and app ids, which change without a signal Sway exposes. When the
digest changes it sends a 256-byte WORLD_CHANGED notice (type 4, word 2 the
new serial) on the frame line. A notice the line could not take is sent
again on the next check.

WORLD (31) answers all of it with no export guard: information for the
model, never a binding for input. The tail is a 64-byte head (serial,
keyboard, field, field flags, outputs, windows, focused output), one
128-byte record per output (id, x, y, width, height, scale in thousandths,
transform, the usable area, the full-screen surface and a 32-byte name),
then WINDOWS' 320-byte records. The Rust side is `Client::world` and
`compositor::WorldSignal` ([world.rs](../crates/ghostd/src/desktop/compositor/world.rs));
`Observer::receive` consumes the notices so the capture thread never sees
them. The seat worker's `desktop-world` thread turns each answer into
`world::Desktop` and pushes it to the coordinator
([docs/benchmarks/2026-12-17-desktop-model.md](../docs/benchmarks/2026-12-17-desktop-model.md)).

The head's last word says what the person sees of Ghost's own lists:
bits 0–15 the find highlights on screen, 16–31 the application list's rows
(zero when hidden), 32–47 its page and 48–63 its pages. Find highlights
never outlive what they marked. Ghost's own scroll, wheel or drag on that
output clears them in the same turn as the input, before the reply says
it was sent, and so does a window operation (on every output). Content
damage that crosses a highlight in a frame clears it too; damage over the
whole output is a repaint and does not.

WINDOW (18) and LAUNCH (19) are bound by identity, like TEXT, KEY and TAP:
pending damage never refuses them, since a window operation names its
window and a launch touches nothing on screen. The epoch and generation
still do. They may also name no export at all (output and sequence zero)
with the epoch of a WORLD answer: the window is resolved on the model and
acted on with no frame wait, and any change to the scene's structure
since that answer refuses it (`Client::window_on`, `Client::launch_on`).

## The application list (17 December)

LAUNCHER (32) shows the numbered application list over every window on
the output in the header, or the focused one when it is zero: `a` the
page, `b` the number of pages, the literal the names in number order, one
per line ending `\n`, a leading 0x01 marking a running application. An
empty literal hides it. It is drawn in Dracula colours by
[drawing.c](drawing.c), never in the plain view, and takes no permit
since it sends no input. "Show me my applications" and "open the finder"
show it; "open number 7", "next page" and an application's name act on it
(`seat::Request::Apps`, `world::OpenTarget::Listed`).

`ghost-open` opens a folder (LOCAL_FILE with a directory) in the default
file manager, and a web address in any default browser, Firefox and the
Chromium family with their own new-window switches. APP_URI (launch mode
5) opens an http(s) address in a named desktop entry, the literal being
the desktop id, a newline and the address: the person's browser role.

## Named shortcuts (17 December)

CHORD (33) presses one shortcut as one operation: the modifiers in `b`
(1 Ctrl, 2 Shift, 4 Alt, 8 Super) down, the key `a` (a Linux key code)
tapped, the modifiers up, in one turn of the loop, so Ghost never leaves
a modifier held and Stop has nothing to release. It is bound like KEY:
`surface` must be the keyboard destination, visible on the output in the
header. Like WINDOW it may name a WORLD answer's epoch with sequence zero,
but it names the destination's output. Which keys a shortcut is in each
kind of application is Ghost's own table
([keys.rs](../crates/ghostd/src/desktop/world/keys.rs)).

## The field holds exactly this (17 December)

FIELD_MATCHES (34) proves that a text field holds exactly some text without
the text leaving Sway. Ghost sends the field's surface in `surface` and
the SHA-256 of the expected UTF-8 text as a 32-byte literal; Sway hashes
the surrounding text the client reported over text-input-v3 and answers
in the reply's `hit` word (`count` stays zero): 1 equal, 2 not equal, 0 unknown. Unknown covers a surface that
is not the keyboard destination, no enabled text input, a protected
purpose (password, PIN), hint (hidden, sensitive) or application, a
composition in progress (Ghost's own COMPOSE pre-edit or an input
method's, not yet committed)
and a client that reports no surrounding text. The bound is the protocol's: a
client sends at most 4000 bytes around the cursor, so a longer document
compares not equal and is proved another way (the saved file). Equal is
never a guess. No guard and no permit: it is information, like WORLD.

TEXT, KEY, TAP and CHORD need their keyboard destination visible on the
named output, not wholly inside it: GTK's file dialog is larger than an
800×600 output, and a person names a file in it all the same.

## Slow-machine lab

A `--lab` build reads `GHOST_LAB_REPLY_DELAY_MS` (the loop sleeps that
long before each control request, as a busy loop would) and
`GHOST_LAB_FRAME_DELAY_MS` (once per frame cycle, on the first output's
displayed frame, holding Sway's loop as a slow renderer does) once at
start.
`compositor/session` passes them, `LIBGL_ALWAYS_SOFTWARE` and
`GALLIUM_DRIVER` to Sway. The packaged build ignores them. The lab tests
`slow_compositor_lab` and `killed_worker_lab`
([session_lab.rs](../crates/ghostd/src/desktop/seat/session_lab.rs)) run
on them; results in
[2026-12-16-session-robustness.md](../docs/benchmarks/2026-12-16-session-robustness.md).

## Worker integration contract

The coordinator adds `pub mod compositor;` in the desktop module. No new
Rust dependency is needed. Select the backend in worker/server.rs at the
existing portal branch, before dropping the screen publisher. Keep the
same request routing, Stop and single action owner. Never forward the
four FDs through the worker command protocol. At process initialization
consume the inherited descriptors with
`compositor::attach([OwnedFd; 4]) -> io::Result<Connection>`. The capture
thread calls `Observer::receive(&self) -> io::Result<Update>`. Retire
observations on Removed, Superseded, disconnect or discontinuity.

The following are proposed extraction points in shared files.

* In capture/mod.rs keep the existing Observation and Frame accessors.
  Move the GNOME Scene/Screen internals behind backend-specific evidence.
  Provide `observe(&self, node: u32) -> Option<Observation>`,
  `nodes(&self) -> Vec<u32>`, `closed(&self) -> bool`,
  `wait(&self, seen: u64, limit: Duration) -> u64`, `refresh(&self)`,
  `async latest(&self, node: u32) -> Option<Arc<Frame>>` and
  `async project(&self, frame: &Arc<Frame>, pixel: [u32; 2]) -> Option<Point>`.
  Keep the exact image stamp privately alongside a tightly packed BGRx
  or BGRA crop, cursor, damage, generation and producer time. The output
  id must fit u32. Stamp::region rejects unsupported mappings. Keep
  presentation feedback separate and invalidate cached OCR with the
  same identity checks used by screen.rs.
* In overlay.rs keep grouping, numbering and pin state. Replace the final
  Shell call with a renderer accepting the visible choices, page and
  current image identity. The seat adapter maps those to
  `Client::draw(&mut self, image: &Image, list: &[Drawing<'_>]) -> Result<(), pointer::Failure>`
  and `Client::hide(&mut self) -> Result<(), pointer::Failure>`.
  Hide on stop and observation replacement. Never silently truncate
  choice numbers above 255 or claim an unsupported label size.
* The supervisor calls `Client::inspect(&mut self, image: &Image) -> Result<Receipt, pointer::Failure>`
  and verifies the destination, epoch and observed pixels before
  `Permit::arm(&self, image: &Image)` for each input. Recheck after hover.
  Keep the channel off the async voice loop. Use `Stop::signal(&self) -> io::Result<()>`
  independently, and `Client::heartbeat(&mut self) -> io::Result<Receipt>`
  for reconciliation. On replacement, `Client::reauthorize(&mut self, image: &Image) -> Result<(), pointer::Failure>`
  belongs only to the local supervisor after a fresh grant. No classifier
  or page content can supply that grant.

## Floating desktop and private requests 17–24

With the lab prefix above, run the five desktop scenarios together.

```bash
/usr/bin/python3 -IB tools/desktop-access/day/native/run.py "$p" desktop
```

The normal session starts floating. The panel shows the voice launcher,
window counts and output name. Placement uses the output's exclusive area, including Waybar's
42 logical pixels. The synthetic lab panel reserves its actual 28 pixels. The older, short tiled test canvas is explicit with `--fixtures`.
The new driver uses `--demo` to restrict GIO to a disposable desktop
catalog with a synthetic URL handler and text viewer. It requires the lab
grim oracle. No browser profile or network service is used. The build
also requires gio-unix-2.0 development files for the small launcher.

All eight operations use the original request header. WINDOWS and
LIST_MARKS use the INSPECT guard. Their successful replies have a normal
96-byte header with zero stack count and a variable tail ending at the
seqpacket boundary. Every other new operation consumes exactly one fresh
permit, including each drag step and scroll. Keep observers and Stop
independent. A submitted operation still needs new evidence.

| Op | Header arguments a, b | Payload and result |
|---|---|---|
| 17 WINDOWS | 0, 0 | Up to 64 window_info records of 320 bytes. ID zero describes an output. Active floating windows follow in bottom-to-top order. Hidden windows have output zero. Names are NUL-terminated UTF-8 prefixes. |
| 18 WINDOW | placement enum, surface ID or zero for keyboard focus | One u64 containing the second surface for SWAP or PAIR, output ID for SEND_TO (zero requires a unique other output), otherwise zero. PAIR puts the first window left. RESTORE uses the current workspace. |
| 19 LAUNCH | launch enum, 0 | Literal desktop ID, HTTP(S) URL or absolute regular file path. GIO opens desktop entries and resolves defaults in a helper. Firefox and Chromium-family browser flags select window or tab. |
| 20 ANCHOR | surface ID, style 0 coral or 1 blue | Replace the anchored display list in surface-local logical pixels. Brushes 8 and 9 are underline and outline. Brush 10 takes the subject rectangle and a multiline literal. It places the panel right or left and omits it if neither fits. |
| 21 LIST_MARKS | surface ID, 0 | Header word 11 carries style and the tail contains the original strokes. Empty if absent. Edit and resubmit with ANCHOR. CLEAR removes all layers. |
| 22 FIND | first number 1–255, 0 | Replace one output's highlights with up to 32 match_box records (u16 x, y, width, height in clean buffer pixels). Empty clears that output. |
| 23 DRAG | press 1, glide 2 or release 3, surface ID | Only glide carries a u16 x,y pair. Check hit, keyboard and pointer focus on every step. Glide checks the destination hit too. |
| 24 SCAN | surface ID, signed steps | Vertical wheel guarded by the current pointer hit and focus. Use negative steps to return and verify each previous viewport. |
| 30 OVERLAY_RENDER | surface ID, 0 for counts or 1 for counts and label rectangle | Two u64 payload words give the layer and painted stroke counts. With b=1, reply header words 4, 5, 6 and 10 carry x, y, width and height of the last painted label for the requested surface. The rectangle is clipped to the output and given in buffer pixels. Zero width or height means there is no painted label. |

FIELDS bits 8 and 16 report whether the focused, unprotected text input
supplies text-input-v3 surrounding text, and whether that snapshot is
nonempty. Missing support is unknown. Protected surfaces never set either
bit. FIELDS includes neither the text nor its length.

The Rust adapter reuses the existing perception index. On the capture
side project the clean buffer into the full, unrotated Frame, run
`Index::update` and pass its verified lines to `Search::page` in reading
order. Keep one Search per output. Compare pixels again before arming
`show_matches`. The search retains text, rectangles, output and page
locally and removes only a matching suffix/prefix of adjacent pages.
Missing overlap, changed generation and overflow fail closed. Stop
scrolling at an unchanged viewport. On return to the first matching
page check the saved pixels before showing its numbers. Keep the owner
heartbeat going during OCR. The native driver supplies its own Tesseract
reader and independently checks presented marks using grim.

For a drag, first move to the source, then recheck pixels, surface and
pointer. Arm each step separately. On abandonment signal Stop, reconcile
the heartbeat and verify the destination. The compositor tries to return
the pointer to the source if the same surface still owns it. Release can
still commit a drop. Never infer cancellation from button-up or retry an
uncertain result.

### Verified window, pointer and annotation operations

The following extend protocol v2. Existing request and reply layouts and
placement values are kept.

| Op | Arguments | Effect or reply tail |
|---|---|---|
| 18 WINDOW | placement 15 or 16, surface ID | Enter or leave workspace fullscreen. The window occupies the whole output in fullscreen, including the panel area. Placement 7 continues to fill the usable area. |
| 23 DRAG | press or drop, surface ID | The optional two-u16 buffer pixel is the exact point required for this press or drop. The checked path stays on the same surface. |
| 24 SCAN | surface ID, signed detents | A header surface binding and rectangle, when provided, require the wheel to land within that viewport. |
| 27 WORK_AREA | 0, 0 | Four signed words (global logical x, y, width, height) and the fullscreen surface ID of the stamped output. A zero ID means no fullscreen surface. |
| 28 HIDE_DRAWING | 0, 0 | Remove the transient drawing, which carries speech feedback. |
| 29 MARKS_CLEAR | 0, 0 | Remove anchored annotations and search highlights under a current permit. |
| 30 OVERLAY_RENDER | anchor surface ID or zero, 0 | Two words carrying the number of annotation layers and the number of visible strokes painted for that anchor on the exact committed output frame. Zero asks for the layer count alone. |

The worker's typed requests live in the seat. The coordinator passes window
names from the operator and uses the current view to ground pointer locations.

| Request family | Seat request | Fresh evidence |
|---|---|---|
| Tile, raise or move a window to the other monitor | `ManageWindow(Place(target, placement))` | Exact usable-area geometry for tiling, focus and stacking for raising, and the same surface inside the destination output's logical bounds for a move. |
| Put two windows side by side | `ManageWindow(Pair(left, right))` or `PairVisible` | Both original surfaces in their exact non-overlapping halves. The two-window shorthand requires two visible windows on the focused output. |
| Enter or leave fullscreen | `ManageWindow(Fullscreen(target, enabled))` | Fullscreen layer membership and full output bounds on entry. |
| Close a window | `ManageWindow(Close(target))` | The bound surface disappears and its peers still exist. Exact names or application aliases identify named closes. |
| Move or reorder a visible item | `ActionView(target)`, then `Drag(DragAction)` with observed buffer-pixel points, optional hold time, subject label and expected new region or relative order | The exact label relocates and the requested placement holds. Stop releases Ghost's button, cancels a Wayland data drag when Ghost owns its grab, and invalidates the pending phases. |
| Scroll through a long view | `ActionView(target)`, then `Scroll(ScrollPage)` with region, point, direction and the app's wheel detents per page | A settled view reports one moved page or zero observed motion. Acquire another view before sending another page. |
| Add or clear screen marks | `Annotate(Add(target, marks))` or `Annotate(Clear)` | A fresh composed frame reports the anchored strokes, or the absence of annotation layers on every output. The plain export samples before the overlay. |

`WindowTarget::Focused` resolves “this” against the current keyboard focus.
`Referenced` uses the last successfully acted-on window from this seat
generation. `Named` resolves a unique window by its spoken title or application
name. `ActionView` reports the surface origin and output scale for converting
buffer pixels to logical annotation coordinates. Pointer views are consumed
once and the worker checks the observed pixels before arming input.

Run the worker action lab against a private SwayFX lab build:

```sh
GHOST_ACTIONS_PREFIX=PREFIX cargo test -p ghostd --lib checked_actions_in_compositor_stack -- --ignored --nocapture
```

## SwayFX lab

SwayFX requires a working Mesa render node. It has
no physical input or KMS backend in this build. Use fresh prefixes.

```bash
compositor/build "$p" --lab
```

Run the same seat, recovery and native commands above, including the
separate `desktop` trial. The launcher reads the build's `bin/ghost-base`
file and enables effects for the FX lab. `GHOST_NO_EFFECTS=1` omits
the effects file for a renderer control. The two scene libraries share
symbol names, so always use the matching private libraries and check
that SceneFX loads first. See the [study](../docs/research/swayfx.md)
for results, the [theme](themes/dracula/README.md) for licensing and
the desktop activation contract.

For the dressed demo build with `compositor/session.d/build` instead.
Unpack the shell programs and their missing libraries under the same
prefix, including Waybar, Mako, Fuzzel, swaybg, Font Awesome, Foot and
grim. The service allowlist checks actual executable paths. A symlink
to a different prefix will fail. The demo also needs system Chrome,
GNOME Text Editor, Nautilus and notify-send. The default Python is
Ubuntu's system Python. From the checkout, supply a new output directory.

```bash
compositor/session.d/build "$p" --lab
demo="$PWD/tools/desktop-access/stack/desktop/showcase.py"
compositor/session --showcase "$p" /usr/bin/python3 -IBu "$demo" "$p/stills"
compositor/session --showcase "$p" /usr/bin/python3 -IBu "$demo" "$p/film" --movie
ffmpeg -framerate 8 -i "$p/film/frame%03d.png" -c:v libx264 -threads 3 \
    -crf 16 -pix_fmt yuv420p -movflags +faststart -map_metadata -1 "$p/desktop.mp4"
```

The stills test compares a clean window corner to grim before adding a
badge and checks that the clean crop stays unchanged. The movie contains 288 frames.
Keep output private until every frame has been checked for identifying
text. This is a separate harness from the older nested demonstration.

## Same-frame inspection

On FX, send PAIRED (25) with the output and current generation. This
schedules a single pair on that output; output zero schedules one on every
output. Keep consuming FRAME messages until a nonzero
commit on that output has word 31 in 1…65. Use a bounded deadline and
discard a superseded pair. Regular samples and early motion do not pay
for the second render. It replays the current SceneFX list to a separate
buffer, preserving application alpha, occlusion and source rectangles,
without compositor rounding, blur, shadow, cursor, or Ghost marks.
This cannot reconstruct pixels an application never drew or opaque
occluded content. Treat text behind glass as a lead. Reveal the target
and recheck both hit and focus with fresh evidence before any input.

Read slot `frame[6]` and slot `frame[6] + 4` at the same stride. Check
both sequence words against `frame[2]` before and after copying. The plain
slot has `frame[31] - 1` records at byte offset `4096*2160*4 + 8 + 256*256*4`.
Each is ten little-endian 64-bit words, unsigned surface ID then signed
content x, y, width, height, outer radius, left, top, right and bottom
shadow extents. Coordinates are global logical pixels for floating windows
on the requested output. Join by the same ID as WINDOWS. A shadow is
measured from the outer window, not the content. An unchanged 320-byte
WINDOWS record gives the outer rectangle. See
[paired.py](../tools/desktop-access/stack/desktop/paired.py).

```bash
compositor/session --showcase "$p" /usr/bin/python3 -IBu \
    "$PWD/tools/desktop-access/stack/desktop/edges.py" "$p/edges"
compositor/session --x-ime "$p" /usr/bin/python3 -IBu \
    "$PWD/tools/desktop-access/stack/seat.py" "$p" --distribution --lab
```

The lab-only decoration probe (101) exercises the pointer handler on
a server title without allowing a surface click. It returns uncertain.
Verify the result through WINDOWS. The installed build excludes it.

## Live text (17 December)

COMPOSE (35) shows the words still settling in the focused field as an
input method's pre-edit and commits each settled stretch once
([compose.inc](compose.inc), protocol.h). `a` is OPEN, SHOW or CANCEL; it
is bound like TEXT to the keyboard destination and, after OPEN, to a token
for that editor, which dies with the editor's disable or destroy or when
another editor takes the keyboard. It names no export, only the generation
of a WORLD answer. SHOW puts a deletion before the cursor (surrounding text
only), a commit and the new pre-edit in one `done`. Stop clears the
pre-edit before revoking the seat. X clients and protected fields are
refused. `ghost_composing(in)` says whether Ghost's pre-edit is in an editor.
CHECK answers whether the text before the editor's cursor, as it last
reported it, ends with a literal Ghost supplies. The comparison is made in
Sway, and the text never leaves it. A correction of committed text commits
nothing after a deletion until CHECK has seen it take effect
(`seat::correct`).
Rust: `Client::compose_open`, `compose_show`, `compose_cancel`, `compose_check`; the seat's
`Request::Compose`. Results and the per-application behaviour:
[docs/benchmarks/2026-12-17-live-text.md](../docs/benchmarks/2026-12-17-live-text.md).
