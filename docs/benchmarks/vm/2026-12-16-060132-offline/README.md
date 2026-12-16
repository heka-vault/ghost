# Ghost Desktop VM · 2026-12-16-060132-offline

Offline fixture Jev. **0/10** requests passed (last time 4/10). Checkout `c4320036262a11777e495c0b6c88bfdcbe9c8415`.

Ubuntu 26.04 on KVM, 3 vCPUs, 12 GiB. Full Tauri and Ghost Desktop Debian packages. GDM automatic login, transcript wake, Kokoro am_michael through HDA. See [session diagnostics and package hashes](session.txt).

## Stages

- Image · reused clean snapshot, checked on reset
- Packages · reused local artifacts, checked on install
- synthesis · pass
- reset · pass
- install · pass
- fixtures · fail
- Spoken outcomes · fail

[clean](clean.png) [final](final.png) [install](install.png) [models](models.png)

## Requests

Times are milliseconds from playback return to the first passing observation, including polling and SSH. A dash means no measured success. Audio buffering and late events can shift a result into a later request. Journal durations measure the action only. The first fixture event can be a partial edit or a focus change. *Ghost said* is the host's Parakeet transcript of the guest's speaker between this request and the next; a release build logs neither what Ghost heard nor what it said. *Last* is [2026-12-15-232725-offline](../2026-12-15-232725-offline/README.md).

| Request | Result | Last | ms | Ghost said | QEMU | Evidence |
|---|---|---|---:|---|---|---|
| Ghost, desktop mode | blocked | pass | — | — | — | — |
| Click Save draft | blocked | fail | — | — | — | — |
| Write this I'm trying this by voice | blocked | fail | — | — | — | — |
| Tile this to the left half of the screen | blocked | pass | — | — | — | — |
| Find all the comments that mention ghost | blocked | pass | — | — | — | — |
| Open the calculator | blocked | pass | — | — | — | — |
| Write this down for me. Ghost types every word I say. Then I send it. | blocked | fail | — | — | — | — |
| Send it | blocked | fail | — | — | — | — |
| Open the sidebar | blocked | fail | — | — | — | — |
| Switch to the thread about release notes | blocked | fail | — | — | — | — |

## Failure ledger

These are #258 proof requests, with no corresponding Skydive clip scored. Stage labels identify the observed failure boundary. They do not establish root cause.

- **fixtures** failed during setup or execution. Expected successful completion. See [diagnostics](session.txt).
- **setup** · “Ghost, desktop mode” did not complete. Goal — A seat worker shares the daemon's two compositor sockets. See [diagnostics](session.txt).
- **setup** · “Click Save draft” did not complete. Goal — One Save draft click and no discard. See [diagnostics](session.txt).
- **setup** · “Write this I'm trying this by voice” did not complete. Goal — The field contains exactly “I'm trying this by voice”. See [diagnostics](session.txt).
- **setup** · “Tile this to the left half of the screen” did not complete. Goal — Drafts repaints in the left half. See [diagnostics](session.txt).
- **setup** · “Find all the comments that mention ghost” did not complete. Goal — Two visible matching lines marked in Chat. See [diagnostics](session.txt).
- **setup** · “Open the calculator” did not complete. Goal — The Calculator fixture opens and paints. See [diagnostics](session.txt).
- **setup** · “Write this down for me. Ghost types every word I say. Then I send it.” did not complete. Goal — The login thread holds the dictated sentences without sending. See [diagnostics](session.txt).
- **setup** · “Send it” did not complete. Goal — Exactly one send and matching receipt in the login thread. See [diagnostics](session.txt).
- **setup** · “Open the sidebar” did not complete. Goal — Sidebar becomes visible. See [diagnostics](session.txt).
- **setup** · “Switch to the thread about release notes” did not complete. Goal — The selected thread changes to Release notes. See [diagnostics](session.txt).

## Workstation limits

Virgl cannot establish native GPU scanout or mixed-scale behavior on two physical monitors. HDA omits room acoustics and the reSpeaker microphone. Automatic login with an ephemeral keyring does not test unlocking the login keyring with a password.
