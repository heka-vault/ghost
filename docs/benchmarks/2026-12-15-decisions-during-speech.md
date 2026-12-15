# Decisions during speech on generated desktop turns

**Keep this in replay.** Two disposable preparations found more intended
controls and started earlier, at the price of many unused preparations.
The timer saved 14.3 ms per evaluation turn on average and zero at p95.
The live recognizer cannot currently provide the stream this assumes.

## What the recognizer can provide

[Parakeet::transcribe_tokens](../../crates/ghost-infer/src/parakeet.rs)
computes features and encodes the supplied buffer, decodes it and joins
tokens. There is no incremental encoder cache, word-stability event or
word timing stream. [ParakeetStt](../../crates/ghost-voice/src/stt.rs)
buffers a segment. Its optional silence_began path pads the buffer and
runs another recognition on the shared model. Speculate can emit
EarlyTranscript after quiet starts. Resumed speech invalidates the read.
It cannot warm targets throughout uninterrupted speech.

[ADR 0054](../adr/0054-words-arrive-as-they-are-spoken.md) reports 170 ms
median for the regular read, about 0.17 core-seconds per extra read,
45 ms extra median lock delay for the stop read and 3/54 early readings
that would start a different answer. At the measured 60 ms quiet trigger
plus a hypothetical 170 ms read, words would arrive after even a 200 ms
timer. Five full-cost reads per second would take roughly 0.85 core
before final recognition. These are extrapolations, not a new audio trial.
Shorter prefixes can cost less. Re-encoding a growing segment repeatedly
duplicates work and can delay the final read.

A first audio experiment would tee active, permitted, echo-filtered desktop
segments into one replaceable bounded prefix job every 200 ms. Skip when
busy, prioritize final recognition, and measure lock occupancy, prefix
churn, audio losses and Stop latency. Use a separate budgeted decoder if
in-flight work can block final recognition. Real streaming needs a
cache-aware encoder, chunk decoder state, alignment, revision and flush
semantics in ghost-infer. Add a private cancellable prefix sink in
ghost-voice with turn, revision, frame time, arrival time and alternatives.
Reset on resume, mode or focus changes, lock, mic off and Stop. Preserve
the ordinary final read, echo and hold gates, Smart Turn and grace.
Never put provisional words in the transcript, control API or logs.
Changing the segment timer would also require a voice-stage hook.
No audio, daemon routing or voice settings changed here.

## Reproduction and clocks

