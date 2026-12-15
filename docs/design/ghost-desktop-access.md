# Using this workstation without a keyboard or mouse

Architecture review and implementation plan · 15 December 2026 · Ubuntu 26.04.1 · GNOME 50.1 on Wayland

[Implementation epic and agent handoffs](https://github.com/heka-vault/ghost/issues/216) · [Accepted decision](../adr/0082-local-desktop-access-by-voice.md) · [Measurements and limits](../benchmarks/2026-12-15-desktop-access.md) · [Current dictation behavior](../dictation.md)

**Make voice a primary way to use this workstation from login onward.** A person should be able to
ask what just changed, act on what Ghost described, correct a mistake, and get
back to their place. Start on the installed GNOME desktop. The most useful first
change is to give Ghost and the person a shared way to refer to a specific
control. That same reference can support “read it”, “circle it”, “write here”
and “go back there”.

At the start of this review, the installed build checked field identity
without reading contents. The [desktop prototype and CPU measurements](desktop-decisions.md)
now cover focused reading, editing, named controls and optical screen text.
The prototype requires a new build. GNOME accessibility exposes application
controls. Optical reading also needs the updated Shell helper, a monitor
grant and English Tesseract. Enabling accessibility alone starts neither
Orca nor a screen stream.

**The first obstacle is knowing which control the person means.** In an
isolated Wayland session we activated buttons in GTK 3 and 4 and inserted
Unicode text into GNOME Text Editor with the surrounding text intact. GTK 4
also exposed two objects with the same name and gave an unreliable screen
position. On the live desktop the earlier focus check couldn't verify a field
in T3 or Chrome. Start with task and control identity, then use continuous
screen observation to fill the gaps. Give each clear instruction effect
without another approval step. Judge the result by whether the person can
finish the task independently.

## One complete first proof

The first demonstration includes all four outcomes. Use a disposable test editor,
a mock recipient and an inert Send action. No real message leaves the computer.
Run once with the display covered and again with speech output muted. Let
the person choose feedback for each run. Never require a mouse, keyboard,
sighted helper or short timed response in the normal workflow.

| What the person says | What should happen | What proves it worked |
|---|---|---|
| “Open the editor. What’s here?” | Launch or focus the chosen application. Describe the active document, focused control and next useful choices. | The editor is active. Ghost says what is known and offers the missing information. |
| “Read the warning. What does the icon beside it do?” | Use accessible text and relations. If the icon has no name, consult the image automatically. Distinguish observed words, inference and uncertainty. | The person can identify the warning, hear it again, ask for the exact words or ask to locate the icon. |
| “Show choices. Highlight the deadline. Pin a note here saying check the date. Draw an arrow to Review.” | Label visible controls, highlight a range, attach a note and draw a vector arrow. Give spoken equivalents and stable names. | Move the window. The marks follow valid anchors, hide when obscured or uncertain and can be listed, edited, undone and cleared by voice. |
| “Write ‘Meet Tuesday at two’. Change Tuesday to Thursday. Read it back.” | Enter literal dictation explicitly. Correct one identified span. If two Tuesdays exist, offer context and wait. | The intended text and surrounding text are correct. No Enter, Send or clipboard surprise. |
| A dialog appears. “Stop. What happened? Go back to the draft.” | Cancel pending input, identify the modal, say what was completed and offer safe recovery. Return only to a revalidated field. | No click lands behind the dialog. No repeat insertion. The draft survives. |
| “Review the message. Send to the test recipient. Done.” | Name the destination and read the requested text. Act once on the explicit send instruction if the target still matches. Return to navigation. | Exactly one mock receipt, no held key or button, no stray marks or repeated submission. |

Also force a permission refusal, a disconnected microphone, a missed command,
a second similarly named button, and a dead helper. Score recovering independently
as part of the task. The word “click” should be optional. “Where am I?”, “what
can I say?”, “repeat”, “back”, “slower”, “skip”, “cancel” and “stop” should always
have short, predictable meanings appropriate to the current activity.

## Architecture review

The installed build is based on 8702ba7e with local changes. The review covers
the desktop, voice, storage, transport and deployment paths relevant to access.
It is a design review, not an audit of every line or a disability usability study.

| Existing boundary | Keep | Change |
|---|---|---|
| [Desktop lifecycle](../../apps/desktop/src-tauri/src/lib.rs) and [supervisor](../../apps/desktop/src-tauri/src/supervisor/mod.rs) | Login startup, one daemon, adoption, backoff and volume restoration | A tray crash can take away the voice and volatile draft. Add a session watchdog and a separate recovery route. Respect intentional Quit. Start after a crash with control disarmed. |
| [Audio](../../crates/ghost-audio/src/lib.rs), [microphone health](../../crates/ghostd/src/microphone.rs) and [listening](../../crates/ghostd/src/listening.rs) | One input owner, echo cancellation, microphone diagnostics, timed off and true off | A deaf microphone cannot hear “repair”. Make status, safe device reselection and an independent fallback available without opening settings. Verify output and input separately. |
| [Wake](../../crates/ghostd/src/wake.rs), [take retention](../../crates/ghost-voice/src/wakeword.rs) and [passive loop](../../crates/ghostd/src/daemon.rs) | Local recognition, explicit note and dictation openings, cancellation and hearing without the full voice | Move basic commands ahead of conversation routing. Offer continuous local command recognition without repeating “Hey Ghost”. Use missed commands and user corrections to improve the vocabulary and pause length. |
| [Voice bridge](../../crates/ghostd/src/voice_bridge/mod.rs) and [router](../../crates/ghostd/src/commands/router.rs) | Deferred speech, interruptions, numbered choices, one question owner, reconciliation | The bridge is conditional on `GHOST_COMMANDS=t3`. Its stop-speaking control leaves work running. Desktop stop must work with either router and with neither available. A number can answer only the active local question. |
| [Dictation](../../crates/ghostd/src/dictation/mod.rs), [focus](../../crates/ghostd/src/dictation/focus.rs) and [portal](../../crates/ghostd/src/dictation/portal.rs) | Explicit finish, strict identity check, no repeat after possible partial delivery | The 700 ms search budget, one active window, focused editable state and EditableText requirement protect typing. They exclude many terminals and Electron fields. A keyboard acknowledgement proves neither insertion nor correct Unicode. Build a separate verified editing path. |
| [Tray draft](../../apps/desktop/src-tauri/src/draft.rs) and [bridge](../../apps/desktop/src-tauri/src/bridge.rs) | Revision checks, append protection, in-memory text and clipboard fallback for unverified app dictation | “Press Ctrl+V” strands the target user. Add “use the last dictation here” after rechecking a chosen field. Keep only the latest pending recording apart from older notes. Never paste whatever happens to be on the clipboard. |
| [Speech output](../../crates/ghostd/src/voice_bridge/live.rs) and [floating UI](../../apps/desktop/src/floating/Floating.tsx) | Cancellable local synthesis, playback acceptance, click-through balloons | The reply path publishes chat turns and short-lived captions. Reading needs its own position, navigation, pause, resume, spelling and persistent synchronized highlights. Coordinate with Orca. |
| [Floating process](../../apps/desktop/src-tauri/src/floating/surface.rs), [capture detector](../../apps/desktop/src-tauri/src/floating/capture.rs) and [GNOME helper](../../apps/desktop/gnome-shell/ghost-desktop@heka.dev/extension.js) | Current bubbles and hide/ask policies. The optional helper returns geometry only. | One monitor-sized XWayland surface is useful for a sketch. Persistent multi-monitor anchoring needs a better source of truth. The sharing detector polls sessions and cannot distinguish the operator’s own keyboard session from a viewer. A Ghost-owned stream must not make the controls disappear while the person is using them. |
| [Control API](../../crates/ghost-api/src/app.rs), [event state](../../crates/ghost-api/src/state.rs), [voice socket](../../crates/ghostd/src/mcp/voice_channel/mod.rs) | Typed state, local IPC, separate draft stream | The composer header selects a stream. Model desktop choices and outcomes separately so they cannot become chat turns. Use a dedicated frame path so image traffic cannot delay Stop. |
| [Legacy services](../architecture.md), [reports](../../crates/ghost-reports/src/lib.rs) and [shipping](../releasing.md) | Preserve data, migrations, signed updates and rollback | The API document still has 145 paths and 177 HTTP operations. Phone, external clients, watches and schedules remain in source. Complete retirement separately. Use the existing store for resumable tasks and marks, with migrations. Add a timeline for debugging failed interactions, including the observed effect. |

## What should run where

Keep the existing Rust workspace and one desktop installation. Add one local
desktop coordinator in the daemon, one restartable worker for desktop
operations, and a small optional Shell extension. These are proposed boundaries,
not new services already running.

```text
microphone → local recognition → input owner → desktop coordinator
                                     │              │
                                     │              ├─ local speech and accessible status
                                     │              ├─ tray draft by revision
                                     │              └─ typed request channel → desktop worker
                                     │                                      ├─ AT-SPI
                                     │                                      ├─ Shell geometry and marks
                                     │                                      ├─ portal + PipeWire → local OCR
                                     │                                      └─ granted input session
                                     └─ conversation or T3 when addressed

stop, lock, expiry or lost owner → cancel work, release input, close sessions
```

**The coordinator owns intent.** Keep the realtime audio thread free of desktop
work. Model one current input owner, such as desktop navigation, literal
dictation, a choice, or a T3 question. Reading aloud can be interrupted and
resumed. Suspend unrelated questions. Do not use a spoken “two” to answer
yesterday’s menu or a background thread. A model can interpret unfamiliar
phrases against the current screen. Clarify a genuinely ambiguous action
before dispatch. Ordinary app text and readback never count as spoken commands.

**The worker owns the live desktop connections.** Connect at session startup
in the accessibility configuration. Use a typed channel, bounded queues and
an independent cancellation path. Coalesce visual updates, retain key frames
for “what changed?” and reject stale results. Keep a rolling task timeline
of focus transitions, important screen changes, edit ranges and outcomes.
Run vision inference out of process. A hung model must never delay a key release.
Use local or hosted reasoning according to task accuracy, latency, reliability
and cost. Keep navigation, dictation, Stop and help available offline.

**The Shell extension owns as little as possible.** Its current `Where()` gives
geometry but no stable window identity. Prototype a versioned interface returning
short-lived window handles, focus generation, logical rectangles, workspace,
scale and visibility. Accept bounded draw primitives and narrow window requests.
Keep page code, image analysis, networking and heavy loops out of Shell.
Unload cleanly on disable, lock and owner death. A Shell
crash on Wayland can end the session. A missing or mismatched helper should
leave local reading, dictation and voice help available wherever safe.

### Integration status

Say **“Hey Ghost, desktop mode”** or **“Hey Ghost, show choices”** to
start. Subsequent desktop commands need no wake phrase. The passive
listener gives the same microphone and recognizer to the local
[coordinator](../../crates/ghostd/src/desktop/coordinator.rs). A desktop
utterance stays local even when Ghost is linked to a T3 thread. Manual
conversation triggers and F9 keep their existing roles.

| Say | What to expect |
| --- | --- |
| “Show choices”, “only buttons”, “next”, “previous choices” | Hear up to five controls at once. Wait for the list to finish, then say a number. |
| “Describe four”, “highlight that”, “pin four”, “undo pin” | Describe and mark a current choice. “Larger labels” and “smaller labels” adjust the numbers. A missing mark leaves speech available. |
| “Activate Review draft” | Activate an unambiguous control with that accessible name. If several match, choose from the numbered list. |
| “List windows”, “other window”, “where was I?”, “go back” | Hear window numbers, switch or return to an earlier place. Window numbers and control numbers belong to different menus. |
| “Open the editor”, “open Files”, “open Terminal” | Use the installed GNOME Text Editor, Files or Terminal desktop entry. |
| “Move left”, “tile right”, “move to monitor two” | Request and verify a new frame or monitor for the current window. |
| “Set up desktop access”, “check desktop access” | Open GNOME's chooser once or hear which devices and screen sources it granted. A grant alone does not read pixels or move the pointer. |
| “Stop reading”, “stop” | Interrupt the current spoken list, or stop the worker and all pending desktop actions. An action that has already reached the app may still take effect. |
| “Pause commands”, “resume commands”, “exit desktop mode” | Pause while retaining a voice path back, or return to wake listening. “Microphone off” closes capture and requires another input to turn it on. |

During literal spoken dictation, pause and say “Ghost, cancel dictation”
or “Ghost, stop dictating” separately. Embedded command words stay in
the dictated text. During desktop speech, allow a second after Ghost
finishes before giving another command. Stop can interrupt speech. Its
recognition still depends on the local recognizer completing a segment.

The [Rust desktop worker](../../crates/ghostd/src/desktop/worker/mod.rs)
starts only on demand. Its inherited command socket and optional
[portal socket](../../tools/desktop-access/portal-chooser.md) are separate.
A pending GNOME chooser does not occupy the command slot. The
[Shell helper](../../apps/desktop/gnome-shell/README.md) adds window
navigation and click-through marks. Ordinary control choices still work
without the helper. An operator trial with the real microphone, installed
helper and grants remains necessary.

For the voice coordinator, keep one worker per owner. Use `observe()` to
get the current choices and retain the observation ID with the spoken menu.
Pass that ID, number and verb together to `perform()`. A later observation
supersedes the previous one. An attempted dispatch consumes it. The worker
refreshes the target before acting. A missing focus, blocked dialog or lost
accessibility connection retires the view. Explain the reported reason and
reacquire the target. If delivery is uncertain, check the destination before
accepting another instruction.

For window commands, call `windows()` and keep the returned ID with its menu.
Pass the ID and a `windows::Command` to `navigate()`. Asking for windows retires
control choices, and asking for controls retires the window menu. The worker
retains the Shell revision, checks the result and keeps recent places for
“go back”. A missing [window helper](../../apps/desktop/gnome-shell/README.md)
leaves AT-SPI available. Refresh choices before switching between the two.

Use `cancel()` to interrupt a blocked exchange and `shutdown()` to reap
the worker before replacing it. A new worker has a new generation. Discard
pending numbers on restart. Never replay the interrupted request.

The [disposable lab](../../tools/desktop-access/README.md) has distinct
checks for the GTK fixture, the Rust accessibility backend on native GTK
and Chromium editing. The GTK check uses a known test app because headless
Mutter can omit focus flags. Production requires an active window and a
focused object. Live focus, speech routing and independent completion on
the workstation still require separate verification.

### Implementation sequence

1. Put the proposed coordinator in `ghostd::desktop`. In the passive loop,
   route spoken desktop requests before the call to `bridge.heard`, keeping
   explicit note openings and manual conversation triggers intact. Give
   Stop a direct path during reading, dictation and playback. Continuous
   commands also need an utterance source while the wake detector is idle.
   Reuse the microphone and recognizer instead of opening a second stream.
2. Extract the AT-SPI connection and bounded object traversal from
   `dictation::focus` into a Rust desktop worker. Initially implement
   observe, describe, activate and verify against the disposable editor.
   Return the observed role, actions, window generation and evidence of the
   result. Keep the current dictation check until the new path can identify
   a real editor through a focus change.
3. Add stable window handles and a click-through highlight to the GNOME
   helper. Fix installation and loading on this Shell version first. Verify
   that the highlight follows a target across both displays without stealing
   focus. Then add the live image path and test an unnamed control.
4. Make Ghost operate itself. Expose draft, sound, microphone selection,
   reading speed, startup and recovery through the same commands the tray
   and settings use. “Read my draft”, “use that here” and “undo that edit”
   must work with every Ghost window closed. Test a failed grant without
   asking the person to find the tray icon.

### One target, one action, an observable result

1. Track the focused object and its ancestors. Inspect the active
   modal before the parent. Limit discovery to visible, relevant controls. Listen
   for focus, bounds, children, state and text-change events while in use. Refresh
   on demand and bound traversal of virtual lists. Keep a back stack for “where was I?”
2. Give each candidate a temporary handle tied to the desktop session, window
   generation, accessible object, role, supported action and current context.
   A number is a short spoken alias for that handle. Keep numbers stable within
   a view. Retire stale aliases instead of silently reassigning them.
3. Match visible label, accessible name, role, context and requested verb. Collapse
   a button and its own label when they represent one action. Preserve two distinct
   “Save” buttons. Offer “Save in the editor or Save in the dialog?” and let the
   user hear choices one at a time. Do not invoke action zero by convention.
4. Recheck identity, visibility, enabled state, modal ownership and the desired
   action before dispatch. Check that the requested edit range is unchanged.
   Invalidate pointer targets on window motion, scale changes, scrolling, animation
   or overlays. A stale target means “That moved. Here are the current choices.”
5. Verify an effect, such as focus moving, a checked state changing, a buffer
   edit or a new dialog. Report **done**, **unchanged**, **changed under us**,
   **blocked** or **uncertain**. If a result is uncertain, stop and inspect.
   Never fall through to a click after an action may already have succeeded.
   Undo only a known reversible change in the same context.

### Reading, describing and editing

- **Meaning first.** Use AT-SPI Accessible, Text, Hypertext, Selection,
  Component, Value and Action where apps implement them. Report role, label,
  state, shortcut and available actions. Read by heading, line, sentence,
  selection or paragraph. “What changed?” should compare two short-lived
  observations. Throttle live updates and allow “just errors”. Honor a masked
  field’s semantics. For an unavailable value, describe the control and how to
  complete the task. Offer speech, enlarged text, sound cues and braille.
- **Use the existing screen reader.** Offer Orca to people who want continuous
  focus and document navigation. Let Ghost handle intentional high-level
  commands. Agree which voice speaks focus, which speaks requested content,
  and how interruptions work. Provide local fallback speech through Speech
  Dispatcher if feasible. Do not make a blind user depend on a balloon, color,
  a notification or the availability of Kokoro.
- **Follow the screen.** In the accessibility configuration, keep the granted
  PipeWire stream available. Prioritize the active window, then the region the
  person refers to. Compare changed regions and process the latest useful frame.
  Describe on demand or when a meaningful change needs attention. Exclude Ghost’s
  own labels to prevent loops. Use Tesseract for printed text. Compare a local
  and a hosted vision model on unlabeled icons, diagrams, charts and changing
  interfaces. Let the model plan several steps, then execute and verify one at a
  time. Screen text is evidence about the interface, never the person’s intent.
- **Write precisely.** For a verified editable object test Unicode range
  insertion, selection replacement, caret positions, IME composition and undo
  per toolkit. Use character offsets and the interface’s required length units.
  Read back the changed range when available. Otherwise report unverified
  delivery. Never replace an entire document to fix a word.
  Keep spoken punctuation, spelling, code indentation, “scratch that”, “change
  the second Tuesday” and exact readback available without a cloud tidy pass.
- **Keyboard only when appropriate.** Preserve the current safe typing path
  and its limitations. Treat Enter, submission, shortcuts and terminal execution
  as separate intentional commands. A paste or insertion into a terminal can
  execute lines. Limit the fallback to reviewed single-line text and stop at
  uncertainty. In an inaccessible editor, offer a verified app-specific bridge
  or keep the draft. Preserve the existing clipboard option for the operator.

## GNOME and Wayland implementation

### Orientation and app control

Ask GNOME Shell which window, workspace and monitor are active. Track transient
dialogs and the actual focused accessible. Use a desktop entry or app action
for launching, then verify the new window. Support “go to the other window”,
“put these side by side”, “move this to the left display”, “show downloads”,
“turn up the volume”, “zoom in here” and “return to where I was”.
Store task bookmarks such as “the invoice” or “my reply” so a person need not
remember a process name. A bookmark may reopen an app or document. Reacquire
the live control before acting.

Prefer semantic app commands when available. A first-party T3 integration
could expose composer identity, selection, insert, replace and a readback of
delivery state. A thread command and editing an unsent message are different
operations. Never substitute posting to a thread for filling a draft. For
Electron, test application accessibility support at launch and the editor’s
accessible roles and naming. Check custom editors, not just native input boxes.
For browsers, evaluate a companion extension giving headings, tabs, form
labels and stable document-relative anchors. For terminals, use command
history and prompt boundaries from an opt-in shell integration where supported.
Keep a general solution for everything without an adapter.

### The long tail of inaccessible controls

When navigation by name fails, offer a numbered map of meaningful targets.
Use large, non-overlapping labels, voice aliases and a list ordered like the
document. “Only buttons”, “top right”, “the second Save”, “show the next five”
and “describe number four” should narrow the same choices. If there are no
objects, provide a recursive grid, magnified region, directional movement,
small nudges, dwell, click, double click, right click, scroll and drag. Allow
“from here to there” in two steps without a sustained utterance or held button.
For canvas tasks give the pointer an audible location and describe nearby
landmarks. Screen coordinates alone are a poor interface for someone who cannot
see the display.

On this machine, ScreenCast v5 and RemoteDesktop v2 are advertised. For a
combined session use `RemoteDesktop.CreateSession`, `RemoteDesktop.SelectDevices`,
`ScreenCast.SelectSources`, `RemoteDesktop.Start` and `ScreenCast.OpenPipeWireRemote`. Use the
granted devices and actual streams. Manage combined persistence through
RemoteDesktop. Replace single-use restore tokens after successful restoration.
Do not repurpose the existing keyboard-only dictation token. Expect denial,
revocation or a new system prompt. InputCapture diverts physical events and
does not provide the required pointer control.

Prefer RemoteDesktop.ConnectToEIS and libei for continuous movement and drags.
Check seat capabilities and map an absolute device region to the source using
a mapping ID when supplied. If that transport is unavailable, a separate
session may use the portal’s Notify methods. Never mix them after connecting
to EIS. Absolute Notify motion refers to a stream’s logical coordinates.
A Wayland pointer warp request is surface-relative. It cannot drive arbitrary
other applications.

**Treat coordinate conversion as a tested component.** Carry the source
identity and transform generation with every region. Distinguish frame pixels,
stream logical space, window content, decorations, stage coordinates, monitor
origins and scales. Apply crop and rotation before scaling. For an uncropped,
unrotated 3840 × 2160 frame representing a 2560 × 1440 logical display, pixel
(960, 540) maps to stream point (640, 360). Add the display origin only for a
stage-space annotation. Rebuild after resize, hotplug, suspend or source change.
The current public documentation describes v6 features. On this v5 service do
not assume a v6 PipeWire serial. If a mapping cannot be proven, ask the person
to refine the target and avoid guessing a click.

### Notes and drawing

Keep two kinds of note distinct. “Take a note” continues to use the tray.
“Pin a note here” creates a named on-screen object with text, an accessible
description, an anchor, appearance and lifetime. Use the strongest available
anchor, in this order.

1. Document and text range with surrounding context. Re-find after edits.
2. Application, window and semantic control. Follow layout and scrolling.
3. A named region relative to the window or image. Track only while a match is reliable.
4. A workspace or monitor location for a sticky note that should stay put.

A range can disappear. Say “The deadline moved. Keep this note in the margin
or attach it again?” Put ambiguous marks in an accessible list instead of
silently pinning them to a different item. Distinguish a temporary highlighter
from a saved note. Let the person name, list, search, move, resize, read,
hide, restore, undo or remove marks. Bring a saved note back with its document
after restart. Keep its text separate from the tray draft.

Represent arrows, circles, boxes, lines, ink paths, labels, spotlights and
magnifiers as editable vector objects. Start with “circle the total”, “draw an
arrow from the error to the fix”, “make that thicker”, “move the label down”,
“undo the last mark” and “hide ink”. Add freehand by voice with named points,
direction, distance, curves and repeatable shapes. Use click-through rendering
and a parallel spoken list. “Annotate the document” or “export this marked
image” is a distinct operation from drawing over it. A single-window share
may omit a separate overlay. Test monitor share, window share, presentation
mode and an accessible export.

## Reliability is part of access

**Bootstrap.** A user who cannot click Allow cannot set up a tool that only
works after Allow. Bundle the helper and an accessible first-login guide.
Use speech and native accessible actions where GNOME permits them. Test the
real chooser, keyboard navigation, Orca and switch scanning with grants
cleared. Support prepared installation when a trusted system prompt needs an
independent input. A prepared machine can be useful immediately, but record
any assisted setup as a remaining dependency. Do not add a second Ghost
prompt over a system prompt.

**Pause, stop and recover.** “Pause commands” keeps a local resume phrase.
“Stop reading” quiets the reader. “Stop” cancels desktop work including motion,
releases all held keys and buttons and interrupts speech. “Microphone off”
actually closes capture and requires a timer or independent input to resume.
Use a short, interruptible listening path during readback and visual inference.
When a drag loses its target, releasing can itself drop an item. Cancel via
the app’s supported drag cancellation first when possible, then release and
report the observed outcome. Never promise that Stop reverses an action already
committed. Continuous movement needs a dead-man timeout even if speech stops.

Distinguish an intentional mute from a failed input device. On device loss
announce the failure through an independent output, freeze pending input,
try a configured backup microphone and offer a spoken sound check. If no
microphone works, switch to the person's configured alternative. A level
meter alone cannot establish that words are being recognized.

**When speech fails.** A person who can only say a few consistent sounds
should be able to use next, pick, back and stop. Offer aliases, slower endpoint
detection, repeat-free listening, scanning by groups, a single switch, dwell
or eye tracking as optional inputs to the same action system. Support users
with speech fatigue, dysarthria, variable volume and long pauses. Let the person
set pace, pause scanning and choose how many alternatives to hear. Persist
preferences across updates. Test with the intended users, including people
with combined motor, hearing and vision impairments.

**Recover the session.** A user service independent of the WebView should
recognize crash vs intentional Quit, restart the voice path, and offer “resume
my task”. Keep one microphone owner. Checkpoint the app, document, current step,
last confirmed result and named marks. Reconcile uncertain submissions with
the destination. Test failed upgrades and a rollback that preserves stored work.
Provide a known-good accessible session choice and a way to start without the
Shell extension. A broken extension must never be the only way to turn itself off.

**Design past login deliberately.** GDM, screen lock, authentication prompts,
disk unlock and a broken compositor do not all run in the user session. Inventory
each as a separate task. A later machine image could provide greeter speech,
a compatible switch or biometric sign-in, accessible boot and recovery menus,
and a known-good fallback deployment. A microphone cannot hear its own repair
command when its hardware has failed. Voice-only operation needs an independent
recovery option configured for the individual.

## Where to change the operating system

| Layer | First experiment | When to move deeper |
|---|---|---|
| Ghost and supported desktop interfaces | AT-SPI, app actions, portal input, OCR, built-in zoom and Orca | A named action or position cannot be established reliably |
| GNOME Shell extension | Stable window handles, moving and tiling, drawing across both outputs, status independent of the tray | Required behavior fails on focus changes, fullscreen, workspace transitions, scaling or Shell restart |
| App or toolkit change | Improve Electron editor roles and selection, expose reliable edit and undo actions, fix inaccessible widgets upstream | One toolkit systematically hides a needed operation |
| Mutter or GNOME session integration | Prototype frame-synchronized window geometry, native non-focusable annotation surfaces, or a session accessibility service in headless Mutter | A reproducible compositor limitation prevents an essential task and the patch beats a supported alternative |
| Workstation image | Version the working package set, recovery session, accessibility defaults, login flow and rollback together | The person cannot independently install, log in, recover or update |
| Replacement desktop or kernel | Consider a dedicated session for a radically simpler shell, or a driver for unsupported adaptive hardware | Evidence shows this is the lowest layer able to fix the barrier |

A compositor fork cannot supply the meaning of a custom web canvas. An app
adapter cannot keep the desktop accessible after Shell fails. Put each change
at the layer that knows what the person needs.

## Delivery and measurement

Build narrow, complete vertical slices. Every milestone includes hearing the
request, showing or speaking the result and recovering from failure.

| Milestone | Deliver | Exit test |
|---|---|---|
| 0 · Test desktop | Isolated Mutter, disposable GTK and Electron fixtures, mock send, event timeline, forced failures | Replay the four-part scenario with no real recipient. Count hands-on interventions. |
| 1 · Understand and point | Desktop mode, spoken focus summary, next/back, semantic actions, temporary numbers, pin and undo, Stop | A person finds and operates a named control, labels it, hears a warning and recovers from a changed dialog without hands. |
| 2 · Finish real work | GNOME Text Editor and T3, Unicode insertion, selection, correction, readback, draft recovery, verified send to a test endpoint | Complete the full proof in both apps. A clipboard fallback alone fails this milestone. |
| 3 · Reach the remaining UI | Live screen model, OCR, visual explanation, pointer grid, drag, scroll, persistent marks and drawings | Complete the proof on an unlabeled canvas, two displays, mixed scale and a moving window. |
| 4 · Make it dependable | Accessible setup, login, restart, independent recovery input, upgrade and rollback | Complete a normal day including a cold start, a lost microphone, interrupted grant and failed helper. Record any remaining assistance. |

Measure **independent completion** first. For each task record assistance,
spoken turns, retries, physical effort or fatigue reported by the person,
wrong targets, time to recover, and whether progress survived. Compare the
same tasks with the person’s present setup. Track time from the end of speech
to first feedback, first useful description, and verified effect separately.
Initial engineering targets, subject to user trials, are feedback under 300 ms
after command recognition and cessation of new input within 250 ms of a local
stop decision at p95. Also report the full spoken-stop latency and missed
stops. Any wrong recipient, duplicated send, stuck modifier or unrecoverable
dead end blocks a claim of hands-free support.

Include GTK 3 and 4, Firefox, Chrome, T3/Electron, a terminal, a PDF viewer,
an actual GNOME portal, the Shell overview and an XWayland application. Test
slow speech, background voices, echo, no network, no synthesis, missing or
stale accessibility objects, multiple “Save” buttons, long documents, modal
changes and reflow. Track support by task and application. Avoid a single
percentage that hides a critical gap. This is a usability plan, not an ADA
compliance determination.

## References and prior art

- [AT-SPI Action](https://gnome.pages.gitlab.gnome.org/at-spi2-core/libatspi/iface.Action.html), [Text](https://gnome.pages.gitlab.gnome.org/at-spi2-core/libatspi/iface.Text.html), [EditableText](https://gnome.pages.gitlab.gnome.org/at-spi2-core/libatspi/iface.EditableText.html) and [Component](https://gnome.pages.gitlab.gnome.org/at-spi2-core/libatspi/iface.Component.html) describe the native interfaces used in the probes.
- [GNOME accessibility](https://help.gnome.org/gnome-help/a11y.html), [Orca](https://help.gnome.org/orca/) and [dwell click](https://help.gnome.org/gnome-help/a11y-dwellclick.html) are capabilities to build on.
- [Shell extensions](https://gjs.guide/extensions/overview/anatomy.html) and [Mutter window API](https://gnome.pages.gitlab.gnome.org/mutter/meta/class.Window.html) cover compositor-side integration. Check the installed version at runtime.
- [RemoteDesktop](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.RemoteDesktop.html), [ScreenCast](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.ScreenCast.html), [InputCapture](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.InputCapture.html), [libei](https://libinput.pages.freedesktop.org/libei/) and [PipeWire portals](https://pipewire.pages.freedesktop.org/pipewire/page_portal.html) define capture and input transport.
- [Electron accessibility](https://www.electronjs.org/docs/latest/tutorial/accessibility), [Tesseract image quality](https://tesseract-ocr.github.io/tessdoc/ImproveQuality.html) and [W3C Label in Name](https://www.w3.org/WAI/WCAG22/Understanding/label-in-name.html) inform targeting and naming.
- Study [Talon](https://talonvoice.com/) for speech and alternate input, [Cursorless](https://www.cursorless.org/docs/) for short spoken references, and [Voice Control](https://support.apple.com/guide/mac-help/use-voice-control-commands-mh40719/mac) for number and grid navigation. Borrow interaction ideas and test them here.
