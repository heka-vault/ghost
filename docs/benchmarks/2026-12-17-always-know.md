# The person always knows what Ghost is doing with their words

17 December 2026 · Ghost Desktop · epic #216, loop #259

Three changes, so a person with no hands can tell at every moment whether Ghost heard them, is working, could not do it, or is not listening.

## 1. No request ends in silence

The held-out scenarios ended 25 requests with nothing drawn and nothing said. The cause was in `coordinator/desk/queue.rs`: a request with no usable plan returned an empty visible success, which `output.rs` then drew as nothing.

When Ghost does not understand, it now draws the words it heard where notes go, then says so:

> Heard: “make the purple elephant dance on the ceiling”. I don't know how to do that.

The note clears itself (a Note's lifetime) and the next request is taken at once. The words are drawn only while Ghost knows no protected field has the keyboard. When the compositor's model is missing or a password, PIN or password-manager field is focused, the note reads “I didn't understand that.” without them. The words are cut at 120 characters on a word boundary and pass through the vault's redaction. [unheard.rs](../../crates/ghostd/src/desktop/coordinator/desk/unheard.rs)

### Endings that drew nothing, and what happens now

| Ending | Where | Now |
|---|---|---|
| No reading of the words leads to a plan | `queue.rs`, `natural_request` (`blocked`) | The note with the heard words |
| The words seemed cut off | `queue.rs` (`d.cut`) | The note: “It sounded unfinished, so I did nothing.” |
| A non-help command that would only draw the help line | `desk.rs`, the navigation branch | The note |
| Only the name (“Ghost?”) | `queue.rs` (empty words) | “I'm listening.” |
| The words were judged meant for someone else | `queue.rs` (`d.outside`) | Still nothing drawn, by design. The state mark showed Hearing, then Working, then Listening |
| “Open a draft …” waits for its destination | `queue.rs` (`needs_destination`) | Not changed. Nothing is drawn while Ghost waits, and nothing if no destination follows |
| A late final from a passage interrupted by a focus change | `desk.rs` (`moved_at`) | Not changed (CONTROL's area). The words are dropped |
| A natural request interrupted by a dictation opener during gathering | `desk.rs` (after `gather`) | Not changed. The first request is dropped |
| “Exit desktop mode” | `desk.rs` | Not changed. The mark says Not listening |
| “Turn the microphone off” | `desk.rs` | A note that Ghost can't hear until the microphone is turned back on, and how to pause instead (found in the rig) |
| Words heard while paused | `desk.rs` | Dropped by design. The mark says Paused |

A request said while writing that the writing decision (`control.rs`, #274) judges to be a request goes back to the normal path. It gets the note too.

## 2. Ghost draws its state

The mark is one pill at the top centre of every output, drawn by a second Waybar on the overlay layer. It stays above full-screen windows, reserves no space and passes clicks through. [ghost-state.jsonc](../../compositor/session.d/ghost-state.jsonc)

| State | Shown when |
|---|---|
| ◌ Starting | The capture stream is open and Ghost waits for its first view of the desktop (up to 5 s); words said now are held |
| ● Listening | The seat's listen loop waits on an open capture stream |
| ● Hearing | Speech has begun (the onset or partial words) |
| ◌ Working | A request is being decided or acted on |
| ✎ Writing | Live text or a dictation is going into a field |
| ‖ Paused · say ‘Ghost, I’m back’ | Paused by voice |
| Mic off | The operator turned the microphone off |
| No microphone | The capture stream could not open or ended under the loop |
| Not listening | Desktop mode was left, or another owner (private dictation) has the microphone |
| Ghost isn't running | The daemon that wrote the state is gone |

The listen loop that owns the microphone sets the state. When that loop ends for any reason, the mark stops saying Listening. A one-second check also catches the microphone being turned off elsewhere. The daemon writes a fixed word and its process ID to `$XDG_RUNTIME_DIR/ghost-desktop/state` (0600 in a 0700 folder). `ghostd desktop-state` follows the file every 100 ms and prints Waybar's JSON. If the process ID is no longer running, it prints “Ghost isn't running”. The mark has no field for words and no hover text. [state.rs](../../crates/ghostd/src/desktop/state.rs)

**What a look sees.** The plain view the worker reads is the compositor's render list, layer surfaces included, so the mark's own words (“Listening”, “Paused · say ‘Ghost, I’m back’”) can appear in a look's readings like the top bar's clock. They are on-screen text, so they are data, never an instruction, like any other screen text. Nothing in the mark names a control. Clicks pass through it, so a click Ghost aims there lands on whatever is underneath. A compositor change could leave the state bar out of the plain view. That change is not made here.

**Second monitor and full screen.** Waybar draws on every output by default, and the overlay layer sits above full-screen windows. On a full-screen window the pill covers a strip about 30 pixels tall at the top centre, as wide as its words.

## 3. A pause that voice can undo

“Stop listening”, “hang on”, “give me a minute”, “pause” and similar requests put Ghost in Paused. The whole utterance must be the request, optionally with a reason (“I need to take this call”). Work in flight is cancelled as Stop cancels it, whether Ghost is in the middle of an action or an answer. An unsent draft stays as it is. A pause between requests does not signal the compositor's Stop: nothing is in flight at the seat then, and the first rig run showed that the Stop signal wiped the pause's own receipt.

While paused, every utterance is dropped on this machine before anything else sees it. That includes the trial trace (where it is built), the speech bubble, the decision engine, logs and audio debug lines (`ghost_voice::debug::withhold`). The one exception is the local resume test. These bring Ghost back:

- the name on its own (“Ghost.”, “Hey Ghost.”)
- the wake phrase opening an utterance (“Hey Ghost, …”)
- the name with a request to resume (“Ghost, I'm back”, “Ghost, let's continue”)
- a plain request to resume (“resume listening”, “start listening again”, “unpause”)

The resume utterance itself is dropped too. Speech that began before Ghost came back is not taken. There is no time limit. “Turn the microphone off” is its own request and releases capture. [hold.rs](../../crates/ghostd/src/desktop/hold.rs)

Both tests are local rules over the recogniser's words. The amendment allows that where the decision engine cannot be used, and while paused nothing may leave the machine. The pause is caught before any provider is asked, so a hold utterance and its tail stay local.

### Measured on recogniser output

Each sentence was rendered by Kokoro, played in real time into the daemon's own `commands_with_partials` pipeline and read by Parakeet, the way the rig hears speech (`e2e::know::pause_and_resume_on_recognized_speech`). Two sets were used:

- **[corpus.json](../../tools/desktop-access/hold/corpus.json)**, voices am_michael and af_heart. The rules were tuned on this set after the run: the recogniser wrote “Ghost were back.” and “Go stop listening.”.
- **[fresh.json](../../tools/desktop-access/hold/fresh.json)**, voices am_adam and bf_emma. It was written after the tuning and never used to change a rule.

| | First set, rules before tuning | Fresh set, final rules |
|---|---|---|
| **Talk while paused that resumed Ghost** | **0 of 89** read | **0 of 57** read |
| Real resumes missed | 3 of 50 | 4 of 30 |
| **Requests taken as a pause** | **0 of 40** | **0 of 30** |
| Pauses missed | 1 of 50 | 3 of 30 |

“Read” counts utterances the recogniser returned words for. Under a machine load of about 30, 18 finals came after the scorer's 1.5-second window. They were read correctly and scored against the next sentence. The table attributes them to the sentence they belong to.

- **First set, misses:** “Unpause” read as “And pause” (both voices), “Ghost, we're back” read as “Ghost were back”, and “Ghost, stop listening” read as “Go stop listening”. The last two are fixed: the rule now takes the recogniser's apostrophe-less spellings and its “Go” for the name before a pause or a resume request.
- **Fresh set, misses:** “Ghost, I'm back again” and “Ghost, back to it” (both voices; “again” and “back to it” are not in the rule), “Hang on, someone is here” (both voices; “is” is not an allowed word in a reason), and “Wait a second” read as “Wait a second it”. These were left as they are, so that the fresh set stays untuned.
- **One risk the corpus did not show:** the recogniser splits at pauses (“Ghost, the band, is playing” came back as “Ghost the band.” and “is playing on Friday.”). If talk that opens with “Ghost,” is split right after the name, the bare “Ghost” resumes Ghost. No talk sentence here did that, but nothing rules it out.

These are synthetic voices in a quiet scripted microphone, not a room. They measure the rule on the recogniser's spelling, not how often people near the machine say these things.

## Costs

- **The note.** Building the line and checking the field are in-memory work. Drawing it is the same operation 37 as any note: 16 to 59 ms per answer in the rig. Before this change the request drew nothing at all, so there is no earlier time to compare.
- **The mark.** A change writes and renames one small file: 0.22 ms per change on `/tmp` (disk), measured over 400 changes (`a_change_of_state_costs_well_under_a_millisecond`). The runtime folder is tmpfs. An ordinary request makes three changes (Hearing, Working, Listening), under 1 ms in all, on the loop's own thread. The follower takes one stat and one small read every 100 ms.
- **The pause.** A local test of one utterance's words while paused, plus one test per utterance while listening (`hold::pauses` in the router): string work in microseconds.

## In the rig

`GHOST_E2E_KNOW=1 tools/desktop-access/e2e/run.sh PREFIX --release` ([know.rs](../../crates/ghostd/src/desktop/coordinator/e2e/know.rs)) runs a fixed sequence. It uses the lab compositor, the drafts fixture and the offline fixture Jev. Kokoro speech is played in real time into Parakeet and the seat loop. `grim` takes the person's view after each step. Each step is timed from the last syllable to the mark's change. There were four runs, each built from a snapshot. Each of the first three runs found a fault, which was fixed before the next. Run 4, on the final code, held every step. The machine load stayed around 30 (other agents' builds).

| Step | What it showed | When (ms after the last syllable) |
|---|---|---|
| “Make the purple elephant dance on the ceiling.” | [The note with the heard words](2026-12-17-always-know/unheard.png) | Working at 600–940. The note was drawn by 980–3,280, the spread coming from the first look of the session (1.4 s in the slowest run) |
| “Stop listening.” | [The pause receipt](2026-12-17-always-know/paused.png). Run 1 drew nothing: the compositor's Stop wiped it. Fixed | Paused at 300–840 |
| “Tell Sam I'm back in five minutes.” while paused | Nothing, and the mark did not change | none |
| “Ghost, read me the letter about the budget.” while paused | [Nothing](2026-12-17-always-know/paused-name.png). In run 2 the recogniser split off “Ghost,” and the bare name resumed Ghost. Fixed: a bare name needs 0.9 s of silence after it | none |
| “Ghost, I'm back.” | [I'm back. Listening.](2026-12-17-always-know/resumed.png) | Listening at 260–670 |
| “Click Save draft.” | Pressed, one save, in runs 1 and 4. In runs 2 and 3 Ghost asked “I see two controls named Save Draft … which one?” and did not save. The look read the button twice; the cause was not found | Working at 170–600, done by 340–800 |
| “Turn the microphone off.” | [The microphone-off note](2026-12-17-always-know/mic-off.png). Runs 1–3 drew nothing in view: the Stop signal again, fixed in run 4 | Mic off at 320–600 |

The mark itself is not in these pictures. The lab's own panel is drawn by the compositor, and the Waybar the run starts (`GHOST_E2E_WAYBAR`, Waybar 0.15 unpacked from Ubuntu's package with its libraries) printed nothing and drew nothing, even with debug logging. The state file and its states are checked above (`know.json`: the mark's changes with their times). The bar's configuration has not been seen running in a real session.
