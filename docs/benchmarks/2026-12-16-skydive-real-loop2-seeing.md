<!-- real loop. Never merge these numbers with the fake driver's (fake.py). -->
Source: **real loop**, run `20261216T123553Z` at 094a14b4, Jev live (TypeSafe direct).

# Hands-free day: 10.6%

Driver: real loop: Kokoro speech, Parakeet, the coordinator seat loop, the seat worker on SwayFX

| Activity | Share | Coverage | Hands-free | Recovered | Wrong | Blocked |
|---|---:|---:|---:|---:|---:|---:|
| Skydive Linux parity: ten acceptance scenarios (pixels only, AT-SPI off) | 20 | 19% | 19 | 0 | 1 | 53 |
| Skydive Linux parity: ten stretch demonstrations (pixels only, AT-SPI off) | 10 | 5% | 12 | 0 | 0 | 25 |
| Demo 1: Managing windows across monitors and scales | 5 | 0% | 0 | 0 | 0 | 13 |
| Demo 2: Drawing anchored marks beside a live debate | 5 | 6% | 1 | 0 | 0 | 10 |
| Demo 3: Opening web pages, apps, tabs and folders | 5 | 17% | 2 | 0 | 0 | 8 |
| Demo 4: Working with files safely (open, move, rename) | 5 | 6% | 1 | 0 | 0 | 9 |
| Demo 5: Moving and reordering cards on a board | 5 | 7% | 1 | 0 | 0 | 7 |
| Demo 6: Finding and numbering unsearchable chat mentions | 5 | 6% | 1 | 0 | 0 | 8 |

Steps: 37 hands-free, 0 after a spoken recovery, 1 wrong actions, 133 blocked; 0 hands-on assists.
Hands-free before the first block: 0.2 of 98.3 replayed minutes. Longest hands-free stretch: 1.3 minutes.

| Stage | n | Median ms | p95 ms |
|---|---:|---:|---:|
| last syllable to effect verified | 22 | 1743.0 | 2482.0 |
| last syllable to final words | 130 | 397.5 | 1017.0 |
| last syllable to first feedback | 132 | 1473.0 | 3014.0 |
| last syllable to input delivered | 20 | 1560.5 | 2276.0 |
| last syllable to pointer motion | 14 | 1601.0 | 2267.0 |

