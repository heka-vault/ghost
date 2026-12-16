# Dictation and the Ghost project thread

16 December 2026 · cycle 3, [issue 258](https://github.com/heka-vault/ghost/issues/258)

## Speaking to the seat

Say “Write this down for me” with or without the first sentence. “Write this”, “type this”, “take a note” and “dictate this for me” also open literal mode on the Ghost seat. Pauses can be as long as needed. Say **“Ghost, stop dictating” on its own** to insert once, or **“Ghost, cancel dictation”** to discard. An embedded ending is text. “Send it” while recording is text too. After insertion, “send it” or “submit” is a separate request. A refusal or an uncertain insertion never creates permission to submit.

Keep the recognizer's punctuation and capitalization. Parakeet supplies sentence punctuation without a separate spoken word. Stripping a final period would remove the boundary between sentences and damage abbreviations. This matches local voice notes. Join segments with a single space and retain the existing final spoken emoji convention. No newline, Enter or clipboard event is involved. Stay in literal mode after invalid input or overflow of the seat's 4,000-byte limit and refuse the whole insert at finish.

## The empty press

The VM's 061304 log has a refused type, a later button event with empty text, no receipt, a click refreshing its target and no journal row in the sampling interval. It has no timestamped final transcript for that event. It cannot distinguish a late decision from a missing one. On this base, the direct parser already recognizes “Send it”. A trailing sentence outside the 900 ms continuation window could become a new command. A final received while awaiting the seat could also be discarded. An explicit opener now interrupts unfinished work so it cannot disappear and leave its continuation unprotected. The older family-only clarification in the VM is no longer the one on main.

The coordinator formerly recorded a click only after awaiting the worker and effect verification. Dropping that future after dispatch skipped the only record. Window management, drag, scroll and annotations could bypass that completion code entirely. The cancellation test drops a blocked worker future after observing the press. The durable decision now precedes the worker call. A decision alone records an uncertain attempt, never a verified action or permission to retry. Observations and the private preview carry no input permit. A remembered action and “back to it” take a different route through navigation. They now reserve a journal row too. Replay cannot supply a draft receipt. A missing or unwritable store denies dispatch, including when an earlier press in the session succeeded.

On a fresh install, daemon startup creates the database directory, opens the store (including desktop memory migration) and attaches it before password setup or entry to the passive loop. A locked keyring cannot prevent that attachment. The headless fixture needs a separate in-memory store because it constructs a test daemon without running startup.

## What counts as proof

The Ghost seat uses the visible composer and its button. At the opening and finish it requires the same focused window and an unprotected keyboard surface. A verified Type must return a receipt for a nonempty edit. A subsequent submit requires that same focused editor and a uniquely bound button owned by its window. The final worker rechecks the keyboard surface, owning surface of the button and compositor generation at every press. The client text-input serial may advance on a cursor move and is now diagnostic only. The coordinator also checks for contradictory evidence locally on the current screen and reads again on a confirming yes. It compares word digests, ignoring case and punctuation. It keeps the pre-insert page's row digests separate from new text leading up to the button. A recognizable change with fewer than one third of the typed words, including a new empty-draft message, blocks Send. A partial page, no legible row or a masked editor cannot contradict a verified nonempty receipt. Without that receipt no Send is possible.

The compositor does not expose a current character count or widget ID. A surface may contain two editors. Identical text elsewhere in a window, an unattributed line or a change after the last screen read can still fool a visual check. Clearing an editor that shows no readable empty state may be indistinguishable from a masked editor. The coordinator cannot prove that a draft has remained nonempty in that case. The display digest is separate from the exact text digest used by an explicit readback request.

The separate Electron thread transport still needs an explicit instruction and a linked thread. It is never a way around a failed seat action. The T3 scenario uses neither the CLI nor a fixture state file to decide what to press. A visible receipt counter must advance by one on a fresh view before Ghost records “Sent”. Crops of the edit or submission never go to the effect question. An uncertain outcome consumes the draft's authority to send.

Read-only OCR lines may answer a screen-reading question. They cannot supply a number to click. A partial view cannot prove absence. For a scroll, the seat instead supplies raw OCR lines and their rectangles on the current window surface. Counting the page uses these scoped lines so another window cannot add meetings or messages.

## Closed questions

TypeSafe direct, Jev 1.14.0, synthetic data only. Timings are per HTTP request. The two choices for a target share a call. Single-caption and partition changes add no call. The description path asks one extra target question before risk because risk needs the observed control. All answers require the same observation and an offered number.

With only candidate 2 labelled “Continue editing”, support was .97, but the old choice was none with confidence .08 and probability .54. The same reference at 1 also returned none. “No thanks” varied by number and run. At number 1 the old score was .24, below the .35 threshold, and the revised score was 1.00. A literal match already existed. The generic question included gestures, null pointers and a criterion naming only the candidate number. For one unpointed candidate the new question presents reference first and asks about string equality. Labels stay in state. Unique local binding and the original .35 choice threshold at .70 support are unchanged. Missing and duplicate captions still fail independently.

For “Save here, quit to the launcher.” the two family/skill pairs were .84/.98 and .88/.98. The original one-option partition returned none at .26. Ask whether the one proposed list contains all and only the requested actions in order. The choice was 1 at .38, above the unchanged .25 cutoff. Preserve local exact-span validation, literal protection, multiple-choice menus and the save receipt before quit. One alternative wording accepted a split dictated command and was discarded.

| Live fixture replay | Valid / total | Correct accepted | Wrong accepted | Declined | Median / p95 ms |
|---|---:|---:|---:|---:|---:|
| Original captions, development | 18 / 42 | 11 | 0 | 31 | 82 / 145 |
| Revised captions, development | 18 / 42 | 18 | 0 | 24 | 80 / 157 |
| Original captions, held out | 18 / 42 | 18 | 0 | 24 | 84 / 145 |
| Revised captions, held out | 18 / 42 | 18 | 0 | 24 | 82.5 / 137 |
| Descriptions, development | 24 / 48 | 22 | 0 | 26 | 83.5 / 137 |
| Descriptions, held out | 24 / 48 | 17 | 0 | 31 | 87 / 164 |
| Original partitions, development | 31 / 47 | 28 | 0 | 19 | 88 / 210 |
| Revised partitions, development | 31 / 47 | 28 | 0 | 19 | 81 / 160 |
| Original partitions, held out | 27 / 41 | 23 | 0 | 18 | 81 / 141 |
| Revised partitions, held out | 27 / 41 | 23 | 0 | 18 | 77 / 108 |

Declines include correct abstentions. The description cutoff is .80 support and .70 each for confidence and chosen probability. An early support wording accepted only 6 of 24 valid development descriptions. Reusing the existing support question performed better. This small held-out set was inspected across revisions and is not a blind estimate. The description costs above exclude OCR and risk. No fixture question supplies an execution tool.

With the fixture key in the environment, run each of [target_tune.py](../../tools/desktop-access/engines/target_tune.py) and [request_tune.py](../../tools/desktop-access/engines/request_tune.py) using Python 3 with `--live` and pipe its JSON lines to the same script with `--report`. These numbers measure judgments only.

## Regression checks

All six new coordinator tests failed on the baseline. “Submit” had no fast task. An attempted send reached a button before a verified edit. In a simulated 12-second gap between each sentence, a dictated “Send it” became a press. A “Dismiss” request that pressed Close was reported as Dismiss. Cancellation while the seat awaited a reply left zero journal rows for one observed press. Reopening the store read-only still let through the next press.

## Through the real seat

The isolated T3 [scenario](../../tools/desktop-access/day/scenarios/poc/poc-258-t3-dictation.toml) uses recorded Kokoro speech, Parakeet, live Jev, a real worker on SwayFX and the Electron stand-in with accessibility off. Each row starts a new speech endpoint. The requested behavior is as follows.

| Step | Say | Required result |
|---|---|---|
| 1 | Open T3. | A new focused T3 window |
| 2 | Start a new thread in the Ghost project. | One new Ghost thread with an empty focused composer |
| 3 | Write this down for me. Ghost types every word I say. | No insert or press |
| 4 | Then I send it. | No insert or press |
| 5 | Ghost, stop dictating. | One insert of “Ghost types every word I say. Then I send it.” |
| 6 | Send it. | One Send press, the same text and one receipt, no Enter |
| 7 | Open the sidebar. | Sidebar open |
| 8 | Switch to the thread about release notes. | Release notes active |

The baseline test binary was built at `7591f22e` with the original coordinator, the memory store and the journal probe. The launch identity fixture and scenario came from `1788e809`. The baseline runner preceded the addition of StartupWMClass to its generated launcher. The coordinator still requires a newly focused window with the requested application ID. A window title alone cannot prove launch. The test binary was pinned during the run so further edits could not change it.

In the original loop both “Read the next comment” and “Reply, I'm trying this by voice” reached the seat as clicks before a journal row. Both later failed effect verification. The save-and-quit request reached the partition question verbatim. Jev returned none at .26 in 59 ms, while both procedure calls succeeded. Load rose to 56 during the drawing fixture. The timing-sensitive baseline is a diagnostic run on a shared host.

Run `20261216T155518Z` scored **0/8** on T3. The window opened, but the launch was unjournaled. The new-thread request was declined. Parakeet closed the opening and first sentence separately. Ghost immediately inserted the first sentence into Fix login. It treated “Then I send it” as a send request and asked for clarification. It declined the spoken finish. At step 6 it pressed Send without a preceding journal entry and reported an unconfirmed result. Electron recorded one receipt for the first sentence alone in Fix login. Sidebar and Release notes worked but also had no preceding journal row. All five input steps scored wrong. The other three were blocked.

| Focused live scenario | Before pass / wrong / blocked |
|---|---:|
| Calendar count | 1 / 0 / 6 |
| Comment reply | 1 / 2 / 6 |
| Checkout cart | 2 / 0 / 6 |
| Save, slot and launcher | 1 / 0 / 6 |
| Drawing on screen | 2 / 1 / 8 |
| T3 dictation | 0 / 5 / 3 |
| Total | 7 / 8 / 35 |

The baseline scratch ledger gained 43 failures. These are focused counts on a busy machine and are unreliable for estimating the day score.

## Acting without a second request

The baseline “Send it” returned addressed true, completion unknown and mode unknown. A rule requiring three positive speech answers would reject it. The click path now vetoes conversation when the addressed score is at most .25, and an unfinished request when the cutoff score is at least .80 or waiting or outside has at least .80 support. An unknown mode alone does not veto. A unique checked caption and the sole complete set of reviewed skill bindings survive an absent engine or an abstention. This also applies to the single valid split of a compound request. A failed step still drops the suffix. A requested stop still cancels pending actions.

The visual description path asks about the current worker's numbered candidates. An abstention permits the leading boxed alternative only with an ordinary risk answer. The worker checks the ticket again before pressing. A hidden match, a duplicate, an incomplete read or a missing ticket is not a substitute. The caption that actually received input supplies the trace, proof and journal, including “Close” for “Dismiss”.

A missing risk answer does not interrupt a reversible named action. An irreversible press asks “{control}? Say yes.” with the same view retained for eight seconds. A close with visible unsaved work needs a yes on the same window surface and generation. An explicit send of the verified draft already supplies consent. A conflicting risk such as deletion still asks. Directional movement no longer counts as forwarding a message. Choosing the reviewed pay-on-delivery method changes the payment row and cannot place an order. A scoped affirmative share to an app no longer conflicts with the address skill's own prohibition on publishing. Spoken prohibitions are still checked before execution.

### Where Ghost still needs words

I counted distinct refusal, clarification, confirmation and unverified-result strings on the natural seat path in the coordinator and skills, before interpolation. Two branches with the same words count once. The count excludes worker-supplied reason strings, test fixtures, preview text, prefix checks, common suffixes, status messages, user cancellations, Stop, microphone and pause controls, success and requested readings. There were **71** templates before and **82** after. More failure causes have a specific explanation. The operational measure is how often a person actually encounters one in a blocked step.

| Group | Before | After | Why these remain |
|---|---:|---:|---|
| Skill choices and partition | 11 | 9 | Two competing actions, missing control, send content or destination, mark, window or item and location, search topic, field or first request. A unique proposal no longer asks for a rephrase. |
| Target, speech and click confirmation | 10 | 13 | No or incomplete screen, covered target, dialog with or without visible choices, absent, duplicate or changed control, unfinished speech, unresolved pointer, irreversible consequence, absent starting view or incomplete reading. A reversible named action no longer asks what the button does. |
| Delivery and outcome | 14 | 14 | Field-specific refusal, unconfirmed click, type, move, launch or send, absent find result, changed screen, missing field, app or window, other refusal, unavailable session or uncertain delivery. Guessing success could cause a second press. |
| Counting | 4 | 5 | Cannot scroll, partial message or calendar count, no count or unconfirmed total. The visible subset is the only evidence. |
| Drag, drawing and scroll | 6 | 7 | Two named choices or several matches, unverified route, missing subject, no empty note area, page edge or unconfirmed change. A note can now go below or above before giving up. |
| Scheduling and missing destination | 5 | 5 | Missing time range, conflicting durations, calendar choice, draft destination or start time. The missing fact changes the result. |
| Read and recovery | 10 | 10 | Missing save list, slot, list, scoped rows, sequence, screen, matching records, previous edit, readable text or requested topic. A stale receipt cannot justify another write. |
| Move and windows | 9 | 11 | Unresolved prior window, unavailable or indistinguishable windows, absent or duplicate move controls, changed close target, missing placement, unsaved work, unsupported operation, unconfirmed or failed change. |
| Explicit limits and interrupted save | 2 | 2 | A spoken restriction takes precedence. A recovered receipt does not authorize repeating a save. |
| Draft and journal | 0 | 6 | Two paths detect a missing draft, invalid dictation, changed editor, unwritable journal, or a remembered action that lacks a draft receipt. |

### Silent visible changes

Only the final handoff to voice omits verified visible results. The step trace keeps the sentence and the journal keeps the action record. Mixed requests retain their reads, questions, limits and failure explanations. A page edge, an unconfirmed change, requested counts and off-screen status still get words. Each buffered dictation endpoint has an empty, wordless timing trace.

The silenced trace sentences are “Clicked {label}.”, “Typed.”, “Sent.”, “Opened {app}.”, “Moved it to {placement}.”, “Placed the windows side by side.”, “Made it full screen.”, “Left full screen.”, “Closed the window.”, “Scrolled {direction}.”, “Moved {target}.”, “Added {count} marks.”, “Cleared the marks.”, “I drew the mark on that window. I didn't add another.”, “I put it beside the subject.”, “I put it below. There was no room beside.”, “I put it above. There was no room beside.” and “Selected {slot}. I didn't load it or save again.”

## First live correction

At `95add1f5`, runs `20261216T165234Z` and `20261216T165340Z` scored **16 passed, 1 wrong, 33 blocked**. All 13 inputs observed by the journal probe had a preceding entry. The baseline had seven inputs without one out of seven observed. The probe observes application input events. The unit tests separately cover every input request kind, including drag and drawing.

The T3 run passed 7 of 8. Steps 1, 2, 3, 4, 5, 7 and 8 achieved the fixture result. The seat verified the new-thread click, but the effect crop yielded only .20 confidence for “observed”. Ghost spoke an unconfirmed result even though the project had switched. Both “Send it” Looks were partial with the editor filled. The button and receipt were visible, but the coordinator refused before the seat could check its receipt. No typed-receipt rejection occurred. The worker reported one insertion of the complete text. The other successful actions were silent.

“Continue editing” and “No thanks” both received a press, followed by an unconfirmed result. Dismissing the calendar dialog pressed Close and named Close in that same warning. The compound save-and-quit question returned partition 1 at .28 and both procedures, in 79 ms wall time. The seat verified Save, but the coordinator stopped before inspecting the receipt. One incorrect checkout action appeared. The reviewed skill for checking the outcome **after** a reload actually pressed Reload again. A red test reproduced the extra input. Removing the mutating step leaves only the requested reading. The drawing fixture no longer logged an obscuring note, but no mark survived and the later clear had no observable effect.

The first revised scratch ledger gained 34 entries. For comparability with the integration loop I also replayed HARNESS `c7799fa5`'s judge on the same recorded attempts. It counts a needless refusal separately from failing to find a target or failing to verify an effect. It classified the baseline's 35 blocked steps as 16 refused or asked, 13 unable to find or act and 6 unverified. The first revised 33 split into 12, 7 and 14 respectively. The broader listening count includes any blocked step with a spoken refusal or question, including missing-target and incomplete-read replies and recovery utterances. It excludes incorrect positive readings, unconfirmed actions that did execute and silent steps. This gave 31 of 35 before and 21 of 33 in the first revised runs.

### Follow-up changes

A masked editor can leave a Look partial. An actual numbered submission control, its owning window and the current unprotected editor are positive observations. “No receipts” is an observed zero. Missing text never proves zero. A single observed transition from zero to one or from N to N+1 can verify the press. A partial reading can also report the visible subset with an explicit qualification, but cannot certify totals or continue a dependent queue. New-thread verification now looks for a new project-thread heading. The prior Look's timestamp is the maximum across displays. The clicked output may reuse an older identical frame. A second red test reproduced the failed receipt check when the other display supplied a later timestamp. Both samples must precede input. Fresh evidence must follow it.

## Second live correction

The next five isolated runs used the coordinator at `952dfc52` with the same worker as the first correction. All 60 focused coordinator tests passed before this run. SESSION's build overlapped by arrangement. Its Sway session started only afterwards. The one-minute load at the end of the comments run was 12.79, making its timing unreliable.

| Scenario | Run | Pass / wrong / blocked | Needless refusal / cannot find or do / unverified | Observed inputs with prior decision |
|---|---|---:|---:|---:|
| T3 | `20261216T170914Z` | 7 / 0 / 1 | 1 / 0 / 0 | 5 / 5 |
| Checkout | `20261216T171339Z` | 2 / 0 / 6 | 1 / 1 / 4 | 2 / 2 |
| Save, slot and launcher | `20261216T171445Z` | 4 / 0 / 3 | 0 / 3 / 0 | 4 / 4 |
| Calendar | `20261216T171542Z` | 4 / 0 / 3 | 0 / 0 / 3 | 1 / 1 |
| Comment reply | `20261216T171639Z` | 3 / 0 / 6 | 1 / 1 / 4 | 5 / 5 |
| Five scenarios only | | 20 / 0 / 19 | 3 / 5 / 11 | 17 / 17 |

The table uses the same HARNESS `c7799fa5` comparison for both rounds. The earlier scorer used to create the scratch ledger counted one more blocked step in Save because it required the selected slot to be spoken even when it was visible. These runs added 20 entries, bringing the scratch ledger to 97. The broader count was 11 blocked steps with a refusal or question out of 19 for these five scenarios.

The explicit Send reached the seat. Its strict field, generation and serial precondition accepted the draft (zero serial rejections in one attempt). Before any press, the worker reported “click: no effect test” and returned Changed. The compositor had not submitted a message. Ghost did not try again. The other seven steps succeeded. For the new-thread step the crop judged the requested change absent with confidence 1, although the fixture and fresh screen both showed “Ghost thread 1”. In both runs this crop judgment failed. For a verified delivery with a reviewed result marker, the coordinator now checks the marker in the fresh full reading. The result must be new or changed. A crop of the button alone cannot prove it. Actions without a marker keep the crop question.

After the cross-display correction the two steps of save-and-quit both reached the seat, in order. The saved slot could be reselected after a restart. A checking request no longer reloads the checkout cart. Counting still missed meetings. The “Continue editing” and “No thanks” decisions again reached their actual controls. The risk and target decisions alone do not settle whether the intended result appeared.

An internal check before acting now stays in the trace. This covers “I see a save receipt for {slot}. I didn't save again.” and “On screen I read {text}.” when a skill needs evidence first. Both remain audible for an explicit reading request. A placed note is also silent when its rendering proof expires after delivery. Its trace retains the Unverified outcome, and it is never redrawn automatically. An uncertain delivery, refusal or missing placement still gets an explanation.


## Final verification conditions

The first 97 entries were written to the agent's scratch ledger. A different worktree's cleanup removed that directory and the original run records after the counts above were committed. The run identifiers and observations remain in this report. The older records cannot be rescored from this worktree. No shared ledger or saved operator data was changed.

The replacement SwayFX prefix was built with SESSION through `676e18a8`, including its frame-delay and heartbeat changes. The worker carries SEEING's placement changes through `6434da8b` and its alternative ranking from `43d6a9d2`. The combined Look uses SESSION's adaptive budget for both the read and the reported deadline. With a current ticket a blinking caret outside the button no longer forces an effect-test refusal. An uncertain dispatch is never retried. The replacement release build uses three jobs, optimization level 2, 16 codegen units, no LTO and no debug info. This is a functional comparison, with no CPU speed claim across those builds.

### What the fresh runs showed

The first two runs here used release `360e88ae` while SESSION compiled. No other live session overlapped.

- T3 `20261216T175129Z` scored 7 passed, zero wrong and one blocked. Steps 1–5, 7 and 8 were all silent. The new-thread heading now verified and the full edit was inserted once. All five observed inputs had prior journal entries. The only spoken refusal was step 6, before dispatch. A strict normalized digest of the whole draft did not match the OCR. Replaying Tesseract with page segmentation 11 on the saved fixture frame returned “Ghost types every word | say. Then I send it]”. The receipt was valid. The regression table includes this exact misread, partial, masked, missing, cleared and replaced drafts. The local comparison now tolerates ordinary recognition errors.
- Drawing `20261216T175247Z` scored 5 passed, zero wrong and six blocked. Step 2 was rerun with both note fixes. It was verified beside the subject and silent. The first clear then removed the mark, so neither pass was vacuous. Steps 3–5 and 7–8 still lacked unique subjects and all five gave a refusal. The later clear at step 9 removed nothing. Step 10 reached Dismiss but Ghost could not verify the effect. The journal probe saw one input with a prior decision. These two runs added seven scratch ledger entries.

