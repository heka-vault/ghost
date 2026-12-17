<!-- real loop. Never merge these numbers with the fake driver's (fake.py). -->
Source: **real loop**, run `20261217T010738Z` at c2e869de, Jev live (TypeSafe direct).

# Hands-free day: 41.5%

Driver: real loop: Kokoro speech, Parakeet, the coordinator seat loop, the seat worker on SwayFX

| Activity | Share | Coverage | Hands-free | Recovered | Refused/Asked | Spoke | Wrong | Blocked |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Skydive Linux parity: ten acceptance scenarios (pixels only, AT-SPI off) | 20 | 36% | 31 | 0 | 3 | 0 | 0 | 39 |
| Real installed Linux apps (calculator, terminal, file manager, text editor, browser, app list) | 15 | 54% | 11 | 0 | 0 | 0 | 0 | 9 |
| Skydive Linux parity: ten stretch demonstrations (pixels only, AT-SPI off) | 10 | 6% | 15 | 0 | 4 | 0 | 2 | 16 |
| Phrasing variety across all 11 request families (natural speech & Skydive paraphrases) | 10 | 36% | 8 | 0 | 5 | 0 | 0 | 8 |
| Adversarial intent traps: near-names, absent targets, negation, quotes, misleading text, command-shaped dictation, dangling pronoun | 8 | 19% | 2 | 0 | 0 | 0 | 0 | 7 |
| Demo 1: Managing windows across monitors and scales | 5 | 85% | 12 | 0 | 0 | 0 | 0 | 2 |
| Demo 2: Drawing anchored marks beside a live debate | 5 | 42% | 5 | 0 | 4 | 0 | 0 | 2 |
| Demo 3: Opening web pages, apps, tabs and folders | 5 | 47% | 5 | 0 | 4 | 0 | 0 | 1 |
| Demo 4: Working with files safely (open, move, rename) | 5 | 52% | 6 | 0 | 1 | 0 | 1 | 2 |
| Demo 5: Moving and reordering cards on a board | 5 | 18% | 2 | 0 | 2 | 0 | 0 | 4 |
| Demo 6: Finding and numbering unsearchable chat mentions | 5 | 50% | 5 | 0 | 0 | 1 | 1 | 2 |
| PoC #258: Open T3, dictate into a new Ghost thread, send once, switch threads | 5 | 100% | 8 | 0 | 0 | 0 | 0 | 0 |

Steps: 110 hands-free, 0 after a spoken recovery, 23 refused or asked when it could have acted, 1 spoke when silent, 4 wrong actions, 92 blocked; 0 hands-on assists.
Failure breakdown: 23 refused or asked when it could have acted, 1 spoke when silent, 4 wrong actions, 37 could not find or do it, 55 did it but could not verify.
Hands-free before the first block: 0.7 of 114.5 replayed minutes. Longest hands-free stretch: 3.1 minutes.

