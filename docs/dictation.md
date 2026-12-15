# Dictation

After setup, Ghost starts in the tray. Choose **Open Ghost** or launch Ghost again to
bring up the window. **Dictation settings…** opens **Settings › Sound › Dictation**.
You can leave the window closed while you work.

![Ghost displays three lines of dictation beside a small microphone meter and Wisp](screenshots/dictation-bubble.webp)

## Take a note by voice

1. While Ghost is listening for its name, say **“Hey Ghost, write this down for me”**
   or **“Hey Ghost, take a note.”** You can include the first sentence in the same breath.
2. Wait for **Taking a note** in the speech bubble before continuing. You may hear an earlier chime when Ghost recognizes its name.
   Ghost shows a new phrase each time you pause.
3. Pause and say **“Ghost, stop dictating”** on its own. You can also tap the
   dictation key if enabled or choose **Finish dictation** in the tray.
4. Choose **Edit draft…** in the tray to review your note. Press **Copy** in the
   editor or choose **Copy draft** in the tray when you want the text on your
   clipboard. Enter adds a new line in the editor.

For example, say “Hey Ghost, write this down for me, move the review to Thursday.”
Ghost treats “move the review to Thursday” as note text. Nothing in the draft
editor sends a command. For sensitive notes, wait until you see
**Taking a note** before speaking the content. A misheard opening can start a
conversation with your configured model.

Once dictation starts, a voice note stays on this computer. Ghost uses local
speech recognition and skips the optional tidy model. The finished note appends
to any unsent text. The tray holds one draft in memory. You can close or
reload the editor and open it again. **Quitting Ghost loses the draft.**
Keep Ghost running in the tray to receive new notes.

To start fresh, choose **Discard draft…** in the tray or **Discard…** in the
editor. Ghost shows the words first. Choose **Keep** to go back or **Discard**
to erase them. Discarding a draft can’t be undone. If another note arrives
while you’re deciding, Ghost keeps both notes for review. Copy and Discard
are unavailable while you dictate or when the draft is empty.

## Dictate into an app by voice

For the first use, open **Dictation settings…** in the tray. Under **Typing in
other apps**, choose **Allow typing** and approve GNOME’s keyboard request.
You can leave F9 off. If the row already says **Ready**, no setup is needed.

1. Put the text cursor in the field you want, in any app.
2. While Ghost is listening for its name, say **“Hey Ghost, dictate this for me”**. You can
   include the first sentence in the same breath: “Hey Ghost, dictate this for me, the meeting
   is Thursday.”
3. Keep talking. The words show in the speech bubble as you pause. Nothing is typed yet.
4. Pause and say **“Ghost, stop dictating”** on its own, tap the dictation key if it's on, or
   choose **Finish dictation** in the tray. Ghost types the whole text once into the field.

Everything you say between the request and the stop is text. “Run the tests” inside a
paragraph is typed as words and never starts anything. Only a separate “Ghost, stop dictating”
or “Ghost, cancel dictation”, said after a pause with nothing else, is a command. To drop
what you said, say **“Ghost, cancel dictation”**, press **Escape**, or choose **Cancel
dictation** in the tray.

Ghost checks which field has the keyboard when you start, again once typing is ready, and
once more after the last key. It reads only which field that is (its app and its place in the
app's accessibility tree, through GNOME's AT-SPI), never what the field or the screen shows.
The text becomes an unsent draft in Ghost's message box instead, and nothing is typed, when:

- no field could be told to have the keyboard when you started. The bubble says **Taking a
  note** from then on. Apps that don't expose accessibility (Chromium and Electron apps
  unless accessibility is on, many terminals, some XWayland apps) are always this case;
- typing isn’t allowed yet. Ghost keeps the draft so GNOME’s permission dialog
  won’t take focus from your text field while you dictate.
- the keyboard moved to another field or window before typing;
- typing failed, or the dictation stopped by itself at ten minutes or because the microphone
  went away.

If typing fails partway, or the keyboard moves while Ghost types, some of the text may already
be in an app. The bubble says so. Ghost never types the rest or the whole again: check the app
and use the draft. These checks narrow the chance of typing into the wrong place; focus can
still move in the moment between the last check and the keys, so they are not a guarantee.

A spoken dictation stays local like a note: Ghost's own speech recognition, no tidy model,
never the clipboard. Typing uses GNOME's keyboard access (the same as the key), so the key
doesn't need to be turned on. It works only while Ghost is listening and the desktop is
running.

## Use a key

Turn on **Hold a key to dictate** in Dictation settings. GNOME asks to bind F9
(or another available key). **Change key** opens GNOME’s shortcut settings.
Hold the key while you speak and release it to finish, or tap once to start and
again to finish. The spoken stop phrase is ordinary text when using the key.

