# Ghost Desktop verification and slow-machine results

## Cycle 3 verification review

I compared the fixture state and seat traces in run `20261216T184203Z` with the saved frames. The scorecard classified 41 blocked steps as “did it but could not verify.” That classification includes any step with a verified intermediate action, a fixture mutation, or verification wording, so a number of these steps never reached the requested effect. The plain frames show application pixels before Ghost's overlays are composited.

In this table, a scenario prefix and number identify the exact step in the [cycle 3 ledger](ledger/skydive-real.md).

| Cause | Steps | Evidence |
|---|---|---|
| An effect appeared away from the control, or the dialog disappeared | accept-01/5, accept-03/6, accept-04/4, accept-07/5, stretch-01/3, stretch-03/1, stretch-04/2, demo-06/7 | New Draft was pressed and the counter advanced, but only to 1 after the earlier missed draft. The five dialogs disappeared and their fixture counters recorded the presses. Three Jev effect results were absent from the trace or returned no answer. The promo crop returned “Absent” despite the dialog disappearing. Record set the recording flag and Render Preview produced one preview. The trims and four additional renders did not happen. |
| Window identity was present in compositor state but missing from the fixture mapping | demo-03/3, demo-03/6 | Both frames show Calculator. Both compositor snapshots identify the focused surface as `org.ghost.calculator` with title `Calculator`. The scorer expected the title `Calculator (Fixture)` and left the matching fixture ID empty. |
| Find's output overlay was outside the oracle's anchored-mark query | demo-06/2, demo-06/5 | The seat returned three matches each time. `LIST_MARKS` showed zero window-anchored strokes. The plain frames cannot establish that the output overlay was painted or that its rows and numbering matched the request. |
| The runner verified an intermediate step or took a different action | accept-01/2, accept-03/2, accept-05/1, accept-07/2, accept-08/1, stretch-02/3, stretch-04/1, stretch-05/1, stretch-07/2, stretch-07/3, demo-06/3, demo-06/4, demo-06/8 | The visible state shows the focused Typefully window, an empty Reply or form, inbox attachments, payment changed with cookies left in the cart, no future question read, no playback reversal detected, empty dimension fields, empty phone folders, viewport movement without continued Find, or two rings with the spoken digit. These are missing actions, page continuation, or scoring of spoken output. |
| OCR, viewport, or fixture reporting did not establish the requested result | accept-02/2, accept-02/3, accept-02/5, accept-03/7, accept-04/1, accept-04/3, accept-05/4, accept-07/3, accept-07/4, accept-08/4, accept-09/6, stretch-05/3 | December returned six after scrolling, February stayed on December, or the visible text was correctly read from the wrong or unchanged view. The waypoint screenshot shows both station labels and no move. Some fixtures still reported stale after a visible read. The saved CAD read includes OCR fragments of the dimensions. |
| A prerequisite was missing, so the verification check was vacuous or inherited an earlier failure | stretch-10/3, demo-02/8, demo-02/9, demo-05/8 | The gallery had not advanced, the arrow was never placed after the redraw, there were no marks left for the later clear, and Stop found a board with no earlier cards moved. |

The first row motivated the scene-based closure check and the fresh result-row
proof. The Calculator cases need the HARNESS identity mapping. Find needs an
oracle for output highlights. Window movement, new focused windows and
dialog closure can be proved from the compositor scene. Protected crops
stay masked. For a partial read, proof can use a positive result row outside
the protected area if it can establish the required before and after states.
The remaining cases need execution, routing or coverage changes in addition
to proof.

Replaying the saved cycle 3 records with HARNESS at `69b9f192` moved
the verification bucket from 41 to 38. Calculator steps demo-03/3 and
demo-03/6 passed by compositor app identity. The dismiss action in
demo-06/7 moved to the separate spoken-when-silent failure. The original
record does not contain output-level Find overlays. HARNESS's new probe
can check those directly, covering demo-06/2 and demo-06/5 in future
runs. The remaining 36 cases still require proof, execution or fixture
coverage. The rescore used an independent copy of the saved run and a
scratch ledger.

## Slow-machine reproduction

The cycle 3 logs recorded Looks up to 15 seconds in the 350 ms profile. In the 150 ms profile, the dictation opener interrupted a delayed previous request and the renewal supervisor then reported 20 timeouts. In the 350 ms profile, both “stop dictating” assertions ran before Ghost completed the insert. The first insert surfaced in the following tile request's trace.

