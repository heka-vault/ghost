# Ghost Desktop VM · 2026-12-16-062100-live

Live TypeSafe Jev requested. **0/10** requests passed (last time 4/10). Checkout `17489ac7442abff1dc4aab2eb493fa514a6fb351`.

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

Times are milliseconds from playback return to the first passing observation, including polling and SSH. A dash means no measured success. Audio buffering and late events can shift a result into a later request. Journal durations measure the action only. The first fixture event can be a partial edit or a focus change. *Ghost said* is the host's Parakeet transcript of the guest's speaker from the end of this request to the end of the next; a release build logs neither what Ghost heard nor what it said. *Last* is [2026-12-15-232124-live](../2026-12-15-232124-live/README.md).

| Request | Result | Last | ms | Ghost said | QEMU | Evidence |
|---|---|---|---:|---|---|---|
| Ghost, desktop mode | fail | pass | 5758 | — | [image](wake.png) | [log](wake.json) |
| Click Save draft | fail | fail | — | I can't see the screen right now. | [image](save.png) | [log](save.json) |
| Write this I'm trying this by voice | fail | fail | — | The desktop session isn't available. | [image](write.png) | [log](write.json) |
| Tile this to the left half of the screen | fail | pass | — | The desktop session isn't available. | [image](tile.png) | [log](tile.json) |
| Find all the comments that mention ghost | fail | pass | — | The desktop session isn't available. | [image](find.png) | [log](find.json) |
| Open the calculator | fail | pass | — | The desktop session isn't available. | [image](calculator.png) | [log](calculator.json) |
| Write this down for me. Ghost types every word I say. Then I send it. | fail | fail | — | The desktop session isn't available. | [image](dictate.png) | [log](dictate.json) |
| Send it | fail | fail | — | Did you mean to send a reply to a person, or compare a call length with its time range? / I can't see the screen right now. | [image](send.png) | [log](send.json) |
| Open the sidebar | fail | fail | — | I can't see the screen right now. | [image](sidebar.png) | [log](sidebar.json) |
| Switch to the thread about release notes | fail | fail | — | I can't see the screen right now. | [image](switch.png) | [log](switch.json) |

## Stillness

QEMU frames half a second apart with no request in flight. Ghost refuses input when its target changes between its look and the press, so a region that changes on its own matters.

- after-wake: 0 of 5 intervals changed; region nothing
- after-find: 0 of 5 intervals changed; region nothing

## Failure ledger

These are #258 proof requests, with no corresponding Skydive clip scored. Stage labels identify the observed failure boundary. They do not establish root cause.

- **worker attachment** failed during setup or execution. Expected successful completion. See [diagnostics](session.txt).
- **hearing** · “Ghost, desktop mode” · No confirmed worker connection and screen read after wake. Ghost said nothing · did nothing in the journal · goal: A seat worker shares the daemon's two compositor sockets. The request file reads as “Ghost Desktop Mode.” · [image](wake.png) · [log](wake.json)
- **seeing** · “Click Save draft” · Ghost answered instead of acting (seat worker not attached at the end). Ghost said “I can't see the screen right now.” · did nothing in the journal · goal: One Save draft click and no discard. The request file reads as “Click Save Draft.” · [image](save.png) · [log](save.json)
- **acting** · “Write this I'm trying this by voice” · No attached seat worker at the end of this request. Ghost said “The desktop session isn't available.” · did type  blocked · goal: The field contains exactly “I'm trying this by voice”. The request file reads as “Write this, I'm trying this by voice.” · [image](write.png) · [log](write.json)
- **acting** · “Tile this to the left half of the screen” · No attached seat worker at the end of this request. Ghost said “The desktop session isn't available.” · did place  blocked · goal: Drafts repaints in the left half. The request file reads as “Tile this to the left half of the screen.” · [image](tile.png) · [log](tile.json)
- **acting** · “Find all the comments that mention ghost” · No attached seat worker at the end of this request. Ghost said “The desktop session isn't available.” · did find  blocked · goal: Two visible matching lines marked in Chat. The request file reads as “Find all the comments that mention ghosts.” · [image](find.png) · [log](find.json)
- **acting** · “Open the calculator” · No attached seat worker at the end of this request. Ghost said “The desktop session isn't available.” · did open calculator blocked · goal: The Calculator fixture opens and paints. The request file reads as “Open the calculator.” · [image](calculator.png) · [log](calculator.json)
- **acting** · “Write this down for me. Ghost types every word I say. Then I send it.” · No attached seat worker at the end of this request. Ghost said “The desktop session isn't available.” · did type  blocked · goal: The login thread holds the dictated sentences without sending. The request file reads as “Write this down for me. Ghost types every word I say, then I send it.” · [image](dictate.png) · [log](dictate.json)
- **understanding** · “Send it” · Ghost answered instead of acting (seat worker not attached at the end). Ghost said “Did you mean to send a reply to a person, or compare a call length with its time range? / I can't see the screen right now.” · did nothing in the journal · goal: Exactly one send and matching receipt in the login thread. The request file reads as “Send it.” · [image](send.png) · [log](send.json)
- **seeing** · “Open the sidebar” · Ghost answered instead of acting (seat worker not attached at the end). Ghost said “I can't see the screen right now.” · did nothing in the journal · goal: Sidebar becomes visible. The request file reads as “Open the sidebar.” · [image](sidebar.png) · [log](sidebar.json)
- **seeing** · “Switch to the thread about release notes” · Ghost answered instead of acting (seat worker not attached at the end). Ghost said “I can't see the screen right now.” · did nothing in the journal · goal: The selected thread changes to Release notes. The request file reads as “Switch to the thread about release notes.” · [image](switch.png) · [log](switch.json)

## Workstation limits

Virgl cannot establish native GPU scanout or mixed-scale behavior on two physical monitors. HDA omits room acoustics and the reSpeaker microphone. Automatic login with an ephemeral keyring does not test unlocking the login keyring with a password.
