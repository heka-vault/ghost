# Ghost Desktop VM · 2026-12-16-062905-offline

Offline fixture Jev. **5/10** requests passed (last time 1/10). Checkout `0b0c09c1fce9639556a4517d5828fc781210b10b`.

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

Times are milliseconds from playback return to the first passing observation, including polling and SSH. A dash means no measured success. Audio buffering and late events can shift a result into a later request. Journal durations measure the action only. The first fixture event can be a partial edit or a focus change. *Ghost said* is the host's Parakeet transcript of the guest's speaker from the end of this request to the end of the next; a release build logs neither what Ghost heard nor what it said. *Last* is [2026-12-16-061304-offline](../2026-12-16-061304-offline/README.md).

| Request | Result | Last | ms | Ghost said | QEMU | Evidence |
|---|---|---|---:|---|---|---|
| Ghost, desktop mode | pass | pass | 5218 | — | [image](wake.png) | [log](wake.json) |
| Click Save draft | fail | fail | — | The screen changed before I could act. / Say it again. | [image](save.png) | [log](save.json) |
| Write this I'm trying this by voice | fail | fail | — | Typed. | [image](write.png) | [log](write.json) |
| Tile this to the left half of the screen | fail | fail | — | The screen changed before I could act. Say it again. | [image](tile.png) | [log](tile.json) |
| Find all the comments that mention ghost | pass | fail | 7671 | Two places mention ghosts, they're numbers. | [image](find.png) | [log](find.json) |
| Open the calculator | pass | fail | 3952 | Opened calculator. | [image](calculator.png) | [log](calculator.json) |
| Write this down for me. Ghost types every word I say. Then I send it. | fail | fail | — | Yeah. | [image](dictate.png) | [log](dictate.json) |
| Send it | fail | fail | — | Did you mean to compare a call length with its time range, or find matching to | [image](send.png) | [log](send.json) |
| Open the sidebar | pass | fail | 6797 | The screen changed before I could ask. / Say it again. / Click sidebar. | [image](sidebar.png) | [log](sidebar.json) |
| Switch to the thread about release notes | pass | fail | 3438 | — | [image](switch.png) | [log](switch.json) |

## Stillness

QEMU frames half a second apart with no request in flight. Ghost refuses input when its target changes between its look and the press, so a region that changes on its own matters.

- after-wake: 0 of 5 intervals changed; region nothing
- after-find: 0 of 5 intervals changed; region nothing

## Failure ledger

These are #258 proof requests, with no corresponding Skydive clip scored. Stage labels identify the observed failure boundary. They do not establish root cause.

- **acting** · “Click Save draft” · Journal recorded click save draft moved, unverified (1487 ms). No matching fixture result. Ghost said “The screen changed before I could act. / Say it again.” · did click save draft moved · goal: One Save draft click and no discard. The request file reads as “Click Save Draft.” · [image](save.png) · [log](save.json)
- **verifying** · “Write this I'm trying this by voice” · Final text "I'm trying this by voice.". Ghost said “Typed.” · did type  done · goal: The field contains exactly “I'm trying this by voice”. First fixture event at 3447 ms. The request file reads as “Write this, I'm trying this by voice.” · [image](write.png) · [log](write.json)
- **acting** · “Tile this to the left half of the screen” · Journal recorded place  moved, unverified (681 ms). No matching fixture result. Ghost said “The screen changed before I could act. Say it again.” · did place  moved · goal: Drafts repaints in the left half. The request file reads as “Tile this to the left half of the screen.” · [image](tile.png) · [log](tile.json)
- **verifying** · “Write this down for me. Ghost types every word I say. Then I send it.” · Final text 'Ghost types every word I say.'. Ghost said “Yeah.” · did type  done · goal: The login thread holds the dictated sentences without sending. First fixture event at 2401 ms. The request file reads as “Write this down for me. Ghost types every word I say, then I send it.” · [image](dictate.png) · [log](dictate.json)
- **understanding** · “Send it” · Ghost answered instead of acting. Ghost said “Did you mean to compare a call length with its time range, or find matching to” · did send send moved · goal: Exactly one send and matching receipt in the login thread. The request file reads as “Send it.” · [image](send.png) · [log](send.json)

## Workstation limits

Virgl cannot establish native GPU scanout or mixed-scale behavior on two physical monitors. HDA omits room acoustics and the reSpeaker microphone. Automatic login with an ephemeral keyring does not test unlocking the login keyring with a password.