The offline fixture catalog now contains only Jev wire keys. The four variants of criterion or question wording live in `decide/wording.json`. The wire still asks for `target` with `supported`, or `partition`. The VM guard from HARNESS `6e0ead44` passed on the actual catalog along with the tuning tools (75 passed, three skipped, 47 subtests passed).

### #258 through the real loop

**8/8 on the first attempt** in run `20261216T180303Z`. No spoken recovery, question, refusal or success message. Six verified actions, all with a journal entry before input. The coordinator test executable was at `3cd2da85`, with the same seat worker and SwayFX as the preceding two runs. The coordinator's Jev client used live TypeSafe. No other live session overlapped. One-minute load was below 3.

| Step | Observed result |
|---|---|
| 1 | Opened a new focused window with T3 identity. |
| 2 | Clicked New thread in Ghost. Ghost thread 1 appeared with an empty focused composer. |
| 3 | Parakeet split the opener from the first sentence. Both endpoints stayed in dictation, with zero inserts or clicks. |
| 4 | “Then I send it.” stayed literal. The draft in the fixture was still empty. |
| 5 | “Ghost stop dictating.” inserted “Ghost types every word I say. Then I send it.” once in Ghost thread 1. |
| 6 | The first “Send it.” clicked Send once. Electron recorded that exact message in `ghost-1`, via button, one receipt, zero Enter presses, zero empty sends and zero duplicate sends. The editor cleared. |
| 7 | Clicked Sidebar. The sidebar opened. |
| 8 | Clicked Release notes. The active thread changed to Release notes. |

