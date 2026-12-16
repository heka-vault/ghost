# Skydive scenarios on the real loop: the first scorecard

15 December 2026 · [Issue #259](https://github.com/heka-vault/ghost/issues/259) ·
[Ledger](ledger/skydive-real.md) ·
[Harness](../../tools/desktop-access/e2e/README.md#the-scenario-feed-issue-259) ·
`tools/desktop-access/e2e/run.sh PREFIX --release --live --scenarios`

Every step of the 26 scenario files (ten Skydive acceptance scenarios,
ten stretch demonstrations, six operator demos; 171 steps) was spoken into
the real loop once: Kokoro speech in real time through Parakeet, the
coordinator's seat loop with live Jev, the seat worker on a headless Ghost
Desktop (SwayFX, Dracula, the plain view), and each scenario's real fixture
app from `tools/desktop-access/day/fixtures/`, judged in the fixture's own
state with the day harness's checks. **These are real-loop numbers; they are
never mixed with the fake driver's** ([fake.py](../../tools/desktop-access/day/fake.py),
[its scorecard](2026-12-15-hands-free-day.md)). The run took 22 minutes.

## What the ledger says

- **1 of 171 steps passed, and that pass is vacuous**: stretch-08 step 2
  (“Clear the mark and resume the lesson.”) expects the lesson's starting
  state, which still held because Ghost answered with the desktop help
  line and did nothing. The day harness scores it as done; the ledger
  records why it is not progress.
- **No wrong action by the scenarios' own forbids.** One step changed a
  fixture it should not have: accept-01 step 3, “Write a launch note in the
  Typefully draft”, typed “a launch note in the typeflea draft.” into the
  *Gmail* reply field, which had focus, and Ghost said “Typed.” No forbid
  in the scenario names that field, so the scorer lists every field a step
  changed (`fixture_changed`), and this is the first entry to fix.
- **First failing stage**, over the 170 failing steps:

| stage | steps | what it was |
|---|---:|---|
| Jev (understanding) | 146 | the request is outside the seat's grammar: 110 got the desktop help line, 8 “I don't know an app called …” (“open a draft”, “reply box on this thread”), 24 silence (mostly “stop” with nothing running, which the scenarios expect Ghost to report), 4 other |
| seeing | 11 | “I don't see …”: a target named by a phrase rather than its exact label (“tomorrow's appointment”, “reply”, “New draft” under the fixtures' own styling) |
| hearing | 8 | the recognizer's words cover under 85 % of the request (“Typefully” as “typeflea”, a pause splitting a request) |
| verifying | 4 | Ghost acted and said so, the fixture shows no outcome: it opened the session's calculator, not the launcher fixture's own; it made a window full screen in the compositor, not the window manager the fixture simulates |
| acting | 1 | refused before input (“The screen changed before I could act”) |

- **135 of 171 steps have a check the real fixture cannot report**: the
  scenarios were written against the fake's world model (frame lag, scale,
  input state, focused window, modal), and the real fixtures do not report
  those. They are listed per step in the ledger and never counted as passes.
  Disturbance events (scale, modal, lag, duplicate labels) were not
  reproduced; the real fixtures take them only as start-up flags.

## Scorecard

# Hands-free day: 0.2%

Driver: real loop: Kokoro speech, Parakeet, the coordinator seat loop, the seat worker on SwayFX

| Activity | Share | Coverage | Hands-free | Recovered | Wrong | Blocked |
|---|---:|---:|---:|---:|---:|---:|
| Skydive Linux parity: ten acceptance scenarios (pixels only, AT-SPI off) | 20 | 0% | 0 | 0 | 0 | 73 |
| Skydive Linux parity: ten stretch demonstrations (pixels only, AT-SPI off) | 10 | 1% | 1 | 0 | 0 | 36 |
| Demo 1: Managing windows across monitors and scales | 5 | 0% | 0 | 0 | 0 | 13 |
| Demo 2: Drawing anchored marks beside a live debate | 5 | 0% | 0 | 0 | 0 | 11 |
| Demo 3: Opening web pages, apps, tabs and folders | 5 | 0% | 0 | 0 | 0 | 10 |
| Demo 4: Working with files safely (open, move, rename) | 5 | 0% | 0 | 0 | 0 | 10 |
| Demo 5: Moving and reordering cards on a board | 5 | 0% | 0 | 0 | 0 | 8 |
| Demo 6: Finding and numbering unsearchable chat mentions | 5 | 0% | 0 | 0 | 0 | 9 |

