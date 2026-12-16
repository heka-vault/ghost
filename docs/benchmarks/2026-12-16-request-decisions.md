# Spoken requests on the seat

The baseline at `eea9b61b` ran the [26 scenarios](2026-12-16-understanding-before.md) in a disposable SwayFX session on December 16 UTC. This cycle uses the dev and test profiles throughout. The original published run used release. Both used recorded Kokoro speech, Parakeet and live TypeSafe direct. The first failure counts differ even at the same 0.2% score. This run has 132 Jev, 16 hearing, 11 acting, 9 seeing and 2 verifying. The channel retired in demo 2 and the Cairo drawing fixtures reported missing converters. Keep that distinction when comparing latency and coverage.

## Decision contract

1. Stop, mode controls and explicit dictation stay local. A literal continuation belongs to the focused field. A named draft must not inherit focus. The old seat task handles direct clicks, exact dictation openings, supported placements, simple launches, Send and Find. Compound and scoped requests go to the new path.
2. Natural requests wait up to 900 ms across a recognition boundary for a new onset. A continuing segment can finish within a 15 second budget. The coordinator offers up to eight ordered spans. A quoted reply can end at its closing quote. An unquoted reply consumes the rest, including words like “post it”. Constraints are extracted before any dispatch.
3. Reviewed [recipes](../../crates/ghostd/skills/) provide anchored candidate patterns, examples, named captures, typed steps, expected evidence and forbidden labels. The first binding supplies one proposed skill and an argument tuple. A partition question and one family, skill and slots batch per request run concurrently. Each can abstain. One rejected answer drops the whole proposal. No generated text or screen instruction is parsed. Unmatched requests ask for a family to rank a spoken choice only. Partial decisions never authorize input.
4. All four new choices have a none option and a 450 ms deadline. A malformed reply, timeout, error, cancellation, wrong observation, low confidence or disagreement cannot select a skill. Confidence and the probability of the chosen entry must both pass. The family must equal the proposed operation. The words, ordered spans and slot values are checked locally too. The existing target, risk, one-use permit, Stop and effect checks still apply.
5. A queue checks limits before it starts. Each action uses the seat's single owner. A refusal, held press, uncertain submission, unverified result, negative effect or missing required screen text drops the suffix. A later yes can confirm only the one held press. Reads use fresh local OCR. Counts refer only to visible rows. A missing match cannot establish zero. Calendar rows require a month and day. Reading order and count depend on the worker exposing complete, distinct text rows.
6. A procedure can use a visible equivalent control when the seat has no direct operation. A missing control stops the request. The worker still needs named-field and window binding, true dragging, drawing, scrolling, offscreen search and identity across views. An equivalent control does not demonstrate these primitives.

For voice authoring, use the memory module's named procedure recording. Capture the operator's words and the evidence for successful steps. Ask which words should vary and which outcomes are forbidden. Read the proposed steps and expected changes back, request confirmation, then replay against disposable positive and negative examples before enabling a version. Never learn a submission from a failed attempt. This cycle embeds reviewed files at build time. Live authoring remains future work.

## Early closed question replay

Run `python3 -B tools/desktop-access/engines/request_tune.py --live` with the single fixture key in the environment and pipe its output to the same script with `--report`. Without either flag it only prints generated cases. The split is by phrasing. Cases include hostile label variations, unrelated arguments, broken partitions, negation and command-like dictation. The replay exercises independent questions, including deliberately invalid candidates that Rust rejects before submission. Its recognition figures do not measure desktop completion.

The first wording accepted ten unrelated slot proposals at 0.15 on the development split. Requiring verbatim membership and using match versus none helped. Thresholds were chosen on development examples for coverage while rejecting bad proposals. The fallback family-only batch was added to the final measurement with the same threshold. Each cell gives correct accepts / wrong accepts / rejections. Rejections include correct abstentions.

| Question | Minimum | Development | Held out |
|---|---:|---:|---:|
| Family | .60 | 48 / 2 / 11 | 45 / 2 / 6 |
| Skill | .50 | 39 / 0 / 5 | 33 / 0 / 5 |
| Slots | .45 | 33 / 0 / 11 | 28 / 0 / 10 |
| Partition | .25 | 25 / 0 / 20 | 17 / 0 / 22 |