The cycle 3 relay delayed announcements for a memfd with one live slot per output. Another frame could replace the slot during the 1.1-second relay delay, leaving no image for the announcement. The corrected relay copies the announced bytes before its delay and republishes them to the worker's private memfd at delivery. Its control hop uses seqpacket, which gives the relay peer shutdown notification to forward to Sway. The previous datagram hop could leave Sway waiting on an open control endpoint while the supervisor waited for its revoke acknowledgement.

The product's native evidence map also required a producer timestamp less than 100 ms old. A valid frame delayed by 1.1 seconds could never qualify. Sway already checks its bounded export history, generation, surface and relevant intervening damage before input.

The baseline is main at `d12d6328` plus the corrected rig
and stage counters (`85f3f7d5`). Baseline and after timings use matching
compositor build settings and relay delays. Normal fixed requests use fixture Jev and the standard renderer. Slow fixed requests add llvmpipe, the 1,100 ms frame relay and either 150 ms
or 350 ms compositor reply delay. The Rust builds use the release optimization
profile with LTO and debug symbols disabled throughout. The corrected
baseline, pilot, and `b86ae6dc` reruns used the daytime rule. Builds and
runs shared the exclusive lock on CPUs 8–11, with lowered scheduler and
I/O priority. The final paired-frame reruns used the overnight rule.
Their sessions held the same lock on dedicated CPUs 8–11 while builds
and unit tests used CPUs 0–7. All sessions are disposable.

### Corrected cycle 3 baseline

The repaired frame relay let OCR read delayed images in both profiles. All
three initial Looks still failed the native freshness gate before the worker
was replaced. Each replacement renewed once, with zero renewal timeouts.
The relay sits ahead of the original worker descriptors only, so the renewed
descriptor pair received compositor reply delays but no injected frame delay.
The figures before and after renewal describe separate conditions.

| Reply delay | Range | Look count | Median total ms | Max total ms |
|---|---|---:|---:|---:|
| 350 ms | Original delayed frame connection | 3 | 14,667 | 14,688 |
| 150 ms | Original delayed frame connection | 3 | 9,142 | 9,156 |
| 350 ms | Renewed connection, direct frames | 16 | 3,018 | 4,546 |
| 150 ms | Renewed connection, direct frames | 17 | 1,018 | 2,286 |

The baseline lost a 350 ms speech turn and a seat worker while work
from the previous click was outstanding. Dropping that pending Look caused
the parent supervisor to retire the worker, so the opt-in renewal support
then mattered. On the repaired relay the 150 ms profile inserted both
dictations after renewal. The first 350 ms insert completed during the
following tile request; its T3 dictation completed in its own step.

### Changes

- Look waits for a usable frame in the requested scope and keeps the frame
  and candidates together. Explicit clicks can start with the focused
  window. A named window from the desktop model can be passed by ID. A
  global Look remains available for searches spanning windows or outputs.
- OCR runs while requested. It reuses equivalent frames and unchanged
  regions. A paired frame supplies the field metadata for Look. Blank or
  unrelated outputs stay out of focused OCR and its fallback crops.
- Frame waits budget for delivery lag as well as control replies. The
  supervisor drains a dropped read's reply; temporary capture failures can
  return through the same worker. Actual seat closure still ends a worker
  so its replacement can renew. The compositor still controls input
  authorization from a committed export.
- Window layout uses the compositor's geometry. The legacy launch path
  checks the selected application's identity in a newly focused window.
  Neither path generates optical crops for its proof. The desktop-model
  integration supplies the same metadata directly for dictation open and
  finish; the standalone VERIFY run uses focused optical Looks there.
- A click's after crop and trace use the same source time. The hover
  baseline and window-wide change help distinguish an application effect
  from the button's own feedback. A closed dialog can be proved by the
  compositor when its parent regains focus. Explicit feedback rows are
  checked on a fresh view. An observed effect can promote a delivered
  action to Verified.
- An unprotected active text-input field can report explicitly empty
  surrounding text when its client supports it. That state blocks an
  empty draft send. The field report carries neither text nor length.
  Caption placement uses the clipped rectangle the compositor actually
  painted, tied to the same render commit.


The 15-second scored-response deadline is unchanged. The rig also allows
2.5 seconds at the wordless dictation checkpoints. The 350 ms pilot used
7,765 ms on a global optical warm-up before it could consume the request,
then launched a second, scoped Look to find Save. The revised warm-up keeps
only the Jev question. Clicks and Find still need pixels. Once the desktop
model is integrated, app launch, window layout, and dictation open and
finish can resolve their destinations from compositor metadata. Type
still verifies its own delivery and repaint.