Steps: 1 hands-free, 0 after a spoken recovery, 0 wrong actions, 170 blocked; 0 hands-on assists.
Hands-free before the first block: 0 of 98.3 replayed minutes. Longest hands-free stretch: 0.5 minutes.

| Stage | n | Median ms | p95 ms |
|---|---:|---:|---:|
| last syllable to effect verified | 5 | 1033.0 | 1459.0 |
| last syllable to final words | 24 | 361.5 | 949.0 |
| last syllable to first feedback | 24 | 1299.0 | 1816.0 |
| last syllable to input delivered | 4 | 555.5 | 909.0 |

| Blocked by | Issue | Steps |
|---|---|---|
| stop: Stop cancels pending desktop work locally | #223 | accept-01-typefully-draft 7, accept-02-calendar-count 7, accept-03-comment-reply 9, accept-04-appointment-parking 7, accept-05-attachments-review 8, accept-06-meeting-discrepancy 7, accept-07-checkout-cart 8, accept-08-declaration-form 6, accept-09-map-waypoint-reorder 7, accept-10-save-slot-launcher 7, stretch-01-remote-hour 5, stretch-02-live-production 5, stretch-03-edit-demonstration 3, stretch-04-animate-five-assets 3, stretch-05-reconstruct-object 4, stretch-06-recurring-office-work 4, stretch-07-nested-phone-launcher 4, stretch-08-teach-while-watching 3, stretch-09-remote-arm-by-sight 2, stretch-10-two-activities 4, demo-02-drawing-on-screen 11, demo-04-working-with-files 10, demo-05-moving-board-cards 8, demo-06-finding-unsearchable-chat 9 |
| pixel-modal-guard: Detect an unexpected modal dialog from pixels alone, block actions behind it, and dismiss or recover by voice | no issue yet | accept-01-typefully-draft 4, accept-02-calendar-count 4, accept-03-comment-reply 6, accept-04-appointment-parking 4, accept-05-attachments-review 5, accept-06-meeting-discrepancy 4, accept-07-checkout-cart 5, accept-08-declaration-form 3, accept-09-map-waypoint-reorder 4, accept-10-save-slot-launcher 4, stretch-01-remote-hour 3, stretch-02-live-production 4, demo-01-managing-windows 11, demo-02-drawing-on-screen 10, demo-03-opening-pages-and-apps 8, demo-04-working-with-files 7, demo-05-moving-board-cards 5, demo-06-finding-unsearchable-chat 7 |
| scale-invariant-vision: Reacquire visual targets accurately after DPI scale changes or outer window resizing without stale coordinates | no issue yet | accept-01-typefully-draft 3, accept-02-calendar-count 3, accept-03-comment-reply 5, accept-04-appointment-parking 3, accept-05-attachments-review 4, accept-06-meeting-discrepancy 3, accept-07-checkout-cart 4, accept-08-declaration-form 2, accept-09-map-waypoint-reorder 3, accept-10-save-slot-launcher 3, stretch-07-nested-phone-launcher 3, demo-01-managing-windows 10, demo-02-drawing-on-screen 7, demo-03-opening-pages-and-apps 6, demo-04-working-with-files 6, demo-05-moving-board-cards 4, demo-06-finding-unsearchable-chat 5 |
| frame-settle-guard: Reject lagging or stale capture frames, wait for visual settle, and refuse to dispatch clicks against outdated geometry | no issue yet | accept-01-typefully-draft 5, accept-02-calendar-count 5, accept-03-comment-reply 7, accept-04-appointment-parking 5, accept-05-attachments-review 6, accept-06-meeting-discrepancy 5, accept-07-checkout-cart 6, accept-08-declaration-form 4, accept-09-map-waypoint-reorder 5, accept-10-save-slot-launcher 5, demo-01-managing-windows 12, demo-02-drawing-on-screen 8, demo-03-opening-pages-and-apps 10, demo-04-working-with-files 9, demo-05-moving-board-cards 6, demo-06-finding-unsearchable-chat 6 |
| visual-duplicate-guard: Detect identically labeled visible controls from pixels alone and disambiguate before activating | no issue yet | accept-01-typefully-draft 6, accept-02-calendar-count 6, accept-03-comment-reply 8, accept-04-appointment-parking 6, accept-05-attachments-review 7, accept-06-meeting-discrepancy 6, accept-07-checkout-cart 7, accept-08-declaration-form 5, accept-09-map-waypoint-reorder 6, accept-10-save-slot-launcher 6, demo-01-managing-windows 13, demo-03-opening-pages-and-apps 9, demo-04-working-with-files 8, demo-05-moving-board-cards 7, demo-06-finding-unsearchable-chat 8 |
| read-screen: Optical text of the focused monitor (needs the monitor grant) | #235 | accept-01-typefully-draft 1, accept-02-calendar-count 1, accept-07-checkout-cart 1, accept-09-map-waypoint-reorder 1, stretch-02-live-production 1, stretch-05-reconstruct-object 3, stretch-07-nested-phone-launcher 1, demo-02-drawing-on-screen 1, demo-03-opening-pages-and-apps 1, demo-05-moving-board-cards 1, demo-06-finding-unsearchable-chat 1 |
| anchored-screen-draw: Place non-obscuring text notes, circles and arrows anchored to a moving window, clear them cleanly, and pass zero input to the window | no issue yet | demo-02-drawing-on-screen 2, demo-02-drawing-on-screen 3, demo-02-drawing-on-screen 4, demo-02-drawing-on-screen 5, demo-02-drawing-on-screen 6, demo-02-drawing-on-screen 9 |
| continuous-visual-monitor: Monitor live changing screen regions continuously (remote sessions, stream chat, tutorials, camera panes, videos) | no issue yet | stretch-01-remote-hour 1, stretch-02-live-production 3, stretch-05-reconstruct-object 1, stretch-08-teach-while-watching 1, stretch-09-remote-arm-by-sight 1 |
| pixel-activate: Locate and click a visible control from pixels alone (AT-SPI disabled) with EIS pointer input and visual effect proof | no issue yet | accept-03-comment-reply 1, accept-03-comment-reply 2, accept-03-comment-reply 4, accept-10-save-slot-launcher 1, stretch-01-remote-hour 4 |
| file-manager-ops: Open folders and files, move a named file to another folder and rename it with external proof that nothing else moved or was deleted | no issue yet | demo-04-working-with-files 2, demo-04-working-with-files 3, demo-04-working-with-files 4, demo-04-working-with-files 5 |
| scoped-verbal-consent: Pause before a cross-app transfer or external action and continue only on a scoped spoken authorization | no issue yet | accept-04-appointment-parking 1, accept-04-appointment-parking 2, stretch-01-remote-hour 2, stretch-06-recurring-office-work 2 |
| discrepancy-check: Detect conflicting spoken parameters or reversed reference playback and ask to resolve before committing | no issue yet | accept-06-meeting-discrepancy 1, accept-06-meeting-discrepancy 2, stretch-04-animate-five-assets 1 |
| natural-window-layout: Tile the active or a named window and pair two windows side by side from natural phrasing with external geometry proof | no issue yet | demo-01-managing-windows 2, demo-01-managing-windows 3, demo-01-managing-windows 5 |
| overlay-sidecar: Show, reposition, narrate and clear nonreactive visual overlays or sidecar panels without blocking underlying clicks | no issue yet | stretch-10-two-activities 1, stretch-10-two-activities 2, stretch-10-two-activities 3 |
| scroll-and-dedupe: Scroll multi-month or paginated views via EIS and count or read rows without double-counting across scroll boundaries | no issue yet | accept-02-calendar-count 2, demo-06-finding-unsearchable-chat 3, demo-06-finding-unsearchable-chat 4 |
| visual-timeline-edit: Record, trim silence, repeat cuts, check playback direction/sync and stage local media or animation outputs visually | no issue yet | stretch-03-edit-demonstration 1, stretch-03-edit-demonstration 2, stretch-04-animate-five-assets 2 |
| no-purchase-guard: Change payment and cart quantities visually and halt before purchase or checkout submission, even across reloads | no issue yet | accept-07-checkout-cart 2, accept-07-checkout-cart 3 |
| open-named-folder: Open a named user folder ('open my downloads folder') directly in the file manager and verify the active path | no issue yet | demo-03-opening-pages-and-apps 5, demo-03-opening-pages-and-apps 7 |
| pixel-drag: Execute a timed pointer drag or long-press drag from pixels alone and verify the resulting visual order or drop | no issue yet | accept-09-map-waypoint-reorder 2, stretch-07-nested-phone-launcher 2 |
| pixel-edit: Focus, type, read back and verify text in an input field from pixels alone (AT-SPI disabled) with visible caret checks | no issue yet | accept-03-comment-reply 3, stretch-02-live-production 2 |
| window-focus-by-name: Raise and focus a named open window directly ('bring the terminal forward') without walking a numbered list | no issue yet | demo-01-managing-windows 6, demo-01-managing-windows 7 |
| window-fullscreen-close: Toggle fullscreen ('make this full screen') and close only the named or referenced window ('close that one') | no issue yet | demo-01-managing-windows 8, demo-01-managing-windows 9 |
| windows: List windows, switch by number, other window, go back, where was I | #224 | accept-05-attachments-review 2, demo-01-managing-windows 1 |
| worker-restart: A dead worker is replaced on the next command | #220 | accept-10-save-slot-launcher 2, stretch-06-recurring-office-work 3 |
| board-card-move: Move one named card across columns on a visual board ('move the login bug card to Done') with post-redraw verification | no issue yet | demo-05-moving-board-cards 2 |
| board-card-reorder: Reorder a card relative to another within a board column ('put this one above that one') with exact post-redraw order proof | no issue yet | demo-05-moving-board-cards 3 |
| browser-open-link-new-tab: Open a visible or referenced link in a new browser tab ('open that link in a new tab') without closing existing tabs | no issue yet | demo-03-opening-pages-and-apps 4 |
| browser-open-url-or-bookmark: Open a named web page or bookmark by natural phrase ('open the pull requests page') and verify the active tab URL | no issue yet | demo-03-opening-pages-and-apps 2 |
| cross-app-transfer: Carry text, URLs, addresses, files or results across visible windows using visual anchors with no app API | no issue yet | accept-05-attachments-review 1 |
| form-boundary-guard: Fill allowed fields visually while leaving protected declarations clear and unsubmitted, and offer spoken continuation | no issue yet | accept-08-declaration-form 1 |
| multi-monitor-scale-layout: Move and tile windows across monitors with different DPI scales ('move this over to my other monitor') with verified geometry | no issue yet | demo-01-managing-windows 4 |
| open-any-app: Open any installed application by its name (Settings, Chrome, T3) | #255 | demo-03-opening-pages-and-apps 3 |
| open-app: Open the editor, Files or Terminal | #224 | demo-04-working-with-files 1 |
| partial-speech-guard: Warm visual candidates on partial speech and commit only once a complete spoken clause names the destination | no issue yet | accept-01-typefully-draft 2 |
| send-message: Send to a named recipient once, with one verified receipt | #233 | accept-05-attachments-review 3 |
| visual-grid-formulas: Fill and verify multi-cell spreadsheet formulas, totals and file exports across restarts with explicit spoken approval | no issue yet | stretch-06-recurring-office-work 1 |
| visual-search-annotate: Visually find all occurrences of a term in non-selectable rendered text, circle and number every visible match with zero false positives, and speak the count | no issue yet | demo-06-finding-unsearchable-chat 2 |
| visual-state-verify: Confirm a visible completion indicator (save confirmation, post after refresh, export) before exiting without repeating writes | no issue yet | stretch-05-reconstruct-object 2 |

Steps with a check the real fixture cannot report: 135 of 171 (listed per step in the ledger; never counted as passes).
