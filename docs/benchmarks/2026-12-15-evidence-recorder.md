# A map of visible evidence that refuses instead of going stale

15 December 2026 · [Design §1](../design/ghost-see-decide-act.md#1-keep-a-current-map-of-visible-evidence) · [Probes](../research/see-decide-act.md) · [Epic 216](https://github.com/heka-vault/ghost/issues/216)

**First build: zero stale or wrongly mapped proposals in replay.** Across
nine generated sequences on two monitors at scales 1 and 2, every usable
control matched the newest delivered frame, pixel for pixel, and mapped
inside the fixture's own logical rectangle. **A still screen stops the
warm path 100 ms after its last frame.** Mutter sends no frames while
nothing changes. A request for a fresh buffer is prototyped in capture and
modelled in replay, but its live latency is unmeasured.

No live session, PipeWire, accessibility bus, Tesseract, network or audio
device was used. All frames are generated. A stand-in OCR job returns the
fixture's own words after 120 ms, so staleness is under test, not reading.
The crate was not built: the brief reserves cargo for the coordinator. The
std-only core was built and tested with plain `rustc` and checked with
`clippy-driver -D warnings`.

```sh
python3 -I tools/desktop-access/evidence/run.py test    # 11 tests
python3 -I tools/desktop-access/evidence/run.py bench 3 # this table
```

## Nine generated sequences

Monitor A is 1280 × 720 at scale 1. Monitor B is 960 × 540 logical at
scale 2 (1920 × 1080 pixels). Six buttons, three captions and the frames a
damage-driven producer would send, at most one per 16.7 ms. A query every
4 ms per monitor asks for a snapshot and checks three held tickets, as a
decision layer and a pointer owner would. **Stale** means a usable control
with no identical control in the newest delivered frame. **Mapped** counts
a usable control whose safe interior falls outside the fixture's logical
rectangle or on the wrong monitor. **Diverged** counts consumed frames
whose incremental shapes differ from a full rebuild of the same pixels.
**Words** counts OCR words offered that the frame does not show there.
Counts are from the first of three rounds. Ages and costs are nearest-rank
percentiles.

| Sequence | Frames | Usable answers | Stale | Mapped | Diverged | Words | Refusals | Crop age p95 ms | Consume p95 ms |
|---|---:|---:|---:|---:|---:|---:|---|---:|---:|
| Two scales, then quiet | 3 | 346 | 0 | 0 | 0 | 0 | quiet 900, behind 12, gone 10, context 10 | 96 | 4.62 |
| Quiet, fresh sample on request | 11 | 1,426 | 0 | 0 | 0 | 0 | quiet 180, behind 12, gone 10, context 10 | 95 | 4.45 |
| Moving duplicate | 26 | 978 | 0 | 0 | 0 | 0 | behind 152, quiet 68, gone 60, duplicates 60 | 91 | 2.22 |
| Menu over a control | 10 | 1,034 | 0 | 0 | 0 | 0 | quiet 122, behind 18, gone 10 | 96 | 4.39 |
| Dropped frames | 18 | 958 | 0 | 0 | 0 | 0 | context 126, quiet 88, gone 32, behind 20 | 88 | 4.01 |
| Cursor-only updates | 2 | 228 | 0 | 0 | 0 | 0 | quiet 600, behind 4 | 96 | 3.88 |
| Embedded cursor over controls | 26 | 804 | 0 | 0 | 0 | 0 | behind 74, quiet 56, gone 50, context 64 | 88 | 1.90 |
| Scale change on B | 9 | 908 | 0 | 0 | 0 | 0 | quiet 120, epoch 30, duplicates 10, behind 4 | 95 | 4.16 |
| Busy text while OCR runs | 80 | 1,528 | 0 | 0 | 0 | 0 | context 260, behind 164 | 16 | 1.35 |

Three rounds, 6,876 queries, 24,642 usable answers: zero stale, mapped,
diverged and words. Coverage, meaning fixture buttons offered as usable
controls whenever the monitor was usable, was 1.00 in every sequence. The
fixtures are flat colours and generated glyphs. That number says the
incremental map loses nothing a full rebuild finds. It says nothing about
real toolkits, icons or anti-aliased text.

**The tests can fail.** With the map trusting producer damage alone, the
dropped-frames sequence offered 80 stale controls and diverged 5 times: 27
changed tiles were outside the damage of the buffer kept after a skip.
With the “behind” check removed, the unit test for it fails. The replay
itself does not catch that one, since it models a busy recorder outside
the map.

## What each refusal means

| Result | When | Caller does |
|---|---|---|
| Current | Same generation, layout, shape and pixels, nothing newer accepted, no look-alike change, under 100 ms since the producer stamped the frame | May map through Capture::project |
| Refresh: behind | Capture has accepted a buffer the map has not consumed, or the map is consuming one now | Ask again |
| Refresh: quiet | No fresh buffer for 100 ms | `request_fresh()`, ask again |
| Refresh: context | Something within one tile of it changed since the ticket | Take a new snapshot; the id is kept if the shape is |
| Refuse: gone | Covered, moved, resized or repainted | Re-resolve the reference |
| Refuse: duplicates | A look-alike appeared, moved or left, on either monitor | Re-resolve; never pick by memory |
| Refuse: epoch | Scene, scale, size, transform or mapping changed | Start over |
| Refuse: closed | Capture ended, lock, owner loss | Stop |

A menu over a control makes its shape merge or vanish, so its ticket is
gone at the first consumed frame. A cursor sprite burned into the image
does the same to whatever it crosses (50 refusals in the embedded run).
With cursor metadata the image never changes, and pointer readings came
from metadata alone: 198 fresh readings while the content aged out.

## Idle screens starve the warm path

In both quiet sequences the first refusal came **102–104 ms after the last
frame**: the 100 ms limit plus the 4 ms query step. From then on every
query refused until a new frame. In the plain quiet run that was the rest
of the run: 900 quiet refusals. Cursor-only packets renew nothing: 600
quiet refusals while the pointer moved every 8 ms. A system that waited
for the next natural frame would stall indefinitely on a still desktop.

**Fix, prototyped:** `Capture::refresh()` asks the capture thread to
reactivate its streams once, at most every 50 ms. The thread already does
this when the Shell scene changes, to get a fresh image after a discarded
one. A fresh buffer with identical pixels renews evidence. Its Arrival
carries a new sequence and producer time while the Frame is shared. A
cached frame is never restamped. In replay, assuming the new buffer
arrives one frame period later, the monitor was usable again **20 ms**
after the refusal. On GNOME this latency is not measured: whether Mutter
records a frame on reactivation, and how quickly, must be checked in a
headless Mutter before trusting it. If it is slow or toggling disturbs
sharing indicators, the next step is the design's **presentation
receipt**: a serial and accumulated damage from Mutter since a named
frame, so a still screen can be attested without pixels.

A separate exposure remains. During the dropped-frames run a control was
usable 30 times while the generated screen had already changed in a frame
not yet delivered (4 times with the embedded cursor). No consumer can see
pixels that were never sent. The age bound limits that window to 100 ms.
The pointer owner's recheck after hover against a causally later frame,
and later a presentation receipt, close it. Nothing in this map may be
used to press without that recheck.

## Cost, memory and audio

| Measurement | Value |
|---|---|
| Consume one frame, both monitors, p50 / p95 | 0.89 / 2.70 ms |
| 3840 × 2160 full rebuild (new epoch), p50 / max of 7 | 20.2 / 22.1 ms |
| 3840 × 2160 identical fresh frame (tile comparison only) | 3.2 / 5.4 ms |
| 3840 × 2160 one control changed | 4.4 / 6.3 ms |
| Map bookkeeping besides images | about 7 KB |
| Images held | one per monitor beyond capture's latest, shared when equal; at most 2 per monitor (about 135 MiB for two 4K monitors, as the design estimates) |
| Benchmark process peak RSS (includes truth rendering) | 72 MiB |
| 10 ms audio probe idle, p50 / p95 / max lateness | 0.09 / 0.22 / 0.60 ms, 0 missed |
| Same beside the replay at nice 0 | 0.08 / 0.12 / 0.76 ms, 0 missed of 1,414 |
| Same beside the replay at nice 10 | 0.09 / 0.12 / 0.83 ms, 0 missed of 1,409 |

The probe is `tools/desktop-access/vision/trial.py`'s synthetic PCM
deadline loop. An earlier run at load average 6 had a 3.18 ms maximum and
no miss. The replay is one thread on a 12-core i5-11600K, so this shows
interference, not saturation. The recorder thread runs at nice 10. OCR is
one Tesseract job at a time with one thread (`OMP_THREAD_LIMIT=1`). It is
not niced yet: that is a one-line change in the perception module, outside this build.

## Limits

* Shapes are connected components against a flat background, with a box
  test (60% fill, 95% of the outline inked), glyph lines by alignment and
  one level of containment. Gradients, shadows, anti-aliased borders and
  textured backgrounds will split or merge shapes. A missing shape is a
  coverage loss, never a stale proposal. Text lines from shapes carry no
  words. Words come only from the perception index, attached per line
  when none of that line's tiles changed since the frame Tesseract read.
* Twins are exact pixel matches. A label in a different font weight is a
  different appearance. Near duplicates need the decision layer's own
  check.
* The pure stage mapping in snapshots handles transform 0 only and is for
  ranking. The pointer owner maps through `Capture::project`.
* Cursor position is whatever Mutter's metadata reports, in buffer pixels.
  Neither the coordinate space nor the cursor-only packet shape has been
  observed live.