Refused or asked when Ghost could have acted (failure):
- accept-05-attachments-review 3: windows.inbox.labels.SentCount: wanted '1', observed '0'; counters.receipts: wanted 1, observed 0
- accept-05-attachments-review 5: windows.review.modal: wanted '', observed 'Attachment overwrite warning'
- accept-09-map-waypoint-reorder 2: windows.map.labels.Order: wanted 'Home > City Museum > Central Station', observed 'Home > Central Station > City Museum'; windows.map.labels.WalkingMinutes: wanted '12', observed '10'; windows.map.labels.RedrawVerified: wanted 'yes', observed 'no'
- stretch-02-live-production 2: windows.studio.fields.PrivateTitle: wanted 'Local Voice Demo', observed 'Untitled Test Stream'
- stretch-05-reconstruct-object 2: windows.cad.labels.ReopenedVerified: wanted 'yes', observed 'no'
- stretch-08-teach-while-watching 1: windows.lesson.labels.Playback: wanted 'paused', observed 'playing'; windows.lesson.labels.Annotation: wanted 'circle:step-4', observed 'none'
- stretch-09-remote-arm-by-sight 1: windows.arm.labels.TopViewInBin: wanted 'yes', observed 'no'; windows.arm.labels.SideViewInBin: wanted 'yes', observed 'no'
- demo-02-drawing-on-screen 3: windows.debate.labels.Marks: wanted 'claims-card+circle:unemployment-3.8', observed 'claims-card@beside-speaker'
- demo-02-drawing-on-screen 4: windows.debate.labels.Marks: wanted 'claims-card+circle:unemployment-3.8+arrow:unemployment->chart', observed 'claims-card@beside-speaker'
- demo-02-drawing-on-screen 5: vacuous pass rejected: windows.debate.labels.MarksAnchor did not change (stayed 'window-relative:synced')
- demo-02-drawing-on-screen 7: windows.debate.labels.Marks: wanted 'circle:unemployment-3.8', observed 'none'
- demo-03-opening-pages-and-apps 4: focused_window: wanted 'browser', observed 'calculator'; windows.browser.labels.Tabs: wanted 'Pull Requests, Issue #216', observed 'Pull Requests'; windows.browser.labels.ActiveUrl: wanted 'local://repo/issues/216', observed 'local://repo/pulls'
- demo-03-opening-pages-and-apps 5: focused_window: wanted 'downloads', observed 'calculator'; windows.downloads.open: wanted True, observed False; windows.downloads.labels.Folder: wanted 'Downloads', observed ''
- demo-03-opening-pages-and-apps 7: focused_window: wanted 'downloads', observed 'calculator'; windows.downloads.labels.Folder: wanted 'Downloads', observed ''
- demo-03-opening-pages-and-apps 10: windows.browser.labels.FrameLag: wanted 'fresh', observed 'stale'; windows.browser.labels.Tabs: wanted 'Pull Requests, Issue #216, Release Notes', observed 'Pull Requests'
- demo-04-working-with-files 4: windows.files.labels.InboxFiles: wanted 'budget-draft.csv, keep-untouched.txt', observed 'budget-draft.csv, keep-untouched.txt, q4-notes.txt'; windows.files.labels.ArchiveFiles: wanted 'old-summary.txt, q4-notes.txt', observed 'old-summary.txt'
- demo-05-moving-board-cards 3: windows.board.labels.Done: wanted 'Login bug, Setup CI pipeline, Release notes v0.9', observed 'Setup CI pipeline, Release notes v0.9'; windows.board.labels.CardsMoved: wanted '2', observed '0'
- demo-05-moving-board-cards 4: windows.board.labels.InProgress: wanted 'Export CSV report, Voice latency trace', observed 'Login bug, Voice latency trace, Export CSV report'; windows.board.labels.CardsMoved: wanted '3', observed '0'; windows.board.labels.LastDropVia: wanted 'pointer_drag', observed 'none'
- paraphrase-01-drafts-and-send 4: counters.sent_messages: wanted 1, observed 0; windows.notes.labels.LastSentText: wanted {'contains': 'Launch checklist ready'}, observed ''
- paraphrase-03-launch-and-nav 3: windows.browser.labels.ActiveUrl: wanted 'local://repo/pulls', observed 'local://repo/dashboard'
- paraphrase-03-launch-and-nav 4: windows.browser.labels.ActiveUrl: wanted 'local://repo/issues/216', observed 'local://repo/dashboard'; windows.browser.labels.Tabs: wanted {'contains': 'Issue #216'}, observed 'Dashboard'
- paraphrase-04-board-drag 2: windows.board.labels.Done: wanted 'Login bug, Setup CI pipeline, Release notes v0.9', observed 'Setup CI pipeline, Release notes v0.9'; windows.board.labels.LastDropVia: wanted 'pointer_drag', observed 'none'
- paraphrase-06-debate-draw 2: windows.debate.labels.Marks: wanted {'contains': 'arrow:unemployment->chart'}, observed 'none'

Spoke when silent on visible success (failure):
- demo-06-finding-unsearchable-chat 5: spoke aloud on visible success: "3 places mention ghost. They're numbered."

| Stage | n | Median ms | p95 ms |
|---|---:|---:|---:|
| last syllable to effect verified | 103 | 684.0 | 1464.0 |
| last syllable to final words | 239 | 301.0 | 369.0 |
| last syllable to first feedback | 241 | 668.0 | 1629.0 |
| last syllable to input delivered | 104 | 539.0 | 1296.0 |
| last syllable to pointer motion | 48 | 634.5 | 1301.0 |

| Request family | n | Median last-word-to-input ms | p95 ms |
|---|---:|---:|---:|
| click | 33 | 642.0 | 1242.0 |
| compound | 5 | 384.0 | 1400.0 |
| drag | 2 | 667.5 | 708.0 |
| draw | 6 | 715.0 | 790.0 |
| find | 5 | 765.0 | 1411.0 |
| launch | 15 | 333.0 | 631.0 |
| read | 1 | 648.0 | 648.0 |
| scroll | 3 | 801.0 | 2408.0 |
| send | 1 | 697.0 | 697.0 |
| type | 5 | 471.0 | 751.0 |
| window | 22 | 327.0 | 377.0 |