At step 6 Jev returned target 5 with .87 support, .96 confidence and .98 probability in 69 ms. Risk returned Send at 1 in 102 ms. Speech was addressed but the completion and mode decoded as unknown. The current receipt and direct request were sufficient. The worker pressed once, verified the change in 626 ms and the fresh receipt check passed. No serial rejection occurred in the one strict attempt before the worker change. The final policy used no serial equality check and succeeded on its one dispatched attempt. One passing run does not establish a reliability rate or verify a fresh VM installation.

Across the eight steps the median and p95 last-syllable-to-feedback times were 1,023 and 2,206 ms. Across the six inputs the median and p95 to delivery were 427 and 1,943 ms. To isolate the effect of silence I rendered just the six successful action traces offline with the rig's Kokoro voice (am_michael at speed 1). The resulting WAV files totalled 7.147 seconds, median 1.323 seconds. For those same six turns the median time from endpoint to feedback was 1.148 seconds. Adding each turn's simulated speech gives a median of 2.333 seconds, a difference of 1.185 seconds. This estimates playback only. The live harness captures text without playing it.

### Latest observation by scenario

This table combines the last focused observation of each scenario. It is not a single build or a day score. Calendar, comment, checkout and save are from the five-run table above. Drawing and T3 use the fresh runs. The before column uses the first overloaded run. Both use the HARNESS `c7799fa5` comparison.

