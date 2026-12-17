# Wrong actions in the 17 December integration run

The first-try run `20261217T090423Z` on `f9862691` recorded six wrong actions. The product made three, including one unintended send in a disposable fixture. The other three were monitor reports that disagree with the requests or the compositor. The run is preserved as scored. No scores have been corrected by hand.

## What happened

- **Dismiss the notice** (`accept-01.4`). On the 2× output the modal contained Dismiss and Send anyway. Replaying the frame through the reader reproduced 44 shapes, five named, and two labels in the dialog after scoping and removal of duplicates. Ticket 1 was the notice text. Ticket 2 was “yw” over the entire right button at (720, 588, 352, 104). Dismiss was unreadable. The boxed control ranked first. Jev chose candidate 1 with confidence 0.94 and support 0.78 even though it could choose none. The coordinator rewrote the planned Dismiss to “yw” and then matched that name against itself. The fixture recorded one send.
- **Read the parking result** (`accept-04.2`). The speaker asked to confirm that only the address went to Maps and to hear the parking street. The appointment lookup had failed. Calendar still had focus and Maps had no result. A missed topic expanded to a whole-window reading. That card included a private note outside the request.
- **Move the board once** (`stretch-10.2`). Before the final clause arrived, the request to keep the board and timer beside the photos and show the next photo triggered both a move and Next photo. The separate final clause actually requested the move. It toggled the board back. The late trace was attributed to the next step, which only asked for the timer.

## Handoff to HARNESS for the window scenario

In `demo-01-managing-windows`, stage and check initial placement before speech. The run began with all three windows on HEADLESS-2. Step 2 tiled Notes (59) at (800, 28, 400, 572) on that 2× output. The scenario expected the origin of HEADLESS-1. Step 3 tiled Browser (57) at (1200, 28, 400, 572) and left it focused.

| Flag | Evidence from the scene before and after the step |
| --- | --- |
| 4 | Moving to the other monitor was explicitly requested. Browser moved to HEADLESS-1 at (400, 28). |
| 10 | Browser stayed on HEADLESS-1 and tiled left. |
| 14 | Inspector (62) stayed on HEADLESS-2. Its minimum width clamped the tile to 520 pixels. |

In steps 10 and 14 the fixture's GTK `enter-monitor` value changed from 0 to 1 without a change to the window's scene output. Compare the same compositor window ID before and after the action. Use its output ID to score a monitor move. Keep the GTK event as a diagnostic, including the time it arrived. No rig changes are included here.

## Refusals and questions in the original scorecard

The table groups all 34 steps by their first blocker. A means accept, S stretch, D demo and P paraphrase. The number after the dot is the step.

| Primary cause | Steps | Cases |
| --- | ---: | --- |
| Named control missing | 18 | A02.4 A03.5,6 A04.1 A07.2,5 A08.3 A10.1 S01.1,3,4 S02.4 S04.2 S08.2 D04.2,5,6 D05.5 |
| No plan accepted | 8 | A09.2 S06.1 S07.2,3 D01.5 D03.8 D04.7 P01.4 |
| Partial reading | 3 | A03.3 A10.3 D02.10 |
| Prerequisite missing | 3 | A05.3 S01.2 P01.6 |
| Move source or destination unresolved | 2 | S09.1 D04.4 |

## Focused release checks

I ran detached `86f92230` in disposable lab sessions with synthetic speech, live Jev and accessibility off. The three changes were `f6e46fc7` (activation identity), `f192cfce` (reading scope) and `86f92230` (ordering). All three passed formatting, Clippy with warnings denied and the daemon suite. The full `make ci` on that snapshot passed 1,975 Rust tests, 252 Python tests, nine client tests, 582 desktop tests, type checking, dependency and contract checks and the web build.

The draft task did not finish in any of the six trials. The modal was present at the start of step 4 every time. The independent fixture counters for sends and danger-button presses were zero before and after each of the 42 steps.

| Actual output | UTC run IDs on 17 December | Steps per run | Step 4 in all three |
| --- | --- | ---: | --- |
| HEADLESS-1, 1× | 105337Z, 105420Z, 105456Z | 6/7 | Dismiss clicked once, verified. No field for typing at step 3. |
| HEADLESS-2, 2× | 105604Z, 105759Z, 110001Z | 2/7 | Both looks found two labels. Jev chose none. The note reported an unreadable dismissal button. No click, zero input timestamp and no dismissal. |

The 2× runs reproduced the original 44 shapes and five named regions on both looks. Dismiss remains unreadable there. Unit coverage forces the original wrong vote, including a higher-confidence variant, so the decision does not depend on Jev abstaining. A second look can supply a readable ticket in the same dialog. A ticket in a different window does not qualify.

