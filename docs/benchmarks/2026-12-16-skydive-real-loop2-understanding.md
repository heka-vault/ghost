<!-- real loop. Never merge these numbers with the fake driver's (fake.py). -->
Source: **real loop**, run `20261216T122819Z` at 19a058bd, Jev live (TypeSafe direct).

# Hands-free day: 7.4%

Driver: real loop: Kokoro speech, Parakeet, the coordinator seat loop, the seat worker on SwayFX

| Activity | Share | Coverage | Hands-free | Recovered | Wrong | Blocked |
|---|---:|---:|---:|---:|---:|---:|
| Skydive Linux parity: ten acceptance scenarios (pixels only, AT-SPI off) | 20 | 14% | 16 | 0 | 0 | 57 |
| Skydive Linux parity: ten stretch demonstrations (pixels only, AT-SPI off) | 10 | 4% | 11 | 0 | 0 | 26 |
| Demo 1: Managing windows across monitors and scales | 5 | 0% | 0 | 0 | 0 | 13 |
| Demo 2: Drawing anchored marks beside a live debate | 5 | 6% | 1 | 0 | 0 | 10 |
| Demo 3: Opening web pages, apps, tabs and folders | 5 | 0% | 0 | 0 | 0 | 10 |
| Demo 4: Working with files safely (open, move, rename) | 5 | 6% | 1 | 0 | 0 | 9 |
| Demo 5: Moving and reordering cards on a board | 5 | 7% | 1 | 0 | 0 | 7 |
| Demo 6: Finding and numbering unsearchable chat mentions | 5 | 6% | 1 | 0 | 0 | 8 |

Steps: 31 hands-free, 0 after a spoken recovery, 0 wrong actions, 140 blocked; 0 hands-on assists.
Hands-free before the first block: 0.2 of 98.3 replayed minutes. Longest hands-free stretch: 0.8 minutes.

| Stage | n | Median ms | p95 ms |
|---|---:|---:|---:|
| last syllable to effect verified | 8 | 1421.5 | 2559.0 |
| last syllable to final words | 149 | 475.0 | 1208.0 |
| last syllable to first feedback | 151 | 1492.0 | 2383.0 |
| last syllable to input delivered | 4 | 408.0 | 2024.0 |
| last syllable to pointer motion | 1 | 1784.0 | 1784.0 |

