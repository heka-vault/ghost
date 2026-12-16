# Ghost Desktop VM · 2026-12-16-152244-live

Live TypeSafe Jev, observed effect confirmed in the desktop journal. **10/10** requests passed, 13/13 steps (last time 10/10 requests). Checkout `e8b697f306a72abcd03127e56478590e05a0a1d7`.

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
- worker attachment · pass
- worker continuity · pass
- Spoken outcomes · pass

[chat](chat.png) [clean](clean.png) [drafts](drafts.png) [final](final.png) [install](install.png) [launcher](launcher.png) [login](login.png) [models](models.png) [threads](threads.png)

## Requests

Times are milliseconds from playback return to the first passing observation, including polling and SSH. A dash means no measured success. Audio buffering and late events can shift a result into a later request. Journal durations measure the action only. The first fixture event can be a partial edit or a focus change. *Ghost said* is the host's Parakeet transcript of the guest's speaker from the end of this request to the end of the next; a release build logs neither what Ghost heard nor what it said. *Last* is [2026-12-16-151545-live](../2026-12-16-151545-live/README.md).

| Request | Result | Last | ms | Ghost said | QEMU | Evidence |
|---|---|---|---:|---|---|---|
| Ghost, desktop mode | pass | pass | 4578 | — | [image](wake.png) | [log](wake.json) |
| Click Save draft | pass | pass | 2212 | — | [image](save.png) | [log](save.json) |
| Write this I'm trying this by voice | pass | pass | 1191 | I clicked save draft once, I couldn't confirm the result. | [image](write.png) | [log](write.json) |
| Ghost, stop dictating. | pass | pass | 3817 | — | [image](write_done.png) | [log](write_done.json) |
| Tile this to the left half of the screen | pass | pass | 6932 | — | [image](tile.png) | [log](tile.json) |
| Find all the comments that mention ghost | pass | pass | 8731 | Two places mention ghosts, their number. | [image](find.png) | [log](find.json) |
| Open the calculator | pass | pass | 3523 | — | [image](calculator.png) | [log](calculator.json) |
| Write this down for me. Ghost types every word I say. | pass | pass | 1264 | — | [image](dictate.png) | [log](dictate.json) |
| Then I send it. | pass | pass | 1275 | — | [image](dictate_more.png) | [log](dictate_more.json) |
| Ghost, stop dictating. | pass | pass | 4934 | — | [image](dictate_done.png) | [log](dictate_done.json) |
| Send it | pass | pass | 8196 | — | [image](send.png) | [log](send.json) |
| Open the sidebar | pass | pass | 3635 | — | [image](sidebar.png) | [log](sidebar.json) |
| Switch to the thread about release notes | pass | pass | 3772 | — | [image](switch.png) | [log](switch.json) |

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

No failed steps.

## Workstation limits

Virgl cannot establish native GPU scanout or mixed-scale behavior on two physical monitors. HDA omits room acoustics and the reSpeaker microphone. Automatic login with an ephemeral keyring does not test unlocking the login keyring with a password.
