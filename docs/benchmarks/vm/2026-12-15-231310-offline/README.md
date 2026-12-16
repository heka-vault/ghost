# Ghost Desktop VM · 2026-12-15-231310-offline

Offline fixture Jev. **3/10** requests passed. Checkout `2c925d260e4fea4cd6f4b809ba68c614f16f1d96`.

Ubuntu 26.04 on KVM, 3 vCPUs, 12 GiB. Full Tauri and Ghost Desktop Debian packages. GDM automatic login, transcript wake, Kokoro am_michael through HDA. See [session diagnostics and package hashes](session.txt).

## Stages

- Image · reused clean snapshot, checked on reset
- Packages · reused local artifacts, checked on install
- reset · pass
- install · pass
- fixtures · pass
- configure · pass
- login · pass
- speech · pass
- Spoken outcomes · fail

[chat](chat.png) [clean](clean.png) [drafts](drafts.png) [install](install.png) [launcher](launcher.png) [login](login.png) [models](models.png) [threads](threads.png)

## Requests

Times are milliseconds from playback return to the first passing observation, including polling and SSH. A dash means no measured success. Audio buffering and late events can shift a result into a later request. Journal durations measure the action only.

| Request | Result | ms | QEMU | Evidence |
|---|---|---:|---|---|
| Ghost, desktop mode | pass | 6735 | [image](wake.png) | [log](wake.json) |
| Click Save draft | fail | — | [image](save.png) | [log](save.json) |
| Write this I'm trying this by voice | fail | — | [image](write.png) | [log](write.json) |
| Tile this to the left half of the screen | fail | — | [image](tile.png) | [log](tile.json) |
| Find all the comments that mention ghost | pass | 6695 | [image](find.png) | [log](find.json) |
| Open the calculator | pass | 3570 | [image](calculator.png) | [log](calculator.json) |
| Write this down for me. Ghost types every word I say. Then I send it. | fail | — | [image](dictate.png) | [log](dictate.json) |
| Send it | fail | — | [image](send.png) | [log](send.json) |
| Open the sidebar | fail | — | [image](sidebar.png) | [log](sidebar.json) |
| Switch to the thread about release notes | fail | — | [image](switch.png) | [log](switch.json) |

## Failure ledger

These are #258 proof requests, with no corresponding Skydive clip scored. Stage labels identify the observed failure boundary. They do not establish root cause.

- **seeing** · “Click Save draft” · Journal recorded click save draft not_found, unverified (54 ms). No matching fixture result. Expected One Save draft click and no discard. [image](save.png) · [log](save.json)
- **verifying** · “Write this I'm trying this by voice” · Final text "I'm trying this by voice.". Expected The field contains exactly I'm trying this by voice. [image](write.png) · [log](write.json)
- **verifying** · “Tile this to the left half of the screen” · Drafts repainted at [640, 758], scene check did not agree. Expected Drafts repaints in the left half. [image](tile.png) · [log](tile.json)
- **verifying** · “Write this down for me. Ghost types every word I say. Then I send it.” · Final text 'Ghost types every word I say.'. Expected The login thread holds the dictated sentences without sending. [image](dictate.png) · [log](dictate.json)
- **verifying** · “Send it” · No send or receipt arrived during the observation window. Expected Exactly one send and matching receipt in the login thread. [image](send.png) · [log](send.json)
- **acting** · “Open the sidebar” · Sidebar did not open. A send outcome arrived during this step. Expected Sidebar becomes visible. [image](sidebar.png) · [log](sidebar.json)
- **seeing** · “Switch to the thread about release notes” · Journal recorded click release notes not_found, unverified (1944 ms). No matching fixture result. Expected The selected thread changes to Release notes. [image](switch.png) · [log](switch.json)

## Workstation limits

Virgl cannot establish native GPU scanout or mixed-scale behavior on two physical monitors. HDA omits room acoustics and the reSpeaker microphone. Automatic login with an ephemeral keyring does not test unlocking the login keyring with a password.

## Review of the first complete run

I ran the individual stages in order before connecting them to the single
command. The application was built from d21d6ab0, the session from 0c79b09c.
The fixture endpoint received speech, risk, target and effect questions.
The speaker recording peaked at −12.5 dB. In the first setup probes the
default trained wake detectors remained passive after the bare name.
One playback during voice loading also produced no worker. The scored
test waits for capture and uses transcript wake. In an earlier draft
probe the seat logged three retries followed by
`seat: text refused: Unavailable, editors 1`. The clean run typed the
words and added a full stop. Exact dictation therefore failed.

The [tile image](tile.png) shows correct placement despite Ghost's
unchanged verdict. The [Find image](find.png) shows two labels at the
right lines. **Seeing** failed on the next window. The marks should have
cleared when Chat lost focus. They persisted over [Calculator](calculator.png)
and the [thread composer](dictate.png). No send receipt arrived. The
attempt recorded in the sidebar window of time logged
`seat: click: no surface under the target`. An earlier exploratory Save
request also yielded `click save draft not_found` in 89 ms.
