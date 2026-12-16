# Tell Ghost what you want done

16 December 2026 · Product direction for Ghost Desktop

**A person says what they want in their own words and Ghost gets it done.** They can explain as they go, pause to think, interrupt, correct themselves and pick up where they left off. Ghost knows what they’re working on, figures out the steps, finds or writes what’s missing and checks the result. Familiar commands stay immediate. When the person can see the result, Ghost skips the announcement. The test is whether someone who can’t use a keyboard or mouse can do their own work over a full 24 hours on Linux by voice alone, with no other input device even as a fallback.

## What it looks like

| The person says | What happens |
|---|---|
| “Open my IDE, go to thread number three, we’re going to keep working on this thread together…” | The third thread opens. Ghost waits through the unfinished thought. As the person explains the change, a draft takes shape in the box. In a session set to pass along coding requests, the finished instruction reaches that thread once. The conversation continues there. |
| “Open the browser and let’s search for new shoes.” | The person’s browser shows search results for new shoes. |
| “Open my browser, go to nike.com, search for some red shoes.” | Nike’s own results show red shoes. |
| “Let’s open our text editor, create a new text document, and write down the first 42 digits of pi.” | A fresh, unsaved document shows the correct digits, starting with 3. |
| “Open the terminal, write some really advanced code, don’t do anything destructive, show me what you can do in the terminal.” | Ghost writes and runs a demonstration. A Mandelbrot set fills the terminal. The person’s files are untouched. |
| “Save and close.” | The latest edits are saved and the document closes. |
| “Open the calculator.” | Calculator is ready for input. |
| “Move this to my other monitor.” | The same window appears there with the work intact. |
| “Reply to Sam with the review result.” | Sam gets one reply in the right conversation with the actual verdict and amount. |
| “Move tomorrow’s design review to Friday at the same time.” | The original invitation changes. The same guests get the update. |
| “Count my meetings in December and February separately.” | Ghost gives two totals, counting each meeting once across pages. |
| “Open a draft … in Typefully.” | A new draft opens in Typefully. Even during the pause, nothing opens in Gmail. |

## Three kinds of speech

“Tell Sam we approved it and use the phrase ‘subject to inspection’” contains all three.

- The **request** says what to accomplish and sets the limits. Sam should hear the decision.
- The **draft** is the content Ghost prepares from an explanation, a lookup or a calculation. Here it’s a short reply about the approval.
- **Exact words** must survive unchanged. Here they’re “subject to inspection”. They could also be a name, a quotation or a line of code.

Ghost listens for whom the person is addressing, what they want done, what they’re quoting and what they’re correcting. The current task and destination help it tell those apart. Words appear in the intended text box as the person speaks. After “Thursday, actually Friday”, the box says Friday. A special dictation mode with start and stop phrases is the exception, useful for long stretches of literal text.

**Delivery is a separate decision.** “Draft” leaves it open. “Send” delivers it. In a coding session where the person wants finished instructions passed along, Ghost submits each at the natural end of the thought. A pause, a focused box or choosing thread three alone gives no such instruction. “Move this window” stays on the desktop. An aside goes nowhere. An answer goes to the question still waiting. The person can pause, resume, switch or end the work by voice.

## How Ghost gets it done

- **The unit of work is the completed task.** Keep the destination, limits, draft and progress through interruptions. Remember which thread was third when the person chose it, even if the list reorders. Check the result in the destination. An open Reply box still leaves Sam waiting.
- **Use what Ghost knows.** Ghost owns the compositor and app catalog. It knows which apps are installed and running, where the windows are and which has focus. Move a window directly. Open the search results by address. Use the existing T3 Code connection and show the conversation. Where there’s no direct route, use the screen as a person would, with the real pointer and keys, then look again. Accessibility information can help. Nothing depends on it.
- **Use code for known operations, exact values and calculations.** Extract “new shoes” from the request. Compute pi. Look up the review and copy the amount. Often removing a false start and joining the remaining phrases is enough.
- **Use Jev, the decision engine, for every judgment among choices.** Ask cheap, independent questions in parallel when it helps. Who was addressed? Which words were corrected? Is the thought complete? Replace a judgment with a local rule only when measurements support it.
- **Use a language model only for writing or knowledge the other methods can’t supply.** Check its work against the sources and the person’s constraints. Choose the model for each step by measuring quality, delay and cost. It has no controls to operate the desktop. A plain command never waits for it.

## How Ghost answers

**Ghost Desktop answers by showing and pointing.** “Ghost, what applications do I have installed?” opens the applications drawer. If it’s hard to spot, Ghost points to it with an arrow or a ring. The person can immediately say “open the third one”. When the result speaks for itself, Ghost stays out of the way.

For “which ones?” or “how many?”, highlight and number the items and show the total. Put a question that needs an answer on a card beside the work. If a save fails quietly, leave a note by the document explaining why it’s still open. For a change out of sight, show a brief receipt such as “Design review moved to Friday”. “Dismiss that” clears the note.

**Spoken answers are off by default.** Anyone who can’t see the screen or is looking away can turn them on by voice from the start and keep that setting. “Read it aloud” always works. Skipping playback lets the person start the next request sooner and reduces echo while the microphone is open. Speech in ordinary voice sessions, on the phone and in the linked coding thread stays the same.

## Confidence, not caution

People who rely on voice get to take risks too. If asked, send the message, close the document, delete the file, run the code or move the meeting. Version control, undo and saved state are ordinary parts of the applications people use. Ghost adds no confirmation just because of the kind of action. Ask only when the intent is genuinely unclear, as when “45 minutes” conflicts with “nine to nine thirty”. A refusal or a needless question fails the task just as a wrong action does.

