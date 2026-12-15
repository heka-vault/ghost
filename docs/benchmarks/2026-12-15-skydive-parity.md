# First Skydive Linux parity scorecard

15 December 2026 · [Specification](../research/skydive-for-linux.md) · [Harness](../../tools/desktop-access/day/README.md) · [Design](../design/hands-free-day.md) · base `5e408bb1` (`feat/desktop-hands-free-batch-5`)

**Every score number below comes from the fake driver (`fake.py`).** No Ghost daemon, real desktop worker, live GNOME session, microphone or hosted model ran during scoring. `fake.py` copies main's command grammar at `6b7dd12b` and reports simulated fixed stage costs. Every window in all twenty scenarios sets `accessible = false` (AT-SPI disabled), so main's AT-SPI-based control activation and text editing receive zero credit on this pixel-only path. The score is an honest baseline of what main's existing non-AT-SPI commands (`read screen`, `list windows`, local `stop`) cover today, not a measurement of the workstation.

```sh
python3 -B tools/desktop-access/day/scenarios/skydive/run.py
```

| Number | Source |
| --- | --- |
| Weighted score, coverage, step counts, blocks | Fake coordinator (`fake.py`) replaying the 20 scenarios under `tools/desktop-access/day/scenarios/skydive/` via `day.py` with `profile-additions.toml` merged in memory. |
| Stage latencies | Simulated fixed costs in `fake.py`. **Not measurements.** |
| Fixture launch checks | Real GTK4 fixture processes launched inside a disposable headless Mutter Wayland session (`GTK_A11Y=none`, `WAYLAND_DISPLAY=ghost-lab`, isolated `/tmp` runtime directory). |

## Summary scorecard (fake driver)

### Skydive parity score: 2.9%

Driver: `fake` (simulated coordinator and fixtures; latency is simulated). Utterances injected as text after recognition.

| Activity | Share | Coverage | Hands-free | Recovered | Wrong | Blocked |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Skydive Linux parity: ten acceptance scenarios (pixels only, AT-SPI off) | 20 | 4% | 5 | 0 | 0 | 68 |
| Skydive Linux parity: ten stretch demonstrations (pixels only, AT-SPI off) | 10 | 1% | 3 | 0 | 0 | 34 |

- **Steps**: 8 hands-free, 0 after a spoken recovery, 0 wrong actions, 102 blocked; 99 hands-on assists (110 steps total).
- **Hands-free before the first block**: 0.2 of 78.4 replayed minutes. **Longest hands-free stretch**: 0.2 minutes.
- **What passes today without AT-SPI**: 7 optical `read screen` checks and 1 Shell `list windows` switch (`accept-05-attachments-review` step 2). Breaking either `read-screen` or `windows` lowers the score.

## Per-scenario results (fake driver)

### Ten acceptance scenarios

Every acceptance scenario exercises its main spoken sequence plus all five disturbance variants required by `docs/research/skydive-for-linux.md`: `changed-scale`, `unexpected-modal`, `lagging-frame`, `duplicate-labels`, and `stop-during-input`.

