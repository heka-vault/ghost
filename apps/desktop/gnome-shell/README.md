# Ghost’s GNOME Shell helper

The session bus service `dev.heka.Ghost.Desktop` uses the same interface name
at `/dev/heka/Ghost/Desktop`. Each read returns one JSON string.
`Where()` keeps the [bubble placement contract](../../../docs/floating-room.md).
`Snapshot()` gives the [desktop worker](../../../docs/design/ghost-desktop-access.md)
read-only window identity and geometry. It does no screen capture or input.

## Snapshot version 1

```json
{
  "version": 1,
  "session": "da5a9959-4f8a-43dd-a734-1b1a686d43ec",
  "focus_generation": 7,
  "workspace": 2,
  "monitors": [{"frame": [0, 0, 1920, 1080], "scale": 1.5}],
  "focus": {
    "handle": "da5a9959-4f8a-43dd-a734-1b1a686d43ec/43",
    "frame": [40, 70, 960, 800],
    "monitor": 0,
    "fullscreen": false,
    "showing": true
  }
}
```

- Treat the handle as opaque. It survives ordinary focus changes during one
  enable cycle. Re-enabling the helper or restarting Shell starts a fresh
  session. Discard old targets on a new session, bus owner loss, missing
  method or unsupported version.
- Compare the session, focus generation and handle again before acting. The
  generation advances on each focus notification, even if two windows share
  a rectangle or focus returns to the original window. No focus gives
  `focus: null`. Window identity alone cannot establish which field has focus.
- `workspace` is the zero-based active workspace. `showing` means Mutter
  considers the window showing on that workspace. Another surface could still
  cover it. Both fields are null if there is no active workspace.
- Frames are `[x, y, width, height]` in logical stage pixels with signed origins.
  The focused window's monitor indexes this snapshot's monitor array. An
  unavailable monitor index, rectangle or scale is null. Re-read geometry
  before using it. Moving or rescaling a window need not change focus. The
  worker must separately establish the mapping to captured pixels.

## Window navigation

`Windows()` returns the same version 1 snapshot with additional fields. It
leaves the original two reads unchanged. Like the other methods, navigation
is available to callers on the session bus. The helper reads no titles or
window contents. It returns JSON `null` for a locked session or when Mutter
lists more than 128 windows, since a partial list could hide a dialog.

- `windows` lists logical places, each with a root `handle`, desktop entry
  `app_id` when known, workspace index, `focused`, `dialog` and a `target`
  handle. The target follows the transient chain to its leaf. Competing
  branches give a null target. The snapshot's `focus.handle` still identifies
  the actual focused window, including a focused dialog.
- `workspace_generation` advances on a switch, addition, removal or reorder.
  `display_generation` advances on monitor changes. `work_area` is the usable
  rectangle of the focused monitor, when available.
- `overlay_visible` covers both control marks and reading status.
  `overlay_generation` advances on drawing and removal, so a transient mark
  between polls invalidates optical readings. Both are outside the revision
  hash to let the helper renew its own marks.
- `revision` identifies the window observation, including its Shell session.
  Shell recomputes it immediately before acting and refuses a mismatch.

| Request | Effect to check with a new read |
| --- | --- |
| `Focus(revision, handle)` | The given root's target is focused and showing, across workspaces if necessary. |
| `Open(revision, desktopId)` | A new focused window belongs to the exact installed, visible desktop entry. Use `Focus` for existing windows. |
| `Tile(revision, side)` | The focused window occupies the `left` or `right` half of the work area. An odd extra pixel goes on the right. |
| `Move(revision, monitor)` | The focused window is on the requested zero-based monitor (D-Bus `u`). |

All other arguments are strings. A boolean reply reports acceptance only.
Layout requests leave dialogs and fullscreen windows alone. Tiling uses
frame placement and requires a resizable window. Mutter can refuse resize
while maximized. Ghost leaves the window as it was in that case.