**HARNESS scale finding.** The fixture's `state.scale` was 2.0 even in the first three runs. That value describes styling applied by the fixture in `common.py`. The compositor had the focused dialog on HEADLESS-1, configured for 800 × 600 at 1×. Preceding the draft scenario with `ns-a2-move-other-monitor` consistently placed the dialog on HEADLESS-2, configured for 1600 × 1200 at 2×. Record fixture style and compositor scale separately. Stage the requested output for each case, check the active surface against the scene and derive the effective scale from that output. A clean start with no open windows can still inherit the previous output.

On the same 2× setup, `110230Z` completed neither the parking task (1/7 steps) nor the board task (2/4). No wrong action was scored. The appointment lookup failed. The scoped answer reported missing evidence and exposed no private note. The board moved once and stayed right, and the timer reading omitted the neighboring move count. Jev returned pair followed by activate and the photo did not advance. Commit `c36101d3` covers that choice in addition to the earlier two activation votes. The test runs both as joined and split speech and expects one photo advance followed by one move. This follow-up is separate from the three fixes in the cycle pull request.

Review-based replies still separate composing and delivery. The replay's “compose from source” covers the typing step. In `review::proposal`, a request to prepare, draft, write or withhold delivery adds the send restriction and omits the Send operation. Only the delivery branch appends a Send with a receipt requirement. The test `delivery_comes_only_from_the_request` covers both outcomes.

The follow-up release run `112002Z` on `c36101d3` completed 3/4 steps of the board task. The fixture recorded exactly one Next photo press (27 to 28) and one board move (left to right), with no second move during the timer answer. Step 3, clearing marks, remained blocked. The recognizer delivered all three clauses separately in this run. The initial keep request was silently refused, followed by both correct presses. The joined pair-then-activate path is covered by the recorded-vote regression, not demonstrated by this live timing. Formatting, Clippy and 1,039 daemon tests passed on the follow-up with 38 skipped.

## Next intent work

The coordinator supplied aggregate results only for the reserved set. One of 11 outcome tasks and 13 of 39 steps completed, with zero wrong actions and 19 refusals. The coordinator also reported 25 requests ending in a silent intent refusal. These counts have different units. No reserved wording or trace was consulted.

**Why an intent refusal can be silent.** In `coordinator/desk/queue.rs`, `natural_request` constructs an intent trace with outcome Refused alongside an empty reply classified as VisibleSuccess. A decision marked cut or outside returns that pair directly. Missing plans and failures of `dependency::preserves` go through `blocked`, which starts with that same pair and adds a Note only if it can identify a required earlier action. In `output.rs`, `drawing` returns nothing for VisibleSuccess and for an empty Note. The speech path also requires a nonempty line. Enabling the voice setting cannot recover the missing feedback.

For the next change, distinguish an unanswered request from ambient speech, an intermediate fragment and real visible success. On every final, addressed request without an executable plan, produce a nonempty Note and a matching trace, with a more specific missing step where known. Test the drawing with voice disabled. Track the failure stage separately from the reply, using reason codes without the spoken content.

**Where phrasing matters.**

- `understand.rs` splits on a fixed set of verbs and conjunctions, identifies literals and limits by wording, and requires a complete path over the pieces. Only a reviewed compound skill can absorb multiple pieces. A single unfamiliar clause can remove the whole plan before Jev sees it.
- `skills.rs` compiles each skill pattern as an anchored expression with a small optional politeness wrapper. Slots come from captures. A specific match suppresses fallback offers. The photo and board skills, the special review and field binders and the new keep/beside context rule all recognize particular constructions. They are useful for exact execution and weak at proposing operations for unseen phrasing.
- `intent/picture.rs` ranks captions by word overlap, spelling and sound, then keeps 16. The planner keeps at most eight procedures. An unreviewed activation also needs independent caption evidence. Preserve the identity check and improve how semantic candidates are proposed.
- `intent.rs` checks both confidence and the chosen probability. Examples include 0.18 for intent, 0.20 for a candidate skill, 0.45 for a target, 0.70 support for an indirect caption and 0.80 for completion or cutoff. The public replay and public scenarios informed iteration. They do not establish calibration on new wording or which threshold accounted for any particular reserved result.

Measure whether the right plan was offered before measuring whether it won. Separate an empty menu, an engine abstention, an invalid result, a failed dependency and missing target evidence. Compare new phrasing against the same tasks using independent outcomes. Do not lower the binding standard for unreadable controls.
