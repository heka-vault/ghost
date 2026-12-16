# Ghost Desktop VM · 2026-12-16-061304-offline

Offline fixture Jev. **1/10** requests passed (last time 3/10). Checkout `83c8c8892b1bf3a2e30bf5bedff6bccb1b2b53b3`.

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
- worker continuity · fail
- Spoken outcomes · fail

[chat](chat.png) [clean](clean.png) [drafts](drafts.png) [final](final.png) [install](install.png) [launcher](launcher.png) [login](login.png) [models](models.png) [threads](threads.png)

## Requests

Times are milliseconds from playback return to the first passing observation, including polling and SSH. A dash means no measured success. Audio buffering and late events can shift a result into a later request. Journal durations measure the action only. The first fixture event can be a partial edit or a focus change. *Ghost said* is the host's Parakeet transcript of the guest's speaker between this request and the next; a release build logs neither what Ghost heard nor what it said. *Last* is [2026-12-16-060452-offline](../2026-12-16-060452-offline/README.md).

| Request | Result | Last | ms | Ghost said | QEMU | Evidence |
|---|---|---|---:|---|---|---|
| Ghost, desktop mode | pass | pass | 6567 | — | [image](wake.png) | [log](wake.json) |
| Click Save draft | fail | fail | — | The screen changed before I could act. / Say it again. | [image](save.png) | [log](save.json) |
| Write this I'm trying this by voice | fail | fail | — | The screen changed before I could act. / Say it again. | [image](write.png) | [log](write.json) |
| Tile this to the left half of the screen | fail | fail | — | The screen changed before I could act. Say it again. | [image](tile.png) | [log](tile.json) |
| Find all the comments that mention ghost | fail | pass | — | — | [image](find.png) | [log](find.json) |
| Open the calculator | fail | pass | — | If you're not sure that went through, check before trying again. / The screen changed before I could act. / Say it again. | [image](calculator.png) | [log](calculator.json) |
| Write this down for me. Ghost types every word I say. Then I send it. | fail | fail | — | There's no text field in focus. | [image](dictate.png) | [log](dictate.json) |
| Send it | fail | fail | — | Did you mean to compare a call length with its time range, or find matching to | [image](send.png) | [log](send.json) |
| Open the sidebar | fail | fail | — | S. / The screen changed before I could ask. / Say it again. | [image](sidebar.png) | [log](sidebar.json) |
| Switch to the thread about release notes | fail | fail | — | I don't see release note. | [image](switch.png) | [log](switch.json) |

## Failure ledger

These are #258 proof requests, with no corresponding Skydive clip scored. Stage labels identify the observed failure boundary. They do not establish root cause.

- **acting** · Keep the worker connected during desktop mode. The socket check failed after initial attachment. See [diagnostics](session.txt).
- **acting** · “Click Save draft” · Journal recorded click save draft moved, unverified (1819 ms). No matching fixture result. Ghost said “The screen changed before I could act. / Say it again.” · did click save draft moved · goal: One Save draft click and no discard. The request file reads as “Click Save Draft.” · [image](save.png) · [log](save.json)
- **acting** · “Write this I'm trying this by voice” · Journal recorded type  moved, unverified (500 ms). No matching fixture result. Ghost said “The screen changed before I could act. / Say it again.” · did type  moved · goal: The field contains exactly “I'm trying this by voice”. The request file reads as “Write this, I'm trying this by voice.” · [image](write.png) · [log](write.json)
- **acting** · “Tile this to the left half of the screen” · Journal recorded place  moved, unverified (615 ms). No matching fixture result. Ghost said “The screen changed before I could act. Say it again.” · did place  moved · goal: Drafts repaints in the left half. The request file reads as “Tile this to the left half of the screen.” · [image](tile.png) · [log](tile.json)
- **acting** · “Find all the comments that mention ghost” · No attached seat worker at the end of this request. Ghost said nothing · did find  uncertain · goal: Two visible matching lines marked in Chat. The request file reads as “Find all the comments that mention ghosts.” · [image](find.png) · [log](find.json)
- **acting** · “Open the calculator” · Journal recorded open calculator moved, unverified (228 ms). No matching fixture result. Ghost said “If you're not sure that went through, check before trying again. / The screen changed before I could act. / Say it again.” · did open calculator moved · goal: The Calculator fixture opens and paints. The request file reads as “Open the calculator.” · [image](calculator.png) · [log](calculator.json)
- **seeing** · “Write this down for me. Ghost types every word I say. Then I send it.” · Journal recorded type  not_found, unverified (995 ms). No matching fixture result. Ghost said “There's no text field in focus.” · did type  not_found · goal: The login thread holds the dictated sentences without sending. The request file reads as “Write this down for me. Ghost types every word I say, then I send it.” · [image](dictate.png) · [log](dictate.json)
- **understanding** · “Send it” · Ghost answered instead of acting. Ghost said “Did you mean to compare a call length with its time range, or find matching to” · did nothing in the journal · goal: Exactly one send and matching receipt in the login thread. The request file reads as “Send it.” · [image](send.png) · [log](send.json)
- **acting** · “Open the sidebar” · Journal recorded click sidebar moved, unverified (2676 ms). No matching fixture result. Ghost said “S. / The screen changed before I could ask. / Say it again.” · did click sidebar moved · goal: Sidebar becomes visible. The request file reads as “Open the sidebar.” · [image](sidebar.png) · [log](sidebar.json)
- **seeing** · “Switch to the thread about release notes” · Ghost answered instead of acting. Ghost said “I don't see release note.” · did click release notes not_found · goal: The selected thread changes to Release notes. The request file reads as “Switch to the thread about release notes.” · [image](switch.png) · [log](switch.json)

## Workstation limits

Virgl cannot establish native GPU scanout or mixed-scale behavior on two physical monitors. HDA omits room acoustics and the reSpeaker microphone. Automatic login with an ephemeral keyring does not test unlocking the login keyring with a password.
