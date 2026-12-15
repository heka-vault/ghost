# Partial words before silence

**Default:** snapshots on the shared fp32 Parakeet, every 0.4 s of heard
audio, first at 1.4 s of segment (0.4 s of speech after the 1 s pre-roll),
trimmed to the last stable word once more than 3 s follows it
(`PartialConfig::default`, `ghost_voice::partial`). Dictation's live view
uses the same, first at 0.8 s of a piece (a piece has no pre-roll).

Stable words arrive about **0.8 s after each word is spoken** (median), the
first stable word about **1.35 s after speech starts**. While the person
talks, partials take about **2.3 more cores**. The final transcript
was identical in **72 of 72** runs. Final-read latency did not move beyond
run-to-run noise. **24 snapshots** were in flight at a stop and were preempted.

## How it was measured

`cargo run --release -p ghost-voice --example partial-probe -- --reps 3`
on the i5-11600K (6 cores, 12 threads), Ubuntu, ONNX Runtime 1.24.4, four
intra-op threads. Kokoro renders four lines of desktop commands
(`am_michael`, about 2, 5, 10 and 20 s). Each one is played into the real
`ParakeetStt` stage in real time: 20 ms frames, each delivered once its
20 ms has passed, after 1 s of pre-roll and with 0.3 s of quiet before
the stop. No microphone or speaker was used. One warm-up run per line
came first. Each cell below is the median of three repetitions.

- *First stable*: seconds from the first speech frame to the first event
  with a stable word.
- *Lag*: for each word of a reference reading of the whole line (its end
  time from the token frames), the time it first became stable, minus
  when it ended.
- *Stable before stop*: the share of the reference words that were stable
  before the VAD's stop.
- *CPU*: process user+system seconds from the segment's start to 0.3 s
  after its final.
- *Final*: milliseconds from the stop to the `Transcript` frame.
- *10 ms probe*: how late a thread that wants to wake every 10 ms woke
  (p99 / max). It stands in for the audio period.

**The workstation was shared.** Load average was 6.1 at the start and 7.5
at the end, from other agents' builds. Final-read times vary by that much
between runs of the same variant (`off` 20 s: 1,151 ms in the trial run,
1,768 ms here). Treat differences under about 30% as noise.

| variant | length | first stable s | lag p50 s | lag p90 s | stable before stop | snapshots | ms/snapshot | CPU s | final ms | 10 ms probe p99 / max ms |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| off | 2 s | — | — | — | — | 0 | — | 1.09 | 215 | 0.2 / 0.2 |
| off | 5 s | — | — | — | — | 0 | — | 1.66 | 350 | 0.2 / 1.0 |
| off | 10 s | — | — | — | — | 0 | — | 2.82 | 641 | 0.2 / 1.7 |
| off | 20 s | — | — | — | — | 0 | — | 7.14 | 1768 | 0.5 / 3.1 |
| fp32 0.3 s trim 3 | 2 s | 1.19 | 0.52 | 0.95 | 86% | 7 | 217 | 6.98 | 237 | 1.9 / 4.3 |
| fp32 0.3 s trim 3 | 5 s | 1.23 | 0.75 | 1.07 | 93% | 16 | 229 | 17.07 | 356 | 2.1 / 5.4 |
| fp32 0.3 s trim 3 | 10 s | 1.15 | 0.58 | 0.75 | 97% | 32 | 179 | 33.22 | 560 | 0.2 / 3.5 |
| fp32 0.3 s trim 3 | 20 s | 1.14 | 0.66 | 1.04 | 98% | 67 | 175 | 66.48 | 1084 | 1.6 / 7.7 |
| **fp32 0.4 s trim 3** | 2 s | 1.34 | 0.91 | 1.10 | 86% | 6 | 157 | 6.25 | 202 | 0.4 / 1.4 |
| **fp32 0.4 s trim 3** | 5 s | 1.35 | 0.84 | 1.05 | 73% | 12 | 157 | 12.76 | 332 | 0.6 / 2.9 |
| **fp32 0.4 s trim 3** | 10 s | 1.34 | 0.79 | 0.99 | 97% | 24 | 187 | 26.07 | 556 | 0.7 / 6.6 |
| **fp32 0.4 s trim 3** | 20 s | 1.44 | 0.78 | 1.07 | 98% | 51 | 201 | 55.88 | 1109 | 1.9 / 6.7 |
| fp32 0.4 s trim 6 | 2 s | 1.38 | 0.83 | 1.14 | 86% | 5 | 160 | 6.40 | 215 | 0.6 / 1.6 |
| fp32 0.4 s trim 6 | 5 s | 1.37 | 0.85 | 1.01 | 93% | 13 | 221 | 16.04 | 323 | 0.7 / 3.7 |
| fp32 0.4 s trim 6 | 10 s | 1.35 | 0.84 | 0.98 | 93% | 23 | 223 | 29.32 | 516 | 1.3 / 5.8 |
| fp32 0.4 s trim 6 | 20 s | 1.34 | 0.87 | 1.15 | 98% | 51 | 249 | 63.95 | 1159 | 1.1 / 14.3 |
| fp32 0.6 s trim 3 | 2 s | 1.77 | 0.98 | 1.53 | 86% | 4 | 156 | 4.51 | 197 | 0.3 / 1.9 |
| fp32 0.6 s trim 3 | 5 s | 1.83 | 1.11 | 1.32 | 93% | 9 | 172 | 10.46 | 323 | 0.2 / 1.2 |
| fp32 0.6 s trim 3 | 10 s | 1.76 | 1.10 | 1.36 | 72% | 16 | 183 | 18.38 | 572 | 0.3 / 4.2 |
| fp32 0.6 s trim 3 | 20 s | 1.78 | 1.06 | 1.55 | 98% | 35 | 198 | 41.09 | 1270 | 0.7 / 6.3 |
| int8 copy 0.4 s trim 3 | 2 s | 1.72 | 0.92 | 1.48 | 86% | 6 | 112 | 5.41 | 218 | 1.1 / 2.4 |
| int8 copy 0.4 s trim 3 | 5 s | 1.30 | 0.82 | 1.23 | 93% | 13 | 109 | 10.57 | 465 | 0.3 / 2.0 |
| int8 copy 0.4 s trim 3 | 10 s | 1.32 | 0.72 | 0.92 | 93% | 24 | 107 | 18.58 | 597 | 0.2 / 2.5 |
| int8 copy 0.4 s trim 3 | 20 s | 1.75 | 0.89 | 1.56 | 22% | 51 | 113 | 40.45 | 1127 | 0.3 / 3.8 |