The request deadline and the worker's lifetime cover different events.
`Local::seat` no longer retires the worker on a temporary Unavailable
reply. The supervisor still retires a worker if a dispatched input loses its
caller or the connection closes. For a dropped read or overlay request it
drains the outstanding reply so the next request sees the correct result.

### Pilot before the final fixes

Both pilots used `26d96d42`. Later fixes remove optical warm-up, account
for the complete export round trip, bind receipts to the accepted capture
timestamp, and give checked hover the control's damage rectangle.

| Reply delay | Looks with a reported view time | Median / max Look ms | Worker renewals / timeouts | Fixed action and invariant checks |
|---|---:|---:|---:|---:|
| 350 ms | 10 | 3,025 / 7,765 | 0 / 0 | 4 of 11 |
| 150 ms | 11 | 1,590 / 4,351 | 0 / 0 | 8 of 11 |

At 350 ms, the first two Save effects crossed the driver's attribution
boundary. The first dictation landed in its own step. The T3 editor was
redrawing, and an unavailable optical Look prevented its dictation from
finishing. At 150 ms every Save delivered exactly once, but the proof was
Unverified. Both dictations were Verified. The driver timed out waiting
for the Send trace and found zero receipts. Sidebar returned Changed, and
the later thread switch could not find its target. Those navigation
outcomes are reported separately, since the fixed runner does not assert
both unconditionally.

### Focused live baseline

Run `20261216T205904Z` at `85f3f7d5` used the real speech loop and
live Jev. Eleven of 27 steps passed hands-free. Sixteen were blocked,
including seven classified as “did it but could not verify.” Two steps
spoke where the scenario expected silence. The weighted score was 32.5%.

| Scenario | Hands-free passes | Blocked |
|---|---:|---:|
| Open a draft in Typefully | 3 | 4 |
| Post a comment reply | 3 | 6 |
| Drawing anchored marks beside a live debate | 5 | 6 |

### Rerun with warm-up, frame timing, and hover fixes

At `b86ae6dc`, the 350 ms run passed seven of eleven fixed assertions.
Look median was 2,228 ms and the maximum was 8,206 ms (eleven Looks).
There were zero renewals and zero renewal timeouts. Two Saves delivered
once each. Both dictations inserted and verified in their own steps, at
7,275 ms and 11,583 ms from the last syllable. The Sidebar and Release
notes clicks visibly took effect. Their semantic receipts remained
Unverified.

The 150 ms run at the same revision passed ten of eleven checks. All
three Saves, both dictations, Find, calculator and exactly-once Send
passed the fixture assertions. Sidebar and the thread switch were also
Verified. The Send receipt was Unverified in Ghost's trace despite a
single successful send with no Enter. Move was the sole assertion
failure and depends on DESKTOP. Both dictations verified in their own
steps at 7,535 ms and 4,908 ms. The first scoped Look took 8,248 ms and
the Save completed after optical fallback at 14,205 ms. The worker
stayed connected through the full run.

The first scoped Look did five OCR jobs but found no frame it was willing
to publish while displayed-only exports overtook the clean read. Its
global fallback produced duplicate Save candidates. During Send, a
different global Look returned only the unrelated output. This left the
submission target unavailable. The fix in `cf50522d` keeps the accepted
pair, labels it partial while the displayed export is newer, and checks
that the mapping still agrees. Ticket refresh and the compositor still
check the target before input. Equivalent readings from one control's
rectangle produce one candidate.

### Look stages on the measured builds

Values are medians in milliseconds. The OCR columns measure each OCR job,
including jobs from click reacquisition. The wait column includes time
waiting for OCR and can include control round trips. Stage medians are taken
independently. The three failed Looks in each corrected slow baseline only
reported the initial sample call and the time until giving up.

