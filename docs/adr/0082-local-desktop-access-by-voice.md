# 0082. Local desktop access by voice

- **Status** Accepted 2026-12-15. This decision sets the direction for implementation.
- **Amended** 2026-12-15, the same day, by the operator. The preferred action path in §§2–3 changes: Ghost sees the screen as pixels, acts with the real pointer and keys, and verifies by looking; accessibility interfaces are optional evidence and no capability depends on them; the hooks live in a compositor Ghost controls; judgments go to Jev by default; control is by voice alone with no other hardware; the target is functional parity with Skydive on Linux. See [the north star](../design/ghost-north-star.md) and [the action contract](../design/ghost-see-decide-act.md). Where the sections below disagree, those documents win until this record is rewritten.
- **Amended** 2026-12-17 by the operator: in Ghost Desktop every spoken word is for Ghost. See the last section.
- **Scope** One operator’s Ubuntu GNOME Wayland workstation, after login.
- **Builds on** [ADR 0001](0001-personal-self-hosted-on-one-workstation.md), [ADR 0038](0038-the-daemon-ships-inside-the-desktop-app.md), [ADR 0057](0057-not-listening.md), [ADR 0059](0059-the-room-floats-over-the-desktop.md) and [ADR 0081 §10](0081-ghost-is-the-voice-of-a-linked-t3-code-thread.md).
- [Architecture review and milestones](../design/ghost-desktop-access.md) · [Workstation evidence](../benchmarks/2026-12-15-desktop-access.md)

## Problem

A person who cannot use a keyboard or mouse must be able to understand the current
screen, navigate it, write and correct text, add marks and recover when something
changes. A successful action that strands the person at the next dialog is a failed
task. Copying a dictation is useful only if the person can also paste or redirect
it independently.

## Decision

1. **Start with the person’s task.** Treat the desktop as a primary destination
   alongside dictation and T3. Offer a continuous command mode after login, with
   no repeated wake phrase. Include the path into the session in the design.
   Every step must have an accessible continuation, including setup and recovery.
2. **Maintain a current model of the workspace.** Combine accessibility events,
   window geometry, the screen image and application state. Keep the person’s
   place through interruptions. Use OCR or a capable vision model automatically
   when the tree is incomplete. Pick the best performer on actual tasks.
3. **Make equivalent ways to act interchangeable.** Prefer named AT-SPI actions
   and text edits. Add a small GNOME Shell component for window identity,
   workspace control and anchored drawings. Use the portal and libei for pointer
   and keyboard control. Where the standard desktop strands the user, prototype
   a Shell or compositor change. Keep expensive work outside the compositor.
4. **Keep one action owner.** Recheck the intended target and observe the effect.
   A deliberate command such as “send to Dana” is sufficient when unambiguous.
   Ask only to resolve uncertainty. Never replay an uncertain write.
5. **Make stopping independent of reasoning and speech output.** Cancel queued
   actions, release held input and stop movement locally. A voice pause must
   leave a way to resume. True microphone off still closes the microphone.
6. **Remember enough to recover.** Keep task progress, drawings, destinations
   and the last known good action. Recover after a crash by restoring context
   and checking what actually happened. Never resume a drag or submission.
7. **Prove all four workflows together.** Navigation and editing, reading,
   drawing and recovery are equal acceptance criteria. Provide audio-only and
   visual alternatives and a path when speech is unreliable.

This decision supersedes ADR 0081 §10 for the accessibility configuration. The
operator can choose desktop access as the normal login experience. Establish
GNOME’s required grants in accessible setup and reuse them when supported.
Do not interpose a Ghost permission or confirmation step on each task. Give
mode feedback when it helps the person understand what their next words will do.

## Consequences

This expands Ghost’s job beyond the T3 voice interface. It keeps the existing
tray and daemon lifecycle for the first prototype. Desktop control can work without
T3, a model account or the network. First-run permission setup and an unavailable
microphone require deliberate accessibility design. A session process cannot
guarantee access through GDM, the lock screen, a failed desktop or disk unlock.

Start with GNOME as shipped. Consider a small, upstreamable Shell or Mutter
change only after a reproducible task fails through supported interfaces.
A custom session or OS image would need a supported recovery path and continuing
security updates. Replacing Linux or the desktop is not a prerequisite.

## Amended 2026-12-17: every spoken word is for Ghost

In the install check of the cycle 5 packages, the test voice said “Ghost, stop dictating.”
while Ghost was writing. The recogniser returned “Go stop dictating”. Ghost typed it and
kept writing: the end of writing was decided by a phrase list and a rule about how the name
is spelled. The operator, the same day: “We clearly heard ‘stop dictating’ and didn’t stop.
We heard something that sounded like ghost (go) but ignored it.” And: “it’s safe to assume
that every spoken word is a word that goes to the audio interface, and by audio interface I
mean Ghost.” Shown the wording below, including that words from other people, a call or a
video can reach the decision provider: “yes, merge, I am the only user.”

This makes §1 (“a continuous command mode after login, with no repeated wake phrase”) and
§5 (“a voice pause must leave a way to resume”) exact, and adds a data rule.

**Meaning is decided, never matched.** One decision sorts every utterance: a request to
act, text to write, a control of what Ghost is doing now, not meant for Ghost, or unclear.
The decision engine makes it from the words and the desktop. The name is evidence that
raises confidence. Neither the name nor a fixed phrase is required for anything. A phrase
list or a regular expression does not decide what the person meant; a local rule stands in
only where the decision engine is not there, and where numbers show it wins.

