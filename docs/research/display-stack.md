# Which Linux seat should Ghost own?

15 December 2026 · [Reproduce the probes](../../tools/desktop-access/stack/README.md) · [Session design](../design/ghost-display-stack.md)

**Build the primary seat inside a wlroots compositor, starting with Sway.
Keep GNOME for compatibility.** A Ghost render hook sampled white below
a red label and the independently captured output showed red. It reached
GTK in 31.40 ms p95 from a redraw request, including the decision. A
normal Sway overlay and a GNOME Shell actor both appeared in capture.
The hook buys a place to separate rendering and validate the last input
against the scene. The evidence for a faster keyboard is weak. No stack
proved universal text delivery, crash-proof input or a complete voice day.

[Skydive](https://openai.com/index/meet-skydive/) demonstrates watching,
clicking, typing, drawing and accepting spoken changes of direction.
Use those behaviors as the target. The measurements below are local
Linux fixture results. No Mac timing or comparison of model quality is
implied.

## Paired measurements

Ubuntu 26.04.1 amd64, Mutter and GNOME Shell 50.1, Sway 1.11 with
wlroots 0.19.2 pixman, Xvfb 21.1.22 and Openbox 3.6.1. Private HOME,
bus, displays, application profiles and policy-only PipeWire where needed.
The Shell test directs system-bus requests to its disposable bus. No
real microphone, desktop, account, accessibility oracle or hosted service.
Run one stack at a time on a shared workstation. Results are small warm
samples with scheduler noise.

[lab.py](../../tools/desktop-access/stack/lab.py) adapts the earlier
[see.py](../../tools/desktop-access/research/see.py) GTK4 field and
fullscreen marker. Alternate white and black, sample the center, move
to (600,300) or (200,300) accordingly, require exact client motion
before changing again. First output 800×600 at 1×. Five warmups then
30 paired cycles per row. Monotonic ms, nearest-rank **p50 / p95**.
Capture starts at CSS change and ends at the matching pixel. Motion
starts there and ends at GTK's event callback. Whole uses the two outer
timestamps. Release starts at a synthetic local Stop edge with one
acknowledged button down and ends when GTK receives button up, 30 trials.
It measures the final cleanup event only. No speech, inference, queued
gesture cancellation, scanout or application completion is timed.

| Path | Capture | Motion | Whole | Release | Missing or failed |
|---|---:|---:|---:|---:|---|
| GNOME portal | — | — | — | — | RemoteDesktop CreateSession returned Request.Response **2** on the private Shell bus. No session handle, chooser or restored grant measured |
| Mutter direct, GStreamer, Notify | 35.51 / 52.45 | 13.62 / 14.75 | 49.19 / 65.94 | 0.34 / 0.44 | Hidden cursor by default |
| Mutter plus SPA cursor stream | 37.06 / 54.41 | 11.66 / 12.75 | 49.03 / 66.60 | 0.29 / 0.48 | Metadata stream alone timed out waiting for a pixel |
| Shell screenshot + Clutter motion | 24.99 / 30.28 | 6.61 / 12.64 | 32.49 / 34.55 | 0.26 / 0.83 | 2×2 PNG crop only. Buttons, typing and second output use Mutter direct |
| XComposite + XDamage + XTest | 19.12 / 19.98 | 13.25 / 14.45 | 32.75 / 33.19 | 0.12 / 0.97 | One X screen, redirected app only |
| Sway grim + virtual pointer | 78.63 / 79.06 | 0.74 / 0.78 | 79.37 / 79.84 | 0.07 / 0.67 | A new grim process and PPM copy per poll, including startup |
| Ghost in Sway's output commit | 15.88 / 30.28 | 1.11 / 2.89 | 18.38 / 31.40 | 0.62 / 1.03 | Headless full redraw only. Release uses the virtual pointer |
| VKMS + uinput in KVM | — | — | — | — | Kernel path only, no GTK or compositor. See separate timing below |

The hook cut whole-path p95 by 34.54 ms relative to direct Mutter and
48.44 ms relative to the grim loop in these trials. Only 3.15 ms separated
it from the tiny Shell crop. This does not rank persistent screencopy,
DMA-BUF or real monitors. Motion even favored the external Sway client.
Ghost's concurrent EIS work in `crates/ghostd/src/desktop/input/` reports
0.3–6 ms per event in disposable Mutter. Its event boundary differs from
the visible GTK callback here. No demonstrated win over EIS submission.
The added reason to move is control over capture and dispatch ordering.

## What arrived

The string was **café😀中**. Each pass means exact UTF-8 through a synthetic
clipboard offer and seat Ctrl+V, checked at GTK Entry, Chrome stable
158.0.8127.107 textarea and Electron 44.4.2 input. A debugging pipe and
Electron's local page script only set up fields and read results. No app
API entered the tested string. Browser GPU disabled. The unpacked
Electron fixture ran without its sandbox on generated local content.

| Session | GTK / Chrome / Electron paste | Direct typing without paste | Second output | Cursor readback | Ink in observation |
|---|---|---|---|---|---|
| Mutter direct | pass / pass / pass | Direct keysyms lost 中 and 😀 | 3/3 | SPA position 35/35 including warmup with extra stream | Shell marker visible in monitor stream |
| Shell + Mutter | pass / pass / pass | Same keyboard route | 3/3 | global.get_pointer showed prior position immediately after enqueue | Red at center |
| Xvfb | pass / pass / pass | No direct Unicode trial | Unavailable | XFixes and XI2 agreed, 35/35 | Root red, redirected app black |
| Sway | pass / pass / pass | wtype exact in GTK, U+F600 in Chrome and Electron instead of U+1F600 | 3/3 | Client motion only | All 400 red pixels visible |
| Ghost hook | pass / pass / pass | Same wtype failure | 3/3 via virtual pointer | Internal cursor assertion plus GTK | Clean 255, output ff0000 |
| Portal / VM | — | — | — | — | No usable app session |

The second monitor was 1600×1200 at 2×, logical origin (800,0).
GTK reported exactly (200,100), (400,300), (600,500) there. Mutter
took stream-local physical coordinates and the virtual pointer used the
1600×600 logical layout. Only the first monitor was timed. Rotation,
fractional scales and mid-action hotplug remain open.

* **Keymap lifetime matters.** A temporary virtual device alone left the
  headless GTK field empty. After a transient wtype keyboard disappeared,
  Electron 41.3.0 and 44.4.2 both exited **-11** before the oracle. A
  Wayland trace showed keyboard enter and modifiers without a preceding
  keymap. Keeping a US keyboard and reactivating it with a fixture-only
  Shift pair before launching the next client fixed both. Both then
  pasted correctly and both corrupted the emoji on direct append. Never
  use speculative Shift events for recovery on a real seat.
* **No universal text shortcut.** The companion Chromium entry study
  found Ctrl+Shift+U, release, hex and Space delivered 東 and 🙂 in
  Chrome and Electron. This lab reran the existing EIS probe with libei
  1.5.0. Direct Mutter keysyms produced only a. EIS keycodes and GTK
  hex produced a中😀. Its separate 60-cycle motion test used direct
  Notify and measured 13.22 / 16.63 ms after match. Sway avoided an IM
  sequence in GTK only. A paste is one chord but requires clipboard and
  destination cooperation. The test does not preserve a real clipboard.
* **Stop and recovery.** A user-space voice listener can run independently
  of app key grabs on all stacks. None of these probes used audio. Each
  tested app exited before the next launch, and Sway survived the earlier
  Electron crashes. No trial killed an owner mid-drag, proved all modifier
  releases, restarted the compositor or measured an overloaded voice Stop.

## What the system grants

**GNOME.** The [portal](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.RemoteDesktop.html)
can issue a replacement restore token after consent. First use, revocation,
lost grants and partial grants can require intervention. Response 2 means
failure here, with no established cause. This test did not reach Start.
Direct [RemoteDesktop](https://github.com/GNOME/mutter/blob/50.1/data/dbus-interfaces/org.gnome.Mutter.RemoteDesktop.xml)
and [ScreenCast](https://github.com/GNOME/mutter/blob/50.1/data/dbus-interfaces/org.gnome.Mutter.ScreenCast.xml)
sessions and the enabled extension needed zero clicks in the private
sessions. Those are version-specific trusted interfaces. Shell still
shows sharing state. A persistent, policy-approved unattended grant in
the real login remains unproved. Shell can query Meta window actors,
stack, geometry, focus and workspace. A later external press can race
a popup. The extension's 12 ms timer, screenshot and PNG decode are
a lab shortcut with main-thread cost.

[spa.c](../../tools/desktop-access/stack/spa.c) requested cursor, damage
and header metadata with Mutter cursor-mode 2. It saw 77 valid cursor
updates, zero nonempty images and zero measured image damage or image
PTS records. The first chunks had size 0 and flag 1. A second recording
of the same monitor with hidden cursor provided the pixels. Matching
cursor confirmation took **12.69 / 28.03 ms** from decision, checked
after GTK motion, so this is an upper bound on arrival. The two streams
have no proven frame identity. The red non-reactive Shell mark appeared
as ff0000 in PipeWire. A click-through actor alone cannot guarantee
clean capture.

**X11.** Ubuntu 26.04.1 here offered xserver-xorg-core
2:21.1.22-1ubuntu1.3 and Openbox. Xorg core was absent. GNOME Shell
50.1 offered no Xorg session, apt had no candidate for
gnome-session-xsession or ubuntu-session-xsession, and the only installed
login entry was Wayland ubuntu.desktop. Xwayland 24.1.10 covers X clients
only. A separate X desktop is practical. X authority gave prompt-free
input and observation to connected clients, with much weaker isolation.
The probe checked Openbox's _NET_CLIENT_LIST_STACKING, XI2 master position,
XFixes cursor and an override-redirect window with empty input shape.
Named pixmaps avoid the mark but reveal covered content. Reconstructing
the visible desktop must account for stacking, clipping, popups, opacity
and compositor effects. EWMH workspace and active-window properties need
a cooperating WM.

GTK4 X11 and both Ozone X11 clients still launched and accepted the test
string. xterm 407 delivered the exact bytes to a raw PTY with a configured
Ctrl+Shift+V binding. A separate Ptyxis 50.1 standalone reader timed out
after four seconds waiting for its ready file even with the private bus
activation environment updated. Cause unknown. Do not infer general
terminal compatibility. Budget loss of GNOME integration, real per-output
scaling and Wayland-only apps. No battery, GPU or throughput penalty was
measured. Xvfb cannot settle those costs.

**Sway.** The local Wayland socket exposed virtual devices, screencopy,
foreign-toplevel and layer-shell with no chooser. wlrctl listed the GTK
toplevel and moved from x=400 to 401. A GTK3 overlay with keyboard mode
none kept GTK4 active. grim saw the entire square. Foreign-toplevel
alone lacks authoritative hit testing, full stacking and pointer position.
Sway IPC can augment it, with another privilege boundary. The
[hook](../../tools/desktop-access/stack/hook.c) interposes only for
headless research, reads a pixman buffer before commit and calls the
focused seat inside that process. It assumes fullscreen identity mapping.
It writes red into the same buffer after sampling in a separate test.
Full redraws prevent residue here. Partial damage needs separate clean
and marked targets. No physical presentation proof, GPU synchronization,
complete frame accounting or policy enforcement is claimed.

**Below the server.** An isolated 7.0.0-44 KVM guest loaded VKMS, wrote
alternating center pixels through fb0, read them through the mapped
active GETFB2 handle at 1024×768 and sent ±400 relative motion through
a new uinput device. Thirty warm pixel-read-complete to matching evdev
reads took **1.189 / 2.212 microseconds**. This excludes redraw,
composition, libinput and app scheduling. The guest owned the display.
Real [KMS](https://docs.kernel.org/gpu/drm-kms.html) access needs suitable
master or privileged rights for handles, readable buffers or supported
writeback. Planes, cursor, protected surfaces, modifiers and direct scanout
defeat assumptions of one readable desktop. [uinput](https://docs.kernel.org/input/uinput.html)
needs device access and seat assignment. A standing grant is powerful
across sessions. Neither supplies windows, Unicode commits, overlay
exclusion or an atomic target check. No host device was used for this test.

## Open implementations checked

Source review of [Freefall 328d4ec](https://github.com/colonelpanic8/freefall/tree/328d4ecef4f530710a118eaa458852b2a309725d)
only. No private service, account or hosted execution. Its
[Linux dispatch](https://github.com/colonelpanic8/freefall/blob/328d4ecef4f530710a118eaa458852b2a309725d/src/backend/linux.rs)
and [capture](https://github.com/colonelpanic8/freefall/blob/328d4ecef4f530710a118eaa458852b2a309725d/src/backend/capture.rs)
make different tradeoffs per compositor.

| Backend | What Freefall implements | Gap for Ghost |
|---|---|---|
| GNOME and KDE | [Combined portal](https://github.com/colonelpanic8/freefall/blob/328d4ecef4f530710a118eaa458852b2a309725d/src/backend/portal.rs), PipeWire, restore token, reis ConnectToEIS and D-Bus fallback. GNOME nonreactive Main.uiGroup extension, KDE layer-shell | set_multiple(false), embedded cursor else hidden. EIS needs a mapped stroke or known key. D-Bus keysyms can be dropped. No demonstrated own-ink exclusion |
| Sway | grim -c JPEG quality 75, layer-shell, compositor-scoped virtual pointer and keyboard helper, wtype literal text. Explicit refusal of global ydotool | Snapshot process overhead, no separate cursor metadata. Our independent wtype trial shows a Unicode hazard |
| Hyprland | Focused output through hyprctl, grim, layer-shell, cursor dispatch, virtual helper for physical shortcuts, wtype and ydotool paths | Focused output scope and potential global daemon privilege. No Hyprland runtime measurement here |
| X11 | xcap primary monitor, enigo XTest input | No X11 ink backend listed. Our redirected-window test adds that piece |
| Other Wayland | grim or xcap, portal or running ydotoold where available | Depends on exposed protocols and authority. No integrated render hook or KMS backend found |

[Dexter](https://github.com/Steelman-Labs/dexter) documents XTEST/XInput2
and GNOME Wayland portal/PipeWire with printable ASCII only on Wayland.
Ghost's existing real-key Unicode results go further. Reuse Ghost's EIS
worker and local Stop semantics. The proposed compositor earns its
maintenance cost only if it delivers simultaneous clean frames, precise
seat state and revocation during the harder trials in the design.
