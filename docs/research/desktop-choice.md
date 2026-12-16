# Ghost stays on Sway

**Yes, the mouse works.** Sway is a Wayland compositor. It draws the desktop,
places windows and delivers input. It normally tiles windows. Here they open
floating, overlap and focus on click. Drag a title bar to move, grab a border
to resize, or release at a side or corner to snap. The middle ground is to
keep Ghost inside Sway and give it a desktop shell built from Ubuntu packages.

[Watch the floating Ghost desktop, 35 seconds, 1280 × 720](desktop-choice/desktop.mp4)
· [Original tiled Ghost seat](desktop-choice/ghost.mp4)

<video controls preload="metadata" width="960" poster="desktop-choice/desktop.png" src="desktop-choice/desktop.mp4"></video>

[![Three Ghost numbers on folders and an arrow pointing to Weekend notes](desktop-choice/desktop.png)](desktop-choice/desktop.mp4)

This is a real nested Ghost compositor. A virtual mouse on its headless parent
moves the windows. The script launches real apps with local sample data.
Chrome opens a local guide in app mode. Watch the two halves form as GNOME
Text Editor joins it, Foot move, grow and snap to the lower left, Files
overlap them, Mako deliver a notification, and Ghost point to the itinerary.
The panel switches to workspace 2 and back. The parent records the final
display so you see the marks. Ghost reads the scene before those marks.
There is no voice recognition in the film. The recorded volume is a private
null sink. The network indicator reads link state.

**This is a desktop prototype for a disposable seat.** The existing Ghost
build supports nested Wayland and headless pixman only. It cannot replace
a login session yet. No packages, user settings or display manager on the
workstation were changed.

## Using the shell

- Click **Apps** for Fuzzel, the folder for Nautilus, the terminal for Foot
  and a number for a workspace. A task icon brings a covered window forward.
  Middle-click its icon to close or right-click for fullscreen. GTK apps keep
  their own header buttons. Sway titles have no row of window buttons.
- Drop within 14 logical pixels of either side for half width. The top or
  bottom 48 pixels of a side select a quarter. The usable area excludes
  Waybar. These are release targets with no preview or automatic restoration
  of the previous size. Drag back out and resize. Applications may impose a
  minimum size. Super + arrows and the keypad corners offer shortcuts.
- Scroll the speaker to change volume, right-click it to mute, click it for
  pavucontrol. Click network for connection profiles, the monitor for
  wdisplays, or the padlock to lock. The session starts a tray, a polkit
  agent, NetworkManager applet and a ten-minute idle and before-sleep lock.
  The lab leaves the last three services and lock actions alone.
- The [output example](../../compositor/session.d/outputs) places a 2560 × 1600
  laptop at 2× beside a 1920 × 1080 monitor at 1×. The external display starts
  at logical x = 1280. Workspaces 1–2 belong on the laptop and 3–4 on the
  monitor. Replace the connector names and modes before using this example.
- GTK 3 uses Yaru blue dark, GTK 4 receives the dark preference, and Qt
  Widgets use Kvantum with KvGnomeDark. Applications that draw their own
  controls, including Qt Quick and Chromium, can still look different.
  The demo explicitly requests dark mode from Chrome and libadwaita.

## What differs from GNOME