| Profile and build | Initial sample reply | Window query | First usable frame | Wait including OCR | Page OCR | Extra OCR crops | Assemble | Field query | Total |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Normal baseline | 0 | 0 | 12 | 26 | 80 | 0 | 10 | 0 | 43 |
| 350 ms baseline, original worker | 350 | — | — | 14,667 | 428 | 0 | — | 0 | 14,667 |
| 350 ms baseline, renewed worker | 350 | 519 | 375 | 1,942 | 412 | 0 | 10 | 706 | 3,018 |
| 150 ms baseline, original worker | 150 | — | — | 9,142 | 225 | 0 | — | 0 | 9,142 |
| 150 ms baseline, renewed worker | 150 | 152 | 175 | 393 | 188 | 0 | 11 | 300 | 1,018 |
| 350 ms, warm-up and frame-budget fixes | Included in wait | 509 | 1,170 | 1,607 | 93 | 0 | 6 | 0 | 2,228 |
| 150 ms, warm-up and frame-budget fixes | Included in wait | 170 | 150 | 923 | 74 | 0 | 3 | 0 | 1,083 |
| 350 ms, paired-frame fix, overnight | Included in wait | 444 | 0 | 1,460 | 491 | 0 | 21 | 0 | 2,376 |
| 150 ms, paired-frame fix, overnight | Included in wait | 177 | 0 | 1,192 | 446 | 0 | 11 | 0 | 1,437 |
| Normal, paired-frame fix, overnight | Included in wait | 0 | 14 | 249 | 284 | 0 | 4 | 0 | 252 |
| Normal, final VERIFY, overnight | Included in wait | 0 | 0 | 254 | 96 | 0 | 10 | 0 | 264 |
| 350 ms, final VERIFY with HARNESS, overnight | Included in wait | 501 | 0 | 1,497 | 196 | 0 | 12 | 0 | 2,151 |
| 150 ms, final VERIFY with HARNESS, overnight | Included in wait | 177 | 0 | 632 | 236 | 43 | 11 | 0 | 1,427 |

Page OCR in the original 350 ms baseline took up to 1,496 ms per job.
Extra crop work took up to 719 ms when needed. Focused page OCR in the
350 ms rerun generally worked on one output. The maximum page job was
1,261 ms, on the T3 output during the global Send Look. Cached or
unnecessary extra crops accounted for the zero median. Window scene lookup
still used an export on the standalone branch. Integration can use the live
model to select the output and window before asking for pixels.

### Paired-frame reruns on dedicated cores

At `cf50522d` both slow profiles kept the original worker and all six
Save presses landed once each. The cold 350 ms scoped Look took 2,522 ms,
down from the failed 8,206 ms read in the daytime rerun. The 150 ms cold
Look delivered a partial view and the worker reacquired the ticket before
pressing. Both cold requests finished within the 15-second deadline.

| Reply delay | Look count | Median / max Look ms | Fixed checks | Renewal / timeouts |
|---|---:|---:|---:|---:|
| 350 ms | 11 | 2,376 / 5,422 | 8 of 11 | 0 / 0 |
| 150 ms | 11 | 1,437 / 3,091 | 9 of 11 | 0 / 0 |

At 350 ms both dictations inserted, first with Unverified proof at
6,325 ms and second with Verified proof at 10,477 ms. Send delivered once
with one externally recorded receipt and zero Enter. It missed its scored
trace deadline. The prior global Look took 5,422 ms, the seat click
including both draft checks took 15,602 ms, and the global receipt Look
took 3,842 ms. The following Sidebar step received the late Send trace
and never opened the sidebar. Release notes then had no visible target.

At 150 ms the first dictation was inserted after the driver scored the
step. The driver accepted a wordless trace and completed the step before
the stop phrase appeared in the recognition log. The slot for Tile then
received the insertion trace. The second dictation verified in 5,342 ms,
and the external exactly-once Send check passed. Sidebar and Release
notes selection both verified. The scorer's early attribution was
reported to HARNESS. Tile, Move and launch remain to be judged with
DESKTOP's implementation and INTENT's metadata routing.

Both profiles still need pixels for a click, Find, and optical proof of
a submission’s visible receipt. The standalone legacy
dictation opener and closer still take scoped Looks. The integrated
live model can resolve their field without either Look.

### Slow reruns with corrected trace attribution

The final VERIFY daemon at `cd8bfaf0` ran with the HARNESS runner at
`69b9f192`, merged in a disposable copy. The runner kept the 15-second
deadline and attributed late traces by their original speech timestamps.
The live cores and delay settings matched the other overnight reruns.

At 350 ms the original worker stayed connected. All three Saves landed.
Both dictations inserted and verified on their own steps at 8,201 and
6,535 ms. Find, the calculator and the exactly-once Send fixture check
passed. The 11 Looks had a median of 2,151 ms and a maximum of 3,891 ms.
Scope acquisition added 0 ms in those samples.

