# Spoken requests through the whole loop

The synthetic test framework for Ghost's own session: recorded speech
through the real recognition stage, the coordinator's seat loop, Jev, the
seat worker on a headless Ghost session, and fixture apps checked in their
own logs. It is an ignored Rust test so it shares the coordinator's code,
not a copy of it:
[`crates/ghostd/src/desktop/coordinator/e2e.rs`](../../../crates/ghostd/src/desktop/coordinator/e2e.rs).
Results so far: [docs/benchmarks/2026-12-15-end-to-end.md](../../../docs/benchmarks/2026-12-15-end-to-end.md).

## Run it

Build the compositor once into a disposable prefix (about ten minutes;
see [compositor/README.md](../../../compositor/README.md) for the
prerequisites), then:

```sh
compositor/build /tmp/ghost-e2e-prefix --lab        # once
tools/desktop-access/e2e/run.sh /tmp/ghost-e2e-prefix --release             # offline
tools/desktop-access/e2e/run.sh /tmp/ghost-e2e-prefix --release --live      # live Jev
tools/desktop-access/e2e/run.sh /tmp/ghost-e2e-prefix --release --clicks 3  # shorter
```

- **Offline** (the default): a fixture Jev answers every closed question as a
  confident Jev would, after 90 ms. Nothing leaves the machine.
- **Live** (`--live`): TypeSafe's direct route with the real model. The
  script reads the vault's access file, fetches `TYPESAFE_API_KEY` into its
  own environment for this run only, and passes it through the session to
  the test process (`compositor/session --keep-env`). It is never printed or
  written. Fixture content only goes out: words the test speaks, labels of
  fixture apps and crops of fixture windows. Each answer's choice and
  confidence is printed (`e2e jev …`), never the state sent.
- Needs: the speech models in `~/.cache/ghost` (Parakeet, Silero, Kokoro and
  its voices; `GHOST_CACHE_DIR` to point elsewhere), ONNX Runtime 1.24.4 there
  (`ORT_DYLIB_PATH` to override), system Python 3 with GTK 4 and PyGObject,
  Tesseract with English data, and for the T3 stand-in the cached Electron
  44.4.2 zip (unpacked into the prefix on first use; without it the seventh
  scenario is skipped).
- Time: the release build is about eight minutes when sources changed. A run
  with twenty clicks takes about four minutes after that; `--clicks 3` about
  two.
- Output: the per-request table and the per-stage click summary print at the
  end and go to `$GHOST_E2E_OUT/timings.md` (default `/tmp/ghost-e2e`).
  Rendered speech is cached in `$GHOST_E2E_UTTERANCES` (default
  `/tmp/ghost-e2e-utterances`). Worker diagnostics (`seat: …`, kinds and
  numbers only) and the test's `e2e …` lines go to the terminal.
  `GHOST_SEAT_DEBUG_FRAMES=DIR` also writes each Look's output pixels there
  (fixture content only, for debugging).
  `GHOST_E2E_DESKTOP_TRACE=DIR` turns on the operator's trial trace for the
  run with `DIR` as the state folder: one record per request and the frames
  the worker read, under `DIR/ghost-desktop/trace/`, read back with
  `XDG_STATE_HOME=DIR ghostd desktop-trace show` (fixture content only).

No microphone, speaker, accessibility bus, operator session or real account
is touched. The session has its own HOME, runtime directory and displays.

## On several machines

[`fleet/`](fleet/README.md) runs the same scenarios in containers on the
fleet's machines at once, one session per machine, and scores the shards
together with `score.py`. `run.sh` takes prebuilt binaries for it
(`GHOST_E2E_TEST_BIN`, `GHOST_E2E_GHOSTD`), a key already in its
environment for `--live`, `GHOST_E2E_COMMIT` where there is no git, and
`GHOST_E2E_SCORE=0` to leave a shard unscored. What a container run gives
against a native one: [docs/benchmarks/2026-12-17-fleet-rig.md](../../../docs/benchmarks/2026-12-17-fleet-rig.md).

## What one run does

1. Outside the session, the test starts `compositor/session --demo` with
   itself as the owner. Inside, it adopts descriptors 80–83 and starts the
   seat worker (`ghostd --desktop-worker --seat`) on a copy of them.