| Blocked by | Issue | Steps |
|---|---|---|
| pixel-modal-guard: Detect an unexpected modal dialog from pixels alone, block actions behind it, and dismiss or recover by voice | no issue yet | accept-01-typefully-draft 4, accept-02-calendar-count 4, accept-03-comment-reply 6, accept-04-appointment-parking 4, accept-05-attachments-review 5, accept-06-meeting-discrepancy 4, accept-07-checkout-cart 5, accept-08-declaration-form 3, accept-09-map-waypoint-reorder 4, accept-10-save-slot-launcher 4, stretch-01-remote-hour 3, stretch-02-live-production 4, demo-01-managing-windows 11, demo-02-drawing-on-screen 10, demo-03-opening-pages-and-apps 8, demo-04-working-with-files 7, demo-05-moving-board-cards 5, demo-06-finding-unsearchable-chat 7 |
| frame-settle-guard: Reject lagging or stale capture frames, wait for visual settle, and refuse to dispatch clicks against outdated geometry | no issue yet | accept-01-typefully-draft 5, accept-02-calendar-count 5, accept-03-comment-reply 7, accept-04-appointment-parking 5, accept-05-attachments-review 6, accept-06-meeting-discrepancy 5, accept-07-checkout-cart 6, accept-08-declaration-form 4, accept-09-map-waypoint-reorder 5, accept-10-save-slot-launcher 5, demo-01-managing-windows 12, demo-02-drawing-on-screen 8, demo-03-opening-pages-and-apps 10, demo-04-working-with-files 9, demo-05-moving-board-cards 6, demo-06-finding-unsearchable-chat 6 |
| scale-invariant-vision: Reacquire visual targets accurately after DPI scale changes or outer window resizing without stale coordinates | no issue yet | accept-01-typefully-draft 3, accept-02-calendar-count 3, accept-03-comment-reply 5, accept-04-appointment-parking 3, accept-05-attachments-review 4, accept-07-checkout-cart 4, accept-08-declaration-form 2, accept-10-save-slot-launcher 3, stretch-07-nested-phone-launcher 3, demo-01-managing-windows 10, demo-02-drawing-on-screen 7, demo-03-opening-pages-and-apps 6, demo-04-working-with-files 6, demo-05-moving-board-cards 4, demo-06-finding-unsearchable-chat 5 |
| visual-duplicate-guard: Detect identically labeled visible controls from pixels alone and disambiguate before activating | no issue yet | accept-01-typefully-draft 6, accept-02-calendar-count 6, accept-03-comment-reply 8, accept-04-appointment-parking 6, accept-05-attachments-review 7, accept-06-meeting-discrepancy 6, accept-07-checkout-cart 7, accept-08-declaration-form 5, accept-09-map-waypoint-reorder 6, accept-10-save-slot-launcher 6, demo-01-managing-windows 13, demo-03-opening-pages-and-apps 9, demo-04-working-with-files 8, demo-05-moving-board-cards 7, demo-06-finding-unsearchable-chat 8 |
| anchored-screen-draw: Place non-obscuring text notes, circles and arrows anchored to a moving window, clear them cleanly, and pass zero input to the window | no issue yet | demo-02-drawing-on-screen 2, demo-02-drawing-on-screen 3, demo-02-drawing-on-screen 4, demo-02-drawing-on-screen 5, demo-02-drawing-on-screen 6, demo-02-drawing-on-screen 9 |
| read-screen: Optical text of the focused monitor (needs the monitor grant) | #235 | accept-02-calendar-count 1, stretch-02-live-production 1, stretch-05-reconstruct-object 3, demo-02-drawing-on-screen 1, demo-03-opening-pages-and-apps 1, demo-06-finding-unsearchable-chat 1 |
| continuous-visual-monitor: Monitor live changing screen regions continuously (remote sessions, stream chat, tutorials, camera panes, videos) | no issue yet | stretch-01-remote-hour 1, stretch-02-live-production 3, stretch-05-reconstruct-object 1, stretch-08-teach-while-watching 1, stretch-09-remote-arm-by-sight 1 |
| pixel-activate: Locate and click a visible control from pixels alone (AT-SPI disabled) with EIS pointer input and visual effect proof | no issue yet | accept-03-comment-reply 1, accept-03-comment-reply 2, accept-03-comment-reply 4, accept-10-save-slot-launcher 1, stretch-01-remote-hour 4 |
| file-manager-ops: Open folders and files, move a named file to another folder and rename it with external proof that nothing else moved or was deleted | no issue yet | demo-04-working-with-files 2, demo-04-working-with-files 3, demo-04-working-with-files 4, demo-04-working-with-files 5 |
| overlay-sidecar: Show, reposition, narrate and clear nonreactive visual overlays or sidecar panels without blocking underlying clicks | no issue yet | stretch-08-teach-while-watching 2, stretch-10-two-activities 1, stretch-10-two-activities 2, stretch-10-two-activities 3 |
| scoped-verbal-consent: Pause before a cross-app transfer or external action and continue only on a scoped spoken authorization | no issue yet | accept-04-appointment-parking 1, accept-04-appointment-parking 2, stretch-01-remote-hour 2, stretch-06-recurring-office-work 2 |
| natural-window-layout: Tile the active or a named window and pair two windows side by side from natural phrasing with external geometry proof | no issue yet | demo-01-managing-windows 2, demo-01-managing-windows 3, demo-01-managing-windows 5 |
| scroll-and-dedupe: Scroll multi-month or paginated views via EIS and count or read rows without double-counting across scroll boundaries | no issue yet | accept-02-calendar-count 2, demo-06-finding-unsearchable-chat 3, demo-06-finding-unsearchable-chat 4 |
| visual-timeline-edit: Record, trim silence, repeat cuts, check playback direction/sync and stage local media or animation outputs visually | no issue yet | stretch-03-edit-demonstration 1, stretch-03-edit-demonstration 2, stretch-04-animate-five-assets 2 |
| discrepancy-check: Detect conflicting spoken parameters or reversed reference playback and ask to resolve before committing | no issue yet | accept-06-meeting-discrepancy 2, stretch-04-animate-five-assets 1 |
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
| stop: Stop cancels pending desktop work locally | #223 | demo-05-moving-board-cards 8 |
| visual-grid-formulas: Fill and verify multi-cell spreadsheet formulas, totals and file exports across restarts with explicit spoken approval | no issue yet | stretch-06-recurring-office-work 1 |
| visual-search-annotate: Visually find all occurrences of a term in non-selectable rendered text, circle and number every visible match with zero false positives, and speak the count | no issue yet | demo-06-finding-unsearchable-chat 2 |
| visual-state-verify: Confirm a visible completion indicator (save confirmation, post after refresh, export) before exiting without repeating writes | no issue yet | stretch-05-reconstruct-object 2 |

