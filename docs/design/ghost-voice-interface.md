# Ghost as a voice interface

Product direction from the December 14 conversation. This is a proposal for
the next implementation, distinct from the [current behavior](../dictation.md).
The [implementation plan](ghost-voice-refactor.md) and
[ADR 0081](../adr/0081-ghost-is-the-voice-of-a-linked-t3-code-thread.md) turn it
into decisions, slices and cutovers.

**The acceptance test is a day without typing.** From an editor, dictate a
paragraph, send a task to the linked T3 Code thread, answer its question by
voice, and return to dictating. The editor keeps focus throughout. No chat
window opens and the screenshot on the clipboard survives.

## What the operator says

| Spoken example | Expected result |
| --- | --- |
| “Hey Ghost, dictate this for me, the meeting is Thursday.” | Show “Dictating to app” near the caret and preview the first sentence. Insert once on explicit finish. |
| “Hey Ghost, write this down for me.” | Show “Taking a note.” Finish into the editable draft. Copy only on request. |
| “Ghost, stop dictating” or F9 | Finish the current recording. The tray also has Finish. |
| “Ghost, cancel dictation” or Escape | Discard this preview. Preserve earlier edits. The tray also has Cancel. |
| “Hey Ghost, run the tests.” | Send the instruction to the linked T3 Code thread. Speak its reply. |
| “Ghost, repeat that” or “Ghost, stop speaking” | Replay or silence the reply locally. Silencing speech leaves the task running. |
| “Ghost, switch to the documentation thread.” | Resolve the destination, ask if ambiguous, and announce the new project and thread. |

The first five rows follow the operator's decisions. The last two are
recommended voice controls. Also support asking which thread is linked,
choosing by number, and answering a question without touching a keyboard.

## Show replies where the operator is working

Use the same speech bubble for listening and answering. Keep Wisp beside
the insertion point, fall back to the pointer, and keep that position until
the reply ends. The operator can continue typing and clicking through it.
Keep the current spoken phrase visible as longer replies move through the
bubble. Leave the last words up for about three seconds. Dismiss them
immediately on an interruption, new dictation or a change to hidden sharing.

The reply source is a live assistant turn and its playback progress
([ADR 0058](../adr/0058-the-screen-hears-the-turn-and-the-words.md)). A timing event carries word positions.
When a long response is still being generated, the text may arrive later
than the first audio. Do not fill the gap with a previous reply. A spoken
T3 reply or question should use the same playback path once available.
Keep the bubble out of pointer hit testing and avoid any screen capture.

## Keep the text destination separate from the command destination

- In dictation, treat everything as text except a standalone finish or cancel
  phrase. “Run the tests” in a paragraph must never start work. Reserve the
  opening locally before sending anything to a harness or saving a wake sample.
- The caret identifies where to type. The pointer is a fallback for placing
  the bubble. Moving the mouse alone should never change the destination.
  Check the focused editable field at the start and again before insertion.
  If the destination changes, cannot be verified, or typing fails, retain the
  text as a draft. On a timeout or lost microphone keep a draft as well.
  If insertion might have partially succeeded, say so and never retry blindly.
- Keep the current GNOME helper position-only. Evaluate GNOME
  [AT-SPI editable text](https://gnome.pages.gitlab.gnome.org/at-spi2-core/libatspi/method.EditableText.insert_text.html)
  for field identity and Unicode insertion. Test GTK, browsers, Electron,
  terminals and XWayland separately. A successful keyboard portal request
  alone cannot establish that an app accepted text.
- The command destination is one explicitly linked thread. Persist the
  environment, project and thread identifiers across restarts. Window focus
  and recent activity never silently redirect commands. If the link breaks,
  keep the unsent instruction and offer spoken choices.

## Let the harness do the work

Use T3 Code first. It already has the project, model, tools and conversation
context. Let it handle requests such as opening a scratch file. Keep Ghost's
prior memory available for explicit recall, without copying old transcripts
into every project. Dictation and unsent notes stay outside that memory.

The installed T3 CLI supports these operations. See the
[CLI evidence](ghost-voice-refactor.md#t3-cli-evidence-v0116) for the limits
of version 0.1.16. Verify the round trip in a disposable thread before release.

1. Resolve a project and thread with `t3 thread list --project … --json`.
   Present a few spoken matches when needed. Never select the newest by default.
2. Verify the linked destination and check for pending questions. Send the
   instruction on standard input with `t3 thread send <thread> - --json`.
   Say “queued” only when the receipt confirms it. Follow that run by ID
   with `t3 thread show` so another thread's activity cannot supply the reply.
3. The installed CLI exposes pending question IDs but omits the question and
   choices. Even `--wait` returns only a waiting status and exit code 2.
   Another answer can change which request the CLI selects between the final
   check and delivery. Announce that T3 needs input and reserve spoken
   answers for a request Ghost can identify and answer directly. Reconcile
   uncertain delivery before offering another send.
4. A spoken interruption should stop playback promptly. Defer unrelated
   spoken replies during dictation. Allow “read the rest” for long answers.

Use a small local [MCP stdio server](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports)
for harness-initiated speech and questions. Connect it directly to the running
Ghost via private local IPC. Bind each question to its originating session.
Return the answer to that same request. Do not also post it as a new T3 turn.
Deduplicate announcements where both channels report the same result.
Keep authentication and the harness's own permission behavior. Ghost adds no
tool approval layer.

## Removal order

1. **Separate dictation from chat.** The [wake matcher](../../crates/ghost-voice/src/wakeword.rs)
   distinguishes notes and field dictation. Keep [typing](../../crates/ghostd/src/dictation/desk.rs)
   independent of the F9 binding. Split [speech model loading](../../crates/ghost-voice/src/pipeline.rs)
   so local dictation works with no harness, network or speech synthesis model.
2. **Move drafts to the tray process.** The [shell draft](../../apps/desktop/src-tauri/src/draft.rs)
   holds the words in memory and the [bridge](../../apps/desktop/src-tauri/src/bridge.rs)
   receives finished notes. Keep one draft across editor closes. Provide
   voice and tray actions for editing, copying and discarding it. Keep the
   bubble, settings and microphone controls.
3. **Replace the old client path before deleting it.** The [current stdio bridge](../../crates/ghostd/src/mcp.rs)
   forwards to the general HTTP client service. Verify direct local speech and
   question round trips first. Retire the old listener, general client registry,
   tokens UI and remote job API. Document reconnection for old integrations.
4. **Delete unused product surfaces and services.** Remove the full chat,
   large overlay, presentation stage, [daily activity loader](../../apps/desktop/src/app/today.tsx),
   agent management and delegation, approval machinery, phone app and transport,
   scheduler and watches. Move shared voice settings first. Remove obsolete
   routes, build targets, schemas and tests alongside their features. Preserve
   existing files and databases. Never replay retired jobs.
5. **Evaluate whole-app control separately.** Prefer named accessibility
   actions when available. Add on-demand screen observation and pointer input
   for visual tasks through a capable harness. GNOME's
   [RemoteDesktop portal](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.RemoteDesktop.html)
   supports clicks and scrolling with pointer access. Its absolute motion
   method uses a screen stream. Keep screen sharing visibly distinct from
   ordinary dictation and provide a voice stop that ends desktop control.