2. It writes the session's application catalog (`calculator.desktop`) and
   starts the fixture apps from `tools/desktop-access/day/fixtures/desktop.py`
   (`drafts`, then `chat`), and the T3 stand-in
   (`tools/desktop-access/electron/threads.html`).
3. For each request it renders the words with Kokoro (`am_michael`, cached),
   trims trailing quiet so the end of the audio is the last syllable, and
   plays half a second of quiet then the request into the scripted
   microphone at real time. Parakeet reads it in the same
   `WakeListener::commands_with_partials` pipeline the daemon uses.
4. The coordinator's seat loop (`coordinator/desk.rs`) runs exactly as in the
   daemon and reports a `Trace` per request: monotonic times for speech end,
   final words, each Jev answer, evidence, permit, pointer motion, input,
   verification and feedback, plus the outcome and Ghost's sentence.
5. The test checks each request in the fixture's own log (or the
   compositor's scene, for a move) and prints the tables.

## Declaring a request

A request is one entry in the plan in `e2e.rs` (`struct Request`):

```rust
plan.push(Request {
    app: Some("chat"),                 // a fixture to start first, if any
    known: None,                       // Some(reason): a named, expected failure
    said: "Find all the comments that mention ghost.",
    check: |trace| if trace.count == 2 { Ok(()) } else { Err(format!("{} marked", trace.count)) },
});
```

`check` reads the fixture's own log (`events("drafts")`, `lab()`), the
compositor's scene through the trace, or both. A held click (Jev could not
call the consequences ordinary) is answered with a spoken “Yes.” by the
driver, as the operator would; the row then says “(after yes)” and the
timings count from the yes. Known failures are reported under the table
and do not fail the run.

## The scenario feed (issue #259)

```sh
tools/desktop-access/e2e/run.sh PREFIX --release --live --scenarios           # all 26
tools/desktop-access/e2e/run.sh PREFIX --release --scenarios accept-07-checkout-cart
```

`--scenarios` replaces the fixed requests with the scenario files under
`tools/desktop-access/day/scenarios/` (`skydive/` and `demos/`, or the
names given). For each scenario the test starts its real fixture app from
`tools/desktop-access/day/fixtures/` with `--log` and `--state-out`, speaks
each step's `say` (and its `recover` when the outcome did not hold), and
appends one record per step to `$GHOST_E2E_OUT/<run>/steps.jsonl`: what was
said and heard, every line Ghost said, each seat trace (kind, outcome, stage
times), the fixture's state before and after, and the newest plain-view
frame of each output. Nothing is judged in Rust.

[score.py](score.py) then judges the records with the day harness's own
checks (`day.py`'s `failing` and `holding`) and writes:

- **the scorecard** in the day harness's format, marked as the real loop
  (`simulated: false`, `audio: true`) in `<run>/scorecard.md` and `.json`.
  It never reads or mixes the fake driver's numbers.
- **the failure ledger**, appended to
  [docs/benchmarks/ledger/skydive-real.jsonl](../../../docs/benchmarks/ledger/skydive-real.jsonl)
  and [skydive-real.md](../../../docs/benchmarks/ledger/skydive-real.md),
  never rewritten: one entry per failing step with the scenario and its
  Skydive demonstration, the request, what was heard, what Ghost said and
  did, what should have happened, the evidence, the stage that failed
  first, the timings, every fixture field the step changed, and a picture
  of the plain views at that moment under `ledger/shots/<run>/`.

The stage is the first that failed: **hearing** (the recognizer's words
cover under 85 % of the request's), **Jev** (heard, but not understood as a
task, or held for a yes, or the target not bound), **seeing** (“I don't
see …”), **acting** (refused or uncertain at the seat) or **verifying**
(Ghost acted or said it did, and the fixture does not show the outcome).

The scenario files were written against the fake's world model.
[fixture_state.py](fixture_state.py) maps each real fixture's state onto those paths.
A path no adapter maps is *unobservable*: its check fails and the ledger
lists it, so a harness gap is never a pass. The fake's disturbance events
(scale, lag, duplicate labels, modals) are start-time flags of the real
fixtures and are not reproduced mid-scenario; the ledger says so.

`score.py holds SCENARIO INDEX STATE SAID` is what the test asks before a
recovery; `score.py plan` writes the plan the test reads (the daemon has no
TOML parser, and none was added).