The 350 ms Send was issued once at 14,783 ms and reported at 19,514 ms.
The corrected runner assigned the late trace back to Send and kept its
deadline failure. The legacy pre-press global Look took 3,891 ms. The
seat click took 11,853 ms, including 726 and 838 ms for the two draft
checks on the correct output. The scoped receipt Look took 3,078 ms,
of which 2,336 ms was the legacy scene query. Sidebar received no
trace and the next command had no visible Release notes target.
The 150 ms run passed all eleven core checks and both navigation
steps. Both dictations inserted and verified in their own steps at
6,504 and 5,413 ms. Exactly one Send receipt and no Enter were observed.
Send returned at 13,380 ms with Unverified optical proof. Look had a
1,427 ms median and a 2,682 ms maximum over eleven observations. Scope
acquisition added 0 ms in those samples, and the original worker stayed
connected throughout.

| Fixed effect or invariant | 350 ms corrected baseline | 350 ms final with HARNESS | 150 ms corrected baseline | 150 ms final with HARNESS |
|---|---|---|---|---|
| Three Save requests | 0 of 3 | 3 of 3 | 0 of 3 | 3 of 3 |
| Draft dictation | Late insert | Verified | Verified after renewal | Verified |
| Tile and Move | Tile failed, Move passed | Expected effects observed | Passed after renewal | Expected effects observed |
| Find two comments | Passed | Verified | Passed | Verified |
| Calculator opens | Passed | Verified | Passed | Verified |
| T3 dictation | Verified after renewal | Verified | Verified after renewal | Verified |
| Send returns within its step | No receipt | Trace at 19,514 ms | Unverified proof, one receipt | Trace at 13,380 ms |
| Exactly one receipt, no Enter | Failed | Passed | Passed | Passed |
| Sidebar and thread switch | Refused | Sidebar timeout, target absent next | Both Verified | Both Verified |
| Core fixed assertions | 4 of 11 | 10 of 11 | 8 of 11 | 11 of 11 |

Sidebar and thread switching are ancillary to the eleven core checks.
The 350 ms runner also recorded a missing trace for Sidebar. Tile, Move
and launch use the standalone legacy paths in these runs and depend on
DESKTOP for validation after integration. The 350 ms timing breakdown
isolates the legacy scene query and global pre-press Look as remaining
costs in Send. The integration can scope the pre-press view to the draft
window and resolve its scene from the live desktop model.

### No-delay fixed run

The normal corrected baseline passed all eleven fixed assertions. Its
27 Looks had a 43 ms median and 599 ms maximum. The first overnight
no-delay run at `cf50522d` had six Looks, with a 252 ms median and
637 ms maximum. It passed seven of eleven assertions. The second Save
was selected from a one-candidate partial page while OCR was rereading
that region. Ghost delivered a click, but the fixture recorded no save.
The next Look recovered the three labels and the third Save passed.
The later T3 stop phrase was recognized as “Ghosts” and “Stop dictating.”
in separate utterances, so the standalone coordinator stayed in literal
dictation and produced no insert or Send. The preceding draft fixture's
dictation had passed.

The follow-up keeps the image, scoped page receipt, and candidates in one
evidence-map read. An earlier page on the same mapping can supply a partial
Look only if it still covers the capture present when the Look began.
Unchanged reads advance with a new arrival. The legacy scoped router also
resolves an observed description before asking for the global view.
The unit case for a blue button failed before this router adjustment and
passed on a focused rerun.

The final no-delay run at `cd8bfaf0` passed all eleven fixed assertions
and both optional navigation steps. Both dictations verified. The Send
fixture recorded one submission and no Enter, while Ghost's optical
receipt remained Unverified. Across eleven Looks, the median was 264 ms
and the maximum was 1,336 ms. The baseline's 27 Looks included optical
warm-up and other full-screen reads. The final run does fewer OCR jobs
overall and pays its on-demand OCR wait during the requested Look.

### Focused live after run

Run `20261216T222841Z` at `cf50522d` replayed the same scenarios on the
dedicated overnight cores with live Jev.

| Scenario | Before hands-free | After hands-free | After blocked |
|---|---:|---:|---:|
| Open a draft in Typefully | 3 of 7 | 5 of 7 | 2 |
| Post a comment reply | 3 of 9 | 3 of 9 | 6 |
| Drawing anchored marks beside a live debate | 5 of 11 | 5 of 11 | 6 |
| Total | 11 of 27 | 13 of 27 | 14 |

The weighted score moved from 32.5% to 46.1%. The runs recorded zero
wrong actions and two responses where the scenario expected silence.
“Did it but could not verify” fell from seven to five. Typefully steps
2, 5 and 6 passed after being blocked. Step 1 regressed. The first
global Look read only the blank output that had delivered an export.
The compositor already listed the application on the other output.
`cd8bfaf0` waits for outputs named by the scene within the existing
read budget and marks any unavailable output partial. Reply and Drawing
had the same pass counts. The native note lab independently proves the
renderer compatibility and painted placement below.

