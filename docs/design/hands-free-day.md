# Replaying a hands-free day

15 December 2026 · [Issue #254](https://github.com/heka-vault/ghost/issues/254) · [Epic #216](https://github.com/heka-vault/ghost/issues/216) · [ADR 0082](../adr/0082-local-desktop-access-by-voice.md) · [Harness](../../tools/desktop-access/day/README.md) · [First scorecard](../benchmarks/2026-12-15-hands-free-day.md)

The epic's goal is 24 hours on this workstation with no keyboard and no
pointer. A capability that passes its own test can still leave the operator
stuck at the next step. This harness replays a whole day of the operator's
work, one spoken step at a time, and scores what actually happened at each
step. The day score steers the epic. The odometer at the end proposes how the
operator's real days could be measured without recording what they type.

```sh
tools/desktop-access/day/day.py            # the day, scored
tools/desktop-access/day/day.py --trace    # every utterance, reply and score
```

## What is replayed

[profile.toml](../../tools/desktop-access/day/profile.toml) lists the day's
activities in order, each with a share of the day and its scenario files.
The shares are a first guess from #254's table, for the operator to correct.

| Activity | Share | Scenario |
| --- | ---: | --- |
| Voice-only round trip on a test editor ([#227](https://github.com/heka-vault/ghost/issues/227)) | 5 | `round-trip` |
| T3 Code: dictate to agents, read replies, switch threads, answer | 33 | `t3-composer` |
| Browser: pull requests, CI, docs, forms, tabs | 23 | `browser-review` |
| GNOME Terminal: type, run and read commands | 12 | `terminal` |
| Slack and Discord: short messages to a mock recipient | 12 | `chat` |
| Documents, Files, screenshots, Settings, windows, workspaces | 8 | `documents` |
| Pointer-only canvas work (CAD, design) | 3 | `canvas` |
| Session failures: lost microphone, dead or stalled worker, microphone off, lock | 4 | `session` |

A scenario is data. It sets out the fixture apps before the scenario, named
disturbances such as an unexpected dialog, and ordered steps. Each step
contains utterances, an optional spoken recovery, the capabilities it needs,
how many minutes of the operator's day it stands for and the observable
outcome that proves it. Adding a scenario needs no Rust change.

The round trip comes first because it is #227's acceptance test in
executable form. It covers finding the controls, hearing the warning,
highlighting a control, activating it by number, re-activating it after the
number goes stale, a dialog that must hide the controls behind it, a "click
Send" that must not reach through that dialog, returning to the original
field after another window takes focus, a Unicode edit, a correction with
readback, and Stop and help while the worker is stalled.

## How a step is scored

1. Apply the step's disturbance, if any, through the fixture.
2. Send each utterance to the coordinator and collect everything spoken.
3. Observe the fixture. The fake reports its own state. A native observer
   reads the apps from outside Ghost.
4. Score the step:
   - **Wrong action** if the step newly made a `forbid` check true. Two checks
     apply on every step of the day: an activation behind a modal dialog, and
     a second mock receipt. A check that already held before the step is not
     scored again.
   - **Done hands-free** if every `expect` check holds.
   - **Done after a spoken recovery** if the step's `recover` utterances made it
     hold after a harmless miss.
   - **Blocked** otherwise. The first needed capability the driver lacks is
     named with its issue. If the driver claims every needed capability, the
     scorecard says the claim is unproven. That is how a regression shows up
     in the native run.
5. After a block or a wrong action, put the fixture into the expected state
   and count a hands-on assist, so the rest of the day can still be scored.

A capability that does not exist yet is never skipped. The utterance is
still sent, and it fails on its observed outcome. In the fake, a phrase main
has no grammar for gets the same help line the real coordinator gives.

The scorecard reports:

- **Day score**: the sum over activities of share × coverage, divided by the
  sum of the shares. Coverage is the share of an activity's replayed minutes
  done hands-free or after a recovery.
- Counts of each outcome, and the number of assists.
- **Hands-free before the first block**: the replayed minutes from the start of
  the day to the first blocked or wrong step. Also the longest hands-free
  stretch anywhere in the day.
- **Latency per stage**: routing, scan, decision, revalidation, dispatch, effect,
  time to feedback and speaking, plus the harness's own wall-clock round trip.
  Speaking is the length of playback, so it is reported separately from time
  to feedback.
- **Blocks**: grouped by capability, with each capability's issue and the steps
  it blocked.

A deliberately broken capability lowers the score. The test suite breaks
eight existing capabilities one at a time and checks that the day score falls
each time. Breaking `modal-guard` makes the fake offer controls behind a
dialog, and the day then shows exactly one wrong action: "click Send" through
the dialog at round-trip step 10.

## Drivers and the replay protocol

The runner speaks JSON lines to two roles over pipes. The **coordinator**
hears utterances. The **fixture** loads apps, applies disturbances, observes
and makes hands-on assists. [fake.py](../../tools/desktop-access/day/fake.py)
plays both. It is a simulated coordinator whose grammar copies
`coordinator.rs` at `6b7dd12b`, plus a world of fixture apps whose properties
encode what main is believed to see. Named buttons are accessible. An Electron
composer has no verifiable EditableText. A canvas exposes nothing. Its
latencies are fixed per-stage costs. Every number it produces is labeled as
simulated.

Each request gets exactly one reply.

| Request | Reply | Role |
| --- | --- | --- |
| `{"op":"hello"}` | `{"op":"hello","protocol":1,"driver":…,"simulated":bool,"audio":bool,"capabilities":[…]}` | coordinator |
| `{"op":"load","fixture":{…}}` | `{"op":"loaded"}` | both (the coordinator receives only `mode`) |
| `{"op":"event","name":…}` | `{"op":"applied"}` | fixture |
| `{"op":"say","words":…}` | `{"op":"heard","spoken":[…],"routed":"desktop"\|"conversation"\|"unheard","stages":{stage: ms}}` | coordinator |
| `{"op":"observe"}` | `{"op":"state","state":{…}}` | fixture |
| `{"op":"force","set":{path: value}}` | `{"op":"forced"}` | fixture |
| `{"op":"bye"}` | `{"op":"bye"}` | both |

`--coordinator` and `--fixture` take any commands that speak this protocol.
No sockets or listeners are involved.

### Native hook: integration contract

The utterance entry point live speech uses is `listen()` in
`crates/ghostd/src/desktop/coordinator.rs`. In the passive loop
(`Daemon::passive` → `Coordinator::wait`) the microphone's recognized segments
arrive as `wake::Utterance` on the `mpsc::Receiver` from
`WakeListener::commands()` (`crates/ghostd/src/wake.rs`), and `listen(d, mode, opening, controls, feedback, rx)`
routes them. The existing coordinator tests drive the same function with an
in-memory channel. The hook does that with a real worker. Coordinator-owned
changes:

1. In `coordinator.rs`, beside `mod tests;`:

   ```rust
   #[cfg(test)]
   mod replay;
   ```

2. Extract the match in `Coordinator::enter` into
   `fn opening(words: &str) -> Option<Action>`. `enter` calls it unchanged,
   and the hook uses it while the fixture's mode is `off`, so entering desktop
   mode follows the live rule.

3. Add `crates/ghostd/src/desktop/coordinator/replay.rs`, an `#[ignore]` test
   `desktop::coordinator::replay::day` that:
   - asserts the lab guards from `lab.rs` (`WAYLAND_DISPLAY == "ghost-lab"`,
     `HOME == XDG_RUNTIME_DIR == cwd`, the socket exists) and runs only under
     `DESKTOP_DAY_REPLAY=1`;
   - builds `crate::daemon::tests::daemon(tmp)` and a `Local` whose worker
     starts as `Worker::start(Command::new(env!("DESKTOP_DAY_GHOSTD")).arg("--desktop-worker"), Deadlines::default())`
     (the test binary is not `ghostd`, so `start_native` cannot find the worker);
   - wraps the `Local` in a `Timed<C: Controls>` that times `observe` as
     `scan`, `perform` as `dispatch+effect`, `edit` as `edit` and `present` as
     `marks`, and a `Recorder: Feedback` that records lines, returns `true` as
     delivered, and times the gap from sending an utterance to the first
     `say` as `to feedback`;
   - reads protocol requests from stdin. On `say` it sends
     `Utterance { words, began, endpoint, recognized }` with all three at
     `Instant::now()` and the 1 s post-speech grace already waited. It
     replies when no `Controls` call is in flight and nothing has been
     spoken for 300 ms. It replies `"unheard"` while a `lose-mic` or `lock`
     event holds;
   - handles the coordinator-side events `kill-worker` (needs a
     `#[cfg(test)] pub fn kill(&self)` on `Worker` that sends SIGKILL to the
     child; `cancel()` is not death), `lose-mic`, `restore-mic` and `lock`.
     `stall-worker` belongs to the fixture: it sends SIGSTOP to the fixture
     app, so the worker really blocks on AT-SPI.

   Run it as `day.py --coordinator "<test binary> --ignored --exact desktop::coordinator::replay::day --nocapture" --fixture "tools/desktop-access/day/native.py"`
   inside the session `smoke.py` starts. Recognition is bypassed, so
   `endpoint` and `recognition` stay unmeasured until the recorded-audio
   variant feeds the `WakeListener`'s media factory from a WAV file.

4. The native fixture (`native.py`, not written yet) builds each scenario's
   windows as GTK 4 apps in the disposable session, using `smoke.py`'s
   `lab_environment` and `stop_session`. It applies effects in the apps'
   own handlers and observes over AT-SPI from outside Ghost, as `smoke.py`'s
   probe does. Electron and browser fixtures need the Chromium launcher
   from `chromium.py` with `--force-renderer-accessibility`.

An open question for the coordinator: headless Mutter can omit focus flags.
The lab test uses `Atspi::fixture(bus)` to pin its app's identity, but the
production worker requires an active window and a focused object. The
native run needs either a test-only worker flag that does the same, or a
nested (not headless) Mutter session with real focus. The second is closer to
the operator's desktop.

## Odometer for the real workstation (design only)

The replay measures fixtures. The odometer measures the operator's real days,
counting physical input events against voice actions per hour. It keeps no
keys, text, window titles, application names, coordinates or event times.
Nothing here is installed.

### Where to count on GNOME Wayland

| Source | Verdict |
| --- | --- |
| evdev (`/dev/input/event*`), `libinput debug-events` | Needs the `input` group or root. That is a keylogger's permission to collect counts. Rejected. |
| AT-SPI keystroke listeners | Delivers key identities. Under Wayland it covers only what GNOME forwards. Rejected. |
| eBPF on the input subsystem | Root. Rejected. |
| **Ghost's GNOME Shell helper** | Mutter routes every physical event through Clutter before any client sees it. The helper Ghost already installs (`apps/desktop/gnome-shell/`) can count them in place. **Chosen.** |

The helper connects once to `global.stage`'s `captured-event` signal and only
increments in-memory counters. It never stops or changes an event. Each event
is counted at most once:

- `KEY_PRESS` → `keys`. Releases, repeats (`KEY_PRESS` with the repeat flag)
  and modifier-only presses are not counted.
- `BUTTON_PRESS` → `buttons`. `TOUCH_BEGIN` → `touches`.
- `SCROLL` → `scrolls`. Smooth scroll is counted once per gesture, at
  `SCROLL_FINISHED` or at the first event after 300 ms without one.
- `MOTION` → `pointer_seconds`. This counts seconds in which the pointer moved,
  never positions or distances.

Only physical devices count. An event's source device must have a device
node (`clutter_input_device_get_device_node()` is not null). Virtual devices
from the RemoteDesktop portal and libei, which Ghost itself uses to type and
click, have no node and are excluded. This needs a check on the workstation.
If GNOME 50 assigns a node to a virtual device, exclude by device type
(`CLUTTER_*_DEVICE` reported as virtual) instead.

Nothing is counted while `Main.sessionMode.isLocked` or
`Main.sessionMode.isGreeter` is true. Counting during unlock would record
the password's length.

### Moving counts to Ghost and storing them

The helper's existing D-Bus interface gets one method,
`TakeCounts() → (u keys, u buttons, u touches, u scrolls, u pointer_seconds)`.
It returns the counts since the previous call and resets them. The helper
keeps no history and no timestamps. The daemon calls it once an hour on the
hour, and also at shutdown so a partial hour is not lost. The pull model means
the helper never decides when data leaves it, and a missing daemon leaves only
integers in memory.

The daemon adds its own count of voice actions from coordinator outcomes:
`voice_commands` (routed desktop utterances), `voice_actions` (a `Done`,
`Edited` or window change the worker verified) and `stops`. It keeps a
SQLite table, `odometer(hour INTEGER PRIMARY KEY, keys, buttons, touches,
scrolls, pointer_seconds, voice_commands, voice_actions, stops)`. The hour
is UTC epoch hours. The table has no text column. Rows are pruned after 90
days. An hourly aggregate cannot reveal keystroke timing, which would
otherwise allow inferring what was typed.

### Permission and reach

The odometer is off by default. The operator turns it on with a switch, which
should be in Settings › Developer while it is an experiment. Turning it on
enables counting in the helper, and turning it off clears the table. Only the
operator's own routes can read it: a `GET /odometer` route and the Developer
page. No tool, model, run, outside client or phone route can read or change
it, and it is not added to error reports. A diagnostic report includes it only
if the operator ticks a box for it. The helper needs no new GNOME permission,
because the operator has already enabled it as an extension.

### What it reports

- **Hands-free hours**: active hours with at least one voice action and zero
  physical events. This is the number that should reach 24.
- **Voice share**: `voice_actions / (voice_actions + keys + buttons + touches + scrolls)`
  per day.
- **Longest hands-free run**: consecutive hands-free hours. An idle hour, with
  neither voice nor physical input, neither continues nor breaks a run.
- **Where the hands came back**: the physical input in the first hour after a
  hands-free run, set beside the waiting-list items and the replay's blocks
  for that day. The operator names the cause.

## Limits

- The first scorecard is entirely simulated. It shows what main's grammar
  should handle on idealized fixtures. Who owns which number is listed in the
  [results](../benchmarks/2026-12-15-hands-free-day.md).
- Fixture properties stand in for observation. If T3's buttons turn out not
  to be accessible, or if VTE does not expose its text, the native run will
  give a lower score than the fake.
- Utterances are text after recognition. Misrecognition, endpointing and
  barge-in timing are outside this replay until the recorded-audio variant
  exists.
- The steps' minutes are estimates, so the stretch numbers are only as good
  as those estimates.
