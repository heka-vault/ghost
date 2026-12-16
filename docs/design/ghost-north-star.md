# North star: Skydive for Linux, by voice

15 December 2026 · [Epic #216](https://github.com/heka-vault/ghost/issues/216) · draft, to be finalised when the last two agents of this batch return

**Ghost becomes a world-class competitor to OpenAI's Skydive that runs only on Linux and is driven only by voice.** The proof is public and simple: the demonstrations people post of Skydive on a Mac, reproduced with Ghost on Linux, recorded and posted. The working goal behind that is unchanged: the operator uses this workstation for 24 hours with no keyboard and no mouse.

## What is decided

These are the operator's decisions from 15 December. They replace earlier guidance wherever they disagree, including ADR 0082 §§2–3, which will be amended when this batch merges.

| Decision | What it means for the build |
|---|---|
| Linux only | No macOS or Windows compatibility, no cross-platform abstraction, no branching for other systems. |
| Hardwired into the system | Fewer layers. Ghost owns the compositor layer and calls system interfaces directly. GNOME, Mutter or Wayland pieces are changed or replaced where they are in the way. |
| Act as a person does | See the screen as pixels, move the real pointer, press real keys, verify by looking again. |
| No dependence on accessibility interfaces | AT-SPI is optional evidence where it happens to be right. No capability depends on it. |
| 100% voice | No switches, eye trackers or other hardware, not even as a fallback. |
| Jev is the default decision engine | Every judgment goes to Jev unless measurements show a local rule does it better. No large model between a command and its action. Stop stays local. |
| Memory across sessions | What Ghost did, what worked, aliases and application skills persist. |
| Only move forward | No rollback paths, shadow modes or protection of the installed build. |
| Parity is the floor | If it works with Skydive on a Mac, it gets built here. Nothing is ruled out as infeasible. |
| Assumed | The machine is logged in and unlocked. T3 Code is not changed; Ghost uses its existing tools. |

## The loop

One spoken request, six stages, one owner.

| Stage | What does it | Measured so far |
|---|---|---|
| Hear | Parakeet, with words published while the person is still speaking | In progress. Today no words arrive until the person stops. |
| Decide | Jev 1.14 through TypeSafe's API: addressed, complete, command or dictation, which target, risk, effect | 81–108 ms warm median; 279 of 312 judgments correct, 0 wrong accepted |
| See | Ghost's compositor exports a clean frame of every output; the evidence recorder keeps a current map of regions, text and the cursor | 0 stale proposals in 6,876 replayed queries; 0.9 ms median per frame |
| Act | Ghost's seat inside the compositor: pointer, keys and exact Unicode text | 16 ms median from a redraw to delivered motion; 8 of 8 toolkits took exact Unicode |
| Verify | A fresh clean frame, the expected change, and Jev's effect question | Effect question 24 of 24; fresh-frame timing still simulated |
| Remember | Journal, per-application knowledge, aliases, skills | Store and tests in place; not yet fed by live actions |

Stop is outside the loop: 0.17 ms median from Stop to released input inside the compositor.

Every figure above comes from disposable headless or nested sessions and generated fixtures. None has been measured with a live microphone on the workstation.

## What exists and what is not yet joined

Built, tested in isolation and on the integration branch `feat/desktop-hands-free-batch-5`:

- Voice routing for windows, browser, notes, the T3 draft, reading, editing, terminal drafts and icons.
- Ghost's compositor: two patches on pinned Sway and wlroots, a private protocol with no portal or prompt, clean capture, guarded input, exact text, an overlay Ghost cannot see itself, crash recovery.
- The same input and text entry on stock GNOME through libei, kept only until the compositor session carries daily use.
- The evidence recorder, the fused control map, OCR and icon explanation.
- The Jev decision layer, tuned, with TypeSafe direct as the default route.
- Desktop memory, the fewer-words commands, application launching, workspaces and screenshots.
- Two scoreboards: the working-day harness and twenty Skydive scenarios with twelve fixture applications.

Joined on 15 December: **a spoken request travels the whole loop on the Ghost session** (recorded speech, partial words, Jev, the evidence map, the seat, fresh-export verification and Jev's effect question). All seven proof scenarios pass headless with live Jev; last syllable to pointer motion is not yet at target. [Results](../benchmarks/2026-12-15-end-to-end.md), [harness](../../tools/desktop-access/e2e/README.md).

## Simplifying, because Ghost is Linux only

Once the compositor session carries daily use, these go:

- The portal, restore-token and permission-chooser code, and the libei route on stock GNOME.
- The GNOME Shell helper extension and the XWayland floating overlay process. The compositor draws Ghost's marks, bubble and cursor.
- AT-SPI as anything but an optional reader.
- The screen-sharing detector that guesses whether Ghost or a viewer is capturing.

And these get more direct:

- The worker attaches to the compositor over inherited file descriptors. No D-Bus name, no session negotiation.
- Capture comes from the compositor's own buffers with damage and timing, not a negotiated PipeWire stream.
- Text is committed by the compositor to the focused client. No key sequences, no clipboard.
- Window identity, focus, stacking and geometry come from the compositor's own scene, current at the moment of the click.

## Milestones

Each ends with a number on a scoreboard, not a description.

1. **Land the batch.** The integration branch reaches `main` through one pull request with the full check suite green. *Evidence:* CI.
2. **One request, end to end.** In a nested Ghost session with accessibility off: "click Review draft" and "write this …" go from recorded speech through partial words, Jev, the evidence map and the compositor seat to a fixture's own log, with timings for every stage. *Evidence:* last syllable to pointer motion at the 95th percentile, target 300 ms.
3. **Daily driver.** The workstation runs the Ghost session. Dictation into any field, the T3 draft and send, windows and applications, browser pages and terminal by pixels, reading aloud, Stop. *Evidence:* the working-day harness on the real worker, and the operator's own day.
4. **Skydive parity.** The ten acceptance scenarios pass by voice, including their disturbance variants. *Evidence:* the parity scorecard, today 2.9% on the simulated baseline.
5. **Beyond parity.** The ten stretch demonstrations, plus what Skydive cannot do: all day with no hourly allowance, local perception, voice from start to finish. *Evidence:* recordings fit to post.
6. **Twenty-four hours.** *Evidence:* a full day with zero keyboard and pointer events.

## The demonstrations to reproduce

From [the Skydive research](../research/skydive-for-linux.md), each already a scored scenario under `tools/desktop-access/day/scenarios/skydive/`.

Acceptance: a draft opened in the right app after a mid-sentence pause; counting meetings across two months; reading a comment, replying and posting once; an appointment carried into a map; attachments moved to a review while a reply is prepared; a scheduling discrepancy caught and asked about; a cart edited and stopped before ordering; a form filled with one field left for the person; a route waypoint reordered; a save made, quit, and shown again.

Stretch: an hour inside a remote application; running a live production; editing the recording of the demo itself; animating five assets in Blender; building a shape from measurements on screen; recurring office work across sessions; operating a second interface inside a window; teaching while watching a lesson; controlling a remote process by sight; keeping two activities visible at once.

## Settled on 15 December

- **The Ghost session looks like a conventional desktop.** Windows float, overlap and are placed where they open, with a panel and a launcher, as on GNOME. This is the coordinator's choice, left open by the operator. Reasons: every Skydive demonstration is on a conventional desktop, so the recordings compare like for like; pointing at "the window on the left" needs windows that stay where the person left them; and the operator's habits carry over. The compositor patches stay on Sway with floating as the default and a panel beside it; if Sway's floating mode proves a poor fit they move to a stacking wlroots compositor, which the wlroots patch already suits.
- **The first five recordings**, in this order:
  1. *Reply to a comment.* "Read the next comment. Reply 'I'm trying this by voice.' Read it back. Post it." Reading, typing, read-back and one send, all by voice.
  2. *Stop before ordering.* "Change to pay on delivery. Remove both cookie packs. Stop before ordering." Several edits and a held line.
  3. *Catch the discrepancy.* "Set up a 45-minute call … make it nine to nine thirty." Ghost notices the two do not agree and asks.
  4. *The right app after a pause.* "Open a draft … in Typefully." Acting early without acting wrongly.
  5. *Edit the recording of the demo itself.* "Record my explanation, trim the silence, repeat that cut on the next section and stage the upload." The stretch piece: Ghost makes its own demo video.
- **Memory is long and includes what was said.** If Skydive can recall it, Ghost can. Memory keeps dictated text, what was on screen where it matters to a task, and history across weeks, not only kinds and counts. This reverses the rule that dictated words never reach the store (ADR 0077 as amended, and the privacy rule in the operating manual), and both are amended with it. What does not change: it stays on this machine, it is never offered to outside clients or the phone, passwords and protected fields are never kept, passive audio before a wake is still not kept, and "forget that" and "forget everything about …" work by voice.

## What has not been shown

- Any of this with a live microphone, real speech and physical monitors.
- GPU load, and the compositor on real scanout.
- Jev's judgments on real screens instead of generated fixtures.
- The change-detection judgment, which abstains on unchanged controls (13 of 24).
- A whole task driven by voice from start to finish.
