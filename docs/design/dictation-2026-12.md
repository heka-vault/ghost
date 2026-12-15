# Ghost dictation recommendations, 14 December 2026

**Make the tray enough for a whole note.** Say “Hey Ghost, write this down for me,”
watch the words appear beside the cursor, finish, then choose **Copy draft** from
the tray. **Edit draft** opens a compact editor. The
[voice interface plan](ghost-voice-interface.md) describes the transition to
a tray, bubble, draft and settings. See [dictation](../dictation.md) for usage.

## Protect the first sentence

“Hey Ghost, write this down for me, move the review to Thursday” should never
reschedule a meeting. The [matcher](../../crates/ghost-voice/src/wakeword.rs)
now reserves the opening for dictation and omits the recognized request from
saved wake samples. The [daemon](../../crates/ghostd/src/wake.rs) hands the
remaining words to the recorder. Only speech can do this. The bubble now says
**Taking a note** for a draft and **Dictating to app** for direct typing.

I recommend waiting for **Taking a note** before speaking sensitive content.
A trained detector can chime when it hears the name, before the request is
recognized. Give this early chime a distinct sound in a future update.
Test both wake engines on the workstation with and without a pause.

## Then make the tray useful

- **Copy draft** copies the current message box, including edits. Disable it while
  recording and when empty. Route the action to the tray process that owns
  the in-memory draft. Keep its words out of menu labels and notifications.
  [Wispr Flow’s Scratchpad](https://docs.wisprflow.ai/articles/9618237082-using-the-scratchpad-to-save-and-edit-notes)
  shows how explicit Copy can work. Ghost already has the editor it needs.
- **Check placement across apps.** Keep the pin stationary as the text grows.
  [Apple](https://support.apple.com/en-gb/guide/mac-help/mh40584/mac) uses a
  pulsing cursor and a ready tone. [GNOME’s keyboard](https://github.com/GNOME/gnome-shell/blob/50.1/js/ui/keyboard.js#L493-L513)
  uses separate caret signals for Wayland and X11. Test the pointer fallback in
  Electron and XWayland before adding another position source.
- **Make Escape honest.** Show “Esc to discard” only while the shortcut session
  and event listener are active. A saved grant alone cannot guarantee that. Keep
  tray cancellation available. [Wispr Flow](https://docs.wisprflow.ai/articles/6409258247-starting-your-first-dictation)
  uses Escape to cancel. Apple uses it to finish. Ghost should explicitly say
  which outcome to expect.

## Explain sharing and protect visible words

The [portal](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.RemoteDesktop.html)
separates keyboard access from screen sources. Ghost’s [typing code](../../crates/ghostd/src/dictation/portal.rs)
requests keyboard access. [Mutter 50.1](https://github.com/GNOME/mutter/blob/50.1/src/backends/meta-remote-desktop-session.c#L472-L490)
registers remote access even without a screen stream. [GNOME Shell 50.1](https://github.com/GNOME/gnome-shell/blob/50.1/js/ui/status/remoteAccess.js#L170-L216)
keeps the indicator visible for [at least five seconds](https://github.com/GNOME/gnome-shell/blob/50.1/js/ui/status/remoteAccess.js#L12).
Ghost’s [two-second check](../../apps/desktop/src-tauri/src/floating/capture.rs)
counts either kind of session. This explains why the two indicators can disagree.

The helper reports positions only. Ghost now labels ambiguous sessions “Screen or input access.”
Default to a meter without words during detected sharing, respecting an explicit
Hide choice. Never dismiss a concurrent share because F9 is typing. A poll can
miss the start of a share, so keep a manual **Hide words** switch for meetings.
Test keyboard access alone, sharing alone and both together. Preserve screenshots
in all three. Verify that switching windows during a recording cannot send a note
to the wrong app. For direct typing, fall back to the draft on a detected focus change.

## Add conversational editing last

Start with **“Ghost, scratch that”** on its own during a voice note. Remove only
the last dictated phrase from this recording. Offer **“Ghost, undo”** and show
brief feedback. [Windows](https://support.microsoft.com/en-us/accessibility/windows/use-voice-typing-to-talk-instead-of-type-on-your-pc)
supports deleting the last phrase and [Google Docs](https://support.google.com/docs/answer/4492226?hl=en)
shows the command it heard. Keep F9 literal. Test quoting the command mid-sentence
and undoing it with an existing draft. Neither should touch earlier edits.