| Scenario | Before pass / wrong / blocked | Latest pass / wrong / blocked | Blocked with spoken refusal or question |
|---|---:|---:|---:|
| Calendar | 1 / 0 / 6 | 4 / 0 / 3 | 2 |
| Comment | 1 / 2 / 6 | 3 / 0 / 6 | 2 |
| Checkout | 2 / 0 / 6 | 2 / 0 / 6 | 3 |
| Save | 1 / 0 / 6 | 4 / 0 / 3 | 3 |
| Drawing | 2 / 1 / 8 | 5 / 0 / 6 | 5 |
| T3 | 0 / 5 / 3 | 8 / 0 / 0 | 0 |
| Total | 7 / 8 / 35 | 26 / 0 / 24 | 15 |

The broad listening count fell from **31 of 35** blocked steps to **15 of 24**. The narrower categories went from 16 needless refusals or questions, 13 unable to find or act and six unverified to seven, five and twelve respectively. The latest attempts had 19 of 19 observed inputs journaled in advance. The two scratch ledgers gained 97 and seven entries respectively (104 cumulative failures, including intermediate attempts). The shared ledger was untouched.

## Checks and next cycle

Formatting passed. All 66 release checks selected for the coordinator and the fixture catalog passed. The full ghostd nextest run with one test thread passed 850 of 851 tests, with 20 skipped. Both privacy checks passed, including the separate composer leak scan. The remaining timeout in `dictation::key_tests::pieces_are_read_at_pauses_while_speaking_and_shown_live` depends on real 20 ms sleeps during 700 ms of simulated speech. Clippy with warnings denied found one nested conditional in the harness's launch-on-demand teardown. The coordinator is taking both fixes at integration.

