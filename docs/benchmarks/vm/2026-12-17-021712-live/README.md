# Ghost Desktop VM · 2026-12-17-021712-live

Live TypeSafe Jev, observed effect confirmed in the desktop journal. **9/10** requests passed, 12/13 steps (last time 10/10 requests). Checkout `21f80fea9ea763959b76945a0c68edab43100781`.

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
- Spoken outcomes · fail

[chat](chat.png) [clean](clean.png) [drafts](drafts.png) [final](final.png) [install](install.png) [launcher](launcher.png) [login](login.png) [models](models.png) [threads](threads.png)

## Requests

Times are milliseconds from playback return to the first passing observation, including polling and SSH. A dash means no measured success. Audio buffering and late events can shift a result into a later request. Journal durations measure the action only. The first fixture event can be a partial edit or a focus change. *Ghost said* is the host's Parakeet transcript of the guest's speaker from the end of this request to the end of the next; a release build logs neither what Ghost heard nor what it said. *Last* is [2026-12-17-005934-live](../2026-12-17-005934-live/README.md).

| Request | Result | Last | ms | Ghost said | QEMU | Evidence |
|---|---|---|---:|---|---|---|
| Ghost, desktop mode | pass | pass | 2461 | — | [image](wake.png) | [log](wake.json) |
| Click Save draft | pass | pass | 3515 | — | [image](save.png) | [log](save.json) |
| Write this I'm trying this by voice | pass | pass | 1167 | — | [image](write.png) | [log](write.json) |
| Ghost, stop dictating. | pass | pass | 4210 | — | [image](write_done.png) | [log](write_done.json) |
| Tile this to the left half of the screen | pass | pass | 3745 | — | [image](tile.png) | [log](tile.json) |
| Find all the comments that mention ghost | pass | pass | 9584 | Two places mention ghosts, they're numbers. | [image](find.png) | [log](find.json) |
| Open the calculator | pass | pass | 2388 | — | [image](calculator.png) | [log](calculator.json) |
| Write this down for me. Ghost types every word I say. | pass | pass | 1219 | — | [image](dictate.png) | [log](dictate.json) |
| Then I send it. | pass | pass | 2054 | — | [image](dictate_more.png) | [log](dictate_more.json) |
| Ghost, stop dictating. | pass | pass | 3675 | — | [image](dictate_done.png) | [log](dictate_done.json) |
| Send it | fail | pass | — | I don't have a verified draft to send. I didn't click. | [image](send.png) | [log](send.json) |
| Open the sidebar | pass | pass | 7064 | — | [image](sidebar.png) | [log](sidebar.json) |
| Switch to the thread about release notes | pass | pass | 5889 | I clicked. | [image](switch.png) | [log](switch.json) |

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

**10/19** real-install checks passed. Each effect is read in the VM (a process, a saved file, the stand-in sites' log, QEMU's frame), not from Ghost.

| Request | Result | ms | Ghost said | Expected | QEMU | Evidence |
|---|---|---:|---|---|---|---|
| Open my editor. | fail | — | — | A new Text Editor window | [image](real_editor.png) | [log](real_editor.json) |
| Write this Ghost was here. | pass | 1226 | Request was too long. I didn't do anything. | Nothing saved while dictation is still open | [image](real_line.png) | [log](real_line.json) |
| Ghost, stop dictating. | fail | — | — | Ghost reports the dictated line typed (seen in the saved file next) | [image](real_line_done.png) | [log](real_line_done.json) |
| Save it as notes. | fail | — | I couldn't verify save app. | A file named notes holding “Ghost was here” | [image](real_save_as.png) | [log](real_save_as.json) |
| Close it. | fail | — | — | The editor's window closes | [image](real_close_it.png) | [log](real_close_it.json) |
| Start the terminal. | pass | 2533 | — | A new foot process | [image](real_terminal.png) | [log](real_terminal.json) |
| Type touch hello and press enter. | pass | 7035 | — | The command ran: ~/hello exists | [image](real_run.png) | [log](real_run.json) |
| Close the window. | pass | 2663 | — | The terminal's process ends | [image](real_close_window.png) | [log](real_close_window.json) |
| Open my editor. | fail | — | — | A Text Editor window open (new, or the open one brought forward) | [image](real_editor_again.png) | [log](real_editor_again.json) |
| Write this A second note. | pass | 1144 | I couldn't confirm that it opened. | Nothing saved while dictation is still open | [image](real_line_again.png) | [log](real_line_again.json) |
| Ghost, stop dictating. | pass | 3858 | — | Ghost reports the dictated line typed (seen in the saved file next) | [image](real_line_again_done.png) | [log](real_line_again_done.json) |
| Save and close. | fail | — | I couldn't verify safe. | A new saved file holding “A second note” and the editor closed | [image](real_save_close.png) | [log](real_save_close.json) |
| Open files. | pass | 2631 | — | A new Files window | [image](real_files.png) | [log](real_files.json) |
| Open my browser. | pass | 3898 | — | A new Firefox process | [image](real_browser.png) | [log](real_browser.json) |
| Search for new shoes. | pass | 2507 | — | The stand-in search page served the words new shoes | [image](real_search.png) | [log](real_search.json) |
| Go to the shoe shop. | fail | — | I couldn't confirm that it opened. | The stand-in shoe shop page served (a site named in Ghost's site list) | [image](real_site.png) | [log](real_site.json) |
| Go to shoeshop dot test. | fail | — | I can't see the screen. I didn't click. | The stand-in shoe shop page served (the domain spelled out) | [image](real_site_domain.png) | [log](real_site_domain.json) |
| Show me my applications. | pass | 5069 | — | The application list drawn on screen | [image](real_apps_show.png) | [log](real_apps_show.json) |
| What applications do I have? | fail | — | Page one of one / Advanced network configuration Bluetooth. | The application list drawn on screen (silent unless asked for words) | [image](real_apps_ask.png) | [log](real_apps_ask.json) |

## Stillness

QEMU frames half a second apart with no request in flight. Ghost refuses input when its target changes between its look and the press, so a region that changes on its own matters.

- after-wake: 0 of 5 intervals changed; region nothing
- after-find: 0 of 5 intervals changed; region nothing

## Failure ledger

These are #258 proof requests, with no corresponding Skydive clip scored. Stage labels identify the observed failure boundary. They do not establish root cause.

- **worker attachment** failed during setup or execution. Expected successful completion. See [diagnostics](session.txt).
- **seeing** · “Send it” · Journal recorded send send not_found, unverified (0 ms). No matching fixture result. Ghost said “I don't have a verified draft to send. I didn't click.” · did send send not_found · goal: Exactly one send and matching receipt in the login thread. The request file reads as “Send it.” · [image](send.png) · [log](send.json)

## Workstation limits

Virgl cannot establish native GPU scanout or mixed-scale behavior on two physical monitors. HDA omits room acoustics and the reSpeaker microphone. Automatic login with an ephemeral keyring does not test unlocking the login keyring with a password.