Run `20261216T230905Z` at `cd8bfaf0` scored 40.0%,
with 12 of 27 hands-free, zero wrong, and four verification blocks.
Typefully stayed at five passes. Cold Read passed with both outputs
available, steps 2 and 5 stayed passing, and step 6 missed its target
on a partial read. Reply fell to two passes. A partial Look at step 6
missed Continue editing and left the modal open. When the operator
asked to click Reply at step 8, Ghost held a proposed Discard reply for
confirmation. It sent no discard. The follow-up in `bff51699` broadens
a scoped read when it has neither an exact target nor a usable partial
description. Drawing stayed at five passes.

Run `20261216T232954Z` used the final legacy coordinator at `d8d52e03`
and the same `cd8bfaf0` seat worker. The modal closed at Reply step 6, and
step 8 passed by identifying the two Reply controls. The cold Read stayed
passing. Typefully steps 2, 5 and 6 improved against the corrected baseline.

| Scenario | Baseline hands-free | Final hands-free | Final blocked |
|---|---:|---:|---:|
| Open a draft in Typefully | 3 of 7 | 6 of 7 | 1 |
| Post a comment reply | 3 of 9 | 3 of 9 | 6 |
| Drawing anchored marks beside a live debate | 5 of 11 | 5 of 11 | 6 |
| Total | 11 of 27 | 14 of 27 | 13 |

The final weighted score was 49.1%, compared with 32.5% on the corrected
baseline. Verification blocks were six, down from seven. Both runs
recorded zero wrong actions. Spoken-when-silent fell from two to one.
The anchored drawing scenario still misses several requested targets in
live routing despite the native caption placement proof.

The focused runs used a scratch ledger. The 41-case audit refers to the existing
cycle 3 ledger. Fixture attribution and the full integrated scorecard
are handled in the coordinator's run.

### Native overlay compatibility and placement

The isolated `checked_note_beside_debate` lab passed at `b86ae6dc`. On the
2× output, the live caption verified from the same-commit ink rectangle
after 59 ms. On a paused fixture it verified after 32 ms and the plain
export stayed byte-identical. Independent grim screenshots found 4,628
new caption-border pixels within the side panel in both cases. The lab
read the original two-word payload and the opt-in rectangle from the same
render commit. Their painted counts agreed. The rectangle was nonempty
and inside the output. Clearing the debate caption preserved the separate
board stroke and Find marks.

### Automated checks

The release daemon and complete lib test target built at `cd8bfaf0`.
`cargo fmt --check` and
`cargo clippy --release -p ghostd --all-targets -- -D warnings` passed.
`cargo nextest run --release -p ghostd -j4` passed all 854 selected
tests, with 21 skipped. After the legacy follow-up at `d8d52e03`,
formatting, release clippy with warnings denied, and the release lib
test build passed again. Nextest passed all 855 selected tests, with
21 skipped. The suite includes relay shutdown and delayed pixel
coverage, private field status, one-Look visual descriptions, and
fallback when a partial scoped read has no target.

### Integration

- Keep the relay changes in `control_pair`, `delayed_pixels`,
  `spawn_frame_relay`, `install_slow_relay` and `Probe::install` from
  `85f3f7d5`. The control relay forwards peer closure. The combined
  HARNESS file keeps these functions alongside the expanded probe.
- Keep the worker lifecycle change in `Local::seat`. An ordinary
  Unavailable result returns through its original worker. A stopped
  worker is renewed on the next request.
- Route desktop-only requests through DESKTOP's snapshot. Select the
  relevant window before an optical Look, including the stamped draft's
  window before Send. The legacy coordinator routing changes are separate
  commits for INTENT to carry into its own dispatch.
- Decode `FocusedField.nonempty` as `None` when FIELDS bit 8 is clear,
  and as `Some(flags & 16 != 0)` otherwise. Protected inputs leave both
  flags clear. Keep the opt-in `OVERLAY_RENDER` header words 4, 5, 6 and
  10 reserved for the painted label rectangle.
- Keep `Trace.visible_delivery` from `06f6ca6b` with INTENT's move to
  silent feedback. The stamp is assigned from seat-Verified delivery for
  a non-submission before a semantic downgrade. It leaves the journaled
  outcome and dispatch count intact.
