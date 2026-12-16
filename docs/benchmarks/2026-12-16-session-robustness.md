# Session robustness on a slow machine

16 December 2026, cycle 3 of the Ghost Desktop loop (issue #259), branch
`t3/loop3-session` on `0eb9c086`. The source is the virtual-machine round of
the same day (`docs/benchmarks/vm/2026-12-16-round.md` on `t3/vm-rig`). A real
install there scored between 0 and 5 of 10 spoken requests. Three of its bugs
belong to the seat and the session, and they outrank scenario score this cycle.

## What was wrong

| VM bug | Cause found | Fix |
|---|---|---|
| 1. The seat channel was retired after a slow reply and never recovered (live Jev 0/10) | `Channel::exchange` shut the socket down when a reply took over 300 ms. Every replacement worker got a `dup` of that socket (`adopted()` is `try_clone`), so its first exchange failed too. A worker killed mid-request also left its late reply in the shared queue, and the next worker read it as its own receipt. | A late reply retires its own request (`Lost::Late`, reported uncertain, never replayed). The channel counts owed replies and drops them before it sends again: the compositor answers every request exactly once, in order, on a seqpacket socket. The wait adapts: 2 s at first, then twice the slowest reply, up to 6 s. A replacement worker gets **new endpoints** from the session supervisor over a renewal line at descriptor 84 (`compositor::renew`, session ABI 2). The Stop eventfd travels with the request, so every Stop handle stays valid. The worker asks for the grant again (HEARTBEAT, then AUTHORIZE) on a committed export. |
| 2. "The screen changed before I could act" on a still screen (6 of 10 in run 061304) | Three causes, all of which strike more often on a slow machine: **(a)** the compositor accepted input only on the output's *newest* export, under 100 ms old, so any repaint between look and press refused it. Ghost's own warm pair requests repaint every 150 ms while the person speaks. **(b)** The worker waited 150 ms for an export (80 ms after typing, 600 ms in total to re-arm), and when a frame came late it answered "changed". **(c)** The compositor's heartbeat watchdog revoked the seat whenever its own loop went 500 ms without processing a request, even with heartbeats queued and nothing held. That moved the generation and epoch, so all evidence went stale. | (a) Each output keeps its last 16 exports, each with the damage since it was taken. An input may name any of them while the epoch and generation hold and nothing changed inside its box. A record is trusted for up to 10 s. (b) Every frame and effect wait in the worker stretches by how much slower exports arrive and the compositor replies here than on the workstation (`Desk::patient`, 1× to 8×). (c) The watchdog revokes only while something is held, and never with a request waiting in the queue. |
| 3. Tile reported as not placed when it was (run 060452) | Verifying a placement had 700 ms, with 150 ms export waits inside it. Resizing a GTK window on a software renderer (configure, client commit, then a render and readback of the output) takes longer than that. | The same adaptive waits. |

Also fixed, for the coordinator: a paired frame whose displayed pixels or geometry changed is a new frame (`capture/seat.rs`; it hid Ghost's own marks from verification). Also added: a typed receipt and a guarded send (item 5, below).

## Time budgets in the seat path (bug 4)

| Budget | Where | Was | Now | Reason |
|---|---|---|---|---|
| Control reply | `compositor/wire.rs` `REPLY` | 300 ms, then the channel is retired | 2 s, adapts to 2× the slowest reply (6 s at most). Retires the request only. | The reply waits on Sway's loop, which one render and readback of every output can hold. Nothing else waits on it: Stop has its own descriptor, and a request is never replayed. |
| Owed reply drain | `wire.rs` `settle` | none | one budget per owed reply, then `Busy` with nothing sent | Never more than one request in flight. |
| Evidence age | `ghost.c` input check | 100 ms, newest export only | 10 s, any of the last 16 exports, with no damage in the box since it was taken | Damage, epoch and generation decide. The age only bounds trust in one record. |
| Heartbeat expiry | `ghost.c` `expiry` | 500 ms from the last heartbeat or sample, then revoke | 500 ms from the last request processed; revokes only while something is held and no request is waiting | It is a dead-man switch for held input. A busy loop is not a dead owner. |
| Export waits (150, 200, 300 ms; 80 and 60 ms after typing; 100 ms settle; 125 ms marks) | `worker/desk.rs`, `seat/*.rs` (`export`, `action_frame`) | fixed | × measured pace ÷ 30 ms, 1× to 8× | 30 ms is a sampled export's arrival time on the workstation's GPU. The pace is the slowest recent arrival, decaying by a quarter per sample, and is learned only from arrivals and silent timeouts. |
| Effect windows (`EFFECT` 700 ms, `HOVER` 400 ms, re-arm 600 ms, ticket renewal 400 and 700 ms, same-name check 1.5 s, drag settle 850 ms) | same | fixed | × pace, as above | Each is a number of frames plus the client's own repaint. |
| Look | `LOOK` 1.8 s, inner waits 250 and 900 ms | 1.8 s | `LOOK` × pace (a one-token change in `Desk::look`); the inner waits are unchanged | `Desk::look` belongs to SEEING this cycle. Its exports are paced through `export`. |
| Launch | 8 s | unchanged | — | Already generous for the first window of an app. |
| Seat request | `worker/mod.rs` 6 s (Look 6 s, Launch 10 s) | unchanged | — | The outer bound. A request killed by it leaves a worker that is now replaced on new endpoints. |
| Renewal | `inherit.rs` `RENEW_WAIT` | — | 6 s | The supervisor waits up to 3 s for Sway's revocation. |
| Heartbeat thread | `HEARTBEAT` 150 ms, `WARM_EVERY` 150 ms | unchanged | — | Under the compositor's 200 ms contract. Warm pairs no longer invalidate evidence. |
| Reply pace | `wire.rs` `pace`, read by `Desk::patient` | — | the slowest recent reply, decaying by a quarter per reply | A busy loop slows every reply between a look and its verification, not only frames. Without this, run 1 failed 0.3 s and 1 s replies. |

## Tests that reproduce each bug

| Test | Reproduces | On `main` |
|---|---|---|
| `compositor::wire::tests::a_late_reply_retires_its_request_not_the_channel` | bug 1: replies at 0.3, 1 and 3 s, scaled to a 200 ms test budget as 30, 100 and 300 ms | fails: the first late reply closes the channel |
| `compositor::wire::tests::nothing_is_sent_while_a_reply_is_still_owed` | at most one request in flight; nothing replayed | no owed-reply accounting |
| `compositor::inherit::tests::a_replacement_worker_gets_new_endpoints_not_a_copy` | bug 1, a worker killed mid-request: on a copy of the socket the next worker reads the dead worker's reply as its own (asserted), and after renewal it gets its own | no renewal |
| `compositor::inherit::tests::a_refused_renewal_keeps_nothing_and_says_so` | a supervisor's `F` | — |
| `worker::desk::tests::waits_stretch_with_how_slowly_exports_arrive` | bugs 2b, 3 and 4 | fixed waits |
| `capture::seat::tests::a_pair_whose_display_or_geometry_changed_is_a_new_frame` | item 6 | the mark case fails |
| `worker::desk::tests::a_send_needs_the_field_that_took_the_text_unchanged` | item 5 | — |
| `slow_compositor_lab`, `killed_worker_lab` (ignored; native) | bugs 1–3 on a real SwayFX lab build | see below |

## Lab results

Real SwayFX 0.6.1 lab build (`compositor/build --lab`) with this branch's
`ghost.c`, two headless outputs (800 × 600 at 1×, 1600 × 1200 at 2×), the
`desktop.py` board and chat fixtures, `slow_compositor_lab` and
`killed_worker_lab` ([session_lab.rs](../../crates/ghostd/src/desktop/seat/session_lab.rs)).
The workstation was shared with three other agents' builds. The 1-minute
load average at the start of each profile is given, and **every timing
taken above a load of about 10 is indicative only**. Each profile is a new
session doing two rounds of Look, then tile the board left, tile chat right,
and raise the board.

**Before** is no single build of `main`. `main`'s compositor cannot inject
latency, and `main`'s client retires the channel on the first reply over
300 ms. That is what HARNESS measured on `main` with its relay
(`docs/benchmarks/2026-12-16-slow-machine.md` on `t3/loop3-harness`,
355eafff): 0 of 11 requests, `seat: channel retired` more than 40 times in
114 s, and no recovery. The middle column is this branch before reply
latency fed the worker's waits and before the evidence bound was raised
from 3 s to 10 s (run 1). The right column is the final code (run 2).

| Reply delay | Load | Run 1: Verified of 8 | Run 2: Verified of 8 | Run 2 time per tile | Channel closed |
|---|---|---|---|---|---|
| 0 | 13.9 / 14.6 | 8 | 8 | 14–50 ms | never |
| 0.3 s | 16.0 / 15.7 | 2 (4 Unverified, 2 Changed) | **8** | 2.4–2.8 s | never |
| 1 s | 15.2 / 12.4 | 1 (Look only; 6 Changed) | **8** | 8–12 s | never |
| 3 s | 9.5 / 7.2 | — (stopped) | Looks 2/2; tiles and raises 2/6 (2 Changed, 2 Unverified) | 15–30 s | never; budget adapted to 6 s |

At 3 s a reply, one window action takes more exchanges than the worker's own
6 s per-request budget (`worker/mod.rs`), so some waits are cut. The session
stays usable, and the next request works. Whether to stretch that outer
budget too is open; a voice user would not wait 30 s anyway.

**Killed worker** (`killed_worker_lab`, 400 ms replies, load 1.8): a worker
process acting in a loop was SIGKILLed with a request in flight.
`compositor::renew` returned new endpoints in **333 ms**, the new worker's
grant was given again on a committed export, and the replacement **verified
3 of 3** tiles (3.2–3.6 s each at 400 ms replies). On `main` the
replacement gets a copy of the same socket. The unit test
`a_replacement_worker_gets_new_endpoints_not_a_copy` shows that copy
reading the dead worker's reply as its own receipt.

**HARNESS's slow profile** (350 ms replies, 1100 ms frames, llvmpipe;
load 2.0): Looks failed (14–15 s) and the tiles were Unverified or Changed;
the channel never closed. This is **not comparable** with HARNESS's
baseline. This lab's `GHOST_LAB_FRAME_DELAY_MS` sleeps inside Sway's loop on
every capture of both outputs, previews included, so each frame cycle takes
over 4 s. HARNESS's relay delays only the frame announcements to the
worker and does not block Sway. The comparable after-number is
`run.sh --slow` with the relay on this branch, which is left to the
coordinator's integration run. Raw lines: `lab <profile> <action> <outcome> <ms>
closed= budget_ms= owed= pace_ms=`.

## Item 5: a typed receipt and a guarded send

A verified `Type` returns `Done.typed: Option<Typed>` with `{ field:
FieldRef { surface, protected }, serial, nonempty, generation }`, where
`serial` is the field's text-input commit serial once the text is in.
`Request::ClickIf { view, number, typed }` presses only when the same field
is still the keyboard destination in the same generation, it is not
protected and the text was not empty. The serial is only information: by
the operator's direction an app that commits on a cursor move must not
block a send. Otherwise nothing is pressed and the reason is
`Reason::DraftChanged`. `View.focused_field` names the focused text field by
the same identity. A Look costs one more INSPECT and one FIELDS exchange to
fill it. The VM's empty send (run 061304) needs FLOW to route "send it"
through `ClickIf`.

## Refusal paths left in the seat

The operator asked on 16 December for fewer refusals: a refusal is a failure
for someone who cannot reach for a mouse. In `worker/desk.rs` and
`seat/*.rs` after this change:

- **Changed** (nothing sent; 22 sites in `desk.rs`, 19 in `seat/*.rs`).
  These cover a target no longer unique or no longer showing its words, a
  view other than the one announced, focus moving between resolving a
  field and typing into it, a window's generation or epoch moving under a
  request, and no committed export within the (now adaptive) wait. Click,
  Type, window actions and Launch now look again or run once more on
  Changed before answering. Drag, Scroll and Annotate still answer Changed
  at once, because their evidence is a path or a viewport the coordinator
  chose.
- **Refused** (11 + 9): requests Ghost may not make or that match nothing.
  These cover no such window, several windows by that name, no text field,
  a protected field, a stale `ClickIf` receipt (`DraftChanged`), and no
  other monitor. These protect the operator's protected fields and avoid
  guessing between two targets.
- **Unavailable** (8 + 4): no seat, a closed channel, the screen locked.
  A closed channel now ends the worker, and the next request starts on
  renewed endpoints.
- **Uncertain**: never retried, unchanged. Stop still releases all input
  locally.

## Session descriptor ABI 2: mismatched pairs

`ghostd desktop-session-abi` prints `2`. The packaged supervisor
(`compositor/install/launch.py`) starts Ghost only on `2`, with the renewal
line at descriptor 84 and `GHOST_SEAT_RENEWAL=84`, and the session package
depends on the same `heka-ghost-desktop` version.

| Session (supervisor) | ghostd | What happens |
|---|---|---|
| new (ABI 2) | new | Renewal works: a replaced worker gets new endpoints. |
| new | old (prints 1) | Ghost does not start. The session log says “… does not take this session's descriptors (ABI 2). Install Ghost and Ghost Desktop from the same release.” The desktop itself runs. |
| old (wants 1) | new (prints 2) | Ghost does not start. The old supervisor logs “does not advertise Ghost session descriptor ABI 1.” |
| lab `compositor/session`, `session.d/try` | new | Both now pass the line. |
| any owner without the line (an older lab launcher, a test owner that calls `compositor::install` itself) | new | `renew()` answers `Unsupported` and the coordinator falls back to copying the adopted descriptors, which is the old behaviour. |

`scripts/distro-check.sh` now expects `2`.

## The end-to-end rig's relay and renewal (for the integration run)

HARNESS's `run.sh --slow` with the relay (`GHOST_E2E_RELAY_DELAY=1`) was run
on a scratch merge of `355eafff` and this branch (not committed). It scored
0: every request after the first Look was “unavailable”, so this run gives
no count of false “screen changed” refusals. Two causes:

1. A Look stretched by the slow frames outlived the worker's old 6 s
   request budget. The owner killed the worker. Fixed in `676e18a8`: the
   outer budgets are 20 s (Launch 25 s).
2. The replacement's renewal timed out on every request. The relay holds
   the real control socket to Sway and gives the worker its own pair, so
   `renew()` shuts down the relay's socket and Sway never sees a hang-up
   or says `D`. The relay must pass the shutdown on: on EOF or shutdown on
   its worker side, `shutdown(SHUT_RDWR)` its upstream control socket and
   stop relaying. After `renew()` the owner's adopted descriptors are the
   new real ones. To keep delaying, the relay must wrap those again
   (`compositor::adopted()` after each renewal). The e2e owner receives
   descriptor 84 from `compositor/session` with `GHOST_SEAT_RENEWAL=84`.
   `compositor::inherited()` takes it, and `compositor::install` keeps
   the line already taken. A relay that installs its own descriptors must
   leave the line alone.

Bug 2 is therefore fixed in code and shown in this branch's own lab, but it
is **not yet shown under the profile that reproduced it** (HARNESS's
4 false refusals on `main`). That rerun belongs in the integration run once
the relay passes the shutdown on.

## End-to-end rig (fixed requests)

`tools/desktop-access/e2e/run.sh PREFIX --release` on this branch (`b0035eeb`),
with the lab compositor built from this branch, offline fixture Jev and a
scratch ledger. **29 of 29** spoken requests passed: 20 "Click Save draft",
dictation twice, tile left, move to the other monitor, find, open the
calculator, send, open the sidebar and switch threads. No "the screen
changed" and no "channel retired" appeared. The 1-minute load was between
8 and 11 during the run (other agents' builds), so timings are indicative
only.

`cargo fmt --check`, `cargo clippy -p ghostd --all-targets -- -D warnings`
and `cargo nextest run -p ghostd --no-fail-fast` passed: 810 tests passed
and 19 were skipped. One earlier nextest run under a load of 13.6 failed
`dictation::key_tests::pieces_are_read_at_pauses_while_speaking_and_shown_live`,
a timing test outside this work, which passed on the rerun.
