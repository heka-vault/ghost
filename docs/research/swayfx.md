# Ghost Desktop on SwayFX · 15 December 2026

**SwayFX and Dracula are the defaults.** The compositor, checkout installer
and Debian package use SwayFX 0.6.1, SceneFX 0.5 and wlroots 0.20.2.
The stock build remains available with `GHOST_BASE=sway`.

[Watch the 36-second recording](swayfx/desktop.mp4) ·
[Measurements](../benchmarks/2026-12-15-swayfx.md#15-december-2026-default-session) ·
[Reproduce the lab](../../compositor/README.md#swayfx-lab) ·
[Licences and contrast](../../compositor/themes/dracula/README.md)

<video controls preload="metadata" width="960" poster="swayfx/default/marks.png" src="swayfx/desktop.mp4"></video>

[![Ghost marks on the field guide](swayfx/default/marks.png)](swayfx/default/marks.png)

## Desktop at 1920 × 1080

| Scene | Default | Earlier FX build |
|---|---|---|
| Overlapping notes, files and terminal | [Windows](swayfx/default/windows.png) | [Before](swayfx/fx-windows.png) |
| Browser on the left half | [Half](swayfx/default/half.png) | [Earlier placement](swayfx/fx-windows.png) |
| Launcher | [Search apps](swayfx/default/launcher.png) | [Before](swayfx/fx-launcher.png) |
| Route saved | [Notification](swayfx/default/notification.png) | [Before with marks](swayfx/fx-marks.png) |
| Numbered folders, arrow and pointer bubble | [Marks](swayfx/default/marks.png) | [Before](swayfx/fx-marks.png) |
| Title buttons and shadow | [2.5× crop](swayfx/default/corner.png) | [Earlier crop](swayfx/fx-corner.png) |

The cyan border marks focus. Server title controls minimise, toggle
maximise and close. A release outside the pressed control cancels it.
Both server borders and GTK windows use a 14 px outer radius. A 2 px
border leaves a 12 px content radius. Client-drawn transparent corners
and internal widget artwork still belong to the application.
The shadow extends 26, 19, 26 and 33 logical pixels left, up, right and
down. The placement protocol uses the actual exclusive area. The 28 px
synthetic panel exists only in the small seat lab.

The film uses scripted launches and private seat input in an isolated
HOME with a temporary runtime, bus, browser profile and six generic
desktop entries. There is no speech track. The panel displays **fixture**
network, volume and battery values. The production panel uses the real
modules, status tray and taskbar. The recording deliberately excludes
live services and app icons. The [audit](../../tools/desktop-access/stack/desktop/audit.py)
decoded 288 frames and checked 15 stills, 272 distinct RGB images in
all. Local OCR and review found no login or host identifiers, host paths
or real application names. OCR can miss text. The isolated catalog is
the primary privacy control.

## What Ghost sees

[Clean composition](swayfx/default/clean.png) and
[plain composition](swayfx/default/plain.png) came from one render list.
PAIRED (25) asks for one additional render, leaving ordinary motion on
the single-view path. Both slots share the sequence and content geometry
travels with the plain pixels. The [wire contract](../../compositor/README.md#same-frame-inspection)
explains the stale-read checks. The plain pass skips the effects nodes
and corner masks. Neither view includes the cursor or Ghost drawings.
Application alpha, client artwork and opaque occlusion remain. The Rust
observer needs an adapter for word 31 and the extra slots before it can
consume this view.

The [fixture](../../tools/desktop-access/stack/desktop/edges.py)
segments cyan controls and reads each candidate using the native lab's
Tesseract helper. The [clipped corner](swayfx/default/corner-button.png)
and [edge](swayfx/default/edge-button.png) were circled and clicked at
their interior points. The rounded pixel at (160,222) differed between
views. It was cyan in the plain sample. OCR read “c3” on
[glass](swayfx/default/fixed-red.png) and “Beacon” in the
[plain view](swayfx/default/flat.png). A transparent surface may still
receive input. Reveal the control, read it again and verify current hit,
keyboard and pointer identities before clicking.

## Why stale pixels disappeared

[SceneFX issue 235](https://github.com/wlrfx/scenefx/issues/235) describes a
blur sampling the previous contents under an opaque neighbour. The
[probe](../../tools/desktop-access/stack/desktop/blur-probe.py) deliberately
prefilled the same 90 × 240 rectangle under the opaque terminal with
black or red before background clearing. It forced full damage for
this control only. The glass below sampled across the terminal edge.

| Background clear | Black history | Red history | Changed pixels |
|---|---|---|---:|
| Cull behind opaque nodes | [Before](swayfx/default/old-black.png) | [Before](swayfx/default/old-red.png) | 4,545 |
| Clear damage including blur padding | [After](swayfx/default/fixed-black.png) | [After](swayfx/default/fixed-red.png) | 0 |

Differences occupied x=729…749 and y=322…580. Peak red-channel error
was 44/255. The fix changes the background clear only on blur passes.
It keeps visibility culling for individual nodes, damage tracking and
frame callback throttling. This deterministic control isolates old-buffer
dependence. It cannot establish every case of partial damage or fractional
scaling.

To repeat, pipe patched `types/scene/wlr_scene.c` through the probe with
`old red`, `old black`, `fixed red` and `fixed black` in separate lab
builds. Use the original patched file as input every time. Rebuild SceneFX
and run the edge fixture with `--blur-only` after its output directory.
Compare the entire `blur.png` RGB arrays within each pair. Never ship the
prefill instrumentation.

## Maintenance on 15 December 2026

The supplied repository now resolves to [wlrfx/swayfx](https://github.com/wlrfx/swayfx).
Its [0.6 release](https://github.com/wlrfx/swayfx/releases/tag/0.6)
on 5 August rebased onto Sway 1.12, **72 days** after
[Sway 1.12](https://github.com/swaywm/sway/releases/tag/1.12) on 25 May.
The [0.6.1 bugfix release](https://github.com/wlrfx/swayfx/releases/tag/0.6.1)
shipped 13 November, 32 days before this check. The latest
[commit](https://github.com/wlrfx/swayfx/commit/10373646) on 22 November
fixes workspace opacity after output changes, two commits beyond the
tag. [Sway](https://github.com/swaywm/sway/commit/31fd3b95) was active
13 December. SwayFX tracks the latest stable Sway release and trails
its development branch. The preceding 0.5.3 was June 2025, so a prompt
rebase for the next release is not assured.

[Meson](https://github.com/wlrfx/swayfx/blob/0.6.1/meson.build) declares
Sway 1.12.0, wlroots ≥0.20.0 and <0.21.0, and SceneFX 0.5.
This build pins wlroots 0.20.2 and [SceneFX 0.5](https://github.com/wlrfx/scenefx/releases/tag/0.5)
from 8 July. SceneFX [continued work](https://github.com/wlrfx/scenefx/commit/40c7188f)
on 1 December. All three components are MIT licensed. Ubuntu 26.04's
enabled archives list wlroots 0.19 and no swayfx or scenefx package
in apt-cache. The 0.20.2 source is available from the wider Ubuntu
pool. No PPA or system package installation was used.

The [release controls](https://github.com/wlrfx/swayfx/blob/0.6.1/README.md)
include antialiased rounded corners, borders and titles, window shadows
including optional CSD, adjustable blur, inactive dimming, and effects
by layer namespace. Since 0.6 there are resize, move, open, close and
workspace animations. The [profile](../../compositor/themes/dracula/effects)
chooses a 14 px radius, soft offset shadows and two blur passes of
radius four. It leaves dimming and animation at zero for stable
coordinates and readable inactive text. Opaque apps stay opaque.

## Integration limits

SceneFX and wlroots export overlapping symbols. Keep SceneFX first in
the private link order and append fields after SceneFX's private output
members. Inserting fields at the front previously broke surface enter
listeners. See [packaging](../ghost-desktop-packaging.md).

Open reports worth testing before daily use include the following.

- [Firefox lag with rounding](https://github.com/wlrfx/swayfx/issues/458)
  on an older release and [Intel Iris Xe browser artefacts](https://github.com/wlrfx/swayfx/issues/574).
- [Forced XWayland scaling](https://github.com/wlrfx/swayfx/issues/346)
  and [blur gaps at 1.25×](https://github.com/wlrfx/swayfx/issues/577).
  The 1× and 2× pointer tests do not establish fractional accuracy.
- [Stale blur after occlusion](https://github.com/wlrfx/scenefx/issues/235),
  [holes in rounded browser content](https://github.com/wlrfx/scenefx/issues/186)
  and a [screen-sharing indicator surround](https://github.com/wlrfx/swayfx/issues/318).
  The indicator report concerns a visible artefact. I found no evidence
  establishing a general failure of rounded-window capture. The grim
  checks cover output capture only. Test PipeWire, portal window sharing
  and translucent occlusion separately.
- [Scene symbol ordering](https://github.com/wlrfx/swayfx/issues/633),
  [close animation crash](https://github.com/wlrfx/swayfx/issues/623)
  and [long-session memory growth](https://github.com/wlrfx/swayfx/issues/630).
  These are upstream reports, not all reproduced here.

The headless lab covers neither physical scanout nor a login session.
Check portals, the real status tray, audio and network changes, Qt 5,
suspend, locking, fractional scaling and day-long graphics stability on
the intended hardware. The GTK 4 palette removes the CSS assertions.
GTK still reported widget sizing warnings in the editor and file manager.