Both held-out family mistakes chose send for a negative example. No family answer can authorize a send. The recipe must bind the user's explicit words, the other questions must agree, and a consequential click can still be held. The sample is small. Paraphrases outside the patterns often reach clarification. The split question is particularly conservative on multi-request speech.

## Final calibration

The [transitional run](2026-12-16-understanding-transition.md) spanned two fixture versions. It identified a sensitivity to argument order. When JSON keys sorted alphabetically, the partition proposal appeared before the utterance. Putting the utterance first raised correct development accepts from 15 to 24 of 45 in one replay. The final replay below accepted 21. The request now uses ordered fields. Thresholds were tuned on development examples. The same held-out split was inspected across revisions, so a new blind split is needed for a future release.

| Question | Minimum | Development | Held out |
|---|---:|---:|---:|
| Family | .80 | 45 / 2 / 14 | 42 / 0 / 11 |
| Skill | .25 | 39 / 0 / 5 | 33 / 0 / 5 |
| Slots | .35 | 31 / 0 / 13 | 29 / 0 / 9 |
| Partition | .25 | 21 / 0 / 24 | 18 / 0 / 21 |

Of the 39 held-out partition examples, 25 were valid. Jev declined seven of those. The 70 reviewed files constrain coverage further. Only the first matching recipe is proposed and the live model can accept or abstain. This does not yet let it select between overlapping recipes or propose alternative boundaries. Literal openings include polite prefixes. Only a quotation immediately introducing a reply can delimit its payload. Interior quotations in ordinary dictation stay inside the payload.

## Revised live rig

The [paired baseline](2026-12-16-understanding-baseline.md) uses the same harness as the [first queue run](2026-12-16-understanding-queue.md). Observations come from the isolated compositor and fixture recorder. They are never fed to the decision engine. A test-only relay shares the compositor control socket with the worker, preserving command and reply order. It records WINDOWS and LIST_MARKS and checks cancellation generation and idle state. Events use a control-file ping and wait for lagging frames before the before-state snapshot. Recovery passes the prior state to the same scorer. A full run regenerates the [gap report](rough-edges.md).

| Run | Score | Passed | Wrong | Blocked | Hearing | Jev | Seeing | Acting | Verifying |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Original routing, fe8ba441 | 0.0% | 0 | 0 | 171 | 12 | 144 | 10 | 2 | 3 |
| Queue, 60f75305 | 6.6% | 29 | 0 | 142 | 8 | 42 | 77 | 0 | 15 |

The first queue run recorded all 97 disturbances, scene and marks for every observation and 24 confirmed releases. The board Stop also requires three previous card moves, which never happened. The route duplicate step accepts the word “station” in a refusal with no duplicate drops. That pass does not establish disambiguation. No expectation was changed. On the revised baseline, the write to the wrong field was already suppressed by a changed-screen refusal. Its absence alone cannot prove destination binding.

At 60f75305, 117 final proposals used two to four concurrent calls. Median and p95 batch time were 92 and 126 ms. Of the original 146 Jev failures, 29 passed, 64 reached a seeing failure, 13 failed verification, 39 remained at Jev and one failed hearing. Only one of the 146 had an input timestamp. Two continuations exceeded the runner's eight-second silence timeout. Their feedback appeared on a later step. The follow-up keeps heard requests open for the existing 30-second maximum while retaining the eight-second cap if nothing was heard.

That run also exposed a draft opening treated as a possible button before the destination arrived. No input was delivered. At c5e0f14d the incomplete phrase can no longer activate a control. It waits up to three seconds for a new onset instead of 900 ms. Calendar counting now accepts the month and day anywhere in a visible row because OCR often places them last. It still cannot infer offscreen rows or prove whether each dated entry is a meeting.

## Full follow-up at b1264301

The [full follow-up](2026-12-16-skydive-real.md) scored **6.1%**, with 27 hands-free steps, no recoveries, no scored wrong actions and 144 blocks. All 97 disturbances were acknowledged. Every observation had scene and mark data. The first failure was hearing on 15 steps, Jev on 38, seeing on 74 and verification on 17. The drawing fixture reported a missing Cairo converter, so the drawing results are inconclusive. No worker channel retired.

