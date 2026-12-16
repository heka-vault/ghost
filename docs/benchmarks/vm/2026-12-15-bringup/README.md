# First Ghost Desktop VM login, 15 December 2026

The first package pair was built at d21d6ab0. This is a setup investigation
for #258, with no Skydive video equivalent. No speech was played in this run.

| Step | Result | Evidence |
|---|---|---|
| Clean desktop | Pass | [GDM](clean.png), virgl GLES on Intel, 1280 × 800 |
| Application and session release builds | Pass after adding CMake | Full unsigned Tauri application and SwayFX session, both 2026.12.5 |
| Apt | Pass | [After install](install.png) |
| Speech files | Pass | [After copy](models.png), models ready in 10.6 s |
| GDM login | Failed once, then passed | [Greeter](login.png), [desktop](desktop.png), [launcher](launcher.png) |
| Readiness | Failed | Both daemon socket peers present, Tesseract absent. The separate worker starts on demand. |

## Failure ledger

Each row records the request, observation, expectation and stage. Time was
not measured for setup failures. See [diagnostic excerpts](diagnostics.txt).

| Asked | Observed | Expected | Stage and disposition |
|---|---|---|---|
| Verify image | Initial check ran during download and failed | Complete image matches pin | Setup, passed after download |
| Boot with isolated audio | Pulse module could not load libprotocol-native | QEMU connects | Setup, fixed library search path in eafa3314 |
| Install desktop | Kernel extras package unavailable | Working GPU and sound | Setup, redundant dependency removed in 622ed843 |
| Loop a tone through HDA | Silence at −91 dB | Audible tone | Hearing, mixer enabled in 622ed843, both directions peaked at −21.1 dB |
| Capture greeter | QMP returned no surface | Visible greeter | Verifying, fixed via QEMU VNC in 45ef1e5e |
| Run repository CI | Host has no Cargo | Workspace checks run | Build environment, unresolved |
| Build daemon | opusic-sys could not run CMake | Release binaries | Build, fixed in d21d6ab0 |
| Enable automatic login | AccountsService still reported a locked user after chpasswd | GDM accepts account | Login, retried successfully and added wait in a4675139 |
| Read desktop labels | Neither OCR package installed | Worker can start English OCR | Seeing, added dependencies and check in 0c79b09c |
| Start applets | Network applet GTK scale assertion and Bluetooth warnings | Clean startup | Session, unresolved, panel remained visible |
| Start Ghost without conversational credentials | General LLM key missing | Only Jev under test | Configuration, expected limitation |

Automatic login logged that no keyring password was available. The operator's
reported supervisor disconnect did not reproduce during this login.

A second clean overlay passed the automatic login and OCR checks with
the rebuilt session. Apt installed tesseract-ocr and tesseract-ocr-eng
and `tesseract --list-langs` returned `eng`. GDM reported an active Wayland
seat, both socket pairs were established, and Fuzzel opened on Super+Space.