## Why this default

- **Cadence.** Going from 0.4 s to 0.3 s cuts the median lag by about
  0.15 s for about 20% more CPU. Going to 0.6 s adds about 0.25 s of lag
  and saves about 25%. The lag is roughly one cadence, plus one read (about
  0.2 s), plus the next word, because the last word is never agreed on. The
  0.4 s cadence sits in the middle. A desktop command is a few words long,
  so 1.35 s to the first stable word is the number that matters most. It
  follows from the pre-roll and two reads, not from the cadence alone.
- **Trim.** Trimming after 3 s instead of 6 s keeps snapshot windows near 3.5 s.
  On 20 s it costs about 12% less CPU and reads about 50 ms faster, with
  the same lag. Without a trim, a 20 s segment's reads would reach 20 s each.
  A trimmed read is placed by the token frames Parakeet now reports
  (`Transcript::frames`, 80 ms each). Words that start before the last
  stable word's end are left out, and up to five words repeated across the
  boundary are dropped.
- **Model.** A separate int8 copy reads in about 110 ms instead of 160–200 ms
  and takes about 0.6 fewer cores. It also keeps another 1.3 GB resident,
  is not preempted by the shared model's final, and in this run agreed on
  only 22% of the 20 s line's words before the stop. Its median there
  includes a run whose snapshots kept disagreeing. The shared fp32 model
  costs no memory, and a final preempts it. The int8 copy is kept in the
  probe (`ParakeetStt::with_partials_model`) for a quieter machine to
  measure again.
- **Final read.** It is never queued behind a snapshot. Any waited read takes
  a `FinalTurn` first (the stage's final, the wake's check, a dictation
  piece). That preempts a snapshot in flight: ONNX Runtime's terminate
  flag stops the encoder, and the decode stops at its next step. No new
  snapshot starts while a final waits. A snapshot due while the model is
  busy is skipped and taken at the next frame with the newest audio. No
  final differed, and no final-read median rose by more than run-to-run
  noise. In this run, every partial final was at or under `off`.
- **Audio period.** With partials on, the 10 ms probe's p99 rose from
  0.2–0.5 ms to 0.4–1.9 ms, and its worst wake from 3.1 to 6.7 ms. That is
  still inside the period. The capture thread's own deadline was not
  measured here. A loaded machine may need the cadence lowered while
  Ghost speaks, or partials paused (they are already off while Ghost
  speaks).

## What it costs

Partials are on only where asked for: desktop command mode
(`WakeListener::commands_with_partials`) and dictation's live view.
The passive wake, sessions and the phone's call have none. In those
modes, each second of speech adds about 2.3 cores of Parakeet. Nothing
is added after the person stops, because a snapshot in flight is
stopped at the stop. Dictation pieces are cut at every half-second
pause, so only uninterrupted speech of a second or more gets snapshots there.

## Not measured

- Real voices, rooms or the microphone. Kokoro reads cleanly, so real
  speech will disagree between passes more often, which means more
  revisions and later stable words.
- Missed Stop and the desktop's effects. No consumer acts on the
  partials yet (see the handoff for the coordinator's change).
- A quiet machine. Repeat these numbers on one before tightening the
  cadence.