Choose **Dictate into** for the key. Either choice leaves your clipboard alone.

- **The app I’m in** uses the same field check as spoken dictation. Keep the
  original text field focused until typing finishes. If Ghost can’t verify the
  field or lacks keyboard access, it keeps a draft. GNOME can report a failure
  but can’t tell whether the app ignored the keys.
- **Ghost’s message box** makes an unsent draft just like a voice note. The key
  still uses your **Tidy with** choice. Set it to **Off** to keep the words local.

### Cancel

Press **Escape** or choose **Cancel dictation** in the tray while Ghost records or
works on the text. Your previous draft stays as it was. Once delivery starts it
can’t be undone. If you use a tidy model, it may already have received the words.
GNOME asks once to let Ghost use Escape. Choose **Allow** in Dictation settings
if needed. Ghost releases Escape between dictations.

### The bubble and GNOME’s sharing indicator

**Show speech bubble** in the tray works independently of **Float over the desktop**.
The same switch controls previews of your dictation and Ghost’s spoken
replies. The bubble lets clicks through and leaves the keyboard in your app. It appears
by the text cursor when available, then falls back to the pointer or near the
bottom of a monitor. On GNOME Wayland the optional
[desktop helper](floating-room.md#which-monitor-and-the-helper) supplies positions.
While the main Ghost window has focus, the overlay stays out of the way. A note never switches you away from Settings. Choose **Edit draft…** in the tray to read it.

GNOME can show a sharing indicator when it grants keyboard access or while Ghost
types. Ghost uses the Remote Desktop portal for keyboard input only. It requests
no screen images. GNOME Shell 50.1 keeps its indicator visible for at least five
seconds, even if typing finishes sooner. Ghost’s own “Screen or input access” label can
also appear during keyboard access. Voice notes and the message box avoid this
typing session.
If you share your whole screen with another app, the bubble can be visible to
viewers. For private work, choose **Settings › General › Where Ghost appears ›
Floating options… › While my screen is shared › Hide Ghost**. On desktops that
don’t report a share, turn off **Show speech bubble** in the tray before sharing.

## What to expect

- **Up to ten minutes** at a time. At ten minutes Ghost stops and keeps a draft.
  Ghost reads as you go, so a long dictation is written down about as quickly as a short one
  once you stop, and doesn't use more of your computer's memory than a short one.
- **A chime when you can speak.** Ghost's rising chime plays as soon as the microphone is
  open, then your speakers are muted. It's the same chime as Ghost's wake, and the same switch
  turns both off.
- **Optional tidy for the key**, by your choice under **Tidy with** (Settings › Sound › Dictation),
  as much as **How much to tidy** says. Your words go to that model; if it takes too long,
  or changes more than the level allows, Ghost types what it heard.
  - **0, Pure dictation**: every word as heard, fillers and repeats too. No model is asked.
  - **1–39, Fix mistakes**: misheard words, punctuation and capitals only.
  - **40–69, Clean**: fillers ("like", "you know", "I mean"), false starts and stutters go,
    and a word that makes no sense where it is, but a similar-sounding one would, is fixed
    from the rest of what you said. Your words and their order stay.
  - **70–89, Polished** (where it starts): well-formed sentences that say what you meant, in
    your voice.
  - **90–100, Rewrite**: rewritten freely to get your point across, every point kept and
    nothing added.

  The model gets three seconds for a sentence and up to ten for a long dictation. Past about
  three minutes of speech (3,600 characters) the text is typed as Ghost heard it, without the
  model, and your words aren't sent. The choices of model:
  - **Off**: Ghost types what it heard.
  - **Claude Code · Haiku, Sonnet or Opus**: your own Claude Code with that model (offered
    while it is Ghost's model or on this computer). Ghost starts it when you start speaking,
    so it answers about two seconds after you stop.
  - **OpenRouter** · Claude Haiku 5.5 (`anthropic/claude-haiku-5.5`), Gemini 3.5 Flash Lite
    (`google/gemini-3.5-flash-lite`), Llama 3.1 8B on the fastest host
    (`meta-llama/llama-3.1-8b-instruct:nitro`), or another model id you type: under a second.
    These need your OpenRouter key, added right there (it goes into Ghost's vault and never
    comes back out); until it is, they are shown but can't be chosen.

  A Ghost set up before there was a choice keeps doing what it did: OpenRouter when its key is
  set, otherwise Ghost's own model (shown as "Ghost's model"), and Off if the tidy was off.
- **Words Ghost should know** (Settings › Sound › Dictation): names and terms to spell your
  way, one a line, up to 200. After a colon, how it may be heard: `Parakeet: pair of keet,
  parakeets`. The tidy writes a term as you gave it where the text has it misheard. They go
  to the tidy's model along with your words, and aren't used at a level of 0.
- **Fillers go** even with the tidy off (the cleanup): "um", "uh", "er", "hmm". A word said
  three times in a row ("I I I") is kept once. At a level of 0 they stay. Line breaks, tabs
  and control characters are never typed: no Enter is ever sent, so typing into a terminal
  never runs a command.
- **Your music pauses** while you dictate and plays again when you stop, the same way it
  does when you talk to Ghost (Spotify and other players the desktop can control). Your
  speakers are also muted for the recording, so nothing else gets into the microphone, and
  come back when you stop.
- **English only.** Ghost reads your voice as English: its speech model chooses English
  letters only, so a misheard sound never comes out as a Cyrillic or accented letter. What it
  types is plain English characters too, because GNOME can type only the keys your keyboard
  has: an accent comes off (café is typed cafe, ½ as 1/2), curly quotes, long dashes and "…"
  become their plain forms, and anything else (another script, an emoji) is left out.
  If nothing can be typed, Ghost keeps the original text in the message box.
- **While Ghost isn't listening**, the key still works: pressing it is you opening the
  microphone, for that dictation only. Nothing else does.
- **During dictation the wake listener pauses.** Only a spoken dictation checks for the
  separate stop and cancel phrases. Nothing you dictate becomes a wake recording, and neither
  does the request that started it.
- **Not during a conversation** yet: the key is refused until the conversation ends.

## Without the key: a command, or a desktop of your own

Where the desktop has no way for apps to use a key (X11, Hyprland, Sway), make a keyboard
shortcut of your own that runs:

```sh
ghostd dictate toggle    # starts when nothing is going on, stops when Ghost is recording
```

On GNOME: **Settings › Keyboard › View and Customize Shortcuts › Custom Shortcuts**. On
Hyprland: `bind = , F8, exec, ghostd dictate toggle`. With the AppImage, run `ghostd command
install` once so `ghostd` is on your PATH. A recording started by a command
goes to the private draft. Choose **Edit draft…** in the tray to read it.
Ghost must be listening and the tray must be connected. A terminal shortcut
that used to copy your words automatically now leaves the clipboard alone.

From a terminal: `ghostd dictate start`, `stop`, `cancel` (nothing is kept), and `status`
(`Dictating: …` while Ghost records, `Writing it down…` while it reads, and when nothing is
going on, `Not dictating.` and how the last one ended). A script can read the state from the
control API, `GET /dictation`.

## When it says no

| Ghost says | Why |
|---|---|
| Ghost isn't listening. Turn listening on to dictate. | A command while listening is off. The key still works. |
| Ghost is in a conversation. Dictate when it ends. | A conversation, a phone call, or a typed reply is going on, or a microphone Ghost had open is still closing (it waits up to 3 seconds). |
| The Hearing test has the microphone. Finish it first. | |
| Dictation needs Ghost's speech model, which isn't ready yet. | The speech model is still downloading or loading. |
| Ghost can't find a microphone. / Ghost couldn't open the microphone. | Check Settings › Sound. |
| Ghost couldn't type it. Open Ghost to edit or copy your draft. | No characters could be typed or keyboard access failed. Check GNOME’s permission or choose the message box. |
| No text field had the keyboard, so nothing was typed. | Ghost found no field it could check. See [Dictate into an app by voice](#dictate-into-an-app-by-voice). |
| The keyboard moved to somewhere else, so nothing was typed. | The field changed before typing. |
| Typing stopped partway, so some of it may already be in the app. | Check the app before you use the draft; Ghost doesn't type it again. |
| Open Ghost to take a note. No draft was kept. | The desktop wasn’t connected. Open it and try again. |

Pressing Escape, turning listening off, starting a conversation, or quitting Ghost while you
dictate cancels the dictation, and nothing is typed or put on the clipboard.

Ghost listens for its name again only once dictation's microphone has closed. If it ever
doesn't, the waiting list says "Dictation's microphone didn't close" until it does, and
quitting Ghost always works.

## Privacy

Ghost shows the words on your own desktop and keeps unsent drafts in memory.
Dictation itself never writes them to disk or logs, sends them to the phone, or
sends them to a conversation. Only a key dictation can use the tidy model you chose.
No connected tool can start a voice note or a spoken dictation. To check the field, Ghost
asks GNOME's accessibility bus which object has the keyboard and whether it is editable;
it never reads a field's text, its name or the screen, and logs none of it.

**Copy** in the editor and **Copy draft** in the tray put text on the clipboard.
A clipboard manager may keep a history. An app that
receives typed text can save or send it. Sending a draft to Ghost makes it a
normal conversation message.

See [ADR 0077](adr/0077-dictation-the-operator-speaks-and-ghost-writes-it-down.md).