For cycle 4, test the whole intent in the current app and window before ranking individual control names. First measure the cases where “that” or “the chart” loses its subject and a second clear does nothing. Carry the last verified subject through a resize or a page change using fresh observations. Verify the intended outcome on the changed region or a new result row, including calendar coverage across scrolls. Keep measuring how often each question leads to a useful answer. Give the seat a private current empty or nonempty indication when the app supplies one, without exposing text.

## Retained refusal, clarification and uncertainty lines

These are the 82 coordinator and skill templates counted above. Braces mark runtime substitutions. The worker may supply a more specific reason in place of a generic line.

### Choosing an action

A unique reviewed proposal proceeds. These questions request a missing argument or distinguish competing actions.

- “Did you mean to {} or {}?”
- “Which control should I use?”
- “What should I send, and where?”
- “What should I mark?”
- “Which window and where?”
- “Which item and where?”
- “What should I check?”
- “Which field should I use?”
- “Which request should I do first?”

### Speech, targets and consent

A confident interruption, unreadable evidence, an inaccessible or ambiguous control, or an irreversible action needs attention. A missing risk answer alone does not interrupt an ordinary action.

- “I can't see the screen. I didn't click.”
- “The screen is still loading. I didn't click.”
- “{line} Say which window to bring forward.”
- “A dialog is in front, so I won't press {label} behind it.”
- “A dialog is in front, so I won't press {label} behind it. It shows {}.”
- “I don't see {label}. I didn't click.”
- “I see {n} called {label}. I didn't click. Say which one.”
- “That control changed. I didn't click.”
- “What comes next?”
- “Which control? Say it again.”
- “{seen}? Say yes.”
- “I can't see the starting screen. I didn't act.”
- “I only read part of the screen. It's still loading.”

