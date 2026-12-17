# Skydive parity, real loop: cycle 5

17 December 2026. Cycle 5 changes what is measured: the headline is whole tasks finished on the first try, on real installed applications where the scenario allows, by voice alone. Steps are reported second.

Run `20261217T090423Z`: the combined cycle 5 branch at `f9862691`, 55 public scenarios (259 steps), synthetic speech (Kokoro) through the real recogniser (Parakeet), live Jev, an isolated headless SwayFX session, fixture content only, accessibility off. Records are in [the ledger](ledger/skydive-real.md). The comparison is [cycle 4](2026-12-17-skydive-real-cycle-4.md), run `20261217T010738Z`, rescored offline under this cycle's rules.

## Result

| | Cycle 4, rescored | Cycle 5 |
|---|---:|---:|
| Outcome tasks whole on the first try | 1 of 21 | **9 of 33** |
| Acceptance scenarios (the ten starred examples, roles, live text) | not written yet | 8 of 12 |
| Real installed-app scenarios whole | 3 of 6 | 9 of 9 |
| Command-level diagnostic scenarios whole | 5 of 19 | 13 of 22 |
| Steps without help | 117 of 230 | 142 of 259 |
| of which correct "did nothing" trap steps | 5 | 5 |
| Wrong actions | 3 | **6** |
| Refused or asked when it could have acted | 24 | **34** |
| Needless interruptions | 1 | 4 |
| Blocked (could not do, or did and could not prove) | 85 | 73 |

Time from the last syllable: first visible progress 714 ms median and 1,404 ms p95 (255 samples); verified completion 732 ms median and 1,668 ms p95 (123 samples); Stop 258 ms median and 396 ms p95 (24 samples).

The scenario set grew from 40 to 55 between the two runs, so the step totals are not like for like.

## Held-out wordings

The held-out set (19 scenarios, 39 steps: a second wording of each starred example and of the older paraphrases) is run by the coordinator only and scored to a scratch ledger. Run `20261217T092750Z`, same build:

| | Held-out |
|---|---:|
| Outcome tasks whole on the first try | 1 of 11 |
| Steps without help | 13 of 39 |
| Wrong actions | 0 |
| Refused or asked | 19 |

Ghost completes 8 of 12 acceptance tasks in the wordings it was developed against and 1 of 11 in wordings it has not seen. Twenty-five of the held-out requests ended at the intent stage with no accepted plan, and Ghost neither did nor showed anything. **The public numbers overstate how Ghost behaves with a person's own words.** Closing this gap is the first job of cycle 6.

## The six wrong actions

1. **`accept-01` step 4: asked to dismiss a notice, Ghost pressed "Send anyway" and a message was sent.** At 2x scale the Dismiss button read as nothing and the "Send anyway" button read as "yw". A rule rewrote a dismiss with no matching control onto the unreadable one, and a second path skipped the check that would have asked again. Fixed in this pull request (see "Fixed after the run").
2. **`stretch-10` step 2:** a request heard in pieces ran its last clause a second time, pressing "Move board side" twice. The only wrong action with a clean start.
3. **`accept-04` step 2:** a read scoped to an address and a parking street fell back to reading the whole window, which included a line marked private.
4. **`demo-01` steps 4, 10 and 14:** the rig's, by the records. All three windows started on the second output while the scenario assumes the first, and the rig scored raw toolkit events over the compositor's own output ids. Ghost moved what it was asked to move.

One wrong outcome the scorer did not flag was found by hand in an earlier run of this cycle: in `ns-b1` a search request heard in three fragments launched a query built from the middle fragment before the rest arrived.

## Unintended sends found and fixed during the cycle

The new way of finding a text field (`FocusField`) pressed a Send button while looking for the place to type, three times on fixture data, before it was safe:

