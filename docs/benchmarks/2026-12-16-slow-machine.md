# Ghost Desktop slow-machine baseline (2026-12-16, current `main`)

Reproduces on the workstation the two clean-install VM failures recorded in
[docs/benchmarks/vm/2026-12-16-round.md](vm/2026-12-16-round.md):

1. **Retired seat channel never recovers** after a single compositor reply exceeds
   the 300 ms `REPLY` budget (`wire.rs`), leaving every subsequent request failing
   with `seat: channel retired`.
2. **False "The screen changed. I didn't act." (`Outcome::Changed`) refusals on a
   still screen** when frame exports and Looks exceed 1 s.

## How slow mode works

`tools/desktop-access/e2e/run.sh PREFIX --slow` (or `GHOST_E2E_SLOW=1`) configures:

- `GHOST_LAB_REPLY_DELAY_MS` (default `350` ms — exceeds the 300 ms `REPLY` budget)
- `GHOST_LAB_FRAME_DELAY_MS` (default `1100` ms — pushes Looks past 1 s)
- `LIBGL_ALWAYS_SOFTWARE=1` and `GALLIUM_DRIVER=llvmpipe` (Mesa software rendering)

### Latency injection method (baseline vs `--lab` compositor)

- **Numbers in this report (baseline on current `main` at `0eb9c08` + `t3/loop3-harness`
  commit `9e8cc997`, `dev` profile, offline fixture Jev, `--clicks 3`, ABI 1):**
  current `main`'s compositor does not yet read `GHOST_LAB_REPLY_DELAY_MS` or
  `GHOST_LAB_FRAME_DELAY_MS`. `run.sh --slow` automatically detected this (the
  SwayFX binary at `PREFIX/bin/sway` lacks `GHOST_LAB_REPLY_DELAY_MS`) and enabled
  the **rig-side latency relay** (`GHOST_E2E_RELAY_DELAY=1` in
  `crates/ghostd/src/desktop/coordinator/e2e/facts.rs`), which injects
  `GHOST_LAB_REPLY_DELAY_MS` on worker control datagrams and
  `GHOST_LAB_FRAME_DELAY_MS` on worker frame announcements (FIFO, non-serializing)
  while passing `LIBGL_ALWAYS_SOFTWARE=1` and `GALLIUM_DRIVER=llvmpipe` to the
  session owner and fixture apps.
- **After SESSION merges (`--lab` compositor builds):** `run.sh --slow` detects
  `GHOST_LAB_REPLY_DELAY_MS` in `PREFIX/bin/sway`, delegates **reply delay** to
  the compositor (`GHOST_E2E_RELAY_REPLY_DELAY=0`), and **keeps the rig-side
  relay for frame delay** (`GHOST_E2E_FRAME_DELAY_MS`, setting
  `GHOST_LAB_FRAME_DELAY_MS=0` so the harsher compositor frame knob is not
  stacked on top; `delay_source=compositor-reply+rig-frame`), while
  `compositor/session` passes `LIBGL_ALWAYS_SOFTWARE`, `GALLIUM_DRIVER`, and
  `GHOST_LAB_REPLY_DELAY_MS` into SwayFX.

## Profile A — Default `--slow` (350 ms reply / 1100 ms frame, rig relay + `llvmpipe`)

Command:

```sh
nice -n 15 ionice -c 3 env \
  CARGO_BUILD_JOBS=3 \
  bash tools/desktop-access/e2e/run.sh PREFIX --slow --clicks 3
```

Method: **rig-side relay** (`reply=350ms, frame=1100ms`) + `LIBGL_ALWAYS_SOFTWARE=1`,
offline fixture Jev, seat ABI 1 (`no GHOST_SEAT_RENEWAL`).

### Result: 0 of 11 scored action requests passed (VM Bug 1 reproduced)

- On the very first control exchange (before request 0 finished), the 350 ms reply
  exceeded `wire.rs`'s 300 ms `REPLY` timeout.
- `Channel::exchange` called `Channel::close` (`socket.shutdown(Shutdown::Both)`)
  and logged `seat: channel retired`.
- Each replacement worker inherited `try_clone()` of the already-shut-down socket
  and immediately logged `seat: channel retired` again (over 40 occurrences in one
  114 s run). The session never recovered.

