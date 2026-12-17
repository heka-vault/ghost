# Ghost Desktop VM · 2026-12-17-110805-live

Live TypeSafe Jev, observed effect confirmed in the desktop journal. **10/10** requests passed, 13/13 steps (last time 9/10 requests). Checkout `bb6e8e588b3a5696e79225e9c1920a9acf825a00`.

Ubuntu 26.04 on KVM, 3 vCPUs, 12 GiB. Full Tauri and Ghost Desktop Debian packages. GDM automatic login, transcript wake, Kokoro am_michael through HDA. See [session diagnostics and package hashes](session.txt).

## Stages

- Image · reused clean snapshot, checked on reset
- Packages · reused local artifacts, checked on install
- synthesis · pass
- reset · pass
- install · pass
- fixtures · pass
- configure · pass
- login · pass
- Speech playback and observation · pass
- listen · pass
- worker attachment · fail
- Spoken outcomes · pass

[chat](chat.png) [clean](clean.png) [drafts](drafts.png) [final](final.png) [install](install.png) [launcher](launcher.png) [login](login.png) [models](models.png) [threads](threads.png)

## Requests

Times are milliseconds from playback return to the first passing observation, including polling and SSH. A dash means no measured success. Audio buffering and late events can shift a result into a later request. Journal durations measure the action only. The first fixture event can be a partial edit or a focus change. *Ghost said* is the host's Parakeet transcript of the guest's speaker from the end of this request to the end of the next; a release build logs neither what Ghost heard nor what it said. *Last* is [2026-12-17-021712-live](../2026-12-17-021712-live/README.md).

| Request | Result | Last | ms | Ghost said | QEMU | Evidence |
|---|---|---|---:|---|---|---|
| Ghost, desktop mode | pass | pass | 3524 | — | [image](wake.png) | [log](wake.json) |
| Click Save draft | pass | pass | 4836 | — | [image](save.png) | [log](save.json) |
| Write this I'm trying this by voice | pass | pass | 1174 | — | [image](write.png) | [log](write.json) |
| Ghost, stop dictating. | pass | pass | 3551 | — | [image](write_done.png) | [log](write_done.json) |
| Tile this to the left half of the screen | pass | pass | 3870 | — | [image](tile.png) | [log](tile.json) |
| Find all the comments that mention ghost | pass | pass | 8911 | — | [image](find.png) | [log](find.json) |
| Open the calculator | pass | pass | 2437 | — | [image](calculator.png) | [log](calculator.json) |
| Write this down for me. Ghost types every word I say. | pass | pass | 1206 | — | [image](dictate.png) | [log](dictate.json) |
| Then I send it. | pass | pass | 1294 | — | [image](dictate_more.png) | [log](dictate_more.json) |
| Ghost, stop dictating. | pass | pass | 3843 | — | [image](dictate_done.png) | [log](dictate_done.json) |
| Send it | pass | fail | 7600 | — | [image](send.png) | [log](send.json) |
| Open the sidebar | pass | pass | 2577 | — | [image](sidebar.png) | [log](sidebar.json) |
| Switch to the thread about release notes | pass | pass | 6208 | — | [image](switch.png) | [log](switch.json) |

## Checks

- `ghostd desktop-session-abi`: 2; fd 84 open in ghostd
- session.log `seat: channel retired`: 0
- Ghost said the desktop session isn't available: 0 steps
- Refused with “The screen changed”: 0 of 13 steps

## Real install

- pulls: firefox
- pulls: foot
- pulls: libeditorconfig0
- pulls: gnome-text-editor
- pulls: gnome-calculator
- pulls: nm-connection-editor
- dep: foot 1.25.0-1 ii
- dep: gnome-text-editor 50.1-0ubuntu0.1 ii
- dep: nautilus 1:50.2.2-0ubuntu0.2 ii
- dep: gnome-calculator 1:50.0-1ubuntu1 ii
- dep: firefox 1:1snap1-0ubuntu9.1 ii
- dep: firefox-esr  un
- dep: chromium  un
- dep: chromium-browser  un
- snap: firefox 162.0.1-1

**13/30** real-install checks passed. Each effect is read in the VM (a process, a saved file, the stand-in sites' log, QEMU's frame), not from Ghost.