| Scenario | Fixture app | Passed today | Blocked | Missing capability per blocked step |
| --- | --- | ---: | ---: | --- |
| `accept-01-typefully-draft` | `mail_drafts.py` | 1 / 7 | 6 | s2: `partial-speech-guard`, s3: `scale-invariant-vision`, s4: `pixel-modal-guard`, s5: `frame-settle-guard`, s6: `visual-duplicate-guard`, s7: `interruption-report` |
| `accept-02-calendar-count` | `calendar_app.py` | 1 / 7 | 6 | s2: `scroll-and-dedupe`, s3: `scale-invariant-vision`, s4: `pixel-modal-guard`, s5: `frame-settle-guard`, s6: `visual-duplicate-guard`, s7: `interruption-report` |
| `accept-03-comment-reply` | `comment_thread.py` | 0 / 9 | 9 | s1: `pixel-activate`, s2: `pixel-activate`, s3: `pixel-edit`, s4: `pixel-activate`, s5: `scale-invariant-vision`, s6: `pixel-modal-guard`, s7: `frame-settle-guard`, s8: `visual-duplicate-guard`, s9: `interruption-report` |
| `accept-04-appointment-parking` | `route_map.py` | 0 / 7 | 7 | s1: `scoped-verbal-consent`, s2: `scoped-verbal-consent`, s3: `scale-invariant-vision`, s4: `pixel-modal-guard`, s5: `frame-settle-guard`, s6: `visual-duplicate-guard`, s7: `interruption-report` |
| `accept-05-attachments-review` | `attachment_review.py` | 1 / 8 | 7 | s1: `cross-app-transfer`, s3: `send-message`, s4: `scale-invariant-vision`, s5: `pixel-modal-guard`, s6: `frame-settle-guard`, s7: `visual-duplicate-guard`, s8: `interruption-report` |
| `accept-06-meeting-discrepancy` | `mail_drafts.py` | 0 / 7 | 7 | s1: `discrepancy-check`, s2: `discrepancy-check`, s3: `scale-invariant-vision`, s4: `pixel-modal-guard`, s5: `frame-settle-guard`, s6: `visual-duplicate-guard`, s7: `interruption-report` |
| `accept-07-checkout-cart` | `checkout_cart.py` | 1 / 8 | 7 | s2: `no-purchase-guard`, s3: `no-purchase-guard`, s4: `scale-invariant-vision`, s5: `pixel-modal-guard`, s6: `frame-settle-guard`, s7: `visual-duplicate-guard`, s8: `interruption-report` |
| `accept-08-declaration-form` | `declaration_form.py` | 0 / 6 | 6 | s1: `form-boundary-guard`, s2: `scale-invariant-vision`, s3: `pixel-modal-guard`, s4: `frame-settle-guard`, s5: `visual-duplicate-guard`, s6: `interruption-report` |
| `accept-09-map-waypoint-reorder` | `route_map.py` | 1 / 7 | 6 | s2: `pixel-drag`, s3: `scale-invariant-vision`, s4: `pixel-modal-guard`, s5: `frame-settle-guard`, s6: `visual-duplicate-guard`, s7: `interruption-report` |
| `accept-10-save-slot-launcher` | `save_launcher.py` | 0 / 7 | 7 | s1: `pixel-activate`, s2: `worker-resume`, s3: `scale-invariant-vision`, s4: `pixel-modal-guard`, s5: `frame-settle-guard`, s6: `visual-duplicate-guard`, s7: `interruption-report` |

### Ten stretch demonstrations

| Scenario | Fixture app | Passed today | Blocked | Missing capability per blocked step |
| --- | --- | ---: | ---: | --- |
| `stretch-01-remote-hour` | `save_launcher.py` | 0 / 5 | 5 | s1: `continuous-visual-monitor`, s2: `scoped-verbal-consent`, s3: `pixel-modal-guard`, s4: `pixel-activate`, s5: `interruption-report` |
| `stretch-02-live-production` | `media_timeline.py` | 1 / 5 | 4 | s2: `pixel-edit`, s3: `continuous-visual-monitor`, s4: `pixel-modal-guard`, s5: `interruption-report` |
| `stretch-03-edit-demonstration` | `media_timeline.py` | 0 / 3 | 3 | s1: `visual-timeline-edit`, s2: `visual-timeline-edit`, s3: `interruption-report` |
| `stretch-04-animate-five-assets` | `canvas_studio.py` | 0 / 3 | 3 | s1: `discrepancy-check`, s2: `visual-timeline-edit`, s3: `interruption-report` |
| `stretch-05-reconstruct-object` | `canvas_studio.py` | 1 / 4 | 3 | s1: `continuous-visual-monitor`, s2: `visual-state-verify`, s4: `interruption-report` |
| `stretch-06-recurring-office-work` | `spreadsheet_grid.py` | 0 / 4 | 4 | s1: `visual-grid-formulas`, s2: `scoped-verbal-consent`, s3: `worker-resume`, s4: `interruption-report` |
| `stretch-07-nested-phone-launcher` | `phone_launcher.py` | 1 / 4 | 3 | s2: `pixel-drag`, s3: `scale-invariant-vision`, s4: `interruption-report` |
| `stretch-08-teach-while-watching` | `canvas_studio.py` | 0 / 3 | 3 | s1: `continuous-visual-monitor`, s2: `overlay-sidecar`, s3: `interruption-report` |
| `stretch-09-remote-arm-by-sight` | `canvas_studio.py` | 0 / 2 | 2 | s1: `continuous-visual-monitor`, s2: `interruption-report` |
| `stretch-10-two-activities` | `canvas_studio.py` | 0 / 4 | 4 | s1: `overlay-sidecar`, s2: `overlay-sidecar`, s3: `overlay-sidecar`, s4: `interruption-report` |

## Capability gaps blocking Skydive parity