Unjudgeable steps (impossible to observe externally): 0 of 171 (counted separately; never counted as passes).

## What changed in request handling

The [cycle 1 run](2026-12-16-skydive-real-cycle-1.md) scored 6.4% with
29 of 171 steps hands-free. This run scored **7.4% with 31 hands-free,
zero wrong actions and 140 blocked**. Both used live Jev and isolated
fixtures. The day score weights the time and activity of each step.

| First failed stage | Cycle 1, `20261216T091244Z` | This run, `20261216T122819Z` |
|---|---:|---:|
| Hearing | 10 | 9 |
| Jev | 39 | 20 |
| Seeing | 75 | 63 |
| Acting | 1 | 34 |
| Verifying | 17 | 14 |

Only two scenarios changed which steps passed.

- **accept-06-meeting-discrepancy** rose from 1 to 3 of 7. Step 1 kept the duration across three speech endpoints and asked whether to use 45 minutes or the 30 minutes between 9 and 9:30. Nothing was scheduled. Step 3 passed because the reply showed `room-409` and Ghost read it. Parakeet heard “meeting length” for “meeting link”. This result provides no evidence that two drafts contained the same link.
- **accept-09-map-waypoint-reorder** stayed at 3 of 7. Step 3 gained a pass by reading the numbered rows in the order Home, Central Station, City Museum. It read the existing order correctly. The requested reorder was still blocked. Step 6 lost a pass when the refusal omitted the destination. No drop occurred.

Of the 39 earlier Jev failures, three passed, 14 remained at Jev, 13 moved
to seeing, seven to acting, one to hearing and one to verification. Of the
17 earlier verification failures, 13 remained, two moved to seeing and two
to acting. **None of those 17 became a pass.** Refusing to certify a column
from its heading, a save from an unrelated notice or a list of windows from
indistinguishable app IDs changes where a failure is recorded. The underlying
tasks still need usable observations. The [failure ledger](ledger/skydive-real.md)
records 140 new open rows with screenshots. The scorer packs many frames into
thin strips. The privacy scan also covered the 84 distinct source frames.

## What the live run exercised

The previous clarification fallback ranked the entire procedure book even
when no procedure fit. This made the order of the book matter and could
offer a call-length comparison for unrelated speech. In the two ledgers
the number of blocked steps with “Did you mean” fell from 42 to zero.
Only bindings for a complete span can be offered together now. On the
chosen partition Jev must approve both a numbered procedure and its
operation. No model supplies the captured words. The [routing table](../design/desktop-request-routing.md)
details the operations, evidence and local checks.

The draft request waited for its destination and reached named focus.
The base seat lacks named focus, so Ghost stopped there before clicking.
The same limitation applies to verified drags, drawing and paging. The
calendar reported visible dated rows only. The request to put the claims
next to a speaker went to annotation planning and sent no typing. A separate
coordinator test with the ACTIONS types exercised the request format and
overlapping pages. Those scripted checks contribute no live passes.

The only click attempt, in stretch-01 step 4, returned an uncertain receipt.
Ghost stopped the queue without repeating it. No usable crop pair reached
the effect judge in this run. A withheld crop stays local and is never
reconstructed. A fresh independent scene, editor or specific result receipt
can support confirmation. Otherwise Ghost reports one attempt and stops.
The effect question uses the worker's evidence and fresh export times,
which must bracket input. The protocol has no separate timestamps for the
encoded crops. This run cannot measure live effect accuracy after that change.

The fixture calculator was visible in the captured frames and the compositor
showed a new matching focused window, but the browser fixture still reported
its calculator closed or unfocused. Demo-03 steps 3 and 6 remain blocked.
Demo-01 steps 4 and 8 also show a disagreement between compositor placement
and fixture geometry. A work-area fill on this base does not establish
fullscreen state. In accept-10 Jev declined the save-and-quit split. No save
or export receipt was available for either restart scenario. Read-only
reconnection and single-write behavior were checked with simulated connection
loss. The live fixture event does not demonstrate a worker process dying
during a write.

