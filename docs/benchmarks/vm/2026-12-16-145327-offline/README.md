# Ghost Desktop VM · 2026-12-16-145327-offline

Offline fixture Jev. **0/10** requests passed, 0/13 steps (last time 9/10 requests). Checkout `e8b697f306a72abcd03127e56478590e05a0a1d7`.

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
- fixture Jev · fail
- worker attachment · fail
- Spoken outcomes · fail

[chat](chat.png) [clean](clean.png) [drafts](drafts.png) [final](final.png) [install](install.png) [launcher](launcher.png) [login](login.png) [models](models.png) [threads](threads.png)

## Requests

Times are milliseconds from playback return to the first passing observation, including polling and SSH. A dash means no measured success. Audio buffering and late events can shift a result into a later request. Journal durations measure the action only. The first fixture event can be a partial edit or a focus change. *Ghost said* is the host's Parakeet transcript of the guest's speaker from the end of this request to the end of the next; a release build logs neither what Ghost heard nor what it said. *Last* is [2026-12-16-144400-offline](../2026-12-16-144400-offline/README.md).

| Request | Result | Last | ms | Ghost said | QEMU | Evidence |
|---|---|---|---:|---|---|---|
| Ghost, desktop mode | fail | pass | — | — | [image](wake.png) | [log](wake.json) |
| Click Save draft | fail | pass | — | — | [image](save.png) | [log](save.json) |
| Write this I'm trying this by voice | fail | pass | — | — | [image](write.png) | [log](write.json) |
| Ghost, stop dictating. | fail | pass | — | The model provider refused Ghost's key. / Check the model connection and settings. | [image](write_done.png) | [log](write_done.json) |
| Tile this to the left half of the screen | fail | fail | — | The model provider refused Ghost's key. / Check the model connection and settings. | [image](tile.png) | [log](tile.json) |
| Find all the comments that mention ghost | fail | pass | — | The model provider refused Ghost's key. / Check the model connection in settings. | [image](find.png) | [log](find.json) |
| Open the calculator | fail | pass | — | The model provider refused Ghost's key. / Check the model connection and settings. | [image](calculator.png) | [log](calculator.json) |
| Write this down for me. Ghost types every word I say. | fail | pass | — | The model provider refused Ghost's key. | [image](dictate.png) | [log](dictate.json) |
| Then I send it. | fail | pass | — | Check the model connection in settings. / Model provider refused ghosts. / Check the model connection in settings. | [image](dictate_more.png) | [log](dictate_more.json) |
| Ghost, stop dictating. | fail | pass | — | The model provider refused Ghost's key. / Check the model connection in ZX. | [image](dictate_done.png) | [log](dictate_done.json) |
| Send it | fail | pass | — | The model provider refused Ghost's key. / Check the model connection and settings. | [image](send.png) | [log](send.json) |
| Open the sidebar | fail | pass | — | The model provider refused ghosts. / Check the model connection in settings. | [image](sidebar.png) | [log](sidebar.json) |
| Switch to the thread about release notes | fail | pass | — | Model provider refused ghosts. / Check the model connection in settings. | [image](switch.png) | [log](switch.json) |

## Checks

- `ghostd desktop-session-abi`: 2; fd 84 open in ghostd
- session.log `seat: channel retired`: 0
- Ghost said the desktop session isn't available: 0 steps
- Refused with “The screen changed”: 0 of 13 steps

## Stillness

QEMU frames half a second apart with no request in flight. Ghost refuses input when its target changes between its look and the press, so a region that changes on its own matters.

- after-wake: 0 of 5 intervals changed; region nothing
- after-find: 0 of 5 intervals changed; region nothing

## Failure ledger

These are #258 proof requests, with no corresponding Skydive clip scored. Stage labels identify the observed failure boundary. They do not establish root cause.

