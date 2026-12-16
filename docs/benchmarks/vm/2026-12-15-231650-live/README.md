# Ghost Desktop VM · 2026-12-15-231650-live

Live TypeSafe Jev requested. **0/10** requests passed. Checkout `51498860e6e2157f27f8ed3c41a86ec26e3eb489`.

Ubuntu 26.04 on KVM, 3 vCPUs, 12 GiB. Full Tauri and Ghost Desktop Debian packages. GDM automatic login, transcript wake, Kokoro am_michael through HDA. See [session diagnostics and package hashes](session.txt).

## Stages

- Image · reused clean snapshot, checked on reset
- Packages · reused local artifacts, checked on install
- synthesis · pass
- reset · pass
- install · pass
- fixtures · pass
- configure · fail
- Spoken outcomes · fail

[clean](clean.png) [final](final.png) [install](install.png) [models](models.png)

## Requests

Times are milliseconds from playback return to the first passing observation, including polling and SSH. A dash means no measured success. Audio buffering and late events can shift a result into a later request. Journal durations measure the action only.

| Request | Result | ms | QEMU | Evidence |
|---|---|---:|---|---|
| Ghost, desktop mode | blocked | — | — | — |
| Click Save draft | blocked | — | — | — |
| Write this I'm trying this by voice | blocked | — | — | — |
| Tile this to the left half of the screen | blocked | — | — | — |
| Find all the comments that mention ghost | blocked | — | — | — |
| Open the calculator | blocked | — | — | — |
| Write this down for me. Ghost types every word I say. Then I send it. | blocked | — | — | — |
| Send it | blocked | — | — | — |
| Open the sidebar | blocked | — | — | — |
| Switch to the thread about release notes | blocked | — | — | — |

## Failure ledger

These are #258 proof requests, with no corresponding Skydive clip scored. Stage labels identify the observed failure boundary. They do not establish root cause.

- **configure** failed during setup or execution. Expected successful completion. See [diagnostics](session.txt).
- **setup** · “Ghost, desktop mode” did not complete. Expected A seat worker shares the daemon's two compositor sockets. See [diagnostics](session.txt).
- **setup** · “Click Save draft” did not complete. Expected One Save draft click and no discard. See [diagnostics](session.txt).
- **setup** · “Write this I'm trying this by voice” did not complete. Expected The field contains exactly I'm trying this by voice. See [diagnostics](session.txt).
- **setup** · “Tile this to the left half of the screen” did not complete. Expected Drafts repaints in the left half. See [diagnostics](session.txt).
- **setup** · “Find all the comments that mention ghost” did not complete. Expected Two visible matching lines marked in Chat. See [diagnostics](session.txt).
- **setup** · “Open the calculator” did not complete. Expected The Calculator fixture opens and paints. See [diagnostics](session.txt).
- **setup** · “Write this down for me. Ghost types every word I say. Then I send it.” did not complete. Expected The login thread holds the dictated sentences without sending. See [diagnostics](session.txt).
- **setup** · “Send it” did not complete. Expected Exactly one send and matching receipt in the login thread. See [diagnostics](session.txt).
- **setup** · “Open the sidebar” did not complete. Expected Sidebar becomes visible. See [diagnostics](session.txt).
- **setup** · “Switch to the thread about release notes” did not complete. Expected The selected thread changes to Release notes. See [diagnostics](session.txt).

## Workstation limits

Virgl cannot establish native GPU scanout or mixed-scale behavior on two physical monitors. HDA omits room acoustics and the reSpeaker microphone. Automatic login with an ephemeral keyring does not test unlocking the login keyring with a password.

## Diagnosis

The credential step logged `WARN passwords: vault not open: Your keyring is locked`.
No requests were played. During diagnosis a second keyring daemon had a
login collection, while the daemon on the session bus exposed only the
session collection. A probe returned `the keyring didn't answer (ZbusFdo)`.
Selecting the in-memory session collection as the default allowed the
packaged CLI to save and forget a synthetic probe. Subsequent runs require
that probe to pass before contacting the vault.