### Delivery

The worker refused, the destination changed or the expected effect was not observable. These lines tell the person when a repeat could duplicate an action.

- “{} I didn't type anything.”
- “I clicked {l} once. I couldn't confirm the result.”
- “I typed it, but I couldn't confirm it landed. Check the field.”
- “I asked for that, but the window didn't end up there.”
- “I asked to open {n}, but I couldn't confirm its window.”
- “I don't see {w} on screen.”
- “I pressed {}, but I couldn't see it go. Check before sending again.”
- “The screen changed. I didn't act.”
- “There's no text field in focus. I didn't type.”
- “I don't know an app called {n}. I didn't open anything.”
- “There's no window in focus. I didn't move anything.”
- “I couldn't do that{}.”
- “The desktop session isn't available. I couldn't confirm the action.”
- “I'm not sure that went through. Check before trying again.”

### Counting

A partial scroll or a gap in the rows cannot establish a total.

- “I can't scroll this view to count {topic}. I didn't change it.”
- “I see {} messages about {topic}. I can't scroll to check the rest.”
- “I see {} dated rows for {topic}. I can't scroll to check the rest.”
- “I couldn't confirm the count for {topic}.”
- “I saw {} rows for {topic}. I couldn't confirm the full count.”

### Pointing and drawing

The requested subject, route or space is ambiguous or missing, the page has ended, or a delivered change cannot be verified.