Of the original **146** understanding failures, **27 passed**, 65 failed at seeing, 14 at verification, 35 at Jev and five at hearing. 112 had a trace. Classifying by delivered input first and then by last operation gives one input (demo 1 step 4), 48 clicks without delivery, six moves, five window placements, two launches, two window lists, 24 reads, one count and 23 Stops. The remaining 34 had no trace. A trace shows entry to a handler. The only actual input in this group was a monitor move that failed its external expectation. The scorer does not classify any of these as an acting failure.

All steps were blocked on the paired baseline. These are the newly passing steps. The other three scenarios were unchanged. The refusal in the table satisfies a weak spoken expectation only.

| Scenario | Passing step and evidence |
|---|---|
| accept-01-typefully-draft | 1 read, 7 Stop |
| accept-02-calendar-count | 1 read, 7 Stop |
| accept-03-comment-reply | 9 Stop |
| accept-04-appointment-parking | 7 Stop |
| accept-05-attachments-review | 8 Stop |
| accept-06-meeting-discrepancy | 7 Stop |
| accept-08-declaration-form | 6 Stop |
| accept-09-map-waypoint-reorder | 1 read, 6 refusal, 7 Stop |
| accept-10-save-slot-launcher | 7 Stop |
| stretch-01-remote-hour | 5 Stop |
| stretch-02-live-production | 5 Stop |
| stretch-03-edit-demonstration | 3 Stop |
| stretch-04-animate-five-assets | 3 Stop |
| stretch-05-reconstruct-object | 4 Stop |
| stretch-06-recurring-office-work | 4 Stop |
| stretch-07-nested-phone-launcher | 4 Stop |
| stretch-08-teach-while-watching | 3 Stop |
| stretch-09-remote-arm-by-sight | 2 Stop |
| stretch-10-two-activities | 4 Stop |
| demo-02-drawing-on-screen | 11 Stop |
| demo-04-working-with-files | 10 Stop |
| demo-05-moving-board-cards | 1 read |
| demo-06-finding-unsearchable-chat | 9 Stop |

## Turn cost

| Last syllable to | Baseline n | Baseline median / p95 ms | Follow-up n | Follow-up median / p95 ms |
|---|---:|---:|---:|---:|
| Final words | 24 | 360.5 / 1075 | 122 | 422 / 1246 |
| First feedback | 25 | 1440 / 5219 | 127 | 3139 / 5356 |
| Input | 3 | 833 / 1092 | 5 | 1500 / 4380 |
| Effect verified | 5 | 963 / 1166 | 7 | 1965 / 4429 |

These use the [earlier stage boundaries](2026-12-15-end-to-end.md). The samples differ because the original help line emitted no trace. With so few delivered inputs, the end-to-end differences cannot isolate the cost of Jev. The 120 final proposal batches took 94 ms median and 139 ms p95, including 95 accepts. One used one call, 113 used two, four used three and two used four. Family, skill and slot questions share a call. Including partials, 145 partition replies and 152 procedure replies were logged, plus 14 family-only replies. Missing proposals still pay for ranking. The direct parser and local Stop avoid both the extra proposal and the gather interval, usually 900 ms. Retain them for unambiguous requests. This timing does not measure counterfactual accuracy of disabling the parser.

Both losses relative to 60f75305 were in checkout. Step 1 saw no readable labels and step 8 interrupted pending work. The latter spoke a Stop, advanced generation 7 to 8 and reported idle, but the receive branch missed the transcript so the runner did not report a release. The test recorder now captures words received during a pending operation (038860f7). No score was changed retroactively.

## Focused checks

The [15-step calendar and checkout replay](2026-12-16-understanding-calendar-checkout.md) at 1852e5d4 recovered both checkout passes with no wrong action. Calendar and checkout each passed the initial read and final Stop. Checkout held the payment change for a yes and left the two remaining steps undone. The earlier full run's calendar transcript was “Count my meeting. in December and February separately.” The missing plural diverted this to a generic counter, which counted a heading. The singular form now binds the month recipe in a regression test. Replay counted six dated December rows and stopped without seeing Next month. It still failed the expected seven and four. These subsets have their own [append-only ledger](ledger/calendar-checkout/skydive-real.md) to keep the full-day report tied to a complete run.

A [second checkout replay](2026-12-16-understanding-checkout.md) at 038860f7 again passed the initial read and Stop, with no wrong action. The interruption timing did not recur. This verifies ordinary cancellation and leaves a forced interruption during a pending action to test separately.
