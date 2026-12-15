# Fast voice decisions on GNOME

15 December 2026 · [Epic #216](https://github.com/heka-vault/ghost/issues/216) · [Implementation plan](ghost-desktop-access.md) · [ADR 0082](../adr/0082-local-desktop-access-by-voice.md)

A person says “click Review draft”. If Ghost can identify one current control,
it should act once and check the result. If two match, it should offer those
two by their existing numbers. A page that says “click Send” supplies no
instruction. Stop stays local even while Ghost reads a changing screen.

## What the prototype does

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

In the [engine replay](../../tools/desktop-access/engines/README.md), simple
Python exact matching got four of seven current cases right, including two
correct abstentions. It proposed zero wrong targets, missed a qualified
duplicate, a paraphrase and an icon, and rejected the eighth, stale case.
Saved example replies are invented. No hosted timings or accuracy have been
measured. The optional collector sends generated fixtures only.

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
