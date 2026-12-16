# Try Ghost Desktop without logging out

`make ghost-desktop-try` opens Ghost Desktop (SwayFX with Dracula, the
session [issue #258](https://github.com/heka-vault/ghost/issues/258) will
put on the login screen) in a window inside your GNOME session. Ghost from
this checkout runs on its seat: it hears you through your own microphone,
speaks through your own speaker, and sees and acts only inside that window.
Practice apps are already open in it. Nothing is installed system-wide and
nothing in your GNOME session is changed.

```sh
make ghost-desktop-try              # refuses if another Ghost is running
make ghost-desktop-try STOP_GHOST=1 # stops it for the try, starts it again after
```

## What happens

1. **Only one Ghost may hold the microphone.** The target first looks for
   the ghostd service, the Ghost app and a daemon started by hand. If one is
   running it says which and stops, unless you ran it with `STOP_GHOST=1`;
   then it stops the service or quits the app, and starts the same one again
   when the try ends. A daemon from `make dev` or `make start` is never
   stopped for you: end it with `make stop` first.
2. **The compositor is built once** into `~/.cache/ghost/desktop/try-prefix`
   (about ten minutes the first time, with no root: the build tools Ubuntu
   lacks are unpacked into that folder). It is rebuilt only when Ghost's
   compositor sources change.
3. **Ghost is built** (`cargo build --release -p ghostd`, several minutes
   after a change) and the speech models are checked, as `make dev` does.
4. **A window opens** with Ghost Desktop inside: a Drafts window with a
   message field and Save draft and Discard buttons, a Chat window with
   comments, and the T3 stand-in (a small Electron app with a message box,
   Send, a sidebar and two threads) when the cached Electron 44.4.2 exists.
   Ghost runs in your own environment, so it uses your settings, your vault
   (Jev's key is resolved by the daemon from the vault, like every provider
   key) and your speech models. The apps in the window get a private home
   and runtime folder.

The terminal then prints what to say first:

1. “Hey Ghost, desktop mode.” in one breath, without a pause after “Ghost”.
   Ghost takes commands from now on without its name.
2. “Click Save draft.” presses the button in the Drafts window.
3. “Write this. I'm trying this by voice, smiley face.” types into the
   focused field.
4. “Tile this to the left half of the screen.” moves the focused window.
5. “Find all the comments that mention ghost.” numbers the matches in Chat.

Then try “Open the calculator.”, and in the T3 stand-in “Write this down for
me.” followed by a few sentences, “Send it.”, “Open the sidebar.” and
“Switch to the thread about release notes.”

“Stop.” cancels what Ghost is doing at once. “Exit desktop mode.” gives
the microphone back to ordinary Ghost. **To end the try**, close the window
or press Ctrl+C in the terminal. Ghost, the window and the apps stop, and a
Ghost that was stopped for the try starts again.

## What is known not to work

- **Desktop mode may not start from the first wake.** Only the words heard
  together with the wake phrase enter desktop mode. In the headless check
  Parakeet read synthesised “Hey Ghost, desktop mode” as “Hey Ghost Dead”
  and “He goes down”, and Ghost opened an ordinary conversation instead.
  If Ghost answers as in a conversation, say “Hey Ghost, desktop mode.”
  again in one breath. Saying “desktop mode” inside a conversation does
  not switch.
- **Only what is inside the window.** Ghost sees and acts on the nested
  desktop only, never on your GNOME windows. The window is one output, so
  “move this to the other monitor” has nowhere to go.
- **The first click after start can be refused** (“The screen changed
  before I could act.”) while the session settles. Say it again.
- **Clicks take about 0.8 s** from your last word to the pointer moving when
  Ghost has to look at the screen again, 0.3–0.4 s when the look it started
  while you spoke is ready
  ([run 15](benchmarks/2026-12-15-end-to-end.md)).
- **A click on something that sounds consequential asks first.** “Click
  Discard” is held: Ghost says it sounds like it would delete and waits for
  your “yes”. An ordinary named control is pressed without a question.
- **Most of the Skydive scenarios do not work yet.** Reading the screen
  aloud, multi-step requests (“open a draft in Typefully”), modals, drags
  and anything outside the requests above are recorded as failures in
  [the ledger](benchmarks/ledger/skydive-real.md).
- **Real apps** you launch in the window (your own T3, Chrome) are not set
  up for it: use the practice apps.
- Ghost does not expect you to use the keyboard or mouse inside the window;
  anything you change yourself may make Ghost say the screen changed.

## Sending back what happened

Everything Ghost and the window logged is in
`~/.local/state/ghost/desktop-try.log` (kinds and numbers from the seat
worker, never your words), and the practice apps' own records of what was
pressed and typed are in `~/.local/state/ghost/desktop-try-fixtures/`
(replaced by the next try). Send both, with the time you tried and what you
said, in a comment on
[issue #259](https://github.com/heka-vault/ghost/issues/259). The fixture
records contain only what you dictated into the practice apps.

## How it was tested

The target was run headless, never on the operator's session or devices:
`compositor/session.d/try-check PREFIX GHOSTD UTTERANCES` starts a clean
environment (`env -i`) with a private home, runtime folder, D-Bus, unlocked
keyring and PipeWire (a null sink for the speaker, a FIFO source for the
microphone), a disposable headless **Mutter** (GNOME's compositor) as the
desktop the window opens in, and `compositor/session.d/try` nested inside
it; then it plays Kokoro speech into the FIFO in real time and reports each
stage. The last run (15 December, SwayFX lab build, release `ghostd`):

```
ok      the nested window (Sway running in Mutter)
ok      Ghost attached to the seat
ok      fixture apps drawn
ok      microphone opened on the virtual source
ok      wake word confirmed
MISSING desktop mode entered
MISSING Click Save draft saved once
ok      Ghost's voice on the speaker (68776 loud samples)
  heard "Hey goes death."
```

So the window, the seat, the fixtures, the microphone, the wake word and
the speaker work through the target; entering desktop mode by voice did
not, because the wake segment's reading of synthesised speech garbled
“desktop mode” (above). The click itself through the same seat loop is
covered by the end-to-end runs 15 and 16
([benchmarks](benchmarks/2026-12-15-end-to-end.md)).

Not tested at all: your microphone and speaker, the echo canceller with
Ghost's voice in the room, the window nested in your logged-in GNOME
session rather than a headless Mutter, your vault's Jev key (the check's
Ghost has an empty vault, so it ran without Jev), the compositor build in
`~/.cache/ghost/desktop/try-prefix` by `try-build` (the check used the lab
build the proofs use; `try-build` repeats the same README steps without
`--lab`), and `STOP_GHOST=1` against the real app and service (detection
was checked read-only: it names the running Ghost app and stops).