**Listening.** On the logged-in, unlocked Ghost Desktop, offer continuous listening from
login by a choice made by voice at setup. Show the active input state and the selected
decision route before the first request. Offer local processing or name the hosted route
the operator chooses, either TypeSafe directly or OpenRouter and the provider it uses for
Jev. Show that provider’s identity and applicable data terms before enabling the route.
Never switch routes because two keys exist or a request failed.

**What may leave the machine.** While active, local code may send the selected route a
bounded transcript of each eligible final segment, including a still-unfinished thought,
and the minimum context needed to choose among actions. Context may include app names,
screened control labels, numbered choices, the type of question or task pending, the
focused target’s role, draft state, pause and playback evidence and candidate actions.
Exclude audio, images, document text, full titles, protected or unknown sensitive content,
prior private drafts and confirmed literal spans. An unrecognized opening or mixed request
may expose ordinary draft words before Ghost identifies them. Because the decision comes
before Ghost knows whom the speaker addressed, that can include words from other people, a
call, a video or an aside, and a decision to ignore speech cannot withdraw words already
sent. In explicit private recording, decide controls and finish locally and send no
recording words to any provider. Keep partial speech local.

**Where an action’s content goes.** Only the requested destination receives the approved
content of an action. An app, website or search service can transmit or sync what Ghost
enters before a separate Send. A linked coding thread receives only the intended
instruction or answer. An aside never goes to it. A writing provider receives no words
under this decision. Enabling one requires a separate choice naming the provider, purpose
and text. No provider receives permission to control the seat. No new local transcript
history is authorized, with the one exception below.

**Stop, pause and the microphone.** Stop cancels work locally. “Stop listening” pauses
Desktop with local resume available and the microphone visibly on: nothing heard on hold is
shown, sent, sampled, logged or kept, and the name or a plain request to resume brings
Ghost back. A request to close the microphone releases capture. Agree a return time by
voice for a recoverable closure and return to local hold at that time. Never reopen
indefinite off. The pause, private recording and microphone rules also apply during
debugging and recovery. Ghost draws its state: Starting, Listening, Hearing, Working, Writing, Paused, Mic off.

**The trial trace, the one local record of words.** So that real use shows where Ghost
fails, the operator may turn on a trace: one record per request with the words heard while
listening, what Ghost decided, read and did, and pictures of the screen. It is the
operator’s switch only, off by default, shown on screen while on, kept on this computer in
its own store (0600 under `~/.local/state/ghost-desktop/trace/`, bounded, cleared by a
command) and never sent anywhere. The mark is a wordless one in the session’s top bar, so
Ghost’s own reading of the screen does not tell a model the trace exists. It is not the
log, the journal, the audit, shared events, a report, a diagnostic report, memory or a
transcript. It holds no audio, nothing heard on hold and nothing of a protected field. When
the protection of a moment is unknown, no picture is kept and the request’s words are
withheld; a request that touched a protected field keeps none of its pictures. A
one-time-code field is caught only when it asks for digits or a number: Chrome and Electron
mark none, so a code typed into a plain text field can be in a picture. No
tool, model, run, outside client, app’s text or the phone turns it on, reads it or learns
it exists.

**Outside this session nothing changes.** Ordinary Ghost keeps its wake
([ADR 0010](0010-wake-by-local-transcript-first.md)), its hold
([ADR 0021](0021-hold-keeps-the-session-while-the-room-talks.md)), not listening
([ADR 0057](0057-not-listening.md)) and private dictation
([ADR 0077](0077-dictation-the-operator-speaks-and-ghost-writes-it-down.md)) as they are.
Inside it, this section is the rule where those disagree: hold has no time limit and no
return to hosted listening by itself; “stop listening” is the pause, not the closed
microphone; an ordinary draft’s words may be part of a segment sent for a decision, while a
private recording’s never are; and unsent drafts still stay out of memory
([ADR 0081 §9](0081-ghost-is-the-voice-of-a-linked-t3-code-thread.md)). The room gate of
[ADR 0072](0072-a-desk-session-tells-the-person-from-the-room-by-level.md) does not reach Desktop’s microphone path today
and has to.

### What this costs, and what is not built

- Words spoken near the computer that were not meant for Ghost can reach the chosen
  decision provider. The operator accepted this as the only user of the computer. What the
  provider keeps was not established.
- Ghost can act on speech that was not meant for it. How often is not measured; no recorded
  human speech exists yet. The measure is actions taken on speech not meant for Ghost,
  against requests ignored that were, over a day of real use.
- Detection of protected fields is fallible: Chrome and Electron present one-time-code
  fields as ordinary text, and pixel detection alone missed 44 of 438 synthetic protected
  examples ([seat safety](../benchmarks/2026-12-16-seat-safety.md)).
- Not built as of this amendment: listening from login without the spoken entry; a timed
  return from a closed microphone; the choice of decision route at setup; the comparison
  against playback; the room gate on this path; the single decision in place of the separate
  pieces of code that each decide what a sentence means (93 fixed patterns in the skill
  matcher among them). Built the same day: ending writing and opening a draft by intent, the
  trial trace (`ghostd desktop-trace`), the pause with local resume, the drawn state (not yet
  seen in a real session) and a drawn note for a request Ghost did not understand.