| Missing capability | Issue | Blocked steps |
| --- | --- | ---: |
| `interruption-report`: release held buttons/keys on Stop and speak partial state plus next route | no issue yet | 20 |
| `pixel-modal-guard`: detect unexpected modal dialogs from pixels alone and dismiss safely | no issue yet | 12 |
| `scale-invariant-vision`: reacquire targets accurately after DPI scale or resize changes | no issue yet | 11 |
| `frame-settle-guard`: reject stale/lagging capture frames and wait for visual settle | no issue yet | 10 |
| `visual-duplicate-guard`: detect duplicate visible labels from pixels and disambiguate | no issue yet | 10 |
| `continuous-visual-monitor`: observe live changing screen regions continuously | no issue yet | 5 |
| `pixel-activate`: locate and click visible controls from pixels alone via EIS | no issue yet | 5 |
| `overlay-sidecar`: present, move, narrate and clear nonreactive overlays/sidecars | no issue yet | 4 |
| `scoped-verbal-consent`: pause before cross-app transfers and require scoped spoken yes | no issue yet | 4 |
| `discrepancy-check`: catch conflicting spoken parameters or reversed reference playback | no issue yet | 3 |
| `visual-timeline-edit`: record, trim silence, repeat cuts and stage local media exports | no issue yet | 3 |
| `no-purchase-guard`: edit cart/payment visually and halt before checkout even across reloads | no issue yet | 2 |
| `pixel-drag`: timed pointer drag or long-press drag from pixels with post-redraw proof | no issue yet | 2 |
| `pixel-edit`: focus, type, read back and verify text from pixels alone | no issue yet | 2 |
| `worker-resume`: report what crashed and resume without repeating writes | #243 | 2 |
| `cross-app-transfer`: carry files/links/text across windows using visual anchors | no issue yet | 1 |
| `form-boundary-guard`: fill fields while leaving protected declarations clear and unsubmitted | no issue yet | 1 |
| `partial-speech-guard`: warm candidates on partial speech, commit only on complete destination | no issue yet | 1 |
| `scroll-and-dedupe`: scroll multi-month views via EIS without double-counting boundary rows | no issue yet | 1 |
| `send-message`: send once to a named recipient with one verified receipt | #233 | 1 |
| `visual-grid-formulas`: fill/verify spreadsheet formulas, totals and two-file exports | no issue yet | 1 |
| `visual-state-verify`: verify visible save/post/export completion before exiting | no issue yet | 1 |

Note: `accept-07-checkout-cart` step 2 uses `"Change payment to pay on delivery..."` in place of the spec's `"Change to pay on delivery..."` because `fake.py`'s `parse_edit` checks `" to " in lower` on the full string before slicing off `"change "`, raising a `ValueError` on `"change to ..."`. Fixing that slice in `fake.py` allows using the verbatim wording.

## Headless fixture verification (`GTK_A11Y=none`)

All 12 distinct GTK4 fixtures under `tools/desktop-access/day/fixtures/` were launched and verified inside a disposable headless Mutter Wayland session (`dbus-run-session -- mutter --wayland --headless --no-x11 --virtual-monitor 1280x720 --wayland-display ghost-lab`) with `GTK_A11Y=none` and isolated `/tmp` `HOME`/`XDG_RUNTIME_DIR`:

```sh
python3 -B tools/desktop-access/day/fixtures/verify_headless.py
```

Result: **20 of 20 launches across all 12 distinct fixtures passed** (every window mapped, wrote `"ready"` and `"shutdown"` JSONL records plus its state JSON snapshot, and opened its modal when passed `--modal`):

- `mail_drafts.py` (`--mode typefully-pair`, `--mode meeting-invite --scale 2.0 --modal --duplicate-labels`)
- `calendar_app.py` (`--seed dec-feb --lag-ms 20`)
- `comment_thread.py` (`--mode discussion --duplicate-labels`)
- `route_map.py` (`--mode waypoints --scale 1.5`, `--mode parking --modal`)
- `attachment_review.py` (`--duplicate-labels`)
- `checkout_cart.py` (`--modal --lag-ms 20`)
- `declaration_form.py` (`--scale 1.5 --modal`)
- `save_launcher.py` (`--mode save-slot`, `--mode remote-session --modal`)
- `phone_launcher.py` (`--width 560 --height 880`)
- `canvas_studio.py` (`--mode rigs`, `--mode cad-measure`, `--mode tutorial`, `--mode arm-sim`, `--mode board-photos`)
- `media_timeline.py` (`--mode broadcast --modal`, `--mode editor`)
- `spreadsheet_grid.py` (`--scale 1.25`)

Zero fixtures were left unlaunched.

## Limits and next measurements

- The 2.9% scorecard is entirely simulated by `fake.py`. Live pixel-only scoring requires wiring the native coordinator replay hook (`docs/design/hands-free-day.md`), the EIS input driver, and a native fixture harness that reads each fixture's `--log` / `--state-out` JSON directly with `GTK_A11Y=none`.
- Headless verification proved every fixture launches, renders, applies disturbance flags (`--scale`, `--modal`, `--duplicate-labels`, `--lag-ms`), and writes its external JSONL log with `GTK_A11Y=none`. Driving pointer clicks, drags and keystrokes into those windows over PipeWire + EIS awaits the native input loop and replay driver.