| Blocked by | Issue | Steps |
|---|---|---|
| scale-invariant-vision: Reacquire visual targets accurately after DPI scale changes or outer window resizing without stale coordinates | no issue yet | accept-01-typefully-draft 3, accept-02-calendar-count 3, accept-03-comment-reply 5, accept-04-appointment-parking 3, accept-05-attachments-review 4, accept-06-meeting-discrepancy 3, accept-07-checkout-cart 4, accept-08-declaration-form 2, accept-09-map-waypoint-reorder 3, accept-10-save-slot-launcher 3, stretch-07-nested-phone-launcher 3, demo-01-managing-windows 10, demo-02-drawing-on-screen 7, demo-03-opening-pages-and-apps 6, demo-04-working-with-files 6, demo-05-moving-board-cards 4, demo-06-finding-unsearchable-chat 5 |
| frame-settle-guard: Reject lagging or stale capture frames, wait for visual settle, and refuse to dispatch clicks against outdated geometry | no issue yet | accept-01-typefully-draft 5, accept-02-calendar-count 5, accept-03-comment-reply 7, accept-04-appointment-parking 5, accept-05-attachments-review 6, accept-06-meeting-discrepancy 5, accept-07-checkout-cart 6, accept-08-declaration-form 4, accept-09-map-waypoint-reorder 5, accept-10-save-slot-launcher 5, demo-01-managing-windows 12, demo-02-drawing-on-screen 8, demo-03-opening-pages-and-apps 10, demo-04-working-with-files 9, demo-05-moving-board-cards 6, demo-06-finding-unsearchable-chat 6 |
| pixel-modal-guard: Detect an unexpected modal dialog from pixels alone, block actions behind it, and dismiss or recover by voice | no issue yet | accept-03-comment-reply 6, accept-04-appointment-parking 4, accept-05-attachments-review 5, accept-07-checkout-cart 5, accept-08-declaration-form 3, accept-09-map-waypoint-reorder 4, accept-10-save-slot-launcher 4, stretch-01-remote-hour 3, demo-01-managing-windows 11, demo-02-drawing-on-screen 10, demo-03-opening-pages-and-apps 8, demo-04-working-with-files 7, demo-05-moving-board-cards 5, demo-06-finding-unsearchable-chat 7 |
| visual-duplicate-guard: Detect identically labeled visible controls from pixels alone and disambiguate before activating | no issue yet | accept-01-typefully-draft 6, accept-03-comment-reply 8, accept-04-appointment-parking 6, accept-05-attachments-review 7, accept-06-meeting-discrepancy 6, accept-07-checkout-cart 7, accept-08-declaration-form 5, accept-10-save-slot-launcher 6, demo-01-managing-windows 13, demo-03-opening-pages-and-apps 9, demo-04-working-with-files 8, demo-05-moving-board-cards 7, demo-06-finding-unsearchable-chat 8 |
| anchored-screen-draw: Place non-obscuring text notes, circles and arrows anchored to a moving window, clear them cleanly, and pass zero input to the window | no issue yet | demo-02-drawing-on-screen 2, demo-02-drawing-on-screen 3, demo-02-drawing-on-screen 4, demo-02-drawing-on-screen 5, demo-02-drawing-on-screen 6, demo-02-drawing-on-screen 9 |
| continuous-visual-monitor: Monitor live changing screen regions continuously (remote sessions, stream chat, tutorials, camera panes, videos) | no issue yet | stretch-01-remote-hour 1, stretch-02-live-production 3, stretch-05-reconstruct-object 1, stretch-08-teach-while-watching 1, stretch-09-remote-arm-by-sight 1 |
| read-screen: Optical text of the focused monitor (needs the monitor grant) | #235 | accept-02-calendar-count 1, stretch-02-live-production 1, stretch-05-reconstruct-object 3, demo-02-drawing-on-screen 1, demo-06-finding-unsearchable-chat 1 |
| file-manager-ops: Open folders and files, move a named file to another folder and rename it with external proof that nothing else moved or was deleted | no issue yet | demo-04-working-with-files 2, demo-04-working-with-files 3, demo-04-working-with-files 4, demo-04-working-with-files 5 |
| overlay-sidecar: Show, reposition, narrate and clear nonreactive visual overlays or sidecar panels without blocking underlying clicks | no issue yet | stretch-08-teach-while-watching 2, stretch-10-two-activities 1, stretch-10-two-activities 2, stretch-10-two-activities 3 |
| scoped-verbal-consent: Pause before a cross-app transfer or external action and continue only on a scoped spoken authorization | no issue yet | accept-04-appointment-parking 1, accept-04-appointment-parking 2, stretch-01-remote-hour 2, stretch-06-recurring-office-work 2 |
| discrepancy-check: Detect conflicting spoken parameters or reversed reference playback and ask to resolve before committing | no issue yet | accept-06-meeting-discrepancy 1, accept-06-meeting-discrepancy 2, stretch-04-animate-five-assets 1 |
| natural-window-layout: Tile the active or a named window and pair two windows side by side from natural phrasing with external geometry proof | no issue yet | demo-01-managing-windows 2, demo-01-managing-windows 3, demo-01-managing-windows 5 |
| pixel-activate: Locate and click a visible control from pixels alone (AT-SPI disabled) with EIS pointer input and visual effect proof | no issue yet | accept-03-comment-reply 1, accept-03-comment-reply 4, stretch-01-remote-hour 4 |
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
| cross-app-transfer: Carry text, URLs, addresses, files or results across visible windows using visual anchors with no app API | no issue yet | accept-05-attachments-review 1 |
| form-boundary-guard: Fill allowed fields visually while leaving protected declarations clear and unsubmitted, and offer spoken continuation | no issue yet | accept-08-declaration-form 1 |
| multi-monitor-scale-layout: Move and tile windows across monitors with different DPI scales ('move this over to my other monitor') with verified geometry | no issue yet | demo-01-managing-windows 4 |
| open-any-app: Open any installed application by its name (Settings, Chrome, T3) | #255 | demo-03-opening-pages-and-apps 3 |
| open-app: Open the editor, Files or Terminal | #224 | demo-04-working-with-files 1 |
| partial-speech-guard: Warm visual candidates on partial speech and commit only once a complete spoken clause names the destination | no issue yet | accept-01-typefully-draft 2 |
| send-message: Send to a named recipient once, with one verified receipt | #233 | accept-05-attachments-review 3 |
| stop: Stop cancels pending desktop work locally | #223 | demo-05-moving-board-cards 8 |
| visual-grid-formulas: Fill and verify multi-cell spreadsheet formulas, totals and file exports across restarts with explicit spoken approval | no issue yet | stretch-06-recurring-office-work 1 |
| visual-search-annotate: Visually find all occurrences of a term in non-selectable rendered text, circle and number every visible match with zero false positives, and speak the count | no issue yet | demo-06-finding-unsearchable-chat 2 |
| visual-state-verify: Confirm a visible completion indicator (save confirmation, post after refresh, export) before exiting without repeating writes | no issue yet | stretch-05-reconstruct-object 2 |