| Request | Result | ms | Ghost said | Expected | QEMU | Evidence |
|---|---|---:|---|---|---|---|
| Open my editor. | fail | — | — | A new Text Editor window | [image](real_editor.png) | [log](real_editor.json) |
| Write this Ghost was here. | fail | 1163 | — | Nothing saved while dictation is still open | [image](real_line.png) | [log](real_line.json) |
| Ghost, stop dictating. | fail | — | — | Ghost reports the dictated line typed (seen in the saved file next) | [image](real_line_done.png) | [log](real_line_done.json) |
| Save it as notes. | fail | — | — | A file named notes holding “Ghost was here” | [image](real_save_as.png) | [log](real_save_as.json) |
| Close it. | fail | — | — | The editor's window closes | [image](real_close_it.png) | [log](real_close_it.json) |
| Start the terminal. | pass | 2340 | — | A new foot process | [image](real_terminal.png) | [log](real_terminal.json) |
| Type touch hello and press enter. | pass | 7177 | — | The command ran: ~/hello exists | [image](real_run.png) | [log](real_run.json) |
| Close the window. | pass | 2432 | — | The terminal's process ends | [image](real_close_window.png) | [log](real_close_window.json) |
| Open my editor. | fail | — | — | A Text Editor window open (new, or the open one brought forward) | [image](real_editor_again.png) | [log](real_editor_again.json) |
| Write this A second note. | fail | — | — | Nothing saved while dictation is still open | [image](real_line_again.png) | [log](real_line_again.json) |
| Ghost, stop dictating. | fail | — | — | Ghost reports the dictated line typed (seen in the saved file next) | [image](real_line_again_done.png) | [log](real_line_again_done.json) |
| Save and close. | fail | — | — | A new saved file holding “A second note” and the editor closed | [image](real_save_close.png) | [log](real_save_close.json) |
| Open files. | fail | — | — | A new Files window | [image](real_files.png) | [log](real_files.json) |
| Search for new shoes. | pass | 5218 | — | The stand-in search page served the words new shoes, in Chrome started from a fresh profile with no first-run window | [image](real_search.png) | [log](real_search.json) |
| Go to the shoe shop. | fail | — | — | The stand-in shoe shop page served (a site named in Ghost's site list) | [image](real_site.png) | [log](real_site.json) |
| Go to shoeshop dot test. | fail | — | — | The stand-in shoe shop page served (the domain spelled out) | [image](real_site_domain.png) | [log](real_site_domain.json) |
| Open my browser. | pass | 1256 | — | Chrome running (a new window, or the open one brought forward) | [image](real_browser.png) | [log](real_browser.json) |
| Show me my applications. | pass | 7983 | — | The application list drawn on screen | [image](real_apps_show.png) | [log](real_apps_show.json) |
| What applications do I have? | fail | — | — | The application list drawn on screen (silent unless asked for words) | [image](real_apps_ask.png) | [log](real_apps_ask.json) |
| Open my editor. | fail | — | — | A Text Editor window open | [image](real_editor_live.png) | [log](real_editor_live.json) |
| I'm going to write a short note about the heating. | fail | — | — | Nothing typed: the introduction supplies no content | [image](real_draft_intro.png) | [log](real_draft_intro.json) |
| The heating works again and the plumber came on Tuesday. | fail | — | — | The words appear while being said and are in the editor once (QEMU's frames, read by OCR) | [image](real_draft_words.png) | [log](real_draft_words.json) |
| Replace the text with Meet Alex at noon to review the checklist. | pass | — | — | The editor holds “Meet Alex at noon to review the checklist.” once (QEMU's frames, read by OCR) | [image](real_replace.png) | [log](real_replace.json) |
| Save it as heating. | fail | — | — | A file named heating holding the dictated words once | [image](real_draft_save.png) | [log](real_draft_save.json) |
| Make the purple elephant dance on the ceiling. | pass | 2462 | — | Something drawn for the person (an answer, a question or a note) | [image](real_unknown.png) | [log](real_unknown.json) |
| Open files. | not scored | — | — | (Played so that Stop has something to stop; not scored on its own) | [image](real_stop_files.png) | [log](real_stop_files.json) |
| Stop. | pass | 2172 | — | “Stopped” drawn | [image](real_stop.png) | [log](real_stop.json) |
| Hey Ghost. | pass | 1196 | — | Desktop mode stays: no ordinary voice session starts | [image](real_hey.png) | [log](real_hey.json) |
| Open the calculator. | pass | 2442 | — | A new GNOME Calculator process | [image](real_calculator_again.png) | [log](real_calculator_again.json) |
| Open the terminal. | pass | 2386 | — | A new foot process | [image](real_terminal_open.png) | [log](real_terminal_open.json) |
| Show my applications. | pass | 7554 | — | The application list drawn on screen | [image](real_apps_my.png) | [log](real_apps_my.json) |

### What was shown and said

- Steps after which Ghost's speaker said anything: 0
- Chrome's browser process after the search: has --ozone-platform=wayland, --enable-wayland-ime, --wayland-text-input-version=3, --no-first-run; missing none; profile existed before: False; Chrome processes: 15
- Frame after the search (OCR): @ ah Wired 40% GJ Thu 17Dec I'm trying this by voice. / save dratt i @ new shoes -Localsea x + x CG %%_ search.test/?q=new+shoes ba ® Sign in to Chrome? new sho…
- Before “I'm going to write a short note about the heating.” the rig did this, not Ghost: opened by the rig
- “The heating works again and the plumber came on Tuesday.” while being said (OCR): Bah Wired New Document
- … after it settled (OCR): Bah Wired New Document
- “Replace the text with Meet Alex at noon to review the checklist.” while being said (OCR): Bah Wired New Document
- … after it settled (OCR): Bah Wired I'm trying this by voice. + Meet Alex at noon to review Open v t Meet Alex at noon to review the checklist./
- Drawn after “Make the purple elephant dance on the ceiling.” (OCR): Make the purple
- Drawn after “Stop.” (OCR): Stopped + Meet Alex at noon to review © Draft e it as heating. Make the purple elephant dance ⟶ Stopped + Meet Alex at noon to review © Draft
- Drawn after “What applications do I have?” (OCR): 22

## Stillness

QEMU frames half a second apart with no request in flight. Ghost refuses input when its target changes between its look and the press, so a region that changes on its own matters.

- after-wake: 0 of 5 intervals changed; region nothing
- after-find: 1 of 5 intervals changed; region [962, 211, 1275, 277]

## Failure ledger

These are #258 proof requests, with no corresponding Skydive clip scored. Stage labels identify the observed failure boundary. They do not establish root cause.

- **worker attachment** failed during setup or execution. Expected successful completion. See [diagnostics](session.txt).

## Workstation limits

Virgl cannot establish native GPU scanout or mixed-scale behavior on two physical monitors. HDA omits room acoustics and the reSpeaker microphone. Automatic login with an ephemeral keyring does not test unlocking the login keyring with a password.