| Day-to-day need | Smallest practical replacement or remaining gap |
|---|---|
| Settings and Quick Settings | Waybar links to wdisplays, pavucontrol and nm-connection-editor. Add blueman for Bluetooth. There is no single control centre. |
| Pointer, touchpad, keyboard | Sway input rules for acceleration, natural scrolling, tap and XKB layouts. A small settings editor that writes validated rules is still missing. GNOME Settings will not configure Sway devices. |
| Power, battery and brightness | swayidle and swaylock handle idle. brightnessctl handles brightness keys. Add Waybar's battery module and powerprofilesctl where the host provides profiles. Suspend, lid policy and logout still belong to the login supervisor. |
| Monitor hotplug | wdisplays adjusts the current layout. Save stable layouts as Sway output rules. Automatic dock profiles would need kanshi plus explicit output-management access. Test fractional scaling and XWayland blur on hardware. |
| Overview, minimizing and snapping | Use the clickable taskbar and workspaces. No GNOME overview, minimize shelf, shared split divider or snap preview. A full-screen window can hide the panel. |
| Notifications and clipboard | Mako popups and makoctl history replace the message centre. Normal copy and paste work between cooperating apps. No persistent clipboard monitor. Adding cliphist would require authorizing a data-control client and retaining potentially sensitive text. |
| File dialogs and sharing | GTK file chooser plus the wlr ScreenCast backend, PipeWire and slurp for output selection. Browser sharing retains its own consent UI. Ghost uses its private channel. Validate an actual stream, browser picker and screenshot flow before relying on these. The wlr screenshot helper may require grim, which the inner seat denies. |
| App integration | StatusNotifier tray via Waybar. Legacy XEmbed-only icons, keyring unlock, online accounts and GNOME extension features need separate integration. Use gnome-keyring for secrets and the existing GNOME apps where possible. |

## Build and integration boundary

The [39-package Ubuntu 26.04 manifest](../../compositor/session.d/packages)
lists explicit runtime packages for the shell on an Ubuntu desktop, including
theme assets, portals and utilities. APT resolves their dependencies. All
had candidates on the amd64 host. The custom Sway/wlroots pair and a browser
are separate. The film used the existing Google Chrome executable with a new
temporary profile. Stock Ubuntu Sway is needed only as the lab parent.

The original [session](../../compositor/session) is an executable, so its
companion files live in [session.d](../../compositor/session.d/config).
[build](../../compositor/session.d/build) stages the pinned seat sources,
applies the desktop delta and resets Cairo's current path before drawing a
new mark. This prevents stray lines between badges. It leaves the seat build
and its ABI untouched. Pointer snap happens in Sway's floating move completion
handler, in workspace logical coordinates. A config alone cannot observe
that release in the restricted seat.

For a future dedicated login, run [activate](../../compositor/session.d/activate)
with a dedicated, initially empty absolute XDG_CONFIG_HOME, optionally set
GHOST_OUTPUTS to a reviewed output file on first run, and supply the supervisor
as its argv. It stages files once and preserves subsequent edits. The supervisor
must keep the environment, load that directory's sway/config, provide the
existing private Ghost descriptors, and start on its own session bus. Sway
then starts [shell](../../compositor/session.d/shell). The disposable launcher
deliberately resets the environment. Do not use it as that login supervisor.

**First deployment milestone** — build and test a separate DRM/libinput/logind
seat on a spare machine, including safe revocation of capture, input and marks
on lock, session switch and suspend. The lab shell has no such guarantee.
Before real use, provision the shell clients through supervisor-owned
connections. The prototype checks the executable path of local peers. That
reduces accidental exposure but cannot authenticate hostile same-user code.
Waybar receives task control and limited IPC queries and subscriptions. Only
recognized numbered workspace commands are reconstructed. Layer surfaces,
output management, session lock and capture are granted by role in the
[patch](../../compositor/session.d/03-desktop.patch). Virtual input remains
private. The lab prefix is accepted only with GHOST_LAB. Even that desktop
variant removes the original lab's general grim access.

Keep Sway 1.11 and wlroots 0.19.2 together. On upgrades rebase the small
C patches, check executable locations, Waybar's workspace command format and
portal protocol versions, then rerun the seat and desktop tests. Rebuild
the pair together. Never substitute a distribution wlroots at runtime.

## Measurements and reproduction

With the rebuilt desktop binary in the standard two-output seat fixture
(no panel running), 30 GTK redraws after five warmups yielded **16.118 ms
median, 17.759 ms p95** through delivered motion. Stop to release over 30
trials was **0.449 / 0.487 ms**. Owner death released in 1.469 ms. All three
2× points were exact. GTK, Foot, Electron and Chrome on Wayland and GTK,
xterm, Electron and Chrome on X11 returned all 35 code points exactly. An
earlier X11 Electron fixture run failed decoding JSON. The complete rerun
passed. The baseline Ghost build separately passed six overlay checks and
seven brushes, and the native driver passed eight scenarios and three
disturbances on rerun after an initial modal miss. Those are baseline results.
The movie checks visible marks, not exclusion from the inner frame buffer.

