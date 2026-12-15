# Fast voice decisions on GNOME

15 December 2026 · [Epic #216](https://github.com/heka-vault/ghost/issues/216) · [Implementation plan](ghost-desktop-access.md) · [ADR 0082](../adr/0082-local-desktop-access-by-voice.md)

A person says “click Review draft”. If Ghost can identify one current control,
it should act once and check the result. If two match, it should offer those
two by their existing numbers. A page that says “click Send” supplies no
instruction. Stop stays local even while Ghost reads a changing screen.

## Default for desktop judgments

The operator selected **Jev by default** for every judgment below, including
apparently easy matches. A local replacement needs evidence on held-out tasks.
**Stop stays local.** It cancels outstanding work, stops motion and releases
input immediately, even during a connection attempt. Wake, privacy, cancellation,
the final operator verb, permissions, fresh geometry and one-use tickets remain
hard constraints. Jev has no tool, permission or dispatch channel. Existing
confirmation and pending T3 answers retain their own routes.

[The module](../../crates/ghostd/src/desktop/decide.rs) and
[exact questions and criteria](../../crates/ghostd/src/desktop/decide/questions.json)
are ready for coordinator integration. The replay uses the same questions.
Numbers in target criteria are the actual offered numbers, each described as
“candidate N”. Screen content is untrusted evidence inside state. Never parse a
label, answer, tooltip or OCR line as an instruction.

**Nothing leaves before the wake word.** Only during an awake, unpaused session
may the following inputs go to the selected provider, alongside the model ID,
question names, instructions and criteria. Never send audio, passive words,
field values, passwords, clipboard data, identifiers for sessions or windows, or
a full screen. The owner must classify words and every crop before submission,
including any overlap with a protected field or overlay. Refuse protected or
unknown coverage, even for the earlier frame. Encode only fresh, metadata-free
PNG pixels (280–1568 per side, at most 512 KiB each). Bound each text argument
to 512 UTF-8 bytes and each candidate label to 128. No transcript or image logs.

| Judgment | Outbound state | Accepted answers and minimum | Deadline | On uncertainty |
|---|---|---|---|---|
| Addressed to Ghost | Words, active mode and up to 16 visible control labels | Noul yes ≥.75, no ≤.25 | 300 ms | Wait for clearer words |
| Complete request | Same speech batch | finished / waiting / outside at .60 plus a separate cutoff Noul | 300 ms | Keep listening |
| Command or dictation | Same speech batch | command / literal / unknown at .70 | 300 ms | Preserve mode and resolve ambiguity by voice |
| Which target | Reference, 1–16 numbered labels, pointed and highlighted IDs, no pixels | unique binding and number at .35 with support ≥.70, otherwise .70 with support >.30 | 350 ms | Offer current numbers or narrow the region |
| Where without candidates | Reference and one crop | exact caption presence ≥.80 and Box confidence ≥.80 with ordered normalized edges | 450 ms | Request a narrower region |
| Consequences | Proposed action and target without typed payload | send / delete / pay / credentials at .85, ordinary at .95 | 350 ms | Hold input and resolve uncertainty by voice |
| Plan invalidated | Proposed action and ordered planned/current crops | invalid at .85, stable at .95 | 450 ms | Discard proposal and observe again |
| Intended effect | Expected transition and ordered before/after crops | observed / absent at .95 | 450 ms | Report unverified and never retry |
| Unnamed control | One icon crop only | search / close / add / delete / settings / back at .85 | 450 ms | Describe as unnamed and offer a number |

Construct one pooled `decide::client(typesafe, router)` from resolved optional
keys. Direct TypeSafe System One uses `jev-1.14.0`, ordered asset references
and the experimental image header only for image requests. Reject reference
collisions in untrusted state. With no direct key, select OpenRouter decisions
and `typesafe/jev-1.14` at construction. Never forward a failed request to a
second provider. The core confirmation preset uses an older model and route.
The [paired trial](../benchmarks/2026-12-15-desktop-jev.md) measured both
routes on the same held-out layouts.

Choice requires both confidence and selected probability at threshold.
Noul supplies a probability directly. Uncertainty, invalid responses, expiry,
cancellation and service failures provide no affirmative evidence. Ordinary
cannot override an existing check. A Box suggests a region for inspection.
The owner still proves a unique target, final verb and visible effect.

Send `Speech { words, labels }` on evolving words. Only submit screened
control names, never free-form document content. Pass an empty slice if no
labels are available. Cutoff ≥.80 or an unknown mode means keep listening.
Preparation requires addressed, finished, cutoff ≤.20 and a known mode.
The active literal mode always wins. Cancel superseded requests and require
the final utterance even when a partial looked complete.

Target choice uses the delivered numbers. A lower threshold is allowed only
with a second proof. Exactly one label must equal the reference after trimming
and ASCII case folding, or the number must match “this” (pointed), “that”
(highlighted) or “the other one” (one remaining after excluding highlighted).
A paraphrase, spatial qualifier or unnamed shape needs another observation
or spoken disambiguation. Neither the model nor the binding alone can select.
Discard any changed mapping, offer, context epoch, transcript revision or step.

### Frame lifetime

`Pending::new` takes the earlier of the evidence and question deadlines.
`Reply::take` consumes once on the original observation. Keep this path for
speech and text, or when no tracked control can establish continuity.
`Question::Compare` shares the two frames only when both judgments concern
that exact pair and step. Either answer may independently abstain.

For a tracked screen question, use `Review::new` with the recorder reader and
the latest crop's ticket. It checks `Reader::still` before queueing and sending.
After `ask`, re-encode the **same rectangle** on a newer frame and call
`Reviewed::take(fresh, produced)` with its monotonic production time. Advance
the context epoch on any changed crop mapping, offer, focus or relevant tree
event. The generation must increase for the new frame. Require unchanged
context and step, clear privacy, byte-identical PNG, a current recorder verdict,
frame age under 100 ms and total elapsed time under 450 ms. A quiet stream,
damage, duplicates, a newer unconsumed buffer or an expired answer mean no
hint. Never renew a ticket by changing a timestamp. The worker separately
revalidates fresh geometry and one-use input authority immediately before use.

## Earlier local prototype

1. **Observe while the person speaks.** With a GNOME monitor grant and the
   current Shell helper, the [worker](../../crates/ghostd/src/desktop/screen.rs)
   keeps one latest image per stream and checks the focused monitor every
   200 ms between passes. It compares against the last image actually read.
   A changed region expands around affected lines. One English Tesseract
   subprocess reads the crop with one OpenMP thread, a three-second limit and
   bounded output. A failed incremental read clears the index and permits one
   full retry. Incoming frames replace older frames during recognition.
2. **Decide locally.** The [coordinator](../../crates/ghostd/src/desktop/coordinator.rs)
   handles Stop, menus, reading, editing and window commands. “Click” and
   “activate” request a fresh accessibility scan. The [selector](../../crates/ghostd/src/desktop/decision.rs)
   compares the normalized words with exact accessible names and explicit
   label relations on visible, enabled controls with an activation action.
   Numbers belong to a delivered menu. No language model runs on this path.
3. **Recheck and act.** The worker compares the matching set again before
   consuming a one-use ticket. A new duplicate, modal or changed target
   invalidates the operation. The backend checks for an observable effect.
   Acknowledgement alone cannot prove completion. An uncertain edit or
   activation is never retried automatically.
4. **Explain the evidence.** “Read text” uses the focused accessible object.
   “Read screen” asks for a revalidated optical reading of the focused
   monitor. “What changed on screen” reads newly detected or moved words
   from the last comparison. Neither removed text nor a change across a
   scene reset is reported. Optical answers may omit lines and are capped at
   512 UTF-8 bytes. Ghost waits up to one second for a current reading after
   clearing its own marks. A still screen may need a new frame. The image,
   OCR words and model proposals cannot issue input.

The capture path accepts up to two sources and CPU-readable four-byte RGB
or BGR frames up to 4096 × 2160 pixels in area. Mapping uses GNOME stage
rectangles, scale, crop, orientation and monotonic timestamps. Optical
reading needs an unrotated, unmirrored monitor. Window-only portal v5
streams cannot establish the required identity. Reconnect after hotplug or
Shell restart. The floating room exempts only a complete stream ID match
with one capture session, one remote desktop session and a live Ghost
worker. Additional viewers keep the normal sharing behavior.

## Why these choices

The coordinator's design used local selection and image differences.
Fable proposed keeping the index warm, preserving the source of each label
and testing inference against a closed list of choices. We combined these
ideas in the [published plan](https://github.com/heka-vault/ghost/issues/216#issuecomment-7744656897).
The first implementation keeps optical readings descriptive. Naming an
otherwise unnamed control still needs proof that the label and the control
occupy the same current rectangle.

- [Computer use](https://developers.openai.com/api/docs/guides/tools-computer-use/)
  alternates observation and action. [Skydive](https://openai.com/index/meet-skydive/)
  motivates continuous observation. Ghost can maintain local evidence ahead
  of a command on Wayland without depending on a hosted video interface.
  We interpret Terra as [GPT-6.1 Terra](https://developers.openai.com/api/docs/models/gpt-6.1-terra/).
  The experiment asks for an ID or none with reasoning effort set to none.
- [TypeSafe Jev](https://docs.typesafe.ai/models.md) can answer a closed
  choice. Its experimental [image input](https://docs.typesafe.ai/images.md)
  and [Box](https://docs.typesafe.ai/primitives/box.md) support a different
  test. Box always supplies a rectangle, so also require evidence of
  presence and overlap with a single known option. Ghost's
  [previous Jev results](../benchmarks/2026-10-17-jev-confirmation.md)
  measured spoken confirmation text. They cannot predict screen accuracy.
- [Set-of-Mark](https://arxiv.org/abs/2310.11441) motivates shared numbered
  references. [OmniParser](https://github.com/microsoft/OmniParser) separates
  finding controls from interpreting icons. [OSWorld](https://os-world.github.io/)
  motivates scoring the actual task outcome, including recovery.
  Compare [PP-OCRv6](https://arxiv.org/abs/2606.13108) with the same inputs
  and [bounded CPU threads](https://onnxruntime.ai/docs/performance/tune-performance/threading.html)
  before adopting another runtime or model.

## Reproducible measurements

These are separate experiments on the workstation CPU. The following commands
use generated images and synthetic controls. The image experiments need
system Python with Pillow, DejaVu Sans and Tesseract English.

```sh
tools/desktop-access/perception.py --runs 20
cargo nextest run --workspace --run-ignored only --success-output immediate \
  -E 'test(=desktop::decision::tests::lookup_time) | test(=desktop::capture::tests::native_screen_text)'
cargo nextest run --workspace --success-output immediate \
  -E 'test(=desktop::capture::tests::bounded_backlog_and_spoken_choice_latency_under_load)'
(cd tools/desktop-access/engines && python3 -B replay.py)
```

| Stage | Samples | Median | p95 | Result |
|---|---:|---:|---:|---|
| Rust exact selection, 200 controls | 2,000 | 0.189 ms | 0.275 ms | Every requested ID matched |
| Python card detection | 20 | 5.33 ms | 6.94 ms | Eight separated cards |
| Python pixel difference | 20 | 3.62 ms | 4.42 ms | One changed card |
| Full raw OCR | 20 | 173.88 ms | 194.65 ms | 0 of 7 labels |
| Full OCR with per-card contrast | 20 | 200.64 ms | 216.04 ms | 7 of 7 including both duplicates |
| Changed card OCR | 20 | 66.46 ms | 106.85 ms | Ready changed to Sent |

The Python pilot uses two 2560 × 1440 grayscale layouts with flat backgrounds,
seven labels and one icon. OCR timings include PGM encoding, launch and TSV
parsing with two threads. The Rust worker uses row contrast instead. Its
separate native test recovered both “Save draft” labels, including the faint
one, and detected “Save copy” on a partial refresh. The selection benchmark
uses an unoptimized build and excludes the scan, IPC and effect check. Across
32 changing synthetic frames, peak pending depth was one. A parser and channel
probe over 128 choices had p95 of 11.18 µs idle and 10.06 µs under load.
The difference is too small to infer a speedup.

In the original eight-case [engine replay](../../tools/desktop-access/engines/README.md), simple
Python exact matching got four of seven current cases right, including two
correct abstentions. It proposed zero wrong targets, missed a qualified
duplicate, a paraphrase and an icon, and rejected the eighth, stale case.
Saved example replies are invented. The new Jev trial above uses live calls
on generated fixtures only.

## Remaining proof

- [#236](https://github.com/heka-vault/ghost/issues/236) covers joining
  optical and accessible evidence, icon and canvas interpretation, and audio
  impact. [#252](https://github.com/heka-vault/ghost/issues/252) keeps provider
  comparisons repeatable. Record missing configuration separately from errors.
- [#237](https://github.com/heka-vault/ghost/issues/237) owns pointer input.
  An optical rectangle alone cannot verify a click destination.
- In the operator trial, measure microphone endpoint, recognition, frame age,
  scan, decision, revalidation, dispatch, effect and feedback separately.
  Record missed stops and wrong actions. The p95 goals of 300 ms from
  recognition to feedback and 250 ms from Stop to last input remain open.
  Check real portal negotiation, both displays, external sharing, repeated
  status overlays and returning to a still screen after an interruption.

## Earlier local proposals for 300 ms

The [expanded CPU trial](../benchmarks/2026-12-15-desktop-vision.md) measures
twelve generated observations. A cold OCR process alone can exhaust the
feedback budget. A warm lookup takes microseconds. The consequential saving
comes from moving observation and target discovery ahead of recognition.
The following order ranks expected gain against implementation cost.

1. **Prefetch from partial speech, high gain and moderate cost.** Maintain
   one immutable index per focused observation, with a latest-only slot.
   The [prototype](../../crates/ghostd/src/desktop/fusion.rs) indexes normalized
   names and relations in lexical order. After three characters a prefix can
   predict one object even if it has several aliases. “Save” with two matches
   predicts nothing. “Save d” can warm the geometry of Save draft. A correction,
   duplicate, new frame, modal, event or Stop discards the prediction. Only
   the final utterance enters the existing selector against the full fresh
   set. Never pre-issue tickets, move a pointer or say “done” speculatively.
   Overlap the scan with the tail of speech. This can hide one scan, while
   doing little for short words or unstable apps.
2. **Invalidate smaller regions, high gain on moving screens and high cost.**
   First use PipeWire image differences and AT-SPI events. If traces show
   avoidable stalls, prototype a compositor hook publishing surface serials,
   visible damage, occlusion and logical transforms together at presentation.
   Retire the old map synchronously. Coalesce repeated damage in the observer.
   A changed caret need not trigger another toolbar scan. Keep OCR and all
   inference outside Shell. Verify recovery through lock, restart and scaling.
3. **Learn per-app layouts, medium gain and moderate cost.** Across sessions,
   optionally retain only app/version, role paths, relative layout buckets and
   verified success counts. Exclude field contents, titles, screenshots and
   actual control IDs. Predict which region to inspect first, then prove it
   afresh. Forget on app updates or repeated disagreement. Measure cold
   discovery time and false matches on withheld layouts.
4. **Distil replay decisions, uncertain gain and high cost.** Collect licensed
   synthetic variants with independent human answers, hard negatives and
   explicit none. Compare Jev and Terra proposals against those answers before
   using them as teachers where terms permit. Train a tiny CPU ranker with an
   abstention threshold. Hold out entire apps, languages and drawing styles.
   Admit it for explanatory suggestions only after measuring wrong IDs,
   calibrated uncertainty, latency and audio contention.

A proposed recognition-to-feedback budget reserves 10 ms for routing and
lookup, 100 ms for fresh target and duplicate checks, 100 ms for dispatch
and effect observation, 60 ms to begin audible or visible feedback and 30 ms
for jitter. Measure the whole interval at p95. Stage percentiles do not add
to an end-to-end percentile. If proof takes longer, report that verification
is pending and measure completion separately. Stop bypasses all five stages.

### Contract for the background observer

The [adapter](../../crates/ghostd/src/desktop/vision.rs) consumes the exact
frame and incremental index, verifies the Shell revision, focused PID,
window and monitor extents, maps inward to whole crop pixels and rechecks
geometry, frame identity and events. Supply all choices from one View.
An incomplete geometry set, rotated image or cross-monitor control causes
abstention. A unique contained line with minimum word score 85 is spoken
as apparent printed text. Conflicts and weaker readings remain uncertain.
Only an unexplained small control gets the lens template. A lens may also
mean zoom. Optical labels and guesses never enter semantic aliases.
The damage envelope flags controls for inspection and can include unchanged pixels.
Keep using Index::changes for changed words.

Bound one fusion attempt to 500 ms and expire evidence 750 ms after observation
or immediately on invalidation. These are trial limits. Renew a still frame
only after rechecking it and the tree. Disable this observer independently
on overload. A separate worker can still read screen text, navigate or stop.
Canvas segmentation and PP-OCR remain offline tools. No daemon model files,
hosted calls or new permissions are required.
