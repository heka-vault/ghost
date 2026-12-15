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
- `revision` identifies the complete observation, including its Shell session.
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

## Check without a running desktop

From the repository root run `apps/desktop/gnome-shell/check.sh`. It needs GJS,
`glib-compile-resources` and `dbus-run-session`. The script runs the extension
on a private bus with mock Shell objects, tests the reads and requests and removes its
temporary files. It does not install or enable the helper.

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
Both `metadata.json` and `extension.js` must be directly inside that folder.
Files alone do not demonstrate activation. Check for a pending re-login,
mismatched Shell version, disabled user extensions or a loading error with
`journalctl --user -b -o cat | grep -F ghost-desktop@heka.dev`. If only
`Where()` works, an older version may still be loaded. The floating bubble
can keep using it. Remove via `gnome-extensions uninstall ghost-desktop@heka.dev`.
