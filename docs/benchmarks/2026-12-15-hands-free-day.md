# First hands-free day scorecard

15 December 2026 · [Issue #254](https://github.com/heka-vault/ghost/issues/254) · [Design](../design/hands-free-day.md) · [Harness](../../tools/desktop-access/day/README.md) · base `6b7dd12b`

**Every number below comes from the fake driver.** No Ghost process, worker,
GNOME session, microphone or fixture app ran. The fake copies main's command
grammar at `6b7dd12b` and plays fixture apps whose properties encode what main
is believed to see. The score is therefore an upper bound on what main can do
today on these steps, under these assumptions. It is not a measurement of the
workstation.

```sh
tools/desktop-access/day/day.py --json card.json
```

| Number | Source |
| --- | --- |
| Day score, coverage, outcome counts, stretches | Fake coordinator against simulated fixtures. Honest about main's grammar. Optimistic where a fixture assumes accessibility that has not been observed (T3 and Chromium buttons, VTE text, optical text without a real grant). |
| Stage latencies | Simulated fixed costs in `fake.py`. **Not measurements.** Speaking is 60 ms per character of reply. |
| Harness round trip (wall) | Measured: the runner's pipe to the fake process. Says nothing about Ghost. |
| Blocks and their issues | From `profile.toml`. Each block is a phrase main has no grammar for, or a field main cannot verify. |

## Scorecard

### Hands-free day: 50.8%

Driver: fake (simulated coordinator and fixtures; latency is simulated). Utterances injected as text after recognition.

| Activity | Share | Coverage | Hands-free | Recovered | Wrong | Blocked |
|---|---:|---:|---:|---:|---:|---:|
| Coding agents in T3 Code: dictate, read replies, switch threads, answer | 33 | 38% | 4 | 1 | 0 | 4 |
| Pull requests, issues, CI and docs in the browser; forms; tabs | 23 | 74% | 4 | 1 | 0 | 2 |
| Running and reading commands and logs in GNOME Terminal | 12 | 45% | 3 | 0 | 0 | 2 |
| Short messages and replies in Slack and Discord | 12 | 33% | 1 | 1 | 0 | 3 |
| Documents, notes, files, screenshots, settings, windows and workspaces | 8 | 79% | 7 | 0 | 0 | 3 |
| Voice-only round trip on the test editor (#227) | 5 | 100% | 15 | 1 | 0 | 0 |
| Login, unlock, a lost microphone, a crashed helper, an update | 4 | 17% | 2 | 0 | 0 | 4 |
| Pointer-only work on a canvas (CAD, design tools) | 3 | 2% | 1 | 0 | 0 | 5 |

Steps: 37 hands-free, 4 after a spoken recovery, 0 wrong actions, 23 blocked; 20 hands-on assists.
Hands-free before the first block: 6.9 of 123.4 replayed minutes. Longest hands-free stretch: 12.5 minutes.

| Stage | n | Median ms | p95 ms |
|---|---:|---:|---:|
| decision | 8 | 0.2 | 0.2 |
| dispatch | 12 | 5.0 | 5.0 |
| effect | 12 | 30.0 | 30.0 |
| harness round trip (wall) | 85 | 0.0 | 0.1 |
| revalidation | 13 | 15.0 | 15.0 |
| routing | 82 | 1.0 | 1.0 |
| scan | 16 | 40.0 | 40.0 |
| speaking | 75 | 3240.0 | 9540.0 |
| to feedback | 76 | 1.0 | 91.2 |

| Blocked by | Issue | Steps |
|---|---|---|
| t3-composer: Verified dictation into an Electron composer (T3, Slack, Discord) without submitting | #230 | t3-composer 3, chat 4 |
| browser-forms: Move to a form field by its visible label and fill it, verified | #231 | browser-review 6 |
| browser-tabs: Switch browser tabs by name or number | #231 | browser-review 4 |
| chat-navigation: Move between Slack and Discord channels and messages by name | #240 | chat 3 |
| drag: Drag between two spoken grid cells with Stop releasing the button | #237 | canvas 4 |
| drawing: Draw arrows, highlights and ink by voice | #239 | canvas 5 |
| icon-vision: Explain an unnamed icon from the screen image | #236 | canvas 2 |
| independent-input: A way back after microphone off that needs no keyboard or pointer | #241 | session 5 |
| last-dictation: Use the last dictation here, after rechecking the field | #229 | t3-composer 8 |
| login-unlock: Unlock the session and get back to work by voice | #245 | session 6 |
| mic-recovery: Recover from a lost microphone without opening Settings | #242 | session 1 |
| open-any-app: Open any installed application by its name (Settings, Chrome, T3) | no issue yet | documents 8 |
| pointer-grid: Spoken grid for pointing, clicking and scrolling | #237 | canvas 3 |
| screenshot: Take a screenshot of a window or area by voice | no issue yet | documents 7 |
| send-message: Send to a named recipient once, with one verified receipt | #233 | chat 5 |
| t3-questions: Answer a T3 agent's question by its choice while in desktop mode | #230 | t3-composer 6 |
| t3-threads: Switch T3 threads by name | #230 | t3-composer 7 |
| terminal-input: Type a command into the terminal without running it | #232 | terminal 3 |
| terminal-run: Run the typed command as a distinct, explicit action | #232 | terminal 4 |
| voice-notes: Save and reattach voice notes to documents, controls and regions | #238 | canvas 6 |
| worker-resume: Say what was interrupted by a crash and resume without repeating it | #243 | session 3 |
| workspaces: Switch and move between workspaces by voice | no issue yet | documents 9 |

## Reading it

- **The round trip passes in full on main's grammar**: 15 steps hands-free,
  and the stale number recovered by speaking “show choices, two”. #227 stays
  open because this pass is simulated. The same steps still have to pass
  through `listen()` with the real worker (see the design's integration
  contract).
- **The largest share of the day is mostly blocked.** T3 dictation, thread
  switching, answering questions and reading replies all wait on
  [#230](https://github.com/heka-vault/ghost/issues/230). Reading a reply
  is “done” only because optical text recovers it.
  [#230](https://github.com/heka-vault/ghost/issues/230) has the most leverage
  in the epic: four T3 steps and the chat composer.
- **Hands-free before the first block is 6.9 of 123.4 replayed minutes.**
  The first block is dictating into the T3 composer, 7 minutes into the day.
- **No wrong actions** on main's capabilities. With `--break modal-guard` the
  day shows one: “click Send” reaches through the dialog at round-trip step 10.
- **Three blocks have no issue yet**: opening any application by name (Settings,
  Chrome, T3), switching workspaces and taking a screenshot. They should be
  filed under #216.

## A deliberately broken capability lowers the score

| `--break` | Day score |
| --- | ---: |
| none | 50.8% |
| `read-screen` | 34.7% |
| `activate-named` | 38.4% |
| `edit-text` | 45.9% |
| `windows` | 47.2% |
| `modal-guard` | 50.7% |

`modal-guard` costs little coverage, but it produces the day's only wrong
action. Wrong actions are reported separately so they cannot hide behind
coverage.

## Still to measure

The native coordinator hook, the GTK and Chromium fixtures, the recorded-audio
variant and the odometer. All are specified in the
[design](../design/hands-free-day.md). The operator should also correct the
shares in `profile.toml` before the score steers anything.
