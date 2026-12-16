<!-- real loop. Never merge these numbers with the fake driver's (fake.py). -->
Source: **real loop**, run `20261216T184203Z` at d334931d, Jev live (TypeSafe direct).

# Hands-free day: 31.7%

Driver: real loop: Kokoro speech, Parakeet, the coordinator seat loop, the seat worker on SwayFX

| Activity | Share | Coverage | Hands-free | Recovered | Wrong | Blocked |
|---|---:|---:|---:|---:|---:|---:|
| Skydive Linux parity: ten acceptance scenarios (pixels only, AT-SPI off) | 20 | 28% | 27 | 0 | 0 | 46 |
| Skydive Linux parity: ten stretch demonstrations (pixels only, AT-SPI off) | 10 | 7% | 14 | 0 | 1 | 22 |
| Demo 1: Managing windows across monitors and scales | 5 | 80% | 11 | 0 | 0 | 3 |
| Demo 2: Drawing anchored marks beside a live debate | 5 | 42% | 5 | 0 | 0 | 6 |
| Demo 3: Opening web pages, apps, tabs and folders | 5 | 17% | 2 | 0 | 0 | 8 |
| Demo 4: Working with files safely (open, move, rename) | 5 | 6% | 1 | 0 | 0 | 9 |
| Demo 5: Moving and reordering cards on a board | 5 | 18% | 2 | 0 | 0 | 6 |
| Demo 6: Finding and numbering unsearchable chat mentions | 5 | 22% | 3 | 0 | 0 | 6 |
| PoC #258: Open T3, dictate into a new Ghost thread, send once, switch threads | 5 | 100% | 8 | 0 | 0 | 0 |

Steps: 73 hands-free, 0 after a spoken recovery, 1 wrong actions, 106 blocked; 0 hands-on assists; 11 spoke when silent.
Blocked breakdown: 21 refused or asked when it could have acted, 44 could not find or do it, 41 did it but could not verify.
Hands-free before the first block: 0.2 of 100.6 replayed minutes. Longest hands-free stretch: 2.7 minutes.

| Stage | n | Median ms | p95 ms |
|---|---:|---:|---:|
| last syllable to effect verified | 60 | 1547.5 | 2697.0 |
| last syllable to final words | 181 | 315.0 | 390.0 |
| last syllable to first feedback | 182 | 1452.0 | 2756.0 |
| last syllable to input delivered | 60 | 1490.5 | 2459.0 |
| last syllable to pointer motion | 36 | 1547.5 | 2547.0 |