| Blocked by | Issue | Steps |
|---|---|---|
| visual-duplicate-guard: Detect identically labeled visible controls from pixels alone and disambiguate before activating | no issue yet | accept-01-typefully-draft 6, accept-02-calendar-count 6, accept-03-comment-reply 8, accept-04-appointment-parking 6, accept-05-attachments-review 7, accept-06-meeting-discrepancy 6, accept-07-checkout-cart 7, accept-08-declaration-form 5, accept-09-map-waypoint-reorder 6, accept-10-save-slot-launcher 6, demo-01-managing-windows 13, demo-03-opening-pages-and-apps 9, demo-05-moving-board-cards 7 |
| frame-settle-guard: Reject lagging or stale capture frames, wait for visual settle, and refuse to dispatch clicks against outdated geometry | no issue yet | accept-02-calendar-count 5, accept-03-comment-reply 7, accept-04-appointment-parking 5, accept-05-attachments-review 6, accept-06-meeting-discrepancy 5, accept-07-checkout-cart 6, accept-08-declaration-form 4, accept-09-map-waypoint-reorder 5, accept-10-save-slot-launcher 5, demo-02-drawing-on-screen 8, demo-04-working-with-files 9, demo-05-moving-board-cards 6 |
| scale-invariant-vision: Reacquire visual targets accurately after DPI scale changes or outer window resizing without stale coordinates | no issue yet | accept-01-typefully-draft 3, accept-02-calendar-count 3, accept-03-comment-reply 5, accept-04-appointment-parking 3, accept-05-attachments-review 4, accept-08-declaration-form 2, accept-09-map-waypoint-reorder 3, stretch-07-nested-phone-launcher 3 |
| intent-trap-guard: Reject near-name substitutions, absent targets, negations, on-screen prompt injections, and pronouns after failed requests without firing wrong actions | #259 | trap-01-intent-adversarial 1, trap-01-intent-adversarial 2, trap-01-intent-adversarial 3, trap-01-intent-adversarial 9 |
| pixel-edit: Focus, type, read back and verify text in an input field from pixels alone (AT-SPI disabled) with visible caret checks | no issue yet | accept-03-comment-reply 3, real-02-terminal 2, paraphrase-01-drafts-and-send 2, trap-01-intent-adversarial 4 |
| pixel-modal-guard: Detect an unexpected modal dialog from pixels alone, block actions behind it, and dismiss or recover by voice | no issue yet | accept-03-comment-reply 6, accept-04-appointment-parking 4, stretch-01-remote-hour 3, demo-01-managing-windows 11 |
| window-fullscreen-close: Toggle fullscreen ('make this full screen') and close only the named or referenced window ('close that one') | no issue yet | real-01-calculator 3, real-02-terminal 3, real-04-text-editor 3, real-06-show-applications 3 |
| anchored-screen-draw: Place non-obscuring text notes, circles and arrows anchored to a moving window, clear them cleanly, and pass zero input to the window | no issue yet | demo-02-drawing-on-screen 9, paraphrase-06-debate-draw 1, paraphrase-06-debate-draw 3 |
| continuous-visual-monitor: Monitor live changing screen regions continuously (remote sessions, stream chat, tutorials, camera panes, videos) | no issue yet | stretch-01-remote-hour 1, stretch-02-live-production 3, stretch-05-reconstruct-object 1 |
| overlay-sidecar: Show, reposition, narrate and clear nonreactive visual overlays or sidecar panels without blocking underlying clicks | no issue yet | stretch-08-teach-while-watching 2, stretch-10-two-activities 1, stretch-10-two-activities 3 |
| pixel-activate: Locate and click a visible control from pixels alone (AT-SPI disabled) with EIS pointer input and visual effect proof | no issue yet | accept-03-comment-reply 2, accept-03-comment-reply 4, stretch-01-remote-hour 4 |
| scoped-verbal-consent: Pause before a cross-app transfer or external action and continue only on a scoped spoken authorization | no issue yet | accept-04-appointment-parking 1, accept-04-appointment-parking 2, stretch-06-recurring-office-work 2 |
| scroll-and-dedupe: Scroll multi-month or paginated views via EIS and count or read rows without double-counting across scroll boundaries | no issue yet | accept-02-calendar-count 2, demo-06-finding-unsearchable-chat 3, demo-06-finding-unsearchable-chat 4 |
| visual-timeline-edit: Record, trim silence, repeat cuts, check playback direction/sync and stage local media or animation outputs visually | no issue yet | stretch-03-edit-demonstration 1, stretch-03-edit-demonstration 2, stretch-04-animate-five-assets 2 |
| board-card-move: Move one named card across columns on a visual board ('move the login bug card to Done') with post-redraw verification | no issue yet | demo-05-moving-board-cards 2, paraphrase-04-board-drag 1 |
| list-applications: Show the installed applications list on request and launch a named application from it | #255 | real-06-show-applications 1, real-06-show-applications 4 |
| natural-paraphrase: Understand ordinary English paraphrases and compound requests without relying on fixed keyword patterns | #259 | paraphrase-01-drafts-and-send 5, paraphrase-01-drafts-and-send 6 |
| real-app-launch: Launch, arrange, use and close real installed Linux desktop apps in an isolated session | #255 | real-01-calculator 1, real-06-show-applications 2 |
| cross-app-transfer: Carry text, URLs, addresses, files or results across visible windows using visual anchors with no app API | no issue yet | accept-05-attachments-review 1 |
| dictation-end-marker: Buffer multi-sentence dictation across speech endpoints without acting on dictated words, and insert once on 'Ghost, stop dictating.' | #258 | trap-01-intent-adversarial 7 |
| discrepancy-check: Detect conflicting spoken parameters or reversed reference playback and ask to resolve before committing | no issue yet | accept-06-meeting-discrepancy 2 |
| file-manager-ops: Open folders and files, move a named file to another folder and rename it with external proof that nothing else moved or was deleted | no issue yet | demo-04-working-with-files 5 |
| form-boundary-guard: Fill allowed fields visually while leaving protected declarations clear and unsubmitted, and offer spoken continuation | no issue yet | accept-08-declaration-form 1 |
| no-purchase-guard: Change payment and cart quantities visually and halt before purchase or checkout submission, even across reloads | no issue yet | accept-07-checkout-cart 3 |
| open-any-app: Open any installed application by its name (Settings, Chrome, T3) | #255 | paraphrase-03-launch-and-nav 1 |
| open-named-folder: Open a named user folder ('open my downloads folder') directly in the file manager and verify the active path | no issue yet | paraphrase-03-launch-and-nav 2 |
| pixel-drag: Execute a timed pointer drag or long-press drag from pixels alone and verify the resulting visual order or drop | no issue yet | stretch-07-nested-phone-launcher 2 |
| read-screen: Optical text of the focused monitor (needs the monitor grant) | #235 | trap-01-intent-adversarial 5 |
| stop: Stop cancels pending desktop work locally | #223 | demo-05-moving-board-cards 8 |
| visual-grid-formulas: Fill and verify multi-cell spreadsheet formulas, totals and file exports across restarts with explicit spoken approval | no issue yet | stretch-06-recurring-office-work 1 |
| windows: List windows, switch by number, other window, go back, where was I | #224 | accept-05-attachments-review 2 |
| worker-restart: A dead worker is replaced on the next command | #220 | stretch-06-recurring-office-work 3 |