Use the [seat build prerequisites and temporary prefix](../../compositor/README.md)
and the two hash-checked XML files from the [stack lab](../../tools/desktop-access/stack/README.md).
Use a fresh prefix, the same build exports, and run from the project root.
On this Ubuntu desktop, in addition to the seat prerequisites, the following
packages were needed for the nested run. Extract missing dependencies into
the same prefix. Installed prerequisites included Nautilus, Text Editor,
Ubuntu fonts and wallpaper, GTK portal, PipeWire, WirePlumber, pactl,
notify-send, gdbus, Pillow, ffmpeg and the Wayland development tools.

```bash
(
    cd "$p" || exit 1
    apt download sway libwlroots-0.19 libseat1 libliftoff0 libxcb-errors0 \
        waybar libfmt10 libgps32 libgtk-layer-shell0 libmpdclient2t64 \
        libplayerctl2 libspdlog1.15 fonts-font-awesome fuzzel mako-notifier \
        swaybg wf-recorder slurp xdg-desktop-portal-wlr
    for archive in *.deb; do dpkg-deb -x "$archive" .; done
)
compositor/session.d/build "$p" --lab
compositor/session --x-ime "$p" /usr/bin/python3 -IBu \
    "$PWD/tools/desktop-access/stack/seat.py" "$p"
tools/desktop-access/stack/desktop/record "$p"
/usr/bin/python3 -IB tools/desktop-access/stack/desktop/check.py "$p"
```

Run only the recording entry point. It builds a parent-only pointer fixture,
stages a temporary launcher and uses private runtime directories, a fresh bus
and no system bus. It writes desktop.mp4 and test frames under the prefix.
The checks verify size, duration, dimensions and 14 pixel samples from
lossless frames. Coordinates assume the packaged fonts and default app sizes.
D-Bus introspection confirmed FileChooser and ScreenCast on the front end
and ScreenCast on the wlr backend. No physical monitors, browser stream,
Qt appearance, authentication, lock, suspend or real audio devices were tested.

## Earlier experiments retained for reference

The operator chose Sway during the comparison. Work on other ports stopped.
These are short stock recordings without Ghost except where marked. Numbers
are median / p95 milliseconds to delivered motion. Different pacing and
capture paths make them unsuitable as a ranking.

| Earlier recording | Motion | What ran |
|---|---:|---|
| [Tiled Ghost](desktop-choice/ghost.mp4) · stock floating Sway | 16.443 / 17.758 | Ghost baseline, Stop 0.112 / 0.505 |
| [GNOME](desktop-choice/gnome.mp4) | 49.19 / 65.94 | Stock direct path from the [earlier lab](display-stack.md) |
| Wayfire | 22.047 / 33.767 | 0.10 post-render plugin |
| labwc | 21.124 / 30.827 | 0.9.3 wlroots interposer |
| Hyprland | 3.277 / 3.930 | 0.53.3 unpaced plugin, another run gave 18.182 / 33.566 |
| Plasma | 68.682 / 100.567 | KWin 6.6.7, partial shell with incomplete menus and tray |
| niri | 23.668 / 47.175 | 26.04 with Waybar and Fuzzel |
| COSMIC compositor | 46.379 / 146.317 | 1.12 with Waybar and Fuzzel, not the complete COSMIC desktop |

The last three used XGetImage and XTest outside native Wayland clients in
Xvfb. The Wayfire, labwc and Hyprland probes sampled one clean pixel and
hit three 2× targets. Their direct button releases did not exercise Ghost
Stop. wtype corrupted an emoji in Chromium clients. The separate Hyprland
input-method-v2 probe delivered all 35 code points in GTK, Chrome and
Electron. KWin EIS connected but the hex-key experiment produced literal
digits. The experimental probes in the stack directory are fixture source
only. Their disposable desktop environments are not part of the Sway build.

The recordings of the other desktops were removed from the repository: their launchers listed the applications installed on the machine they were recorded on. The Ghost recording has that segment cut.
