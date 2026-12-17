# Ghost Desktop on KVM

From the repository root run `tools/desktop-access/vm/run` for fixture
Jev or `tools/desktop-access/vm/run --live` for TypeSafe. The live option
needs the host vault configuration. Both paths create the clean VM and
build the packages on first use. They always replace the previous run
disk. They rebuild the packages whenever a commit outside the desktop
rigs (`tools/desktop-access`), `docs/` and Markdown is newer than the one they were built from (`packages/source`),
about an hour with three jobs. The report records the artifact hashes separately from the
revision of the checkout driving the test.

Each run stops the guest and creates a new directory in
`docs/benchmarks/vm/`. A nonzero exit means setup or a scored request
failed. Look for the first failure in the ledger and open the linked
fixture log and QEMU image. Inspect the report before committing it.
Complete raw logs and speaker WAV stay in the matching directory under
`~/vm/ghost/runs/`. The initial clean image took 2 GiB plus the 808 MiB
download. A run added about 5 GiB to the overlay, 2.8 GiB for cached
models, 118 MiB for Electron and around 30 MiB per recording. The cold
build used about 14 GiB plus Docker storage. Allow extra room for updates.

The complete command also uses Docker, uv, taskset and flock. Run
`python3 -m unittest discover -s tools/desktop-access/vm` for scorer tests.

## VM lifecycle

Run from the checkout root on Ubuntu 26.04 amd64 with KVM, QEMU system
x86 and its GL and PulseAudio modules, qemu-img, OpenSSH, curl, xorriso,
Python 3 with Pillow and apt. No host service is required for sound. The script extracts
pulseaudio and pulseaudio-utils locally, using the host's shared libraries.
Use one rig per account. Keep the default SSH port free or export
`GHOST_VM_PORT` before creation and use it throughout.

```sh
tools/desktop-access/vm/vm create
tools/desktop-access/vm/vm reset
tools/desktop-access/vm/vm ssh 'loginctl list-sessions'
tools/desktop-access/vm/vm shot "$HOME/vm/ghost/greeter.png"
tools/desktop-access/vm/vm stop
tools/desktop-access/vm/vm destroy
```

Creation verifies Canonical's 20261212 Resolute cloud image against the
SHA-256 from the dated release's SHA256SUMS, provisions a disposable
sudo account with a new local SSH key via NoCloud and installs
ubuntu-desktop-minimal and GDM from the current Ubuntu archives. Archive
updates can change a new build. Reset discards the writable overlay and
boots a new one on the powered-off, read-only clean disk. It checks GDM,
GLES and the HDA devices. SSH forwards on loopback only. To attach to the
serial console run `socat -,raw,echo=0 UNIX-CONNECT:$HOME/vm/ghost/serial`.
The account uses SSH keys, with no serial password.

Everything lives in `~/vm/ghost`. Allow 808 MiB for the pinned image,
about 2 GiB more for the clean desktop, plus changed blocks in the run
disk (48 GiB virtual capacity). Use `du -h ~/vm/ghost/*.qcow2` for current
allocation. Destroy removes VM images, seed and keys, retaining local
tools, logs, builds and recordings. QEMU uses 3 vCPUs and 12 GiB RAM.
The graphics file records the QEMU selection. The default uses virgl
with the first render node. Set SOFTWARE=1 to try unaccelerated virtio
when the node is unavailable. Verify the reported renderer and login
on that host, since software GLES alone may lack a suitable allocator.

`vm play /absolute/input.wav` feeds only the emulated HDA capture input.
`vm record /absolute/output.wav` records only the guest speaker until
terminated. Both run on a private PulseAudio socket with two null sinks.
QEMU’s Unix-only VNC server supplies the screenshots independently of the guest.

## Packages

`tools/desktop-access/vm/build` uses Docker to build the application on
Ubuntu 24.04 and the session on Ubuntu 26.04. Use `build app` or
`build session` for one half. Commit application changes first, as the
container builds an archive of HEAD. The compositor build uses the checkout
read-only. Packages land under `~/vm/ghost/packages`. The full Tauri deb
uses normal sidecars, resources and production frontend. It omits release
signing, updater artifacts and error reporting. The archive has no Git
metadata, so the embedded build record only identifies the version.
Docker writes its reusable Rust and Node caches in `~/vm/ghost/build`.
Remove `build/target` and `build/src` when done (they are root-owned:
`docker run --rm -v ~/vm/ghost/build:/w ubuntu:26.04 rm -rf /w/target /w/src`).

## Inspect one login

After reset, run `tools/desktop-access/vm/install "$HOME/vm/ghost/test"`
then `tools/desktop-access/vm/session "$HOME/vm/ghost/test"`. Only the
guest scripts use sudo. AccountsService selects Ghost Desktop and GDM
performs automatic login. This exercises PAM without a password unlock.
The verifier checks the login seat, common supervisor, live SwayFX libraries
and theme, both socket peers, panel, audio and English OCR. QEMU sends
Super+Space to open Fuzzel. The daemon holds the four descriptors until
the first desktop command starts the separate worker.