| Request | Outcome | Ghost said | First feedback (ms) |
|---|---|---|---:|
| Click Save draft. (×3) | `Unavailable` (FAILED: 0 saves) | "I can't see the screen. I didn't click." | 4794, 605, 286 |
| Write this. I'm trying this by voice, smiley face. | `Unavailable` | "The desktop session isn't available. I couldn't confirm the action." | 608 |
| Ghost, stop dictating. | FAILED: no trace | — | — |
| Tile this to the left half of the screen. | `Unavailable` (FAILED: 560×260) | "The desktop session isn't available. I couldn't confirm the action." | 506 |
| Move this to the other monitor. | `Unavailable` (FAILED) | "The desktop session isn't available. I couldn't confirm the action." | 518 |
| Find all the comments that mention ghost. | `Unavailable` (FAILED: 0 marked) | "The desktop session isn't available. I couldn't confirm the action." | 562 |
| Open the calculator. | `Refused` (FAILED: no calculator) | "I can't see the starting screen. I didn't act." | 616 |
| Write this down for me. Ghost types every word I say. | `Unavailable` | "The desktop session isn't available. I couldn't confirm the action." | 641 |
| Ghost, stop dictating. (T3) | FAILED: no trace | — | — |
| Send it. | `Unavailable` (FAILED: 0 receipts) | "I can't see the screen. I didn't click." | 412 |
| Open the sidebar. *(known)* | `Unavailable` | "I can't see the screen. I didn't click." | 450 |
| Switch to the thread about release notes. *(known)* | `Unavailable` | "I can't see the screen. I didn't click." | 395 |

## Profile B — Slow frames under the reply cliff (150 ms reply / 1100 ms frame, rig relay + `llvmpipe`)

Keeping control replies at 150 ms (below the 300 ms `REPLY` cliff) isolates frame
export / Look slowness so the seat channel stays open long enough to exercise
actions on a completely still desktop.

Command:

```sh
nice -n 15 ionice -c 3 env \
  CARGO_BUILD_JOBS=3 \
  GHOST_LAB_REPLY_DELAY_MS=150 \
  GHOST_LAB_FRAME_DELAY_MS=1100 \
  bash tools/desktop-access/e2e/run.sh PREFIX --slow --clicks 3
```

Method: **rig-side relay** (`reply=150ms, frame=1100ms`) + `LIBGL_ALWAYS_SOFTWARE=1`,
offline fixture Jev, seat ABI 1 (`no GHOST_SEAT_RENEWAL`).

### Result: 0 of 11 scored action requests passed (VM Bug 2 reproduced)

- Every `seat: look` took **1800–1976 ms** (22 looks, median ~1942 ms, all > 1.8 s).
- Zero `seat: channel retired` events occurred (the seat socket stayed alive the
  entire 138 s run).
- Four requests on a completely still Drafts / T3 window failed with
  **`Outcome::Changed` — `"The screen changed. I didn't act."`**:
  - `Write this. I'm trying this by voice, smiley face.` (`seat: type: no window list`, `type took 488 ms`)
  - `Tile this to the left half of the screen.` (`seat: window took 759 ms`)
  - `Move this to the other monitor.` (`seat: window took 155 ms`)
  - `Write this down for me. Ghost types every word I say.` (`seat: type: no window list`)
- All three `Click Save draft.` requests and `Send it.` failed with `Unavailable`
  (`"I can't see the screen. I didn't click."`, click first feedback median 3632 ms,
  p95 7093 ms); `Find` took 2234 ms and returned `Unverified` (`"I don't see ghosts
  on screen."`); `Open the calculator.` returned `Refused` (`"I can't see the
  starting screen. I didn't act."`).