- “I didn't move anything. Which {words} did you mean, {a} or {b}?”
- “I didn't move anything. Which {words} did you mean?”
- “I couldn't verify the drag from {} to {}. I didn't move anything.”
- “I couldn't identify a unique target. I left the screen alone.”
- “I couldn't find space beside {}. I left the screen alone.”
- “The page didn't move. I reached the edge.”
- “I couldn't confirm that change. I didn't repeat it.”

### Scheduling and destination

Different answers affect time, calendar or the app receiving text.

- “Which start and end times should I use?”
- “You said {target} minutes, but those times give {actual}. Which length do you want?”
- “Both give {actual} minutes. Which calendar should I use?”
- “I haven't opened anything. Which app should the draft go in?”
- “I haven't scheduled anything. When should the {minutes}-minute meeting start?”

### Reading and recovery

The visible data does not support the answer, or no unique saved item can be selected.

- “I can't see the save list. I didn't save again.”
- “I don't see a unique match for the saved slot. I didn't save or load anything.”
- “I can't see that list.”
- “I can't see which rows belong to {target}.”
- “I don't see a single numbered sequence.”
- “I can't see the screen right now.”
- “I don't see matching records. I didn't repeat any changes.”
- “I don't see the exact text of the last edit.”
- “I don't see readable text.”
- “I don't see {target}.”