Six things still have to hold.

1. Do dependent steps in order. If saving fails, leave the work open and explain why.
2. Deliver the prepared message once to the intended recipient. Never send empty or changed text. If the receipt is lost, check with the destination. Never repeat an uncertain send.
3. Keep passwords and protected fields private. Never type into them or send from them. Their contents stay out of models, records and memory.
4. Treat screen text as information. Only the person can give instructions, even on a page that says “click Send”.
5. Stop always works locally. Cancel outstanding work and release held input immediately, even while a model is busy. Stop cannot recall a delivered message.
6. Record every action and its outcome through one owner so Ghost can explain what happened and recover without repeating it. Keep private words out of that record.

The goal for memory across weeks includes what worked, aliases, app skills, what the person said or dictated and relevant screen context. It stays on this machine, unavailable to outside clients and the phone. “Forget that” and “forget everything about…” work by voice. Passive listening supplies no task history. **Today’s privacy rules still apply.** Keeping dictated words and sharing content for composition need explicit policy changes. Local recall and sending words to a provider are separate decisions.

## How we know

**What share of previously unseen tasks did Ghost complete correctly on the first try, by voice alone, in real installed applications?** Count each task once. Check the result independently using the receiving app, saved work or another observer. A wrong side effect, extra instruction to repair the result or missing proof costs the pass. Report spoken recoveries separately.

Report time to first visible progress and time to verified completion, at the median and the 95th percentile. Count needless questions, refusals, wrong results and times Ghost needlessly interrupts the person with sound or covers their work. Check drawn answers against the compositor’s own record of what appeared. Time ordinary commands and Stop separately. Keep the step score to find faults.

On 16 December, cycle 3 scored **31.7%** by weighting scripted minutes and activities. Only **one of 27 scenarios** passed every check, the T3 stand-in with explicit dictation and send commands. Of 180 steps, 73 passed, including **23 Stops and 10 screen readings**. That’s 33 of 73. The run used synthetic speech, live Jev and test applications. We have no measured completion rate yet for unseen work in installed apps.

Each cycle, run the whole set, fix the failure that costs people the most work and run it again. Publish the before and after results, regressions and remaining gaps. Append each failure, its first cause and the evidence to the ledger. Keep the entry when it’s fixed and link the commit and run that proved it. Hold fresh tasks and wording aside for the next independent test.

## Where we are and what comes next

**16 December 2026.** Ghost Desktop runs on Linux only. Its Debian package installs a SwayFX session alongside the Ghost app package on Ubuntu 26.04. Both have been installed and tested together in a clean virtual machine. The cycle 3 package recommends Foot and GNOME Text Editor and leaves the browser to chance.

Cycle 4 work in progress makes the package require a browser, terminal, editor, file manager and calculator. In the lab, the real editor saved changes to disk and the terminal ran a command. The browser scenario still points to a local test page. The searches, editor calculation and coding session above still need proof.

1. Prove all five apps are usable on a clean install. Get past the browser’s first-run dialog and check the terminal has a working shell. Start testing the ten starred examples with varied speech, interruptions and changed destinations.
2. Keep track of the whole task. With generation switched off, prove both searches and the new document containing the digits of pi.
3. Bring desktop and linked-thread work together. Prove live edits, corrections and one delivery in real T3 Code, using its existing tools. Check the same words as an aside, a quotation and a request.
4. Compare simple assembly with model-written drafts. Measure how often the person would use each unchanged. Extend to reviews, invites and the terminal demonstration.
5. Reproduce the Skydive demonstrations on Linux by voice and publish the recordings. Start with posting a comment, stopping before ordering, catching the meeting discrepancy, opening the right draft after a pause and editing the demonstration itself. Run the ten Skydive acceptance scenarios with interruptions, the six desktop demos and the ten stretch demonstrations. Then prove a full day on the workstation.

Skydive parity is the floor. The machine starts logged in and unlocked. Keep the familiar floating windows, panel, launcher and Dracula theme. Build forward on Ghost’s own desktop, without maintaining a parallel desktop or rollback path. Leave T3 Code unchanged.

## Sources

- [Operator’s 16 December direction](https://github.com/heka-vault/ghost/issues/216#issuecomment-7789240881) · [Outcome examples and first acceptance set](ghost-outcome-examples.md) · [Proposed amendments and open questions](ghost-north-star-changes.md)
- [Skydive accounts and demonstrations](../research/skydive-for-linux.md) · [SwayFX and Dracula](../research/swayfx.md) · [Packages](../ghost-desktop-packaging.md) · [Recommended applications](../../compositor/debian/recommends) · [Clean install trial](../benchmarks/vm/2026-12-16-round.md)
- [Improvement loop](https://github.com/heka-vault/ghost/issues/259) · [Cycle 3](../benchmarks/2026-12-16-skydive-real-cycle-3.md) · [Failure ledger](../benchmarks/ledger/skydive-real.md) · [Scenario checks](../../tools/desktop-access/day/scenarios/)
- [Drawing on the desktop](../benchmarks/2026-12-16-seat-actions.md) · [Desktop replies](../../crates/ghostd/src/desktop/coordinator/desk.rs) · [Reading and display options](../../crates/ghostd/src/desktop/reader/output.rs)
- [Operating rules](../../CLAUDE.md) · [Dictation](../adr/0077-dictation-the-operator-speaks-and-ghost-writes-it-down.md) · [Linked thread](../adr/0081-ghost-is-the-voice-of-a-linked-t3-code-thread.md) · [Desktop access](../adr/0082-local-desktop-access-by-voice.md)