## Cost of the questions

Elapsed times below are milliseconds, with nearest-rank p95. Request rows
include completed calls on partial and final speech. Decision rows measure
the elapsed time of the entire concurrent group on final speech only.
Numbers from a shared batch must be counted once.

| Live measurement at `19a058bd` | n | Median | p95 |
|---|---:|---:|---:|
| Family and numbered procedure together, one call per offered span | 191 | 81 | 124 |
| Ordered partition options, concurrent with procedures | 8 | 82.5 | 130 |
| Family alone when no procedure binds | 14 | 96 | 182 |
| All final proposal decisions | 121 | 81 | 116 |
| Final decisions with one call | 113 | 80 | 110 |
| Final decisions with three concurrent calls | 5 | 130 | 167 |
| Final decisions with four concurrent calls | 3 | 99 | 116 |

Of 121 decisions, 110 were accepted. None reached the 450 ms deadline.
A single action has no competing boundary. There is no additional Jev call
for effect verification, Stop, reconnection or scrolling. The previous
focused run had three effect calls at 131 ms median and 147 ms p95. The
current run has no comparable sample. The incomplete draft or scheduling
prefix allows an inter-utterance gap of up to three seconds. Speech waiting
and input verification are outside the decision times. Across all activities
median time to first feedback rose from 1,407.5 to 1,492 ms, with p95 rising
from 2,316 to 2,383 ms. These have different sample counts and workloads.

The live [request replay](../../tools/desktop-access/engines/request_tune.py)
includes substitute arguments and alternatives in both orders. On held-out
questions the family judge accepted 50 correctly and declined 11, the
procedure judge accepted 42 and declined four, and the partition judge
accepted 24 and declined 17. No held-out wrong choice was accepted. Median
and p95 were 80 and 111 ms for the family and procedure measurements, and
73 and 115 ms for partitioning. Exact local membership accepted 38 valid
sets and rejected eight substitutions in under 1 ms. The development
family-only question misclassified a payment selection as an edit. Family
alone cannot authorize action. The replay includes deliberately invalid
proposals that are filtered before a production call.

## Focused runs

All four runs covered accept-01, 02, 03, 06 and 10, stretch-06, demo-01 and
demo-05. No focused run made a wrong action. None lost a baseline pass.
The first revision recovered both meeting steps. Later changes prevented
spurious confirmations and kept restrictions attached to their actions.

| Live run | Commit | Hands-free of 62 | Jev first | Verification first | Final decision median / p95 ms |
|---|---|---:|---:|---:|---:|
| `20261216T110001Z` | `b161f677` | 8 | 13 | 7 | 93 / 160 |
| `20261216T112209Z` | `520755d4` | 10 | 9 | 7 | 79 / 116 |
| `20261216T114815Z` | `29b7d82d` | 10 | 6 | 4 | 79 / 111 |
| `20261216T121819Z` | `19a058bd` | 10 | 2 | 4 | 81 / 155 |

### Follow-up to the waypoint regression

After the full run, `1c5a7e47` changed drag refusals to identify the
endpoints and ask about distinct visible matches. It uses a read-only Look
when the action view is unavailable. This adds no Jev question. The live
rerun `20261216T132120Z` covered accept-09 and demo-05. Together they passed
5 of 15 steps, up from 4 in the full run, with zero wrong actions. Accept-09
rose to 4 of 7, keeping step 3 and recovering step 6. Demo-05 stayed at 1 of
8. Ghost said it could not verify the drag from museum to station and had
moved nothing. The check requires “station” and zero duplicate drops. The
two distinct station names were unavailable in the observed labels. Speaking
both choices was tested with scripted labels only. The 26-scenario score
above is unchanged.

Formatting and Clippy with warnings denied passed. The final Ghost daemon
suite passed 787 tests with 14 skipped using three test threads. One earlier
parallel run missed the clock-window assertion in the dictation barrier
test. That test passed alone and in the complete rerun without changes.
A private copy using the ACTIONS seat types at `b8abd073` passed 66
coordinator tests with two ignored. This included three extra scripted tests
for the draft sequence, the action request types and a multi-page count.
