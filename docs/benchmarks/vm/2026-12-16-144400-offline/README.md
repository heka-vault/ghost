# Ghost Desktop VM · 2026-12-16-144400-offline

Offline fixture Jev. **9/10** requests passed, 12/13 steps (last time 5/10 requests). Checkout `e8b697f306a72abcd03127e56478590e05a0a1d7`.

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
- Spoken outcomes · fail

[chat](chat.png) [clean](clean.png) [drafts](drafts.png) [final](final.png) [install](install.png) [launcher](launcher.png) [login](login.png) [models](models.png) [threads](threads.png)

## Requests

Times are milliseconds from playback return to the first passing observation, including polling and SSH. A dash means no measured success. Audio buffering and late events can shift a result into a later request. Journal durations measure the action only. The first fixture event can be a partial edit or a focus change. *Ghost said* is the host's Parakeet transcript of the guest's speaker from the end of this request to the end of the next; a release build logs neither what Ghost heard nor what it said. *Last* is [2026-12-16-062905-offline](../2026-12-16-062905-offline/README.md).

| Request | Result | Last | ms | Ghost said | QEMU | Evidence |
|---|---|---|---:|---|---|---|
| Ghost, desktop mode | pass | pass | 8463 | — | [image](wake.png) | [log](wake.json) |
| Click Save draft | pass | fail | 7742 | — | [image](save.png) | [log](save.json) |
| Write this I'm trying this by voice | pass | fail | 1934 | — | [image](write.png) | [log](write.json) |
| Ghost, stop dictating. | pass | — | 4053 | — | [image](write_done.png) | [log](write_done.json) |
| Tile this to the left half of the screen | fail | fail | — | I asked for that, but the window didn't end up there. | [image](tile.png) | [log](tile.json) |
| Find all the comments that mention ghost | pass | pass | 10164 | Two places mention ghosts, they're numbered | [image](find.png) | [log](find.json) |
| Open the calculator | pass | pass | 9115 | — | [image](calculator.png) | [log](calculator.json) |
| Write this down for me. Ghost types every word I say. | pass | fail | 1286 | — | [image](dictate.png) | [log](dictate.json) |
| Then I send it. | pass | — | 1672 | — | [image](dictate_more.png) | [log](dictate_more.json) |
| Ghost, stop dictating. | pass | — | 3637 | — | [image](dictate_done.png) | [log](dictate_done.json) |
| Send it | pass | fail | 6000 | — | [image](send.png) | [log](send.json) |
| Open the sidebar | pass | pass | 7644 | — | [image](sidebar.png) | [log](sidebar.json) |
| Switch to the thread about release notes | pass | pass | 3882 | — | [image](switch.png) | [log](switch.json) |

## Checks

- `ghostd desktop-session-abi`: 2; fd 84 open in ghostd
- session.log `seat: channel retired`: 0
- Ghost said the desktop session isn't available: 0 steps
- Refused with “The screen changed”: 0 of 13 steps

## Stillness

QEMU frames half a second apart with no request in flight. Ghost refuses input when its target changes between its look and the press, so a region that changes on its own matters.

- after-wake: 0 of 5 intervals changed; region nothing
- after-find: 1 of 5 intervals changed; region [1217, 16, 1225, 26]

## Failure ledger

These are #258 proof requests, with no corresponding Skydive clip scored. Stage labels identify the observed failure boundary. They do not establish root cause.

- **verifying** · “Tile this to the left half of the screen” · Drafts repainted at [640, 758], scene check did not agree. Ghost said “I asked for that, but the window didn't end up there.” · did try place  uncertain; place  unchanged · goal: Drafts repaints in the left half. First fixture event at 7303 ms. The request file reads as “Tile this to the left half of the screen.” · [image](tile.png) · [log](tile.json)

## Workstation limits

Virgl cannot establish native GPU scanout or mixed-scale behavior on two physical monitors. HDA omits room acoustics and the reSpeaker microphone. Automatic login with an ephemeral keyring does not test unlocking the login keyring with a password.
