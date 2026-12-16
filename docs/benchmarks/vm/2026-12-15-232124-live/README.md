# Ghost Desktop VM · 2026-12-15-232124-live

Live TypeSafe Jev, observed effect confirmed in the desktop journal. **4/10** requests passed. Checkout `abc8d7bf3ea6bcca52d40a10f751fb7c7d9526c2`.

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
- seat worker · pass
- Spoken outcomes · fail

[chat](chat.png) [clean](clean.png) [drafts](drafts.png) [final](final.png) [install](install.png) [launcher](launcher.png) [login](login.png) [models](models.png) [threads](threads.png)

## Requests

Times are milliseconds from playback return to the first passing observation, including polling and SSH. A dash means no measured success. Audio buffering and late events can shift a result into a later request. Journal durations measure the action only. The first fixture event can be a partial edit or a focus change.

| Request | Result | ms | QEMU | Evidence |
|---|---|---:|---|---|
| Ghost, desktop mode | pass | 9727 | [image](wake.png) | [log](wake.json) |
| Click Save draft | fail | — | [image](save.png) | [log](save.json) |
| Write this I'm trying this by voice | fail | — | [image](write.png) | [log](write.json) |
| Tile this to the left half of the screen | pass | 3428 | [image](tile.png) | [log](tile.json) |
| Find all the comments that mention ghost | pass | 7635 | [image](find.png) | [log](find.json) |
| Open the calculator | pass | 3391 | [image](calculator.png) | [log](calculator.json) |
| Write this down for me. Ghost types every word I say. Then I send it. | fail | — | [image](dictate.png) | [log](dictate.json) |
| Send it | fail | — | [image](send.png) | [log](send.json) |
| Open the sidebar | fail | — | [image](sidebar.png) | [log](sidebar.json) |
| Switch to the thread about release notes | fail | — | [image](switch.png) | [log](switch.json) |

## Failure ledger

These are #258 proof requests, with no corresponding Skydive clip scored. Stage labels identify the observed failure boundary. They do not establish root cause.

- **seeing** · “Click Save draft” · Journal recorded click save draft not_found, unverified (72 ms). No matching fixture result. Goal — One Save draft click and no discard. [image](save.png) · [log](save.json)
- **verifying** · “Write this I'm trying this by voice” · Final text "I'm trying this by voice.". Goal — The field contains exactly “I'm trying this by voice”. First fixture event at 2369 ms. [image](write.png) · [log](write.json)
- **verifying** · “Write this down for me. Ghost types every word I say. Then I send it.” · Final text 'Ghost types every word I say.'. Goal — The login thread holds the dictated sentences without sending. First fixture event at 2481 ms. [image](dictate.png) · [log](dictate.json)
- **verifying** · “Send it” · No send or receipt arrived during the observation window. Goal — Exactly one send and matching receipt in the login thread. [image](send.png) · [log](send.json)
- **acting** · “Open the sidebar” · Sidebar did not open. A send outcome arrived during this step. Goal — Sidebar becomes visible. [image](sidebar.png) · [log](sidebar.json)
- **seeing** · “Switch to the thread about release notes” · Journal recorded click release notes not_found, unverified (1804 ms). No matching fixture result. Goal — The selected thread changes to Release notes. [image](switch.png) · [log](switch.json)

## Workstation limits

Virgl cannot establish native GPU scanout or mixed-scale behavior on two physical monitors. HDA omits room acoustics and the reSpeaker microphone. Automatic login with an ephemeral keyring does not test unlocking the login keyring with a password.

## Visual review

The typed text acquired a trailing period. The journal recorded an
observed effect for both that edit and tiling. Those judgments show
the live client received answers. The first fixture event is timed
from playback return. The speaker capture peaked at −12.5 dB.

**Seeing** · After “Open the calculator”, the two Find markers should
have cleared when Chat lost focus. They remained visible over
[Calculator](calculator.png) and the [T3 stand-in](threads.png).
**Acting** · The attempt to send logged
`seat: click: target not current: Refuse(Epoch)` during the next
request's observation window. The fixture recorded zero receipts.
No step closed the sidebar or changed threads.

The driver checkout was recorded at run start. Timing and report
instrumentation were updated during the install. The application and
session package hashes match the first offline run.
