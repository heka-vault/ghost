# GNOME desktop grant trial

For the operator, after the desktop worker and setup controls are connected.
Use a disposable GNOME 50 Wayland login with two outputs, the test build's
installed Ghost desktop entry, an empty test vault and a synthetic editor
window. Arrange an independent way to cancel, unlock and quit. A monitor
grant now starts local capture and optical text recognition when the current
Shell helper and English Tesseract are available. Keep all content synthetic.
Leave input dispatch, model calls and recording off. The headless GTK smoke
test cannot exercise this chooser.

## Worker integration

1. At desktop mode startup, call `Worker::start_native` with the daemon's
   vault, `Mode::Startup` and the usual worker deadlines. Reserve `Mode::Setup`
   for explicit setup or repair. The worker is usable after its main socket
   handshake. Watch `Worker::grants()` for the separate permission result.
   A locked vault gives `Ended(Vault)`. No saved grant gives
   `Ended(NeedsSetup)` without contacting the portal.
2. The worker uses a second inherited socket on file descriptor 1. Keep
   console output off in the child. Before the owner takes a saved token,
   the worker checks the GNOME screen shield and the portal versions.
   D-Bus calls have a ten second budget. GNOME may take up to fifteen
   minutes to answer Start. Keep AT-SPI, help and Stop responsive.
3. The owner retires `GHOST_DESKTOP_PORTAL` before handing it to the worker.
   Only a successful start can provide a replacement. The owner saves that
   on the blocking pool and reports whether it succeeded in `Status::Active`.
   Interruption, no replacement or a failed save may require fresh setup.
   Keep the F9 typing grant independent. Neither secret belongs in status,
   logs, arguments, environment or public IPC.
4. Report keyboard, pointer, usable screen and granted source count separately.
   A nonzero count with screen off means the remote failed. For the worker,
   `sources()` gives session-local node IDs and optional mapping metadata,
   `take_pipewire()` transfers the descriptor once and `remote_desktop()`
   provides the same connection, unique destination and session handle for
   input. Recheck mappings before any action.
5. On Stop, call `Worker::cancel()`. Always await `shutdown()` before
   replacing the worker. The session watches GNOME ScreenShield,
   Session.Closed and service loss. An ended grant retires capabilities.
   Frame and input consumers must release held input, close
   transferred descriptors and discard targets and cached frames on loss.
   Reconnect after unlock or recovery with a new generation. Never replay
   an action. Leave a refusal or failed restore for explicit repair.

## Operator steps

Repeat the chooser steps using Orca and the configured switch or keyboard
navigation. Record any assistance or unavailable choice. Record only the
build, GNOME and portal versions, action, chooser count, capability flags,
source count, whether a replacement was saved, end reason and recovery time.
Do not copy tokens, D-Bus traces, screen content or window names.

1. Start desktop access with no saved grant. Expect setup guidance and no
   chooser. Request setup. Check GNOME identifies Ghost and focus reaches
   the choices without a second Ghost prompt. Deny, then repeat and dismiss
   the chooser. Each attempt should end with no active indicator, no retry
   and working help. Also try Stop with the chooser still open.
2. Request setup again. Choose one test window or monitor and decline input
   where offered. Compare the reported flags and count with the actual
   selection. Repeat with both monitors and pointer and keyboard enabled.
   Confirm a usable remote, two distinct nodes and only granted devices.
   Record combinations the installed chooser cannot offer. A monitor grant
   alone does not prove that the worker received a usable image.
   With the current helper, say “read screen” on each monitor with the
   fixture focused. Change a label and ask “what changed on screen”.
   Check that Ghost skips its own status and marks, retires stale text on
   focus changes and offers a way forward for a window-only grant. Verify
   the floating room stays available for Ghost’s own capture. Add a second
   test viewer and check the normal sharing preference takes effect.
3. Allow remembering the grant where offered. Quit and start desktop access
   twice. Check the indicator disappears between sessions. Each successful
   restore should save the returned replacement. Record any renewed chooser.
   Without persistence, expect setup guidance at the next start. Check F9's
   permission state remains unchanged without typing.
4. Stop sharing from GNOME. Check capabilities clear and the worker offers
   recovery without prompting repeatedly. Revoke the disposable grant or
   remove a selected test source while Ghost is closed. Start again. GNOME
   may prompt once on the stale token. Dismiss and verify another startup
   needs explicit setup. Repair and grant again.
5. Lock during setup and again while active. Confirm the session retires,
   nothing reconnects on the lock screen and unlock does not restore an
   old action. Repeat with the test owner exiting. Check the indicator
   clears. Use the fake suite for portal service loss.
6. Quit the test build, revoke its disposable grants and end the test login.
   Report any stuck indicator, unexpected prompt or independent intervention
   required before calling this a successful trial.
