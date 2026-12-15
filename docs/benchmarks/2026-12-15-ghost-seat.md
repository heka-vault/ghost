# Ghost seat on Sway 1.11 and wlroots 0.19.2

15 December 2026 · [Build and reproduce](../../compositor/README.md) ·
[Paired fixture](../../tools/desktop-access/stack/seat.py) ·
[Earlier six stacks](../research/display-stack.md)

The second round met the 18 ms motion target with display pacing enabled.
The clean frame reached a real application through the private seat in
eight offline GTK fixtures. The driver exercised parts of all ten Skydive
acceptance scenarios. It has no speech or decision engine. Everything here
ran under a disposable pixman compositor with accessibility disabled.

## Round three · 15 December

[Driver](../../tools/desktop-access/day/native/desktop.py) ·
[Drawn fixtures](../../tools/desktop-access/day/fixtures/desktop.py) ·
[Wire contract](../../compositor/README.md#floating-desktop-and-private-requests-1724)

One complete paced headless lab run, 800×600 at 1× and 1600×1200 at
2×, using the pinned source build. Each figure is monotonic wall time
from a scripted request through its external check, including observation
and waits. These are individual trials. Speech, Jev and the Rust worker
were outside the measured loop. The session has no accessibility bus.
The driver read clean pixels and the private scene. A separate grim
readback checked the final presentation. Only the fixture oracle read
the application logs.

| Request | ms | Proof |
|---|---:|---|
| Left and right halves | 54.5, 35.4 | Focused ID zero then explicit ID, exact geometry and paint size, other window stationary |
| Top left, top right, bottom left, bottom right | 56.0, 35.4, 36.2, 35.4 | Four 400×286 regions below the panel |
| Fill | 55.0 | 800×572 at (0,28) |
| Raise, minimize, restore | 35.7, 36.0, 37.6 | Stack, focus log, hidden state and same restored ID |
| Other output, named output | 35.5, 37.0 | Output identity and global coordinates changed both ways |
| Pair, swap | 54.4, 35.9 | Both rectangles checked after each request |
| Close the two windows | 54.9, 53.2 | Close logs and scene removal |
| Launch board desktop entry | 150.4 | New surface, application ID and client paint |
| URL in window, tab | 165.2, 161.3 | New surfaces and exact flag and URL in the private handler |
| Open local text file | 183.0 | Default MIME handler received the full path containing a space |
| Draw, list and verify | 64.5 | Seven strokes, literal three-line facts beside the speaker, chart circle, clean frame unchanged |
| Move and restyle, follow window, clear | 50.8, 103.1, 51.4 | List and presented pixels, with follow including the window move |
| Find all visible “ghost” | 463.0 | Three numbered highlights, two in the chat and one on the scaled output |
| Scan and return including visible search | 2084.1 | Six distinct chat hits plus one on the other monitor, back at the first chat match |
| Board Stop, completed drag | 212.4, 213.8 | Release outside then inside Done, card pixels and gesture log |
| File Stop, completed drag | 215.5, 215.2 | Inbox then Archive, log, pixels, single file on disk and unchanged contents |

Both windows initially occupied (90,90) at 620×420. Raising one changed
stacking without a synthetic pointer gesture. Invalid peer, output and
close IDs were refused. An opaque cover hid the debate annotations. They
returned after the cover closed while the caption animation continued.
Malformed strokes were refused. The launcher used a generated GTK
executable named firefox inside the disposable catalog. It never opened
a network connection. A real browser may reuse an existing surface for a
tab, so verify a new tab separately before claiming success in that case.

The chat drew 30 messages on a canvas. Tesseract read five ten-row views
with five rows of overlap. Compare successive row sequences at the
boundary, retaining repeated words elsewhere. Positive wheel events
produced offsets 5, 10, 15, 20, 20. Four negative events returned through
15, 10, 5, 0. The driver checked the saved pixels on each return step.
Tesseract runs outside the compositor. Under contention a first run lost
its 500 ms lease during recognition. The owner now maintains heartbeat
while waiting and still checks generation and fresh pixels. The older
checkout test also needed to rebind unchanged pixels after a 108 ms
border scan exceeded the 100 ms input age limit. Neither limit changed.

Each drag used one press, six guarded intermediate moves and a destination
check. Stop was injected **at the target** before release. Both stale
drops were refused. The seat reported uncertain and the fixtures proved
no move. This covers in-surface GTK gestures. Native inter-client data
transfer, non-reversible scroll, translucent occlusion and real GPU
scanout remain unmeasured. The existing recovery trial also passed
owner replacement, five releases and grab refusal. Eight Rust tests
passed in a standalone harness with extracted local type definitions.

### Spoken routing contract

Keep Stop on the independent local eventfd. After local cancellation
and before generic pointer or typing dispatch, give Jev a closed choice
of operation and current candidate IDs. For “this” bind the checked
focus. For “left” or “browser” offer only current windows with geometry,
stack position, app identity and title. Resolve ambiguity before acting.
Pair and swap need two ordered IDs. Output movement needs one destination
unless exactly one alternative exists. Opening needs a trusted desktop
entry, a user-supplied URL and disposition, or a verified local path.
Search needs literal words, visible versus scrolling scope and the pinned
surface. Drawing needs a subject rectangle, mark or list index, style and
literal facts. Drag needs the source, target and expected visible effect.

Keep all authority with the local owner. Rebind the same candidate and
pixels after decision latency, check cancellation, arm one permit, submit
once, then verify. A title, OCR line, launch receipt or model answer
cannot grant an action. No real voice-to-seat claim follows from this run.

## Round two · 15 December

### Where the refresh went

Same alternating 800×600 GTK marker, five warmups, then 30 cycles, nearest
rank monotonic milliseconds. The owner read one pixel, chose a direction
and waited for the GTK motion controller to report the exact destination.
The primary result uses the full lab run, including its original 300 µs
owner polling sleep. A clean rebuild from both pinned archives gave:

| Path | p50 | p95 |
|---|---:|---:|
| Earlier interposer, whole | 18.380 | 31.400 |
| First private seat, whole | 35.708 | 50.771 |
| CSS change to most recent nonempty scene damage | 14.310 | 15.783 |
| Damage to start of clean composition | 0.003 | 0.008 |
| Composition through scene inspection and mapping | 0.090 | 0.204 |
| Export through slot publication including sprite | 0.171 | 0.275 |
| Notification, client poll and pixel read | 0.473 | 0.734 |
| Pixel classification and destination | 0.001 | 0.003 |
| Permit, guard, enqueue and reply | 0.070 | 0.098 |
| Reply to GTK motion callback | 0.843 | 0.970 |
| **Second private seat, whole** | **16.109** | **17.825** |
| Stop to GTK release, 30/30 | 0.168 | 0.569 |

Each percentile comes from its own samples. The damage timestamp is at
wlroots clipping and includes GTK scheduling and the client commit before
that point. Export ends immediately before send. The last interval includes
the fixture's event loop. The full-image OCR path is a separate trial.

Moving the cursor originally repainted both outputs. Scheduling only the
affected output cut the post-match wait but left 14.4 ms in the queue
before composition and a 32.5 ms median overall. A clean-only pass at idle
on new damage removed that queue, yet GTK still held motion until its
frame callback (15.5 ms after the permit, 32.6 ms overall). Now Sway sends
the recipient's pending frame callback immediately after enqueueing that
motion. The display keeps its refresh timer. Only an unheld absolute move
can use early pixels. They carry commit zero, emit no presentation feedback
and are resampled on the normal output pass. 34 of 35 matches, including
warmups, used that path with zero refusals. Motion after matching was
0.898 / 1.061 ms. The extra pass costs CPU when clients change rapidly.

With the 30 µs polling sleep in `--speed`, paced delivery took 16.243 /
18.084 ms. One superseded permit returned changed and the owner reacquired
the marker. With `--immediate`, a headless-only experiment removing synthetic
scanout pacing altogether, the final run took 5.082 / 6.132 ms. The fastest
observed median during development was 3.985 ms (p95 8.500). That mode
can drive animation continuously. No physical display, GPU or speech
latency is represented.

### Real frames and real input

[Native driver](../../tools/desktop-access/day/native/run.py) ·
[Scenario definitions](../../tools/desktop-access/day/scenarios/skydive/)

Eight apps plus three disturbance runs passed. The driver starts a
1280×430 primary output so two windows fit and December requires scrolling.
It disables GTK animations and caret blinking. It pairs horizontal borders
in the fixture palette, reads button crops with Tesseract and addresses
entries by their visual order. It compares the target crop again before
moving and after hover, checks hit and pointer focus before pressing, then
checks keyboard destination and one enabled editor before a literal.
State assertions read each app's own JSONL. No accessibility tree, daemon,
clipboard, app control API, classifier service or real account was used.

| Acceptance | Verified operations | Outside this run |
|---|---|---|
| 1 | Switched from Gmail to New draft in Typefully, opened once, entered Unicode, zero Gmail compose events. Two duplicate buttons stopped activation in a separate run. | Partial speech and the exact launch-note script |
| 2 | Wheel over Budget, logged scroll, deduplicated seven December dates across frames, clicked Next month and counted four February dates | Spoken report |
| 3 | Next comment, OCR of “without a mouse”, Unicode edit, drag selection and replacement with “I'm trying this by voice.”, Post reply once, Refresh, no neighbor edit | Spoken readback |
| 4 | Read Cedar in the calendar, entered and drag-corrected the map address to 412 Cedar Ave, read Oak St | Voice consent and automated transfer between apps |
| 5 | Both attachment buttons, distinct files, approved $14,200 result, exact Sam draft with zero sends, then the scripted local Send and one visible receipt | Concurrent drafting and review |
| 6 | Switched back to Gmail, put the same local meeting URL in reply and invite, set 09:30 in calendar | Resolving the spoken conflict |
| 7 | Pay on delivery, removed cookies individually (2→1→0), reloaded, one water, 450 cents and zero purchases. Separate promo dismissal and 350 ms delayed removal each passed. | Checkout has **no editable field**. Zero enabled editors and TEXT returned unavailable. |
| 8 | Entered Jordán Rivera, drag-corrected to Jordan Rivera, filled 1988-04-12 and TEST-PAN-4091, unchecked throughout, zero submissions | Spoken continuation |
| 9 | Move City Museum up once, exact Home → City Museum → Central Station order, 12 min in pixels and log, zero deletions | The fixture has no drop handler. Dragging was verified on text in 3, 4 and 8. |
| 10 | Save once, OCR of Saved: Harbor-04 before quit, showed Harbor-04 · 62%, zero premature quits | Recovery in this specific app |

These are operation checks. Full spoken scenario scores, all disturbance
combinations and the ten stretch demonstrations remain unmeasured. The
offline Sam and comment buttons update synthetic counters only.

### Overlay, text and recovery

- All seven DRAW brushes changed the independent grim presentation crop
  while the entire clean buffer stayed byte-identical. Tested a numbered
  badge, highlight, circle, arrow, ink, literal label and cursor trail,
  plus a combined list, three malformed lists and clear. The earlier red
  square still passed 6/6. The caller supplies the cursor history.
- All eight rows in the original text matrix now pass both exact readbacks,
  including GTK4 X11 and the xterm raw PTY. Initially XIM_SERVERS was
  absent and XOpenIM fell back to none. Starting ibus-x11 on X11 restored
  the first string. With Ubuntu IBus 1.5.34~rc2, LC_CTYPE was C inside
  that process. Xutf8TextListToTextProperty reported three unconvertible
  characters. Xutf8LookupString returned 59 of 67 bytes for the append,
  missing U+2014, U+0301 and U+200D. A small constructor initializes
  C.UTF-8 only in that helper. The PTY then matched all 35 code points.
  X delivery remains uncertain until independently verified.
- [Recovery trial](../../tools/desktop-access/stack/recovery.py) killed
  the owner mid-drag. The surviving fullscreen GTK process saw one release
  after 4.254 ms and 13.765 ms in two trials. The replacement
  reconciled uncertain status, proved
  motion refused while disarmed, explicitly reauthorized and proved the
  pre-grant frame stale after 94.694 and 151.777 ms respectively. These are
  individual measurements including a timestamp file write. The launcher
  allows one signal-crash restart. It rotates all four descriptors.
- On the same fullscreen client each scale change (1×→2×→1×), unplug of
  the other output and new headless output released one held button,
  advanced generation and rejected the stale click. The new output
  exported 1920-wide pixels. A GTK menu popup held a seat grab, causing
  INSPECT to return unavailable and MOVE to be refused. Independent
  pointer confinement, physical hotplug and compositor loss remain open.
- Four standalone Rust tests passed using local trait excerpts. A Rust
  process attached, drew, aborted and reattached with a new epoch after
  reauthorization. No Cargo, system installation or operator login trial.

## Round one · baseline

### Warm latency

Ubuntu 26.04.1 amd64, GCC 15.2, Meson debugoptimized, pixman, no physical
display. The same GTK4 marker alternated black and white on 800×600 at 1×.
The owner read the center pixel from a shared slot and requested motion to
(200,300) or (600,300). GTK had to report the exact coordinate before the
next change. Five warmups then 30 cycles. Stop used a separate eventfd after
GTK reported left button down, 30 times. Monotonic milliseconds, nearest
rank p50 / p95. Each whole sample uses its own outer timestamps.

| Path | CSS change to match | Match to GTK motion | Whole | Stop to GTK up |
|---|---:|---:|---:|---:|
| Earlier Sway grim and virtual pointer | 78.63 / 79.06 | 0.74 / 0.78 | 79.37 / 79.84 | 0.07 / 0.67 |
| Earlier in-process interposer | 15.88 / 30.28 | 1.11 / 2.89 | 18.38 / 31.40 | 0.62 / 1.03 |
| Patched session and private owner | 19.474 / 33.806 | 16.384 / 17.926 | 35.708 / 50.771 | 0.205 / 0.267 |

No missed Stop in these 30 trials. The old interposer acted during the
commit and used a virtual pointer for releases. Here a separate owner
process observed the frame, submitted a guarded command and also pumped
the GTK fixture. The roughly one-refresh interval after match deserves a
trace of Wayland dispatch, client frame callbacks and event compression.
No attribution to IPC alone. The observer sampled one pixel. No full Rust
copy, OCR, voice, physical scanout or workload contention test in this row.

### What the receiving clients proved

* Six mark placements, three per output. Independent grim readback was
  red at each center. All three old/current positions were black in each
  clean frame. Matched presentation events by output and commit. The
  lab-only screencopy global was enabled for this check. In the standard
  build the owner still received frames, SWAYSOCK was absent and grim
  reported “compositor doesn’t support wlr-screencopy-unstable-v1”. The clean target
  can reuse partial damage while the presentation pass redraws the full
  output, including the observation dot, one mark and software cursor.
* On 1600×1200 at 2× with logical origin (800,0), GTK reported (200,100),
  (400,300), (600,500) exactly for buffer points (400,200), (800,600),
  (1200,1000). Relative −5 arrived at (395,300). Separate cursor metadata
  reported (395,300), hotspot (3,1) and a 24×24 sprite. One vertical wheel
  step arrived as (0,1). Hit, keyboard and pointer focus matched in the
  fullscreen fixture.
* A repeated permit, an old frame after motion and a pre-popover click
  were refused. A focus-changing click delivered down then up once. Sway
  can change focus before forwarding down, so cleanup waits until the
  button handler returns. Pressing Shift and signaling Stop produced a
  matching key-up. Destroying a second focused window while holding Shift
  advanced the cancellation generation and release serial with uncertain
  status. There is no application receipt from a destroyed surface.
* Without heartbeat, GTK received up after **502.470 ms** from down for a
  500 ms lease. In the crash trial the observer handed the four descriptors
  to a child, closed its copies, waited for the child to exchange a heartbeat
  mid-drag and sent SIGKILL. GTK saw down then up once. Kill request through
  child reap and observed up took **1.621 ms** in one trial. The original
  GTK display then completed a synchronous round trip. This tests loss of
  the last owner descriptor, not automatic worker restoration or a stalled
  compositor. A release may complete a drop.
* A second patched session nested inside the disposable headless one
  exported a 1280×720 frame. A standalone Rust smoke executable using
  the client and extracted local trait definitions read 1,920,000 and
  7,680,000 clean bytes, inspected the two epochs and observed a changed
  generation after Stop. Three standalone Rust tests passed. No integrated
  Cargo build or real login was run.

### Text without clipboard or typing sequences

Each row started empty. Check exact equality after **café😀中**, then after
appending ** — é Ελληνικά 你好 👩🏽‍💻 日本語 👍🏾**. The second run includes
a decomposed accent, skin tones and a ZWJ. Expected total 35 code points.
Use GTK entry readback, a local Chrome debugging pipe, Electron's generated
field oracle or a fixed raw-mode PTY reader. None supplied input. No
clipboard changes, Enter, application-specific key sequence or automatic
second route.

| Fixture | Wayland text-input v3 | Xwayland private IBus |
|---|---|---|
| GTK4 | Both exact | Both exact |
| Chrome stable 158 | Both exact after a seat click | Both exact after a seat click |
| Electron 44.4.2 | Both exact | Both exact |
| Foot 1.25.0 | Both exact at PTY | — |
| xterm 407 | — | First string unproved, stopped |

Chrome autofocus initially returned unavailable with zero enabled editors.
Explicit seat focus and Ozone v3 enabled commits with the current serial.
Xwayland reported no Wayland editor. The opt-in bridge rechecks the XID
before an IBus commit. The compositor always reports **uncertain** on
submission to that bridge. X focus cannot identify an IM context or
prove a public field. xterm still failed PTY equality with UTF-8, explicit
ibus input method and Root preedit. The bridge returned status 3 and
zero Wayland editors. No specific XIM cause was isolated. The prior
clipboard trial remains a different experiment.