- **fixture Jev** failed during setup or execution. Expected successful completion. See [diagnostics](session.txt).
- **worker attachment** failed during setup or execution. Expected successful completion. See [diagnostics](session.txt).
- **hearing** · “Ghost, desktop mode” · No confirmed worker connection and screen read after wake. Ghost said nothing · did nothing in the journal · goal: A seat worker shares the daemon's two compositor sockets. The request file reads as “Ghost Desktop Mode.” · [image](wake.png) · [log](wake.json)
- **acting** · “Click Save draft” · No attached seat worker at the end of this request. Ghost said nothing · did nothing in the journal · goal: One Save draft click and no discard. The request file reads as “Click Save Draft.” · [image](save.png) · [log](save.json)
- **acting** · “Write this I'm trying this by voice” · No attached seat worker at the end of this request. Ghost said nothing · did nothing in the journal · goal: No insert yet while dictation is still open. The request file reads as “Write this, I'm trying this by voice.” · [image](write.png) · [log](write.json)
- **acting** · “Ghost, stop dictating.” · No attached seat worker at the end of this request. Ghost said “The model provider refused Ghost's key. / Check the model connection and settings.” · did nothing in the journal · goal: The field contains exactly “I'm trying this by voice.” after Ghost, stop dictating.. The request file reads as “Ghost stop dictating.” · [image](write_done.png) · [log](write_done.json)
- **acting** · “Tile this to the left half of the screen” · No attached seat worker at the end of this request. Ghost said “The model provider refused Ghost's key. / Check the model connection and settings.” · did nothing in the journal · goal: Drafts repaints in the left half. The request file reads as “Tile this to the left half of the screen.” · [image](tile.png) · [log](tile.json)
- **acting** · “Find all the comments that mention ghost” · No attached seat worker at the end of this request. Ghost said “The model provider refused Ghost's key. / Check the model connection in settings.” · did nothing in the journal · goal: Two visible matching lines marked in Chat. The request file reads as “Find all the comments that mention ghosts.” · [image](find.png) · [log](find.json)
- **acting** · “Open the calculator” · No attached seat worker at the end of this request. Ghost said “The model provider refused Ghost's key. / Check the model connection and settings.” · did nothing in the journal · goal: The Calculator fixture opens and paints. The request file reads as “Open the calculator.” · [image](calculator.png) · [log](calculator.json)
- **acting** · “Write this down for me. Ghost types every word I say.” · No attached seat worker at the end of this request. Ghost said “The model provider refused Ghost's key.” · did nothing in the journal · goal: No input yet while dictation is still open. The request file reads as “Write this down for me. Ghost types every word I say.” · [image](dictate.png) · [log](dictate.json)
- **acting** · “Then I send it.” · No attached seat worker at the end of this request. Ghost said “Check the model connection in settings. / Model provider refused ghosts. / Check the model connection in settings.” · did nothing in the journal · goal: Still no input; the second sentence is dictated text, never a command. The request file reads as “Then I send it.” · [image](dictate_more.png) · [log](dictate_more.json)
- **acting** · “Ghost, stop dictating.” · No attached seat worker at the end of this request. Ghost said “The model provider refused Ghost's key. / Check the model connection in ZX.” · did nothing in the journal · goal: Exactly one insert in the login thread holding “Ghost types every word I say. Then I send it.”, without sending. The request file reads as “Ghost stop dictating.” · [image](dictate_done.png) · [log](dictate_done.json)
- **acting** · “Send it” · No attached seat worker at the end of this request. Ghost said “The model provider refused Ghost's key. / Check the model connection and settings.” · did nothing in the journal · goal: Exactly one send and matching receipt in the login thread. The request file reads as “Send it.” · [image](send.png) · [log](send.json)
- **acting** · “Open the sidebar” · No attached seat worker at the end of this request. Ghost said “The model provider refused ghosts. / Check the model connection in settings.” · did nothing in the journal · goal: Sidebar becomes visible. The request file reads as “Open the sidebar.” · [image](sidebar.png) · [log](sidebar.json)
- **acting** · “Switch to the thread about release notes” · No attached seat worker at the end of this request. Ghost said “Model provider refused ghosts. / Check the model connection in settings.” · did nothing in the journal · goal: The selected thread changes to Release notes. The request file reads as “Switch to the thread about release notes.” · [image](switch.png) · [log](switch.json)

## Workstation limits

Virgl cannot establish native GPU scanout or mixed-scale behavior on two physical monitors. HDA omits room acoustics and the reSpeaker microphone. Automatic login with an ephemeral keyring does not test unlocking the login keyring with a password.