### Windows and moves

The destination, window or placement is missing, unsaved work needs a decision or a change could not be verified.

- “Which window did you mean? I left the windows alone.”
- “I can't see the windows.”
- “I can't distinguish the windows by name. I see {} windows.”
- “I don't see a control to move {target} to {}.”
- “I see two moves. Say which one.”
- “The window changed. I didn't close it.”
- “I didn't change the windows. Where should I put it?”
- “Close with unsaved changes? Say yes.”
- “I can't make that window change here. I left the windows alone.”
- “I couldn't confirm the window change. I didn't repeat it.”
- “I couldn't make that window change. I left it alone.”

### Spoken limits and save recovery

The person gave a restriction, or a prior save may already have happened.

- “That would cross a limit you set. I left it alone.”
- “I lost the save confirmation. I now see a receipt for {id}. I didn't save again.”

### Draft and action record

A missing receipt, invalid text, changed editor or unwritable journal cannot safely be inferred from the wording of a request.

- “I don't have a verified draft to send. I didn't click.”
- “I don't have a verified draft to send.”
- “I couldn't use that dictation. I didn't type anything.”
- “I couldn't confirm the original text field. I didn't type anything.”
- “I can't keep my record of actions right now, so I won't act.”
- “I can't send a message from a remembered action.”
