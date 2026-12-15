# How quickly can Ghost see a change and act on it?

15 December 2026 · [Proposed architecture](../design/ghost-see-decide-act.md) · [Epic 216](https://github.com/heka-vault/ghost/issues/216)

**A local loop fits inside a spoken turn for a known visual question.** On this
i5-11600K, a GTK redraw request, headless Mutter, PipeWire, a black/white
decision, absolute motion and the receiving GTK event took **49.90 ms median,
66.22 ms p95**. That buys no general understanding of the screen. Finding
the right control and knowing what happened are the difficult parts.

**No examined interface guarantees arbitrary Unicode in every app or a
click on every framebuffer pixel.** There are useful positive results below.
Build around a granted seat, a continuously prepared picture and explicit
limits on what a visual observation proves. Treat an independent app receipt
as stronger evidence when one exists. Require no accessibility service.

## What other systems actually do

These are readings of first-party papers, documentation and repositories as
of this review. A dash in the timing column means I found no comparable
single-step wall time there. The failure implications in the last column
are my assessment. A new screenshot is feedback. It becomes verification
only when tested against an expectation independent of the chosen action.

| System and source | Grounding, actions and feedback | Timing evidence | What can be reused and where it fails |
|---|---|---|---|
| [OpenAI computer tool](https://developers.openai.com/api/docs/guides/tools-computer-use/) and [Operator's CUA](https://openai.com/index/computer-using-agent/) | Model reads screenshots, plans and emits mouse paths, clicks, scrolling, typing and key chords. Current API can return ordered actions together. Host runs them and returns a screenshot tied to the call ID. CUA self-corrects or hands back control. | — | Keep the host executor and capture boundary. A batch can cross a dialog before the model sees it. No independent semantic detector comes out of the API. |
| [Anthropic computer use](https://platform.claude.com/docs/en/agents-and-tools/tool-use/computer-use-tool) | Client implements screenshot, coordinate moves, clicks, drag, scroll, key, type, wait and zoom according to tool version. Claude reasons over tool results. Zoom gives a second view of small targets. | — | Reuse crop transforms and inspection before action. A scaled image loses small text. Tool success alone cannot distinguish a dropped key. |
| [Gemini computer use](https://ai.google.dev/gemini-api/docs/computer-use) | Client scales 0–1000 coordinates into its viewport, handles click, hover, drag, type, scroll, navigation and waits, returns screenshot and URL. Safety decisions can require confirmation. | [Launch plot](https://blog.google/technology/google-deepmind/gemini-computer-use-model/) measures mean inference per Online-Mind2Web **run**. | Keep explicit transforms and refusal. Coordinates need clipping, viewport calibration and revalidation after reflow. Browser history and URL are extra sensors. |
| [UI-TARS](https://arxiv.org/abs/2501.12326) | A vision-language model trained on screenshot trajectories emits point actions, drag endpoints, scroll, hotkeys, typing, wait and terminal states. Reflection and correction use later observations. | — | A grounding-only request is separable from planning. The published decoder sizes and benchmark accuracy establish no CPU deadline. Fine controls and long sequences remain hard. |
| [Set-of-Mark](https://arxiv.org/abs/2310.11441) and [OmniParser](https://github.com/microsoft/OmniParser) | Partition the image and label regions with IDs. OmniParser combines interactive region detection, OCR and icon descriptions. A separate planner picks marks, a host translates them. Neither parser checks the consequence. | [Microsoft V2](https://www.microsoft.com/en-us/research/articles/omniparser-v2-turning-any-llm-into-a-computer-use-agent/) reports 60% lower parsing latency after shrinking captioning. | Run detection and OCR independently. Defer captions. Segmentation can merge neighbors, marks can cover text and an interactable prediction does not prove hit testing. |
| [Browser Use](https://github.com/browser-use/browser-use) and [Skyvern](https://github.com/Skyvern-AI/skyvern) | Browser Use exposes indexed page actions, browser state and executable code. Skyvern combines visual planning with Playwright operations and workflow steps. Both can inspect browser state between actions. | See Ultrafast below. | Borrow candidate indexing, assertions and per-step state. Browser selectors, JS and navigation events disappear on a native canvas. |
| [Agent S](https://arxiv.org/abs/2410.08164) and [later versions](https://github.com/simular-ai/Agent-S) | Original manager retrieves narrative experience and decomposes work. Workers retrieve episodic steps, use bounded interface operations on element IDs, reflect on observations and summarize trajectories. Later versions change the interface itself. | — | Separate task memory from live grounding. A successful recipe can outlive the app layout or encode a mistaken success. |
| [Cua](https://github.com/trycua/cua) and [Open Interpreter](https://github.com/OpenInterpreter/open-interpreter) | Cua separates sandbox, screenshot/input driver and agent harness. Open Interpreter's QA skill uses agent-browser or Cua for native apps. Code can inspect results and run assertions. | See CUA-S1 below. | Drivers and test oracles work without planning. Arbitrary generated code with the user's seat would have excessive authority. |

### The closest crossings

* [Cua's benchmark](https://github.com/trycua/cua/tree/main/libs/cua-bench-s1#latency)
  is particularly relevant. Its nano scorer ranks enumerated options in a
  parallel pass. Mean inference over six hard cross-dataset GUI families
  was **3 ms text**, **667 ms multimodal**, versus **222 ms multimodal**
  in distribution. The authors did not standardize hardware or batch size.
  On held-out OSWorld next actions it took 306 ms and scored zero exact
  tasks. This is offline next-action prediction. The [model card](https://github.com/trycua/cua/blob/main/libs/cua-s1/MODEL_CARD.md)
  also reports a separate forms checkpoint choosing skip 36/41 times on
  unfamiliar labels, mean confidence 0.974. Budget the cost of producing
  the options. Evaluate omissions as well as wrong choices.
* [Jev Ultrafast](https://github.com/browser-use/jev-ultrafast) precomputes
  legal element sets per operation and asks for the operation and conditional
  targets together. Only typing needs generated text. It rechecks occlusion
  and freshness, waits for suggestions up to 200 ms or ordinary UI settling
  up to two frames or 50 ms, then verifies actual flight results separately.
  The recorded 7.073 s begins **after** initial observation and covers a
  whole search. It cannot establish a 50 ms step. Earlier work on
  [Yappy, Third Hand and WebJev](decision-engines-in-the-wild.md#computer-use-the-loop-that-repeated)
  shows the same importance of structured inputs, exact matching and task
  verifiers. In particular Yappy reported 275–690 ms for five decisions
  over accessibility data. None supplies a general pixel index for Ghost.
* [Levin's OCR agent](https://github.com/awlevin/typesafe-computer-use)
  is the closest direct **timed general desktop** comparison I found.
  Its authors put one screenshot/goal at about **1.5 s** including capture
  and OCR, 130–380 ms model time, against about 5.5 s and 5.2 s respectively
  for a frontier model. They had to supply date reasoning separately.
  This small comparison lacks a measured postcondition time.
* [Video PreTraining](https://arxiv.org/abs/2206.11795) shows a different
  possibility. A domain policy learns pixel-to-keyboard/mouse behavior at
  20 Hz from demonstrations labeled by an inverse dynamics model. Appendix
  on environment synchronization explicitly permits slower or faster than
  real time. A 50 ms game tick is no measured desktop latency.
* [Ghost's prior replay](../benchmarks/2026-12-15-desktop-vision.md)
  found warm contour extraction at 0.30 ms p95 on prepared 600 × 320
  controls, Tesseract at 80.31 ms, and hosted Terra medians 1,253–1,890 ms.
  All Terra responses missed 300 ms. The hand-built drawing recognizers
  and supplied candidate labels make those microsecond lookups optimistic.

I found no comparable published record for **new pixels through verified
desktop effect** on commodity CPU. The fixture below measures a narrow
motion path through the receiving client. Its advantage is prior
knowledge of exactly where to look, two legal answers, a warm local stream
and no generative step. The 3 ms scorer is the most useful published
decision-only comparison. Calling either a record for general computer
use would be misleading.

### Skills and evaluations

The [Agent Skills specification](https://agentskills.io/specification)
uses a folder with a SKILL.md file, YAML name and description for discovery,
Markdown instructions loaded on selection and optional scripts, references
and assets. [Anthropic's webapp-testing example](https://github.com/anthropics/skills/blob/main/skills/webapp-testing/SKILL.md)
guides a model through reconnaissance and Playwright scripts. Agent S
learns analogous experience from trajectories. Skyvern lets authors specify
workflow structure. My inference is to compile *the testable parts* into
reviewed, finite state transitions. Store predicates for when to proceed,
what to observe and when to give up. Keep prose and scripts out of the
seat process. Relearning a search region is cheaper and safer than learning
a new command from a screenshot.

[ScreenSpot](https://arxiv.org/abs/2401.10935) tests whether the predicted
point lands in a labeled box. [UI-TARS tables 4–6 and online evaluation](https://arxiv.org/abs/2501.12326)
give 72B **88.4%** on ScreenSpot, **90.3%** on v2 and **38.1%** on
high-resolution Pro. The 72B DPO agent achieved **22.7%** on OSWorld
with 15 steps and **24.6%** with 50. [Original OSWorld](https://arxiv.org/abs/2404.07972)
uses 369 tasks with initial state and execution-based grading, reporting
12.24% best baseline and 72.36% human. OpenAI reported 38.1% OSWorld
for CUA. These are different runs, budgets and systems. Do not merge
them with newer OSWorld versions. Even perfect point placement leaves
a separate question of whether an editor saved the right document.

## What GNOME 50 offers

[Earlier workstation inventory](../benchmarks/2026-12-15-desktop-access.md)
supplies advertised interfaces, including two outputs, GNOME 50.1, portal
1.21.1 with GNOME backend 50.0, PipeWire 1.6.2 and libei 1.5.0. The new
measurements below use the installed packages in isolation. The following
permission and behavior notes derive from the linked interfaces and code.
Only the rows with measured numbers were timed. No production portal prompt,
grant restoration or real monitor timing was tested.

| Route | Authority and visible behavior | Timing and failure boundary |
|---|---|---|
| [ScreenCast v5](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.ScreenCast.html) and [RemoteDesktop v2](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.RemoteDesktop.html) | One RemoteDesktop session, select devices and monitor sources, Start, inspect actual grants, open restricted PipeWire FD. GNOME may ask the person and shows [sharing controls](https://github.com/GNOME/gnome-shell/blob/50.1/js/ui/status/remoteAccess.js). Request persistence on SelectDevices, rotate the returned token. | Human chooser time unbounded. Warm delivery depends on redraw, frame scheduling, transport and mapping. Token expiry, source closure, partial grants, unsupported formats and lock invalidate the seat. No guaranteed unattended first grant. |
| Portal Notify methods or [libei](https://libinput.pages.freedesktop.org/libei/) via ConnectToEIS | Same grant. Notify sends relative or stream-local absolute motion, buttons, axes, keycodes or keysyms and touch by D-Bus. EIS provides devices, regions, events and frames over a private FD. Visible pointer and real focus effects. Choose one transport per session. | No measured comparison. EIS avoids a method round trip per event. Bind capabilities, wait for resumed devices, honor pause, removal, keymap and region changes. Submission gives no target receipt. InputCapture is the opposite direction. |
| Mutter private [ScreenCast](https://github.com/GNOME/mutter/blob/50.1/data/dbus-interfaces/org.gnome.Mutter.ScreenCast.xml) and [RemoteDesktop](https://github.com/GNOME/mutter/blob/50.1/data/dbus-interfaces/org.gnome.Mutter.RemoteDesktop.xml) | Session bus APIs for monitor, area, window or virtual output, linked by session ID. Native input, EIS, clipboard and keymap. [Peer checks](https://github.com/GNOME/mutter/blob/50.1/src/backends/meta-remote-desktop-session.c) bind session operations. No chooser in standalone Mutter. Shell can expose remote access indicators. Private availability and policy can change. | Below, 52.21 ms p95 redraw to sample and 15.27 ms p95 absolute Notify through GTK event including polling. Use for isolated experiments. Direct access lacks the portal consent contract. |
| [GNOME Shell](https://github.com/GNOME/gnome-shell/blob/50.1/src/shell-global.c) extension and [Clutter virtual device](https://github.com/GNOME/mutter/blob/50.1/clutter/clutter/clutter-virtual-input-device.h) | Installed, enabled code runs with Shell authority. Can sample global pointer/modifiers, focused surface and stage, draw marks, capture via Shell APIs or create virtual seat devices. No separate portal chooser inherent to extension calls. Pointer, overlays and key effects visible. | Direct event submission still awaits compositor/client scheduling. Blocking readback stalls the desktop. Restart, grab, lock and API churn matter. Picking a window actor reveals no child widget inside a Wayland surface. Keep this helper small and revocable. |
| [uinput](https://docs.kernel.org/input/uinput.html) virtual evdev device | Requires access to the kernel device, usually privileged setup. Appears as another keyboard or pointer through udev/libinput. No standard per-app chooser or sharing indicator. Hotplug may be visible. No ordinary evdev write creates a new device. | Enumeration takes time, event dispatch still crosses compositor scheduling. Device classification, acceleration, absolute-axis calibration, seat and session routing can differ. No inherent grant, active-app scope, Unicode or screen readback. Excluded from probes and design. |
| [Screenshot portal](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Screenshot.html), [Shell screenshot service](https://github.com/GNOME/gnome-shell/blob/50.1/js/ui/screenshot.js) | One-shot URI with permission/UI or restricted Shell callers. A screenshot can leave a file. | No continuous damage clock. Unsuitable for a latency loop. |
| Other client paths | Wayland clients own their buffers and receive surface-local input. Previous registry probe lacked global virtual keyboard and image-copy capture. Pointer warp needs appropriate surface context. XTest/X capture target XWayland's world. wlroots screencopy/virtual-pointer protocols are compositor-specific. RDP through GNOME Remote Desktop adds a remote service and consent/configuration. | No demonstrated whole-session route with lower latency here. Privileged KMS readback can miss planes, cursor and compositor transforms. Neither direct framebuffer access nor a second remote session belongs in the product. |

### What a frame tells us

[Mutter's stream producer](https://github.com/GNOME/mutter/blob/50.1/src/backends/meta-screen-cast-stream-src.c)
accumulates redraw regions, can collapse damage to extents and writes the
frame timestamp in nanoseconds to SPA Header PTS. Negotiate damage and
[cursor metadata](https://docs.pipewire.org/structspa__meta__cursor.html)
explicitly. Hidden cursor leaves no pointer pixels. Embedded mode burns a
sprite into the image, with theme, hotspot, occlusion and spoofing problems.
Metadata separates position from bitmap updates. Cache the bitmap only
within its stream generation, check validity and transform the hotspot
correctly. A cursor-only packet cannot renew the age of content. Neither
cursor mode names the element under it. Use Shell readback for position
when available and an observed hover effect as supporting evidence.

A 60 Hz period is 16.7 ms, not a bound. Static screens can stop delivering
frames. Log sequence gaps, producer PTS after validating its clock domain,
dequeue, completion of the local comparison, enqueue and first matched
effect separately. Compare to the last **consumed** image when frames are
skipped. Current [native capture](../../crates/ghostd/src/desktop/capture/native.rs)
already checks header, crop and transform. Its image path cannot be assumed
to deliver cursor-only updates. Do not infer damage time from a GStreamer
running-time timestamp.

### Text delivery

[Mutter's native keysym implementation](https://github.com/GNOME/mutter/blob/50.1/src/backends/native/meta-virtual-input-device-native.c)
searches the current group and synthesizes certain modifiers. A Unicode
keysym with no mapping can vanish despite D-Bus success. [Mutter EIS](https://github.com/GNOME/mutter/blob/50.1/src/backends/meta-eis-client.c)
exposes keymaps and modifier state. Send evdev codes after resolving the
active group, locks and levels. Never assume US positions, confuse XKB
codes with evdev codes or release another device's modifier.

* [Compose](https://xkbcommon.org/doc/current/group__compose.html) depends
  on locale, tables and dead-key history. [GTK simple IM](https://docs.gtk.org/gtk4/class.IMContextSimple.html)
  supports Ctrl+Shift+U, hex digits and Enter. The same Enter can submit
  a form or run a command if interception fails. Never probe a real field
  by typing a test prefix. A grapheme can require several scalars.
* The private SetKeymap API accepts a sealed XKB map FD and layout index,
  can lock changes and resets by omitting the type. This changes seat
  state and can invalidate other devices. A separate exploratory remap/reset
  run ended without a fixture result. Neither restoration nor delivery was
  established. No remapping is in the repeatable probe. Exclude this path.
* [Wayland text-input v3](https://wayland.app/protocols/text-input-unstable-v3)
  connects a focused client and compositor. It gives an unrelated process
  no universal preedit, selection or commit channel. IBus, toolkit IMs,
  password fields, terminal shortcuts and custom key handlers differ.
* [Clipboard v1](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Clipboard.html)
  can request clipboard access before Start. Check clipboard_enabled, own
  a UTF-8 MIME offer, service transfer requests and observe ownership loss.
  Paste carries many scripts without a keyboard layout. It can be disabled,
  transformed, recorded by history or consumed by the wrong client. Selection
  transfer proves a read only. Restoring stale clipboard data can overwrite
  a newer copy and rich offers may be impossible to recreate. Keep this an
  explicit voice operation with privacy consequences.

## Disposable measurements

Run from repository root with distribution Python GI for GTK4 and GStreamer,
the PipeWire GStreamer plugin, Mutter, D-Bus, WirePlumber, a C compiler,
libei1 and libei-dev headers. The second script needs Pillow, DejaVu Sans
and English Tesseract. Here libei-dev 1.5.0-3 was extracted in a temporary
directory with apt download and dpkg-deb -x. CPATH pointed at its
usr/include/libei-1.0 for compilation. Nothing was installed.

```sh
/usr/bin/python3 -I tools/desktop-access/research/see.py
/usr/bin/python3 -I tools/desktop-access/research/effect.py
```

[Launcher](../../tools/desktop-access/research/see.py) uses temporary HOME
and runtime directory, private bus, policy-only WirePlumber, private
PipeWire, no X11, standalone headless Mutter 50.1, one 800 × 600 virtual
monitor and a synthetic GTK4 field. It checks the parent and bus owner.
The [EIS sender](../../tools/desktop-access/research/eis.c) receives only
the fixture FD. No operator devices, accounts, accessibility tree, hosted
inference or audio. This deliberately bypasses the portal chooser in the lab.

1. Earlier runs without keyboard preparation yielded an empty field even
   though calls returned. With a Shift press/release and time for seat
   binding before clicking the entry, direct keysyms for a, 中 and 😀
   yielded only **a**. Mutter warned that both Unicode keyvals lacked a
   keycode. In a separate EIS session on the prepared seat, KEY_A and
   GTK hex sequences 4e2d and 1f600 yielded **a中😀**. The oracle read
   the fixture field, independently of visible font support. This shows
   one compatible IM path. The preparation sequence is a lab setup only.
2. The GTK client requested alternating white and black backgrounds.
   GStreamer took the latest RGBx frame. A center pixel chose x=600 or
   200, y=300. The linked private session sent absolute motion. GTK had
   to report the exact point before the next redraw. Five initial cycles
   included a control move to x=400. Two subsequent dark strips spanning
   both cursor positions were byte-identical with hidden cursor. The client
   events distinguished positions that the captured strip could not.
3. Last run, 60 warm cycles after those five, monotonic wall clock,
   nearest-rank ms. Includes client redraw scheduling, conversion and
   Python polling. No direct SPA damage timestamp, OCR, semantic choice,
   scanout, button or application completion is included.

| Interval | p50 | p95 | Max |
|---|---:|---:|---:|
| GTK style request through matching pixel | 35.42 | 52.21 | 52.72 |
| Match through GTK motion observation | 14.33 | 15.27 | 15.45 |
| Whole paired path | 49.90 | 66.22 | 67.08 |

## How much can verification prove?

[Eight generated crop pairs](../../tools/desktop-access/research/effect.py)
ask whether “Review draft” committed in the intended field. **Any crop
change** accepted all three positives and four of five negatives, including
a caret blink and wrong suffix. **Change plus exact single-line OCR** accepted
one of three positives and two of five negatives. A clipped edit read
“Review dr” and the caret added a vertical bar. A preview, wrong field
and correct edit deliberately shared identical pixels. These are constructed
counterexamples, not prevalence estimates. No stronger classifier can
separate those identical inputs without more evidence.

| Observation | Useful claim | What remains unknown |
|---|---|---|
| Before/after crop, masked cursor, stable neighboring anchors | Something local changed after dispatch | Animation, unrelated redraw or hidden focus theft |
| Narrow blinking stroke, focus ring, selection contrast | Candidate caret location or focus change | Whether this is editable, preedit, or the actual input destination |
| OCR of old and new line plus both neighbors, exact expected delta | Displayed text consistent with the requested edit | Invisible characters, normalization, clipping, persistence, duplicate lookalikes |
| Typed classifier over paired crops with unchanged, expected, conflicting and unknown outcomes | Rank evidence for known visual transitions | Unmeasured on this CPU. Shared OCR errors are correlated. Confidence cannot confer identity. |
| Different view after navigation, independent fixture state or destination receipt | Stronger evidence scoped to that view or transaction | A toast alone cannot prove delivery, thread identity or durable save |

Record both false completion and unnecessary abstention against independent
oracles. Require post-dispatch frames, matching context and a bounded wait
for stable evidence. Two identical stale frames supply no new information.
On ambiguity report the observable fact, preserve the draft, and never
send a second action to find out whether the first one worked.