| Request | Outcome | Worker diagnostic | Ghost said | First feedback (ms) |
|---|---|---|---|---:|
| Click Save draft. (×3) | `Unavailable` (FAILED: 0 saves) | `look took 1873 / 1942 / 1805 ms` | "I can't see the screen. I didn't click." | 7093, 3183, 3632 |
| Write this. I'm trying this by voice, smiley face. | **`Changed`** | `type: no window list`, `type took 488 ms` | **"The screen changed. I didn't act."** | 1130 |
| Ghost, stop dictating. | FAILED: no trace | `look took 1966 ms` | — | — |
| Tile this to the left half of the screen. | **`Changed`** (FAILED: 560×260) | `window took 759 ms` | **"The screen changed. I didn't act."** | 1704 |
| Move this to the other monitor. | **`Changed`** (FAILED) | `window took 155 ms` | **"The screen changed. I didn't act."** | 756 |
| Find all the comments that mention ghost. | `Unverified` (FAILED: 0 marked) | `find took 2234 ms` | "I don't see ghosts on screen." | 2842 |
| Open the calculator. | `Refused` (FAILED: no calculator) | `look took 1805 / 1956 ms` | "I can't see the starting screen. I didn't act." | 4702 |
| Write this down for me. Ghost types every word I say. | **`Changed`** | `type: no window list` | **"The screen changed. I didn't act."** | 868 |
| Ghost, stop dictating. (T3) | FAILED: no trace | `look took 1964 ms` | — | — |
| Send it. | `Unavailable` (FAILED: 0 receipts) | `look took 1945 ms` | "I can't see the screen. I didn't click." | 3646 |
| Open the sidebar. *(known)* | `Unavailable` | `look took 1942 ms` | "I can't see the screen. I didn't click." | 3745 |
| Switch to the thread about release notes. *(known)* | `Unavailable` | `look took 1802 ms` | "I can't see the screen. I didn't click." | 2634 |

## Re-run check after SESSION + FLOW merge

Once `t3/loop3-session` (ABI 2 renewal fd 84 + compositor-side `GHOST_LAB_*`
delays + export/inspect timeout fixes) and `t3/loop3-flow` (dictation buffering)
land, re-run both commands with a `--lab` compositor build. `run.sh --slow` will
automatically switch `delay_source` from `rig-relay` to `compositor-reply+rig-frame`, and both
profiles should show:

- Zero permanent `seat: channel retired` cascades (ABI 2 fd 84 renews the seat
  channel cleanly if a reply ever times out).
- Zero false `"The screen changed. I didn't act."` refusals on still windows under
  slow (>1 s) frame exports.

## After cycle 3 (combined branch, 16 December)

Same rig, release build, offline fixture Jev, `--clicks 3`, compositor built `--lab` from the combined branch (`delay_source=compositor-reply+rig-frame`), software rendering. Machine load 2–11.

| Profile | `main` | Combined cycle 3 |
|---|---|---|
| No delay | all pass | all pass (Looks 37 ms median) |
| A: 350 ms replies, 1100 ms frames | 0 of 11; channel retired on the first reply | 3 Verified (move to other monitor, find, open calculator), 2 Refused, the rest fail; 0 "channel retired", 0 "The screen changed" |
| B: 150 ms replies, 1100 ms frames | 0 of 11; 4 false "The screen changed" on still windows | nearly all fail; 0 "The screen changed"; "session: renewal failed: timed out" 20 times |

What replaced the two original failures:

- **Looks outlast their deadline.** Median 3.3 s, up to 15 s in profile A; clicks answer "I can't see the screen. I didn't click."
- **Dictation inserts nothing** at "Ghost, stop dictating." under either slow profile.
- **Renewal times out through the rig's relay** in profile B after a worker is replaced. The relay now passes a closed worker connection upstream, which did not cure it; the session lab without the relay renewed in 333 ms. Not yet known whether the remaining fault is the rig's or the product's.

Ghost Desktop is not yet usable under this profile. The real-install virtual machine is the deciding measurement.

## After cycle 4 (combined branch, 16 December, evening)

Same rig with the corrected relay and runner, release build, offline fixture Jev, `--clicks 3`, software rendering, live runs on four dedicated cores.

| Profile | `main` before cycle 3 | Cycle 3 | Combined cycle 4 |
|---|---|---|---|
| 150 ms replies, 1100 ms frames | 0 of 11 | nearly all fail | all pass except the first Save click (no trace within the limit); "Send it" delivered once but Unverified |
| 350 ms replies, 1100 ms frames | 0 of 11 | 3 Verified | all pass except the first Save click and "Send it" (no trace within the limit) |

No connection was retired, no worker was replaced, and nothing was refused as "The screen changed" in either profile. Tile and move to the other monitor verify under both. Both dictations insert and verify at "Ghost, stop dictating." (about 2 to 5 s). The first click after start-up still takes about 12 s under slow frames, past the driver's limit; later clicks take 1 to 2.5 s.
