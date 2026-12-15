# Ghost’s GNOME Shell helper

The session bus service `dev.heka.Ghost.Desktop` uses the same interface name
at `/dev/heka/Ghost/Desktop`. Both methods take no arguments and return one JSON
string. `Where()` keeps the [bubble placement contract](../../../docs/floating-room.md).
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

## Check without a running desktop

From the repository root run `apps/desktop/gnome-shell/check.sh`. It needs GJS,
`glib-compile-resources` and `dbus-run-session`. The script runs the extension
on a private bus with mock Shell objects, tests both methods and removes its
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