Run [the standalone replay](../../tools/desktop-access/engines/README.md#decisions-during-speech)
on batch-5 base `e63bc5e7`. Five development turns use editor, Save and
panel layouts. Twenty-one evaluation turns use review, export, icons and
blank layouts with disjoint final phrases. These are authored stress cases,
with repeated phrases inside a split, no training and no independent
population sample. The spelling rule was debugged on the revue/review
example, so treat this as regression evidence. Each trace supplies prefix
arrival times, intermediate silence and resume, true last syllable and
final recognition separately. The annotations are scripted, with no audio.
The endpoint sees only the last two available strings, labels and 30 ms
of quiet. Final words and the future layout change are withheld.

The 100 and 200 ms timers approximate segment silence in continuous desktop
mode. Only a stable closed production gets 100. Trailing syntax, a repair,
single-word targets such as Save, unstable text or uncertainty keep 200.
Ordinary final recognition is always required. A cut means the timer would
expire at or before resumed speech. Stop counting that turn at its first cut.
Saved time compares uncropped final waits to 200 ms, with zero credit for
cut turns. The fixed short counterfactual includes every trace.

| Policy | Development cuts / 5 | Evaluation cuts / 21 | Evaluation total saved | Evaluation p95 wait on intact turns |
|---|---:|---:|---:|---:|
| 200 ms | 0 | 0 | 0 ms | 200 ms |
| 100 ms | 3 | 5 | 1,600 ms | 100 ms |
| Adaptive | 0 | 0 | 300 ms | 200 ms |

Adaptive saved 100 ms on development. It preserved “click Save … as”,
“click Save, no, Save as”, the negative ending, a list and a tired pause.
All internal gaps here are below 200 ms. A stable complete phrase followed
by an unexpected correction after 100 ms could still be cut. No text-only
rule can rule that out. Keep the existing endpoint until audio trials cover
those pauses. The simulated timer does not move the separately supplied
final timestamps or establish audible feedback latency.

## Target preparation

The [Rust path](../../crates/ghostd/src/desktop/anticipate.rs) scores each
control's best semantic alias. Exact gets 100, textual prefix 90, matching
English consonant prefix 80, one mismatch 60. These are hand-set linear
weights, not probabilities. Break ties by ID. Keep at most two geometry
and passive observer descriptions. Never open an action ticket. The
baseline reproduces [Map::speculate](../../crates/ghostd/src/desktop/fusion.rs)
for the generated ASCII, single-name controls with its three-character
minimum and unique owner. Both use the same final validation.

| Policy | Top two / 13 | Turns with hints / 21 | Wrong first ID | Correct empty / 8 | Useful | Wasted / prepared | Median useful lead |
|---|---:|---:|---:|---:|---:|---:|---:|
| Always empty (101) | 0 | 0 | 0 | 8 | 0 | 0 / 0 | — |
| Unique prefix | 8 | 9 | 1 | 7 | 6 | 7 / 13 | 145 ms |
| 100 | 6 | 6 | 0 | 8 | 4 | 6 / 10 | 140 ms |
| 90 | 10 | 14 | 5 | 5 | 6 | 19 / 25 | 220 ms |
| 80 | 11 | 15 | 5 | 5 | 7 | 22 / 29 | 200 ms |
| 60 | 12 | 16 | 5 | 5 | 8 | 25 / 33 | 185 ms |

Recall uses the last prefix before speech ends. Wrong first counts the
first guess even when the second is right or no target exists. Count a
preparation on entry, retaining a continuing ID across revisions. Useful
requires the exact route and a matching fresh unique control, geometry,
role and observer before the original 750 ms expiry. Lead runs from first
uninterrupted preparation to true speech end. It measures available
overlap. Actual scanning, subscribing and effects were not timed.

On the two Review continuations, two hints provided 320 and 350 ms of
lead against 120 and 170 ms for unique prefix. Export image ranked third
and was lost. A late duplicate invalidated the match and swapped bounds
invalidated the preparation for both policies. Neither earns lead credit.
All thresholds had zero wrong confirmed IDs and zero abandoned-target
confirmations. No actions were dispatched in this harness. A confirmed
description alone still cannot execute. At 60 each extra useful hit cost
nine additional wasted descriptions over unique prefix. Reuse cheap
metadata first and measure before paying for subscriptions or extra scans.

The repair classification agreed with 21/21 annotations including one
replacement, one cancellation and one truncated repair. Explicit corrections
go to a delivered menu and separate spoken choice. Literal mode bypasses
routing. The route matched 21/21 scripted outcomes with 11 exact, five menu,
four abstain and one local chooser. Only one of 20 desktop turns requested a
chooser versus 20 for always-chooser and zero for exact-only. The margins,
quality flags and time left are inputs. No chooser accuracy, repeated
speech savings or real timeout distribution was measured.

## Frozen rules on separate layouts

After debugging, I froze the rules and authored eight more traces with
disjoint mail, board and media layouts and phrases. These are synthetic
transfer checks. The 200 ms timer cut zero turns, always-short cut one
and adaptive cut zero while saving 100 ms total. No wrong or abandoned
ID survived confirmation. Both the duplicate and the swap lost their
preparation. The eight repair and route labels matched.

| Policy | Top two / 6 | Turns with hints / 8 | Wrong first ID | Correct empty / 2 | Useful | Wasted / prepared | Median useful lead |
|---|---:|---:|---:|---:|---:|---:|---:|
| Always empty | 0 | 0 | 0 | 2 | 0 | 0 / 0 | — |
| Unique prefix | 3 | 4 | 1 | 1 | 2 | 3 / 5 | 200 ms |
| 100 | 1 | 2 | 1 | 1 | 1 | 2 / 3 | 205 ms |
| 90 | 5 | 6 | 3 | 1 | 4 | 7 / 11 | 305 ms |
| 80 | 6 | 7 | 3 | 1 | 5 | 7 / 12 | 270 ms |
| 60 | 6 | 7 | 3 | 1 | 5 | 8 / 13 | 270 ms |

## Hosted and local budgets

**No live Jev measurement.** TYPESAFE_API_KEY was absent. The unsigned
[Jev adapter](../../tools/desktop-access/engines/speech_adapters.py) uses
[jev-1.14.0](https://docs.typesafe.ai/models.md), Choice with explicit
uncertainty and Noul for sufficiency. It emits 163 generated requests,
excluding literal mode. Target options enumerate singles and unordered
pairs up to eight fixture controls. Do not scale quadratic options to a
desktop or send its labels. Fake replies test wrong keys, unknown IDs,
low confidence, malformed times and strict expiry. Injecting 1 ms before,
at and after each 35/25/40/5 ms deadline accepts only the first. Rust also
tests cancellation and changed turn, session, mode, epoch and revision.

An 80–300 ms round trip misses every one of these four deadlines and
the 70 ms resolver envelope. At 80, 152, 263 and 300 ms, a serialized
request leaves 220, 148, 37 and 0 ms of 300. The [design](../design/desktop-decisions.md)
already reserves 100 for validation, 100 for dispatch and observation,
60 for feedback and 30 for jitter. A 300 ms answer expires. The
[152/263 ms figures](2026-10-17-jev-confirmation.md) come from a different
Jev trial. Even a parallel 80 ms request helps only if independent work
hides it and its own deadline allows it. A separate offline teacher or
background vocabulary experiment with over 300 ms lead could fit.
Neither gets a place in the foreground path.

Optimized standalone rustc 1.98.1, i5-11600K, one thread, 200 labels,
one first call and 500 warm samples. Preparation including validation and
phonetic scoring took 30.9 µs first, 28.0 µs median and 47.3 µs p95.
A separate synthetic 32 → 16 ReLU → 4 linear forward pass on 200 prepared
feature rows took 42.4, 42.8 and 46.0 µs respectively. This is 576 weights,
2,304 bytes at f32 without biases, 576 bytes at int8 before scales.
No trained model or quantized speedup is claimed. Feature extraction,
queueing, audio contention and platform calls must be timed separately.

Start with thousands of generated turns and independently verified
per-revision labels for stability, continuation, correct IDs including
none, repair spans and resolver benefit under measured costs. Include
homophones, long pauses, corrections after apparently complete speech,
changing layouts and hard negatives. Split by voice, app version, layout
and phrase family before fitting. Compare calibration, tail latency,
coverage at equal wrong-ID counts and premature cuts against these rules.
Use teacher proposals only where terms permit and adjudicate disagreements.
