# 0077: Dictation: the operator speaks, Ghost writes it down

- **Status:** proposed
- **Date:** 2026-11-15
- **Builds on:** ADR 0010 (the passive listener), ADR 0013 (the control API), ADR 0018 (performance), ADR 0057 (not listening), ADR 0064 (the microphone plan), ADR 0065 (kept wake takes), ADR 0074 (debug mode)
- **Amends:** the idle-audio rule in CLAUDE.md (a third state beside passive and the realtime voice: the operator's own dictation)

The operator dictates every day with nerd-dictation on F9: a 2021 Vosk model, typing through
`ydotool`. Ghost already has a better reader on the same machine (Parakeet, ADR 0043), the
microphone path tuned for the operator's voice (ADR 0064), and a passive loop that hands the
microphone over cleanly (the Hearing test, ADR 0042). The design plan (2026-11-15, with a
second review's amendments) puts the whole of dictation in seven slices: the key held down,
the paste into the window with the keyboard, the indicator, long dictations, other desktops.
This ADR records what dictation is and the lines it does not cross, and the first slice,
which ends at the clipboard.

## Decision

**Dictation is the operator's own act: start, speak, stop.** Ghost opens a capture on the
microphone a session hears (`microphone::Plan::session`), records until stopped, reads the
whole of it once with the Parakeet it already has (the trailing silence and the dither a
segment gets, waiting its turn behind a read in flight), cleans the text up, and puts it on
the clipboard. `ghostd::dictation` is the one coordinator, and a dictation is its own, not a
request's: a start and a stop each run as the coordinator's task, so a client that goes away
(the CLI killed, the HTTP connection dropped) changes nothing; the request only asks and
waits for the answer. Each change of stage goes one at a time (`ops`, never held across a
capture's open or close, the read or the clipboard); each dictation has a generation; a
second start while one starts, records or is read is refused; stop and cancel with nothing
going on say so and change nothing; a read that finishes after its dictation was cancelled
does nothing. Every operation has one guard that, on any exit that did not settle the stage
(a panic in the start, the recording or the read included), puts it back to idle with the
result *cancelled, something went wrong*, and the unwinding drops the capture before the
lease and wipes what it held. A start is a stage of its own (*starting*) from its first step:
taking the microphone from the passive loop, opening the capture, waiting for its first
frame. Listening off, a session opening and Ghost stopping cancel it as they cancel a
recording; a cancel returns at once, and what the start or the recording had open closes on
its own, off the runtime (the passive loop waits for that, below). An open already under way
is not interrupted: what it opens is closed as soon as it returns. Just before it records, a
start asks again whether listening is on. Every mode has a hard limit on the recording,
counted in samples and in time (a capture that stalls still ends): 30 seconds in this slice
(one whole read, no pieces); at the limit it stops by itself and what was said is read. A
cancel that arrives while the text is being put on the clipboard is too late: it waits for
that (within the clipboard's own bounds, about 7 s at most) and says how it ended.

**It starts only from the operator's routes.** `GET /dictation` and `POST
/dictation/start|stop|toggle|cancel` on the control API, and `ghostd dictate
start|stop|toggle|cancel|status`, a client of them, which a desktop's own keyboard shortcut
runs ([dictation.md](../dictation.md)). Said honestly: the control socket is a boundary of
the operator's user account, not proof of a key press, so a program running as the operator
can start dictation, as it can run any `ghostd` command or type with `ydotool`. What holds is
that no tool of Ghost's own app, no outside client, no phone route, no model, no run, no app
and no webhook starts it, stops it, or reads what it wrote: there is no tool for it, the
phone and outside listeners have no route to it, and `no_tool_starts_dictation_or_reaches_the_clipboard`,
`nothing_an_outside_client_must_not_reach_is_offered` and the phone's route test hold that.
When a later slice pastes into the focused window, the paste comes only from a real key seen
through the desktop's shortcut portal, never from these routes or the CLI: those end at the
clipboard.

**It refuses, with one plain sentence each:** while not listening (ADR 0057 stands
unchanged: no desk capture while it is off); while a session, a phone call or the Hearing
test has the microphone, or the passive loop is not waiting (dictation during a conversation
is a later slice, refused until then); while the speech model is not loaded; while PipeWire
shows no microphone; when the microphone will not open or gives no sound within three
seconds. **It is cancelled**, closing the capture and dropping what was recorded or is being
read, when listening is turned off, when a session opens (a wake, a typed turn, Call, the
phone), and when Ghost stops.

**The audio barrier: every desk capture counted where it lives.** `ghost_audio::live` is a
registry of the desk captures alive, by who holds them (the wake's pipeline, the kept takes'
array tape, a session, the Hearing test, dictation). Each takes a token *before* it starts
opening, so an open in flight counts, and keeps it with the capture until the capture is
gone: `ghost_audio`'s capture holds it as its last field (released after its thread is
joined), and anything else holding a capture keeps the token beside it, dropped after it. So
"is any desk capture alive" has one answer whoever opened it, including a capture whose
owner stopped waiting for it: a pipeline stage left to finish after the pipeline's five-second
wait, or a tape task retired while it was still opening or closing. Dictation takes the
microphone from the passive loop with a lease, as the Hearing test does. The loop stops the
wake as it always has, and then grants the lease only when the registry counts no desk
capture at all; if that does not happen within 3 s, the lease is dropped, dictation is
refused as busy, and nothing is opened. While dictation records nothing of the passive
listener runs and no session runs, so no dictated frame reaches the wake detector, the passive
VAD, Parakeet's wake check, a session's speech-to-text or the realtime uplink (ADR 0063). The
loop listens again, or opens the session that cancelled the dictation, only once dictation
has given the lease back and its own capture has released its token. That wait has no time
limit, because the privacy line is not traded for time: if dictation's capture does not
close, the wake stays off, and once the dictation is over and 2 s have passed the waiting list
says so (`dictation:microphone`, shown, never said) until it closes; Ghost stopping ends the
wait at once, and the process itself then goes: a capture's close runs in a blocking task,
which a runtime waits for when it is dropped, so the daemon's runtime gives what is left
after its own wind-down 5 s and exits without it (`ghostd::wind_down`,
`a_blocking_task_that_never_ends_does_not_hold_the_exit`; that holds for every such task,
not dictation's alone). The kept takes' tape is not waited on by the wake or a session, as before: its
`stop` returns at once, each start and stop moves its ring to a new generation so a frame a
stopping capture had in hand is refused, and the registry counts its captures until they are
gone (the capture and its token are one value with the capture first, so a panic while it
reads still closes the capture before the count falls). Held by `dictation_never_reaches_the_wake_or_a_kept_take` (every read of the room
numbered, the first and last of dictation's frames included; any overlap of the tape's
capture with dictation's a failure),
`dictation_waits_for_a_tape_still_opening_when_the_wake_stopped`,
`a_start_dropped_mid_open_settles_and_the_wake_waits_for_its_capture`,
`a_capture_that_will_not_close_keeps_the_wake_off_says_so_and_shutdown_still_ends` and
`a_frame_held_across_a_stop_is_refused_by_the_generation`.

**Cleanup is deterministic, no model, dictated text only.** Fillers out (um, uh, er, hmm and
their spellings; all-capital words are kept, since "ER" is a word), a word said three or more
times in a row kept once ("I I I"; a doubled word stays, since English says "that that"), the
capital and the sentence's end handed on after a removal, and a final sanitizer, the last
step before the clipboard: CR, LF, tab and the Unicode line and paragraph separators become a
space; NUL, ESC, DEL, every other control character and the bidirectional controls go. No list
of the operator's words in this slice. A session's turn keeps its fillers as before.

**The clipboard, through X11.** GNOME's mutter gives an unfocused Wayland client no
clipboard (no data-control protocol), and `wl-copy` there needs a surface that takes focus.
An X11 client owns a selection without focus, and mutter bridges XWayland's CLIPBOARD to
Wayland clients (checked here on GNOME 50.1 on 2026-11-15: an unfocused X owner's text was
read by a Wayland client, mutter's clipboard manager read it at once, and the text was still
there after the owner went away). On X11 it is how every program copies. `ghostd` owns
CLIPBOARD from an input-only window, never shown or focused, through x11rb's pure-Rust
connection (no Xlib, which would end the whole daemon on an X I/O error, and no libxcb);
x11rb finds the display and reads the Xauthority file, Ghost never does. The clipboard's
lifecycle is one state under one lock (empty, setting up, holding, closed): a new owner is
installed while setting up and the previous one is taken out in the same step, so a close
either finds it or makes it fail, and whatever a close or a replacement takes it interrupts
and joins. Setting up is bounded, step by step: connecting to the display's socket within
2 s (a display whose queue is full would block a plain connect for ever), x11rb's lookup of
the cookie within 1 s on a thread of its own (a lookup that stalls is left to end by itself;
it holds the cookie it finds, never the text), the setup and the selection within 3 s, each
write within 2 s; the request that sets the clipboard waits about 7 s at most. Once it holds
the clipboard the owner waits for pastes with no deadline, which is what holding a clipboard
is, but every wait checks a cancel flag and a cancel shuts its socket down, so a close always
ends it; answering one paste is bounded (2 s per reply). A property the display refused is
answered as a refusal, never as success. A text over 16 KiB (thirty seconds of speech is a
few hundred characters) is refused with its own sentence, so one request always carries it
and the incremental transfer is never needed. The daemon closes the clipboard as it winds
down. Only CLIPBOARD, never PRIMARY; nothing restores what was on the clipboard before in
this slice: dictating replaces it. Where it cannot be set (no `DISPLAY`, no XWayland) the
outcome says so and the words are gone.

**Ghost keeps nothing, and the words go nowhere but the clipboard.** Not the transcript
store, the event bus, the audit, `latency.jsonl`, a log line at any level, `debug::audio()`
(debug mode does not log dictated text either: ADR 0074 does not widen), an error or a
panic report, a diagnostic report, the phone, an outside client, a tool or a model.

**What is wiped from memory, and what is not.** Ghost's own buffers are zeroed when dropped:
the recording (sized once for the whole limit, so it never grows and leaves a copy behind),
each captured frame once it is copied in, the first frame a start holds (wiped when an
abandoned or refused start drops it, as when a recording takes it), the samples of a cancelled
recording (dropped unread by the recording task), the float and the dithered copies given to
Parakeet, the string Parakeet returned and its trimmed copy, every string and token the
cleanup makes (each sized once with room to spare, compared without lowercase copies), a
cancelled read's text, and the clipboard owner's copy of the text and its Latin-1 form. A
panic unwinds through the same drops. Not wiped, because they are not Ghost's to wipe:
Parakeet's and ONNX Runtime's own buffers inside the model, the capture's ring inside
`ghost_audio` and PipeWire's buffers (an abandoned start's capture included), x11rb's request
buffers that carry the text to the display, the display's own copies (XWayland, mutter's
clipboard manager), and the X cookie, which x11rb reads and holds in its setup request (and
in a lookup thread left to finish, above).

The API answers with a state, an outcome and
its reason from closed lists, and numbers (seconds recorded, characters, the delay to the
first frame, the queue wait, the read): its types have no string field
(`dictation_carries_no_words`), and `dictated_words_reach_only_the_clipboard` dictates a
marked sentence over a marked sound through a running daemon, with the real clipboard on a
display of the test's own where Xvfb is installed, through a read cancelled while it runs,
listening turned off while recording, a text too long for the clipboard and one that lands,
and searches every file it wrote (for the words and the sound's bytes), every line it logged
with debug mode on, every event on its bus, every answer it gave and every notification. Its
Parakeet is a fake; the live trials read with the real one.
What the promise is not: once on the clipboard the text is the desktop's. A clipboard
manager (mutter's own, or one the operator installed) may keep it, and the application it is
pasted into may store it or send it anywhere.

**What the operator sees in this slice.** The CLI's own line, and a desktop notification
through `notify-send`, as the desktop route already sends them: "Dictating" while it records,
then one sentence with the character count ("On your clipboard: 42 characters. Press
Ctrl+V."), replaced in place and transient, never the words. No event is published for the
desktop yet: before one is, the phone's forwarding of the bus (`phone::routes`,
`forward_events`, a deny list) becomes an allow list, held on the backlog and the live path.

**Coexisting with nerd-dictation.** The check that pauses the wake while the operator's
outside tool runs stays, renamed (`nerd_dictation::running`) so it is not taken for Ghost's
own. It goes once Ghost's dictation has the key.

## What it costs

- At idle: nothing running. The passive loop waits on one more lease beside the Hearing
  test's; no thread, no capture, no timer until a dictation starts. A turn: nothing; no tool
  schema, no stage. Every desk capture takes and drops a token in the registry (a counter
  under a lock), and nothing but the dictation grant waits on it: the wake, the tape and a
  session behave as they did before this ADR.
- While dictating: one capture stream into memory (about 1 MB for 30 s), and the wake paused.
  After: one whole Parakeet read (about 30 to 50 ms per second of audio, ADR 0044), and one
  thread owning the clipboard, asleep on its socket with no timer, until something else is
  copied.
- Three crates (x11rb, x11rb-protocol, gethostname; MIT or Apache-2.0; cargo-deny passes;
  rustix was already there): about 6 s of a clean release build of a minimal program on a
  12-core machine, built beside the rest of `ghostd`'s, and about 146 KB of a stripped
  binary.
- The delay from the start request to the first captured frame is measured on every
  dictation and logged as numbers (the hand-over, the capture's open, the first frame).
  Measured on 2026-11-15 on this workstation (a debug build, 13 starts, the reSpeaker and a
  webcam microphone): 27 to 44 ms in 11, 130 and 134 ms in two, where PipeWire took about
  100 ms to open the stream; the passive loop let go of the microphone in 2 to 5 ms. A word
  begun within that much of the request is clipped; nothing before the request is heard, by
  design. That is under the plan's 100 ms line most of the time, so no ring of passive audio
  is added. Again after the second review's fixes (the hand-over now waits for the wake's
  captures to close), 13 starts: 26 to 50 ms in 12, 125 ms once; the hand-over 2 to 9 ms.
- One read waited 0 ms for the recognizer in every live run (nothing else reads while
  dictation holds the microphone); the read took 187 to 249 ms for 3.4 s of audio and
  1.57 s for 30 s, and 191 to 312 ms for 3.4 s in the second trial (483 ms for its first
  read).

## Considered options

- **The passive listener's stream, with a ring in front of it for the first word.** Would cost
  nothing to open, but keeps passive audio that a dictation might later read: a change to the
  idle-audio rule not made unless the measured open delay demands it.
- **`wl-copy`.** On GNOME it takes focus to set the clipboard; not shipped with Ghost.
- **The Clipboard portal.** It rides on a RemoteDesktop session, which asks in a GNOME dialog
  and hides the floating view while it lasts (ADR 0059); kept for the paste slice.
- **Dictation while not listening (the held key opens the microphone).** The operator's later
  decision; ADR 0057's promise stands until then.
- **Dictation beside a session.** Needs the session's own speech-in to drop frames with no
  turn, interim or yes made of them; refused until that slice.

## Consequences

- The idle-audio rule gains a third state, the operator's dictation: while it records, the
  session's microphone is open to Ghost's local models only, nothing passive runs, and the
  text goes only to the clipboard.
- A dictation never answers a waiting change: it cannot run in a session, and its words never
  reach the confirmation path.
- Later slices: paste into the focused window (the RemoteDesktop portal, Shift+Insert,
  restoring the clipboard, the destination checked), hold to talk (the GlobalShortcuts portal),
  the indicator and Settings › Sound › Dictation, dictation beside a session, past 30 s in
  pieces, X11 keys, KDE and Hyprland.

## Amended 2026-11-25: hold the key, see your words, Ghost types them

Decided with the operator (the grilling of 2026-11-25; spikes in `.scratch/ptt-spike/`, issues
#182 to #187). It takes slices 2 to 4 and part of 6 together, in one branch.

- **The key.** The daemon owns a GlobalShortcuts portal session, registered as
  `heka-ghost-desktop` (`dictation::portal`). GNOME 50.1, measured: the key is bound after one
  dialog and quietly after that; `Activated` repeats every 30 ms after 500 ms while held and
  one `Deactivated` comes at the release; Shift+F9 does not trigger it. Ghost asks for the
  first of F9, F10, F8, F7, F6 that GNOME's own bindings don't use, reading them and never
  writing them; GNOME's dialog and its Change key pick any other. Hold or tap
  (`dictation::key`, one pure machine): a hold of 300 ms or more is push-to-talk, a shorter
  tap locks recording until the next press; repeats while held are ignored, a release is
  decided after 50 ms, a press within 30 ms of a stop is a bounce. No cancel key yet.
- **The switch.** "Hold a key to dictate" in Settings › Sound, off until the operator turns
  it on; turning it on asks for the key, then for typing. A one-time note on the waiting
  list (`dictation:key`, place Sound) says the key exists while the switch is off.
- **Not listening.** A real key press through the portal opens the microphone for that
  dictation only (ADR 0057 as amended today). `ghostd dictate` and `POST /dictation/*` are
  still refused while not listening.
- **Pieces while speaking.** Each pause of half a second after speech ends a piece (Silero on
  dictation's own frames, `PAUSE`, at least 0.6 s of audio), read on the shared Parakeet
  while recording goes on; the rest is read at the end and the pieces joined. Two minutes at
  the most, held or locked or from a command (`LIMIT`); at the limit it stops and reads.
- **The live view.** The words read so far, the level and the state reach the operator's own
  desktop (`DictationLiveView`, the `dictation` event): on its own channel, merged into the
  `/events` WebSocket only, never the event bus, so the phone, outside clients and the
  daemon's taps never see it; shown, never kept. The scene floats (ADR 0059 as amended today).
- **The model's tidy.** From the key, the text goes to the operator's configured model (the
  fast model when one is set) to fix obvious mistakes, by the switch "Tidy with the model",
  on by default when a model is set and saying where the words go. No tools; three seconds;
  taken only when it changed under a quarter of the words, case and punctuation aside;
  otherwise, and on any failure, what was read is typed. Nothing of it is kept or logged.
  **This sends dictated words off the computer** when the model is a cloud one, by the
  operator's switch.
- **Typed, not pasted.** From the key, the final text is typed once into the window that has
  the keyboard, through a keyboard-only RemoteDesktop session opened for the moment and
  closed after, restored by a token kept in the vault (`GHOST_DICTATION_TYPING`). Measured:
  about 1,600 characters a second, terminals included. GNOME types only keysyms the layout
  has and drops the rest silently, so before typing: controls and line breaks stripped (no
  Enter, ever), typographic punctuation made plain, and if anything outside printable ASCII
  is left, the whole text goes to the clipboard ("Press Ctrl+V", `NoKeys`); typing that fails
  does the same (`TypingFailed`). A command never types: it ends on the clipboard as before.
- **English only** (the operator's choice after an 86 s dictation at the desk went whole to
  the clipboard because Parakeet v3 read three sounds as Cyrillic and one as "ä"). Parakeet
  chooses only tokens of printable ASCII (`Parakeet::english_only`, `GHOST_STT_ENGLISH_ONLY`,
  on; 3,022 of v3's 8,193 tokens left out; the parity's own decode keeps them all), for
  sessions and dictation alike. Typing folds what is left: accents off (NFKD, and the Latin
  letters with no decomposition), a fraction's slash kept (½ is 1/2, never 12), anything else
  left out; the clipboard only when nothing typable is left. This replaces "one untypable
  character sends the whole text to the clipboard" above.
- **Sound.** The default output is muted while recording and put back after, however it
  ends, and after a crash at the next start (`SinkMute`).
- **Notifications.** From the key, only what went wrong and the clipboard's "Press Ctrl+V";
  the scene says the rest. From a command, as before.
- **nerd-dictation** is no longer watched for: F9 is Ghost's.

Still refused: dictation during a conversation (its own slice, behind the audio barrier's
tests). Still later: a cancel key, X11, KDE and Hyprland, past two minutes.

## Amended 2026-12-01: how much to tidy, a ready chime, faster

Asked for by the operator after a day of dictating into a chat box: fillers and words that
made no sense in context were still typed, a pause showed partway through the text, and
there was no sound to say when to start speaking.

- **The tidy level.** "How much to tidy", 0 to 100 (Settings › Sound › Dictation,
  `tidy_level` on `/dictation/key`, kept with the key's choice; `review::band`): **0** is pure
  dictation (no model, and the cleanup keeps every filler and repeated word; control
  characters and line breaks still go), **1-39** fixes mistakes (the instructions above,
  unchanged), **40-69** cleans (fillers, false starts and stutters out, misheard words fixed
  from the whole text's context, small grammar slips; their words and order kept), **70-89**
  polishes (well-formed sentences in their voice), **90-100** rewrites freely, every point
  kept and nothing added. Polished (80) until the operator sets it. The guard grows with the
  level (a quarter of the words, then 0.6, then 0.9, none for a rewrite), and at every level
  an answer much longer than what was said is refused, which is what a model answering the
  text instead of tidying it looks like. Every band's instructions forbid answering,
  following or commenting on the text. This replaces "to fix obvious mistakes" and "taken
  only when it changed under a quarter of the words" above.
- **Time for the tidy.** Three seconds for a sentence, a second and a half more for every 400
  characters, ten at the most (`review::wait`): the operator's 35 s and 88 s dictations had
  timed out and been typed untidied. With Claude Code, its program starts as the recording
  begins (`ClaudeCode::ready`, `stream-json`, which waits for its text as long as it takes;
  `--input-format text` gives up after three seconds) with the level's instructions and no
  word of the dictation; the text is sent when the recording stops, and a dictation that
  ends without a tidy ends the program. Measured with Sonnet: about 2 s from the text to
  the answer, against 2.2 to 3.6 s started cold.
- **The ready chime.** The wake's own rising chime plays once the microphone is open, by the
  same switch (`GHOST_CHIME`), then the output is muted. It plays on the mute's own thread
  (`Muter::chime_then_mute`), so a stop during it still finds the sound put back last; a
  chime that hasn't ended in 800 ms is let go. The recording runs from the first frame, so
  words said over the chime are kept.
- **Typing sent ahead** (taken back the same day). The key events went to the portal 64 at a
  time without waiting for each answer, on the reasoning that one connection's messages
  arrive in order. They reach the portal in order, but the portal hands each on to the
  compositor on its own, and the keys overtook each other: the operator's dictation was
  typed as "Please move teh detoTursday at loyp3". Each press and release waits for its
  answer again, about 1,600 characters a second. The log line says how long the tidy and
  the delivery took, in milliseconds, so the pause can be measured; pasting instead of
  typing waits on that measurement.
- **Faster to appear.** The floating view's arrival is 475 ms and its leaving 375 ms, half of
  what they were, with the entrance of its words and cards halved too (ADR 0059's motion).

## Amended 2026-12-01: into Ghost's own window, and the words Ghost should know

The same day, after looking at how another assistant's desktop app dictates (its Linux build
dictates only into its own message box: its page opens the microphone, a cloud service reads
it, and the text goes into a field it owns, so it needs no key from the desktop and types into
no other app; its dictation into other apps is not in that build, pastes rather than types,
and keeps a personal dictionary). The operator asked for the same shape with Ghost's own
parts.

- **Dictate into** (`into` on `/dictation/key`, Settings › Sound › Dictation, kept with the
  key's choice): **the app I'm in** (`cursor`, as before, and what a Ghost has until its
  operator chooses) or **Ghost's window** (`ghost`). It is the key's; a command's dictation
  ends on the clipboard as before.
- **Into Ghost's window nothing is typed.** As the dictation starts, the main window comes
  forward on Ghost's conversation (the shell reads the live view's `scene` and `into` and
  shows the window the way "Ghost, open the app" does, ADR 0059; the page goes to `#/`) and
  the message box is focused. The words read so far fill the box as each piece is read,
  after anything the person had written there; a box still holding the last dictation
  untouched starts over. It is never floated. At the stop the tidy runs as ever, the box
  takes the text as tidied, the text goes onto the clipboard (whole: nothing is folded to
  ASCII, since nothing is typed), and the wake's falling chime says so, after the output's
  sound is put back (`Muter::chime`, by `GHOST_CHIME`). No notification: the window says it.
  The box's voice control is Stop while it listens (`POST /dictation/stop`), and once there
  is text the box has a Copy button for the text as the person left it. Enter still sends
  the box to Ghost as a typed turn, which is then a turn like any other, kept in the
  transcript: that is the operator's own act, and never happens while the dictation runs.
- **How the text reaches the window.** On the live view's own channel and nowhere else: the
  view says where the dictation goes (`into`), and with the `writing` scene carries the text
  as it is copied, once. The same channel, the same reader (the operator's own desktop) and
  the same rule as the words so far: shown, never kept, not the bus, the store, the audit, a
  log, the phone, an outside client or a tool.
- **Words Ghost should know** (`dictionary` on `/dictation/key`): up to 200 terms of 50
  characters, each with up to five ways it may be heard, one line each, set by the
  operator's routes only (`desk::dictionary_ok`). They follow the tidy's instructions as a
  list (`review::system_with`): write a term as given where the text has it misheard, never
  add one that was not said. They go to the tidy's model with the dictation, so to a cloud
  provider when that is what "Tidy with" names; at a tidy level of 0 no model is asked and
  they are unused.
- **Not taken:** pasting into another app with the clipboard put back after. Into Ghost's
  window the person pastes themselves; where the cursor is, typing is to be measured
  first.

What only the operator's desktop can show: that GNOME gives the raised window the keyboard
(the text lands in the box either way), and the chime's timing.

## Amended 2026-12-01: into Ghost's message box, without bringing its window forward

After the operator used 2026.12.1 for an hour. GNOME did not give the raised window the
keyboard, which they found they preferred: the words filled the box while they kept working
in another window. What they did not want was the window opening on the monitor they were
working on. The main window is a native Wayland window and cannot choose its monitor; the
floating view runs through XWayland and already comes forward on the other one (ADR 0059).

- **The window is not brought forward.** The shell no longer shows it as a dictation starts
  (`bridge::dictation_opens_window` is removed). The page still goes to Ghost's conversation,
  behind, so the box is there to fill.
- **The floating view shows it**, as it shows a dictation typed where the cursor is: the
  state, the level and the words, on the monitor the operator is not working on, never taking
  the keyboard. "It is never floated" above is replaced by this.
- Everything else of **Dictate into: Ghost's message box** (the setting's name now) stands:
  nothing typed, the box filled and then given the tidied text, the clipboard, the falling
  chime, no notification, Stop and Copy in the box.
- Where the floating view cannot show (it is off, or the desktop has no X11) and Ghost's
  window is not in sight, the chime is the only sign the text was copied.
- **Not taken:** running the main window through XWayland so it could be placed. Kept as an
  experiment for later if the box itself is wanted in view.
- **The players are paused, as in a session** (the same day: "when I press F9 now, Spotify
  does not pause"). Muting the output left the music running unheard. The players that are
  playing are paused as the recording begins and played again as it ends, through the
  session's own port (MPRIS, `PlayersPort`) and switch (`GHOST_PAUSE_PLAYERS`), in the order
  asked however short the dictation (`desk::PausePlayers`). A session open as the dictation
  ends keeps them paused, and its own end plays them. The mute stays for what is not a
  player.

## Amended 2026-12-09: Escape, the clipboard every time, ten minutes

The operator's three asks: "never mind" without the text going through the tidy and into the
window; the text on the clipboard even when no text box had the cursor; and dictations long
enough to be useful in a meeting, ten minutes to start.

- **Escape stops a dictation and keeps nothing.** From the start until the text is being
  written down (opening the microphone, recording, reading, the tidy), a press drops it as
  `ghostd dictate cancel` does: nothing typed, copied or sent to the model, no notification,
  the scene's Stopped. Once the text is being typed it is too late, and Escape is let go.
  GNOME's shortcut portal is the only way to hear a key while another app has the keyboard,
  and it keeps one list of shortcuts per app id, replaced by each bind, with every shortcut
  a session bound held until it closes. So Escape has an app id of its own
  (`heka-ghost-desktop.Cancel`, `portal::ESCAPE_APP_ID`), which the portal registers only
  when a desktop entry by that name exists: Ghost writes a hidden one in
  `~/.local/share/applications` (listed by `ghostd uninstall`, ADR 0071). A session binding
  only Escape is opened as a dictation starts and closed as it ends (`desk::PortalEscape`;
  6 ms on GNOME 50.1, `.scratch/ptt-spike/spike3.py`), so Escape is every app's own the rest
  of the time and is never held past the dictation's limit and a minute. GNOME asks once, in
  a third dialog when the switch is turned on, or from Settings › Sound's Allow for a key
  turned on before; never in the middle of a dictation. A dictation from a command uses it
  too once allowed.
- **On the clipboard every time.** Typing can't tell whether a window took the text, so from
  the key it is typed and then put on the clipboard too (`DictationResult.clipboard`), as it
  is said (accents kept; only typing is held to the keyboard's keys).
- **Ten minutes** (`LIMIT`), and what a dictation holds no longer grows with it. Only the
  audio since the last piece is kept; speech with no pause is cut at its quietest tenth of a
  second in its last ten once it reaches 30 s (`PIECE_MOST`, `quietest_cut`) and read while
  recording goes on, so no read is longer than that and Parakeet's working memory per read
  is bounded the same however long the dictation (Parakeet runs without ONNX Runtime's
  arena, #195, so it is given back after each read). What is held for the whole dictation is
  its words.
- **A text longer than the tidy can answer is typed as read** (`review::MOST_CHARS`, 3,600
  characters, about three minutes of speech): the tidy's answer is cut at 1,024 tokens and
  waited for ten seconds at most, so a longer one was always going to be typed as read after
  that wait. Now its words aren't sent at all.
- **Not taken yet:** a meeting mode. Dictation mutes the output, pauses the players, hears
  only the operator's microphone and ends on the clipboard: the opposite of what listening
  in on a call needs. That is its own decision (the meeting notes, #44).

## Amendment, 2026-12-14. Voice notes and the clipboard

The operator wants to dictate from the tray and keep a screenshot on the clipboard.
This supersedes the automatic clipboard copy and the earlier restriction to key and
command starts. It also gives dictation its own floating switch under ADR 0059.

- A local spoken wake followed by a complete note request takes the exclusive
  microphone lease. Only while passively listening, only from speech. No session,
  model tidy, agent, typing permission or clipboard write. A separate “Ghost, stop
  dictating” finishes a note. The key and tray can finish it too.
  Words following the command in the same utterance become the first part of
  the draft. Exclude recognized note requests from saved wake samples and
  diagnostic transcripts.
- A real portal key retains its exclusive permission to override mic-off and type.
  Message-box dictation and failed typing now deliver an unsent draft. Only a
  command still writes the clipboard automatically. GNOME cannot report a focused
  window silently ignoring the keys.
- A draft requires a desktop viewer. The final words travel once on the dedicated
  live stream and append to the window’s in-memory draft. Cancelling drops only the
  preview. Copy and Send are explicit. Normal events and stored results stay text-free.
- The tray can finish or cancel a recording. Escape can use GNOME’s saved grant.
  The bubble uses the caret or pointer at dictation start, subject to the sharing
  policy. The optional GNOME helper reads positions without screen capture or text.

## Amendment, 2026-12-17. Writing in a Ghost Desktop session (ADR 0082)

This record's private dictation (the key, `ghostd dictate`, the message box) is unchanged:
its words go only to the composer. Text written by voice in a Ghost Desktop session is a
different path. There each utterance is judged for what the person meant, so an ordinary
draft's words may be part of a bounded segment sent to the chosen decision provider, and a
separate "Ghost, stop dictating" is no longer the only way out: the name is evidence, never
required ([ADR 0082](0082-local-desktop-access-by-voice.md), amended the same day). An
explicit private recording there still sends no words to any provider.
