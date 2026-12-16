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

No microphone, speaker, accessibility bus, operator session or real account
is touched. The session has its own HOME, runtime directory and displays.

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

## The seam for scenario files

`tools/desktop-access/day/scenarios/` (`skydive/`, `demos/`) declare steps as
TOML: `say = [...]`, `expect = {...}`, `forbid = {...}`, a `[fixture]` with
the app and its arguments. To run them here in place of the hard-coded plan,
replace the `plan` built in `inside()` with one read from a scenario file:

- `say` maps to `Request::said` (one request per phrase).
- `[fixture] fixture_app` and `fixture_args` map to `Request::app`; the
  fixture must append its JSON-lines log to the session directory, as
  `desktop.py` and the day fixtures' `--log` do.
- `expect` and `forbid` need an evaluator over the fixture's
  `--state-out` JSON (the day harness has one,
  `tools/desktop-access/day/`), called from `check`.
- Scenario disturbances (scale, lag, duplicate labels, modals) are fixture
  arguments and need no change here.

The day fixtures (`mail_drafts.py` and the rest) use GTK widgets at default
sizes; the evidence map's OCR reads 20 px text reliably and misses some
14 px button text, so expect those to need either larger text in the
fixtures or better OCR before they pass.