## What the speech test measures

The normal packaged wake detectors listen for specific openers. The test
account selects transcript wake with “Ghost” and “Hey Ghost” so the requested
bare name can enter desktop mode. The daemon must open the HDA microphone
and start its worker when it hears the first utterance. Kokoro uses the
locked wake-training environment and am_michael. The test plays trimmed
WAVs in real time. Timings are elapsed host milliseconds from paplay return
to the first matching poll, including SSH and polling latency. Device
buffering makes these estimates. A separate recorder captures HDA playback.

The lab installs GTK Cairo bindings and Electron dependencies separately
from the product. GTK runs inside a private fixture directory with the
session's actual Wayland socket. The calculator is GNOME Calculator.
The existing Electron 44.4.2 lab runs only generated local files with
network access blocked by its main process and Chromium sandbox disabled.
Each score uses new events only. Tiling additionally requires the worker's
scene verification. Chat cannot log compositor overlays, so Find checks
the worker's hit count and successful mark submission on the painted chat.
The QEMU screenshot supplies independent visual evidence.

After each request the driver waits until the guest's speaker has been
quiet for 2 s (up to 40 s), so the next request is never played over
Ghost's reply. After the VM stops, `listen.py` transcribes the speaker
recording with Parakeet v3 from the pinned `tools/oracle` environment
(`~/vm/ghost/oracle-env`). A release build logs neither what Ghost heard
nor what it said, so this transcript is the report's *Ghost said*. Each
request's window runs from the end of its playback to the end of the
next one's. Failures are staged as hearing, understanding, seeing, acting
or verifying from Ghost's words and the desktop journal. A harness error
is `rig`. After wake and after Find, six QEMU frames half a second apart
record what changed on screen with no request in flight (*Stillness*),
since seat protocol v2 refuses input when its target changed.

The default fixture uses the closed answers and 90 ms delay from
`coordinator/e2e.rs` behind a guest-local TLS endpoint. For #263's
closed questions (`family`, `skill`, `slots`, `partition`), which the
in-tree fixture refuses, it accepts a proposal that passes the same
deterministic checks and answers `none` to a bare family question. An
offline run therefore measures Ghost's own proposal, and a live run
measures Jev's judgement of it. A disposable
certificate and hosts entry exist only in this overlay. Offline means
no Jev API access. Apt and the first model and Electron downloads use
the network. Live mode always starts on a new overlay and rejects these
fixture overrides. It reads only TYPESAFE_API_KEY from the named project
through the host vault, piping it over SSH to `ghostd passwords set`.
The guest has no swap and both its keyring and Ghost data directories
are tmpfs. The rig selects the in-memory Secret Service session collection before GDM,
so this does not verify password login. Never snapshot a running guest.

## Real-install checks

After the ten requests the same session uses the applications the
`ghost-desktop` package depends on, by voice ([real.json](real.json)): the
editor (dictate a line, “save it as notes”, “close it”, then again with
“save and close”), the terminal (“type touch hello and press enter”,
“close the window”), Files, the browser apt installed with its fresh
profile (“search for new shoes”, “go to the shoe shop”) and the
application list. They are scored apart from the ten, and each effect is
read in the VM rather than from Ghost: a process appearing or ending, a
saved file's words, `~/hello`, QEMU's frame for the list.

From cycle 5 they also cover live text (a natural draft into the editor,
read off QEMU's frames by OCR while it is said and after), a request
Ghost cannot understand (what is drawn), “Stop” (“Stopped” drawn) and
“Hey Ghost” followed by the calculator, the terminal and the list. The
rig closes the calculator and terminal before “Hey Ghost”, by `pkill`.
Spoken replies are off by default from cycle 5, so the report lists the
steps after which the speaker said anything at all.

[chrome](chrome) installs Google Chrome in the guest from Google's own
package and makes it the default browser before the session starts, with
no profile, so the first search is in a fresh profile. The report gives
the switches its browser process was started with and the OCR'd frame
after the search (any first-run screen fails the check). Firefox stays
installed, as apt pulled it.

The browser never reaches the network for these. [sites](sites) serves
`search.test` and `shoeshop.test` on 127.0.0.2 with a CA that only
Firefox's enterprise policy (`/etc/firefox/policies`) and the user's NSS
store (`~/.pki/nssdb`, read by Chrome; not its profile) trust, maps both
names in `/etc/hosts`, and points Ghost's search address and its site
list at them (`~/.config/ghost/desktop-roles.json`,
`desktop-sites.json`). The served host and path are logged, and that log
is the evidence. The install step records what apt pulled in for the
browser dependency (`pulls:`, `dep:` and `snap:` lines in the report).
The calculator in the ten requests is the package's own GNOME
Calculator; the rig no longer installs a stand-in under that name.