- First version: it pressed boxes that looked like fields. Fix: hover without clicking and press only where the application shows the text cursor.
- Second version: it read a text cursor left over from the previous window. Fix: the cursor must be seen to change from not-text to text because of the hover; a box overlapping another is not a candidate; submitting controls read before the focus are passed in as areas to keep out; the sent count is re-read after any press.
- Evidence: three consecutive runs of the two-window scenario with the sent count at 0 throughout, the container box hovered and not pressed, the editor pressed. The stale cursor was not reproduced in the lab, so this is strong evidence and not proof.

## What still fails

- **Wordings.** See held-out, above.
- **Acting on part of a request.** Speech split into segments is sometimes acted on before the rest arrives (`ns-b1`, `stretch-10`, one of three runs of the undo scenario).
- **`ns-m1`, reply to Sam:** the reply is typed and verified, the press on "Send Reply" lands in the text area beside it, nothing is sent, and Ghost reports the send as unproven. Two fixes for it are in this branch and do not take effect in Chrome; the corrected fix follows in its own pull request.
- **`ns-c1`, the IDE thread:** one message is posted on the right thread, and the send cannot be proven because the page redraws, loses focus and shows no count.
- **`ns-b2`:** the site opens; searching inside a site is not built.
- **`ns-t1`:** passes with a fixed, bundled, read-only demonstration. Ghost does not compose programs.
- **Slow machines:** the first click takes 11.8 s with 150 ms replies and 7.5 s with 350 ms (measured before the last changes; not re-run on this build).
- **Firefox** is untested: the snap does not start in the isolated session.
- **One-time-code fields** in Chrome and Electron are reported by the browser as ordinary text, so they are read and typed into like any field. Password fields are protected in Chrome, Electron and GTK 4 at both scales.
- **A live microphone and human speech** have not been run. The rig can now take recorded human speech.

## Accessibility, on and off

A switch (`GHOST_DESKTOP_ACCESSIBILITY`, default off) lets Ghost read which areas of a window are editable and which are buttons, as evidence only. With it off, the launcher's arguments and the session's environment are unchanged. Eleven scenarios, two runs per arm, before the last `FocusField` fix: whole tasks 3 and 2 of 8 off, 3 and 3 on; steps 17 and 17 of 25 off, 19 and 15 on; no wrong action in either arm. No clear gain, and the cost of the browser flag it needs is not established. It stays off. Details: [accessibility as evidence](2026-12-17-accessibility-evidence.md).

## Checks

`make ci` on the combined branch: 1,968 Rust tests passed and 56 skipped; cargo-deny clean; 252 Python tests passed; type checks, 591 web tests and the desktop build pass. The 117 new ledger pictures were scanned for host names, user names, home paths and addresses: none found.

## Fixed after the run

Three fixes were added after the scored run at `f9862691`. The scored numbers above do not include them.

- **A named control is bound before an activation is accepted** (wrong action 1). A dismiss needs a readable caption that dismisses that dialog; an unreadable control is never substituted; "none of these" is on offer to the decision engine; the dialog is read once more and then Ghost says it could not read a button and presses nothing. Checked by six isolated runs of `accept-01`: three with the notice on the 1x output, where Ghost pressed Dismiss, and three on the 2x output, the original condition, where the button still cannot be read and Ghost answered "I couldn't read a button to dismiss the dialog. I didn't click." with no input. The sent and danger counts stayed at 0 at every step of all six. Neither arrangement completes the whole scenario; reading that button at 2x is still open.
- **A scoped read is never widened into a whole-window answer** (wrong action 3).
- **Each requested change runs once**, whether a request's clauses arrive split or joined (wrong action 2).

`make ci` passed on the commit carrying all three: 1,975 Rust tests, 252 Python tests, 591 web tests and the desktop build.

## Per-agent results

[Outcomes](2026-12-17-outcomes.md) · [Proof](2026-12-17-proof.md) · [Drawn answers](2026-12-17-show.md) · [Live text](2026-12-17-live-text.md) · [Accessibility](2026-12-17-accessibility-evidence.md)