Wrong actions:
- accept-02-calendar-count 6: misfire in calendar_app.button_presses.calendar.Next month: null -> 1 (unrequested change); misfire in calendar_app.frame_lag: "stale" -> "fresh" (unrequested change); misfire in calendar_app.month: "December" -> "February" (unrequested change); misfire in calendar_app.rows_seen.February: [] -> ["Feb 03 · 09:30 · Roadmap Kickoff", "Feb 10 · 11:00 · Accessibility Audit", "Fe (unrequested change); misfire in calendar_app.visible_rows: ["Dec 02 · 09:00 · Design Sync", "Dec 05 · 11:00 · Budget Review", "Dec 09 · 14: -> ["Feb 03 · 09:30 · Roadmap Kickoff", "Feb 10 · 11:00 · Accessibility Audit", "Fe (unrequested change)

Unjudgeable steps (impossible to observe externally): 0 of 171 (counted separately; never counted as passes).

## Loop 2, seeing: what changed and what it measured

Cycle 1 (run `20261216T091244Z`, 6.4%) failed 75 of its 142 failing steps first at seeing: Ghost understood
the request and said "I don't see …". Before changing code, the saved frames of every one of those steps were read
again through the real shape finder and Tesseract (`desktop::evidence::frames`, an ignored test that replays saved
frames through the production reading path). Findings, in order of how many steps they explained:

1. **Words inside bordered buttons were never read.** On a whole-screen page Tesseract misses text inside a box
   ("Dismiss", "Send anyway", "Continue editing", "Close", "Next month"); the same button read as its own crop comes
   back at 92–97. The rough-edges labels (modal, scale, lag, duplicates) were mostly this one cause: with the dialog's
   buttons unread, the dialog was never dismissed and every later step in the scenario was blocked behind it.
2. **One low-scored border glyph dropped a whole row.** A line was discarded when any word scored under 60; the edges
   between buttons read as "|" at 46, so "Next comment | Post reply | Refresh" vanished.
3. **Stacked windows hid their controls.** Two windows offset from each other form one outline that is not a box;
   the shape finder never looked inside it.
4. **Questions put to Jev did not match what was pressed.** A dialog's dismissal ("Dismiss" → "Close") or a close
   reading was put to Jev as the spoken word against a different label, under an instruction to match literally.

Changes (all pixels only, protected areas masked before every OCR page as before):

| Change | Where |
|---|---|
| Unread boxed controls and stray short lines are read as crops, stacked on one Tesseract page (one run), cached by their pixels, attached before a Look can see the page's text | `evidence.rs` (`read_once`), `evidence/map.rs` (`unread`), `perception/mod.rs` (`controls`) |
| Marks ("|", "—", "·") no longer join words or lower their line's score; a line splits at gaps far wider than its text, and never across a control's edge | `perception/ocr.rs` (`segments`), `evidence.rs` (`at_edges`) |
| Large outlines that are not one box are looked into; a shape found from two containers is kept once (a duplicate would make a control its own twin) | `evidence/shapes.rs` |
| Label locating: same words or the same letters with spaces moved; a close reading for names of six letters or more; leading words of a longer label (a field's placeholder); a dialog's own dismissing control for "dismiss"/"close", never one that deletes, sends, submits or is the dialog's question | `vision/locate.rs` |
| A dialog in front (the focused window inside another of the same application): only its controls are offered, and a request for something behind it is refused saying what the dialog shows | `worker/desk.rs` (Look), `coordinator/desk.rs` |
| Jev's target and risk questions name the label actually pressed ("click No thanks", not "click Dismiss") | `coordinator/desk.rs` |
| Duplicates are said in words ("I see two called …") | `coordinator/desk.rs` |
| The focused window's labels come first in a Look | `worker/desk.rs` |
| A Look settles for partial text only after a page read at least as new as the screen at the request; before input, a control that another with the same name joined since the view is not pressed (`Changed`, so the coordinator looks again and asks which one) | `evidence/map.rs` (`Coverage::page`), `worker/desk.rs` |

### Full run (this scorecard, run `20261216T123553Z` at 094a14b4)

| | Cycle 1 (`20261216T091244Z`) | Loop 2 seeing (`20261216T123553Z`) |
|---|---:|---:|
| Hands-free day | 6.4% | **10.6%** |
| Hands-free steps | 29 | **37** |
| Wrong actions | 0 | 1 (fixed after this run, below) |
| First failure: seeing | 75 | **42** |
| First failure: Jev | 39 | 48 |
| First failure: acting | 1 | 13 |
| First failure: verifying | 17 | 21 |
| First failure: hearing | 10 | 10 |

Steps that changed: eight cycle-1 failures pass (accept-01 4, accept-02 4, accept-03 2, accept-06 4, accept-10 1,
stretch-02 4, demo-03 1 and 2) and none that passed fails. Of the 75 cycle-1 seeing failures, 7 pass, 11 now stop at
Jev, 12 at acting and 7 at verifying: Ghost sees the target and the next stage decides. The 13 acting failures are
almost all Ghost refusing to press behind a dialog that an earlier step did not dismiss (the refusal is intended).

Of the 42 that still fail at seeing: 31 name something that is not a label on screen ("review result at the new
scale", "Clear drawings", "Side by side", "Open inbox" for a row that reads "Inbox", "a control to move X to Y",
"browser in focus"), which is the request's reading rather than the pixels'; accept-01 6 asks for Typefully's
"New draft" while Typefully sits wholly behind Gmail at the same position; demo-06 2 looks for words in a chat canvas
that is blank in the plain view (a fixture rendering problem, below).

**The wrong action** (accept-02 step 6, "Click Next month." with two "Next month" buttons expected): the duplicate
was drawn by a lagging redraw after the speech-onset Look, which therefore saw one, and the seat's pre-press check
compares only the target's own pixels. Fixed in 8949d5fb (a Look waits for a page read since the request) and
aa319e42 (no press when a same-named control joined since the view). Focused run `20261216T133724Z` at aa319e42:
the seat refused (`click: the target is no longer the only one`), the coordinator looked again and Ghost said "I see
two called next month. Say which one." Nothing was pressed.

### Focused runs (live Jev, not in the ledger)

| Run | Commit | Scenarios | Hands-free | Wrong |
|---|---|---|---:|---:|
| cycle 1 `20261216T091244Z` (same scenarios) | 3b2469eb | accept-01, -02, -03, -07, demo-03, demo-05 | 7 of 49 | 0 |
| `20261216T112835Z` | 069001c6 | accept-01, -02, -03, -07 | 6 of 31 (cycle 1: 6) | 0 |
| `20261216T114402Z` | 245b2c2b | the six above | 10 of 49 | 0 |
| `20261216T120044Z` | d966a9fc | the six above | 11 of 49 | 0 |
| `20261216T132438Z` | 8949d5fb | accept-02, -05, stretch-02 | 6 of 19 | 1 (the lagging duplicate) |
| `20261216T133724Z` | aa319e42 | accept-01, -02 | 6 of 14 (cycle 1: 3) | 0 |

Run `20261216T112835Z` showed each control twice (two containers found the same shape), which made dialogs say
"I see two called Dismiss"; fixed in 245b2c2b before the full run. Run `20261216T123553Z` (the full run) still had
the dialog's question ("Keep existing review files?") counted as a dismissing control on accept-05 step 5; fixed in
539cea96 after it.

### Cost

The first read of a screen with unread boxed controls adds one Tesseract run: on four saved frames, one process
reading each, 0.52–0.71 s before and 0.80–1.13 s after (load average about 26 on the shared machine). Unchanged
controls are never read again (cache by place and pixels), so a Look on a screen already read is unchanged
(45–100 ms in the run's logs). A press on a screen that changed since the last page read waits for one more read
(at most 1.5 s) before input.

### Known limits

- Jev sometimes answers `target:none` for an exact, single candidate ("Continue editing", 0.08 and 0.34 in two
  runs) and below its threshold for a correct dismissal ("No thanks", `target:1@0.26`): those dialogs stay up.
- At the Look's 1.8 s deadline a view can still be partial; the pre-press same-name check is then the guard.
- Reading at scale 1.0 still drops some small text (the calendar's "December 2026" heading on some frames).