The [worker's navigator](../../../crates/ghostd/src/desktop/windows.rs) keeps
up to 32 observed places in memory. It rechecks a result for up to two
seconds without resending the request. On uncertainty, inspect the desktop
before accepting another instruction. A missing helper, unsupported version
or new Shell session retires the old history.

## Temporary control numbers

The [overlay](../../../crates/ghostd/src/desktop/overlay.rs) uses the worker's
existing control aliases. Only decimal numbers, emphasis and rectangles reach
Shell. The app's words stay in the private spoken menu. These marks never
receive clicks or key focus. They do not open a capture session or depend on
the floating room being visible.

### Worker contract

- Call `Worker::present(id, command)` with the current control observation.
  Each worker retains one overlay and checks the ID before giving the
  command to the same AT-SPI backend that made the observation. A missing
  renderer leaves the spoken menu available.
- Read `Page.items` in order. `Show` and `Buttons` start groups of five,
  `Next` advances while `more` is true. `Describe(n)` and `Highlight(n)`
  return a single selected alias. Resolve “that” from `selected` within
  this observation. `Size(px)` clamps to 16–40. `Pin(n)` keeps one temporary
  outline across groups, listed separately in `pin`. `Undo` removes it.
  Neither command changes the application. `LastGroup` and `NoPin` leave
  the current menu intact.
- Keep the complete `View` and observation ID for the next command, including
  `perform`. Never rebuild the view from a page. On `Changed`, retire the
  observation and ask for a fresh one. Call synchronous `overlay.stop()`
  before replacing or invalidating controls, dispatching, switching to windows,
  or ending the session. It drops the renewal task and clears the pin and
  selection. Worker cancellation can still kill a stalled child directly.
- `Page.drawn` reports the numbers actually placed at that instant. Missing
  helpers, unsupported geometry, collisions and a 400 ms visual budget can
  leave some or all numbers speech-only. An invalidated display stays hidden
  until a fresh request. Never click a drawing's coordinates.

### Shell contract

`Anchor()` returns JSON with `version: 1`, the current Windows revision,
focused window PID and logical frame, or null. The worker verifies the live
accessibility tree, process identity and window size before translating
window-relative extents. A scale factor never multiplies logical pixels.
A control must fit inside the window and one display.

`ShowOverlay(revision, json)` replaces the drawing and returns a D-Bus
unsigned bit mask. Bit zero corresponds to the first requested mark.
The request fits in 2,048 characters and holds up to six marks.

```json
{"size":22,"marks":[{"number":"4","rect":[120,160,90,40],"highlight":true,"pin":false}]}
```

The drawing belongs to the caller's unique bus name. The worker rechecks
bounds every 350 ms and calls `KeepOverlay(revision)` on that connection.
A failed renewal, lost owner, focus change, scroll, window move, workspace
or monitor change, overview, session change or disable retires the drawing.
Shell expires a stalled lease after 1.5 seconds. In the accessibility stream,
window and focus signals remain global. When showing numbers the worker
tracks object signals from the observed app so Shell's own labels cannot
invalidate themselves. A different app requires a new scan.

## Reading status

`ShowStatus(text)` returns whether Shell displayed a non-interactive page of
up to 128 characters on the focused monitor. The page clears on owner loss,
overview, session change or after 60 seconds. The reader paces successive
pages and releases its connection to clear status before an optical read.

## Check without a running desktop

From the repository root run `apps/desktop/gnome-shell/check.sh`. It needs GJS,
`glib-compile-resources` and `dbus-run-session`. The script runs the extension
on a private bus with mock Shell objects, tests the reads and requests and removes its
temporary files. It does not install or enable the helper.

### Disposable Shell check on 2026-12-15

A private GNOME Shell 50 session ran the GTK lab editor on two virtual
outputs at scale 1. An instrumented copy compared Clutter's reactive pick
inside the label and the stage key focus before and after drawing. Both
stayed unchanged on each output. The pick was the Wayland surface.
The Review button's window-relative origin was (0, 177). The label moved
from (590, 496) to (2030, 389) after a fresh request on the second display.
Shell rejected the old revision and refused to renew an expired drawing.
Drawing generated 28 accessibility object events from Shell and none from
the editor. This probe called the helper directly and sent no physical input.

## GNOME 50 workstation probe

For an operator-led check, run `apps/desktop/gnome-shell/install.sh` from the
checkout as the logged-in user. Save work, sign out of Wayland and sign back in
to let Shell discover or reload the files. Then run in that graphical session:

```sh
gnome-shell --version
gnome-extensions enable ghost-desktop@heka.dev
gnome-extensions info ghost-desktop@heka.dev
gdbus call --session --dest org.freedesktop.DBus \
  --object-path /org/freedesktop/DBus \
  --method org.freedesktop.DBus.NameHasOwner dev.heka.Ghost.Desktop
gdbus call --session --dest dev.heka.Ghost.Desktop \
  --object-path /dev/heka/Ghost/Desktop --method dev.heka.Ghost.Desktop.Where
gdbus call --session --dest dev.heka.Ghost.Desktop \
  --object-path /dev/heka/Ghost/Desktop --method dev.heka.Ghost.Desktop.Snapshot
```

Expect an active extension, `(true,)` and two JSON strings. For a focus probe,
prefix the last call with `sleep 5 &&` to allow time to switch to one of two
maximized windows. Repeat with the other. Check that the handles differ,
the generation advances and the session stays the same. Move the same window
to another display and compare monitor geometry and scale.

If Shell cannot find the helper, check `gnome-extensions list --user` and
`${XDG_DATA_HOME:-$HOME/.local/share}/gnome-shell/extensions/ghost-desktop@heka.dev/`.
Check that `metadata.json`, `extension.js` and `overlay.js` are directly inside that folder.
Files alone do not demonstrate activation. Check for a pending re-login,
mismatched Shell version, disabled user extensions or a loading error with
`journalctl --user -b -o cat | grep -F ghost-desktop@heka.dev`. If only
`Where()` works, an older version may still be loaded. The floating bubble
can keep using it. Remove via `gnome-extensions uninstall ghost-desktop@heka.dev`.

## Operator checklist after worker and voice integration

Use a disposable editor with two Save buttons and a focused text field.
Keep a mock recipient and local receipt counter for any action checks.

1. Show choices, narrow to buttons, hear the next group and describe a Save.
   Confirm each Save keeps its own number. Highlight that number, change
   the size, pin it and undo. Compare the readout with the labels.
2. Type into the original field while numbers are present. Click through a
   label on a harmless control. Check the field retained focus before the
   click and exactly one underlying action ran.
3. Scroll, open a modal, switch workspaces, move across displays with
   different scales and lock. Require the old marks to disappear. Request
   the current choices again and check alignment on both displays.
4. Stop, disconnect the worker, then try with the helper unavailable.
   Check for stray actors, stale aliases and continued spoken navigation.
5. Compare Ghost-only capture with an additional external viewer under each
   floating-room sharing preference. Numeric Shell marks can be visible in a
   monitor share. The floating room still uses its existing capture detector.
   Mutter session counts alone cannot establish which stream Ghost owns.
