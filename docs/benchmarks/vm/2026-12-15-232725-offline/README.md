# Ghost Desktop VM · 2026-12-15-232725-offline

Offline fixture Jev. **4/10** requests passed. Checkout `93a31872dd6f9f5ed31e3381d72197c75df36dc4`.

Ubuntu 26.04 on KVM, 3 vCPUs, 12 GiB. Full Tauri and Ghost Desktop Debian packages. GDM automatic login, transcript wake, Kokoro am_michael through HDA. See [session diagnostics and package hashes](session.txt).

## Stages

- Packages · reused local artifacts, checked on install
- create · pass
- synthesis · pass
- reset · pass
- install · pass
- fixtures · pass
- configure · pass
- login · pass
- Speech playback and observation · pass
- worker attachment · pass
- worker continuity · fail
- Spoken outcomes · fail

[chat](chat.png) [clean](clean.png) [drafts](drafts.png) [final](final.png) [install](install.png) [launcher](launcher.png) [login](login.png) [models](models.png) [threads](threads.png)

## Requests

Times are milliseconds from playback return to the first passing observation, including polling and SSH. A dash means no measured success. Audio buffering and late events can shift a result into a later request. Journal durations measure the action only. The first fixture event can be a partial edit or a focus change.

| Request | Result | ms | QEMU | Evidence |
|---|---|---:|---|---|
| Ghost, desktop mode | pass | 7512 | [image](wake.png) | [log](wake.json) |
| Click Save draft | fail | — | [image](save.png) | [log](save.json) |
| Write this I'm trying this by voice | fail | — | [image](write.png) | [log](write.json) |
| Tile this to the left half of the screen | pass | 3421 | [image](tile.png) | [log](tile.json) |
| Find all the comments that mention ghost | pass | 6791 | [image](find.png) | [log](find.json) |
| Open the calculator | pass | 3451 | [image](calculator.png) | [log](calculator.json) |
| Write this down for me. Ghost types every word I say. Then I send it. | fail | — | [image](dictate.png) | [log](dictate.json) |
| Send it | fail | — | [image](send.png) | [log](send.json) |
| Open the sidebar | fail | — | [image](sidebar.png) | [log](sidebar.json) |
| Switch to the thread about release notes | fail | — | [image](switch.png) | [log](switch.json) |

## Failure ledger

These are #258 proof requests, with no corresponding Skydive clip scored. Stage labels identify the observed failure boundary. They do not establish root cause.

- **seeing** · “Click Save draft” · Journal recorded click save draft not_found, unverified (37 ms). No matching fixture result. Goal — One Save draft click and no discard. [image](save.png) · [log](save.json)
- **verifying** · “Write this I'm trying this by voice” · Final text "I'm trying this by voice.". Goal — The field contains exactly “I'm trying this by voice”. First fixture event at 3420 ms. [image](write.png) · [log](write.json)
- **verifying** · “Write this down for me. Ghost types every word I say. Then I send it.” · Final text 'Ghost types every word I say.'. Goal — The login thread holds the dictated sentences without sending. First fixture event at 2254 ms. [image](dictate.png) · [log](dictate.json)
- **verifying** · “Send it” · No send or receipt arrived during the observation window. Goal — Exactly one send and matching receipt in the login thread. [image](send.png) · [log](send.json)
- **acting** · “Open the sidebar” · No attached seat worker at the end of this request. Goal — Sidebar becomes visible. [image](sidebar.png) · [log](sidebar.json)
- **acting** · “Switch to the thread about release notes” · No attached seat worker at the end of this request. Goal — The selected thread changes to Release notes. [image](switch.png) · [log](switch.json)

## Workstation limits

Virgl cannot establish native GPU scanout or mixed-scale behavior on two physical monitors. HDA omits room acoustics and the reSpeaker microphone. Automatic login with an ephemeral keyring does not test unlocking the login keyring with a password.

## Review

The first-use path recreated the clean VM from the cached verified
image, using the existing release packages and model files. Playback
peaked at −13.4 dB. The worker was attached after wake. During the
sidebar and thread-switch requests the daemon logged
`seat: channel retired` and the shared socket check failed. The desktop
remained visible. This is an action-path failure. The cause of the
retirements is unknown. Stage labels above were corrected after reviewing
the [sidebar](sidebar.json) and [thread-switch](switch.json) logs.

**Seeing** · “Open the calculator” opened its window. The two search
markers should have cleared when Chat lost focus. They persisted over
[Calculator](calculator.png) and [Threads](threads.png).