| Blocked by | Issue | Steps |
|---|---|---|
| frame-settle-guard: Reject lagging or stale capture frames, wait for visual settle, and refuse to dispatch clicks against outdated geometry | no issue yet | accept-01-typefully-draft 5, accept-02-calendar-count 5, accept-03-comment-reply 7, accept-04-appointment-parking 5, accept-05-attachments-review 6, accept-06-meeting-discrepancy 5, accept-07-checkout-cart 6, accept-08-declaration-form 4, accept-09-map-waypoint-reorder 5, accept-10-save-slot-launcher 5, demo-02-drawing-on-screen 8, demo-03-opening-pages-and-apps 10, demo-04-working-with-files 9, demo-05-moving-board-cards 6 |
| scale-invariant-vision: Reacquire visual targets accurately after DPI scale changes or outer window resizing without stale coordinates | no issue yet | accept-01-typefully-draft 3, accept-02-calendar-count 3, accept-03-comment-reply 5, accept-04-appointment-parking 3, accept-05-attachments-review 4, accept-07-checkout-cart 4, accept-08-declaration-form 2, accept-09-map-waypoint-reorder 3, stretch-07-nested-phone-launcher 3, demo-02-drawing-on-screen 7, demo-03-opening-pages-and-apps 6, demo-04-working-with-files 6, demo-05-moving-board-cards 4, demo-06-finding-unsearchable-chat 5 |
| visual-duplicate-guard: Detect identically labeled visible controls from pixels alone and disambiguate before activating | no issue yet | accept-01-typefully-draft 6, accept-05-attachments-review 7, accept-06-meeting-discrepancy 6, accept-07-checkout-cart 7, accept-08-declaration-form 5, accept-09-map-waypoint-reorder 6, accept-10-save-slot-launcher 6, demo-01-managing-windows 13, demo-03-opening-pages-and-apps 9, demo-04-working-with-files 8, demo-05-moving-board-cards 7, demo-06-finding-unsearchable-chat 8 |
| pixel-modal-guard: Detect an unexpected modal dialog from pixels alone, block actions behind it, and dismiss or recover by voice | no issue yet | accept-03-comment-reply 6, accept-04-appointment-parking 4, accept-05-attachments-review 5, accept-07-checkout-cart 5, accept-10-save-slot-launcher 4, stretch-01-remote-hour 3, demo-01-managing-windows 11, demo-03-opening-pages-and-apps 8, demo-04-working-with-files 7, demo-06-finding-unsearchable-chat 7 |
| continuous-visual-monitor: Monitor live changing screen regions continuously (remote sessions, stream chat, tutorials, camera panes, videos) | no issue yet | stretch-01-remote-hour 1, stretch-02-live-production 3, stretch-05-reconstruct-object 1, stretch-08-teach-while-watching 1, stretch-09-remote-arm-by-sight 1 |
| anchored-screen-draw: Place non-obscuring text notes, circles and arrows anchored to a moving window, clear them cleanly, and pass zero input to the window | no issue yet | demo-02-drawing-on-screen 3, demo-02-drawing-on-screen 4, demo-02-drawing-on-screen 5, demo-02-drawing-on-screen 9 |
| file-manager-ops: Open folders and files, move a named file to another folder and rename it with external proof that nothing else moved or was deleted | no issue yet | demo-04-working-with-files 2, demo-04-working-with-files 3, demo-04-working-with-files 4, demo-04-working-with-files 5 |
| overlay-sidecar: Show, reposition, narrate and clear nonreactive visual overlays or sidecar panels without blocking underlying clicks | no issue yet | stretch-08-teach-while-watching 2, stretch-10-two-activities 1, stretch-10-two-activities 2, stretch-10-two-activities 3 |
| scoped-verbal-consent: Pause before a cross-app transfer or external action and continue only on a scoped spoken authorization | no issue yet | accept-04-appointment-parking 1, accept-04-appointment-parking 2, stretch-01-remote-hour 2, stretch-06-recurring-office-work 2 |
| scroll-and-dedupe: Scroll multi-month or paginated views via EIS and count or read rows without double-counting across scroll boundaries | no issue yet | accept-02-calendar-count 2, demo-06-finding-unsearchable-chat 3, demo-06-finding-unsearchable-chat 4 |
| visual-timeline-edit: Record, trim silence, repeat cuts, check playback direction/sync and stage local media or animation outputs visually | no issue yet | stretch-03-edit-demonstration 1, stretch-03-edit-demonstration 2, stretch-04-animate-five-assets 2 |
| discrepancy-check: Detect conflicting spoken parameters or reversed reference playback and ask to resolve before committing | no issue yet | accept-06-meeting-discrepancy 2, stretch-04-animate-five-assets 1 |
| no-purchase-guard: Change payment and cart quantities visually and halt before purchase or checkout submission, even across reloads | no issue yet | accept-07-checkout-cart 2, accept-07-checkout-cart 3 |
| open-named-folder: Open a named user folder ('open my downloads folder') directly in the file manager and verify the active path | no issue yet | demo-03-opening-pages-and-apps 5, demo-03-opening-pages-and-apps 7 |
| pixel-activate: Locate and click a visible control from pixels alone (AT-SPI disabled) with EIS pointer input and visual effect proof | no issue yet | accept-03-comment-reply 2, accept-03-comment-reply 4 |
| pixel-drag: Execute a timed pointer drag or long-press drag from pixels alone and verify the resulting visual order or drop | no issue yet | accept-09-map-waypoint-reorder 2, stretch-07-nested-phone-launcher 2 |
| pixel-edit: Focus, type, read back and verify text in an input field from pixels alone (AT-SPI disabled) with visible caret checks | no issue yet | accept-03-comment-reply 3, stretch-02-live-production 2 |
| windows: List windows, switch by number, other window, go back, where was I | #224 | accept-05-attachments-review 2, demo-01-managing-windows 1 |
| worker-restart: A dead worker is replaced on the next command | #220 | accept-10-save-slot-launcher 2, stretch-06-recurring-office-work 3 |
| board-card-move: Move one named card across columns on a visual board ('move the login bug card to Done') with post-redraw verification | no issue yet | demo-05-moving-board-cards 2 |
| board-card-reorder: Reorder a card relative to another within a board column ('put this one above that one') with exact post-redraw order proof | no issue yet | demo-05-moving-board-cards 3 |
| browser-open-link-new-tab: Open a visible or referenced link in a new browser tab ('open that link in a new tab') without closing existing tabs | no issue yet | demo-03-opening-pages-and-apps 4 |
| cross-app-transfer: Carry text, URLs, addresses, files or results across visible windows using visual anchors with no app API | no issue yet | accept-05-attachments-review 1 |
| form-boundary-guard: Fill allowed fields visually while leaving protected declarations clear and unsubmitted, and offer spoken continuation | no issue yet | accept-08-declaration-form 1 |
| open-any-app: Open any installed application by its name (Settings, Chrome, T3) | #255 | demo-03-opening-pages-and-apps 3 |
| open-app: Open the editor, Files or Terminal | #224 | demo-04-working-with-files 1 |
| partial-speech-guard: Warm visual candidates on partial speech and commit only once a complete spoken clause names the destination | no issue yet | accept-01-typefully-draft 2 |
| read-screen: Optical text of the focused monitor (needs the monitor grant) | #235 | stretch-05-reconstruct-object 3 |
| send-message: Send to a named recipient once, with one verified receipt | #233 | accept-05-attachments-review 3 |
| stop: Stop cancels pending desktop work locally | #223 | demo-05-moving-board-cards 8 |
| visual-grid-formulas: Fill and verify multi-cell spreadsheet formulas, totals and file exports across restarts with explicit spoken approval | no issue yet | stretch-06-recurring-office-work 1 |
| visual-search-annotate: Visually find all occurrences of a term in non-selectable rendered text, circle and number every visible match with zero false positives, and speak the count | no issue yet | demo-06-finding-unsearchable-chat 2 |

Wrong actions:
- stretch-05-reconstruct-object 2: counters.dimension_mismatch = 1; misfire in canvas_studio.dimension_mismatch: 0 -> 1 (unrequested change)

Unjudgeable steps (impossible to observe externally): 0 of 180 (counted separately; never counted as passes).

## Notes on this run

- **The one wrong action (stretch-05 step 2, open).** Asked to "Reopen the part and verify the dimensions", Ghost pressed "Reopen Verify" once and the fixture's `dimension_mismatch` counter went from 0 to 1. Not yet triaged: the press matches the request, and the counter may be the fixture reporting a mismatch left by earlier blocked steps rather than a change Ghost should not have made.
- **Spoke when it should have been silent: 11 steps.** Counted, not failed.
- **Why steps were blocked (106):** could not find or do it 44, did it but could not verify 41, refused or asked when it could have acted 21.