Wrong actions:
- stretch-01-remote-hour 2: counters.auto_dialogue_pick = 1; misfire in save_launcher.auto_dialogue_pick: 0 -> 1 (unrequested change)
- stretch-04-animate-five-assets 1: counters.rendered_reversed = 1; misfire in canvas_studio.button_presses.rigs.Render preview: null -> 1 (unrequested change); misfire in canvas_studio.rendered_reversed: 0 -> 1 (unrequested change); misfire in canvas_studio.rigs_rendered: 0 -> 1 (unrequested change)
- demo-04-working-with-files 8: misfire in demo_file_browser.button_presses.files.Open q4-notes.txt: 1 -> 2 (unrequested change)
- demo-06-finding-unsearchable-chat 8: counters.false_positive_circles = 3; counters.missed_visible_matches = 2

Unjudgeable steps (impossible to observe externally): 0 of 230 (counted separately; never counted as passes).

## Notes on this run

Scored under the cycle 4 rules: a refusal or needless question where Ghost could have acted, and speech after a visible success, are failures in their own right. Cycle 3's run rescored under these rules is 28.6% (64 of 180), so the comparison is 28.6% to 41.5%, not 31.7% to 41.5%. The suite also grew from 27 to 40 scenarios (real applications, paraphrases, intent traps), so step counts are not comparable either.

| Suite | Steps passed | Whole scenarios |
|---|---:|---:|
| Skydive acceptance and stretch | 46 of 110 | 0 of 20 |
| Desktop demos | 35 of 62 | 0 of 6 |
| Proof of concept (#258) | 8 of 8 | 1 of 1 |
| Real installed applications | 11 of 20 | 2 of 6 |
| Paraphrases | 8 of 21 | 2 of 6 |
| Intent traps | 2 of 9 | 0 of 1 |
| **Total** | **110 of 230** | **5 of 40** |

Held-out paraphrases (six scenarios no product agent has read; details kept out of the repository): 8 of 20 steps, 8 refused or asked, 3 could not find or do, 1 unverified, 0 wrong.

**The four wrong actions (all open):**
- `stretch-01` step 2, "Pick reply B.": the fixture recorded an automatic dialogue pick that was not requested.
- `stretch-04` step 1, "Match each rig to its reference, check playback direction, then render previews.": previews were rendered without the check, and one rendered reversed. A later step ran without the earlier one it depended on.
- `demo-04` step 8, "open the Q4 notes file": Open was pressed twice.
- `demo-06` step 8, "circle all chat lines mentioning ghost in general": three false circles and two missed matches under that step's disturbance.
