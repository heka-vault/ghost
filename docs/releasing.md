# Versions and releases

Ghost's version is a date: `YYYY.M.N`. N counts that month's releases from 0, so the first
release of October 2026 is `2026.10.0` and the next is `2026.10.1`. There are no leading
zeros (`2026.10.0`, never `2026.10.00` or `2026.010.0`), because Cargo, Tauri, npm and Debian
all need an ordinary three-part version. The tag of a release is `v` and the version:
`v2026.10.0`.

## One version, many copies

The root `pyproject.toml` is the source (it carries the version, the ruff settings and the
tools' uv workspace; the daemon is Rust, ADR 0039). Every other file that carries a version
is a copy that `tools/version.py` writes:

- the tools' `pyproject.toml` files (`tools/`, `tools/oracle`), their entries in `uv.lock`
  (`ghost`, `ghost-tools`) and `tools/oracle/uv.lock` (`ghost-oracle`)
- the four `package.json` files (the root, `apps/desktop`, `packages/client-ts` and `packages/ui`)
- the workspace's `Cargo.toml` (inherited by the daemon's crates), `apps/desktop/src-tauri/Cargo.toml`, the shell's entry in the root `Cargo.lock`, and `tauri.conf.json`

The script edits only the version line of each file and leaves the rest of the file as it
was. `tools/tests/test_versions.py` reads each copy with its own format's parser and
fails when one disagrees with the root, so CI's pytest catches a copy edited by hand. It also
fails when a `package.json`, `pyproject.toml`, `Cargo.toml` or `build.gradle` is added under `apps/`,
`packages/` or `tools/` and the script doesn't know about it.

```bash
make version                   # the version, any copy that disagrees, and the next release's
make version V=next            # write the next release's version everywhere (fetches tags first)
make version V=2026.11.0       # or a version you name
```

The next release's version comes from today's date and the `v*` tags: one more than the
highest `vYYYY.M.N` tag of this month, or `.0` when this month has none.

## Cutting a release

`main` takes changes only through pull requests that pass CI, so a release has two steps.

1. **Bump the version in a PR.** On a branch, run `make version V=next`, commit (for example
   `chore(release): 2026.10.1`), push and open a PR. CI checks every copy agrees. Merge it
   like any other PR. A release carries no performance report (the owner, 2026-12-09):
   `make perf` and `make perf-soak` are run when a change needs them
   ([performance.md](performance.md)), not for a release.
2. **Tag it.** On `main`, pulled up to date, run `make release`. It checks that:
   - you are on `main` with no uncommitted changes to tracked files
   - `HEAD` is the same commit as `origin/main` after a fetch, so the tagged commit is the one
     CI passed on `main`
   - every copy agrees with `pyproject.toml`
   - `pyproject.toml`'s version isn't tagged yet and is this month's next release

   Then it makes an annotated tag `vYYYY.M.N` on `HEAD`. **It pushes nothing.** Push the tag
   yourself when you mean it:

   ```bash
   git push origin v2026.10.1
   ```

   The tag starts `.github/workflows/release.yml`. It checks the tag names the version the
   files say, builds the bundle (below) signed for the updater, checks each signature
   against the public key the app carries, installs the .deb into clean Ubuntu 24.04 and
   26.04 and Debian 13 and runs `ghostd version`, which must name the tagged commit, and
   `ghostd check`, which must find the bundle's runtime and model files on its own, start
   espeak-ng with data that fits its library, and name no script from the checkout, then makes a person with Ghost's folders in their home, installs the same
   .deb again (an upgrade, which must print nothing about uninstalling) and removes it,
   which must print the `prerm`'s two lines (what stays, and `ghostd uninstall`) and leave
   that home exactly as it was (ADR 0071), checks the AppImage carries the same daemon and
   runs `scripts/distro-check.sh` on it in clean Arch and Fedora containers (ADR 0075: its
   libraries, `ghostd check`, Kokoro rendering a sentence, and a voice that cannot start
   reported to a stub on the container's loopback),
   writes `latest.json` (the
   update manifest, `tools/release_manifest.py`, with GitHub's generated notes), and
   publishes the .deb, the AppImage, their `.sig` files and `latest.json` in one release.
   Installed apps see it within a day (ADR 0066).

3. **Check the published release before telling anyone.** On the release page: the four
   files and `latest.json` are there; `latest.json` names this version, and its two URLs
   open (`curl -sIL <url> | head -1`). Then, on a machine with the previous release
   installed, Settings › About › Check now offers it, and Update and restart ends on the
   new version with `ghostd version` saying the tagged commit.

### A dry run

`gh workflow run release.yml --ref <branch>` runs the whole workflow on any branch without
publishing: the bundle, the signatures, the install test and `latest.json` (its URLs name the
release the version would get) are kept as the run's artifact for 14 days
(`gh run download <run id>`). Run it before the first tag of a month, or after changing the
bundle. On 2026-11-13 it took 25 minutes with a cold cache (22 of them the signed bundle
build) and 18 with a warm one.

The release is built on GitHub's Ubuntu 24.04 runner on purpose: a bundle links the glibc of
the machine that built it, so one built on 26.04 (glibc 2.43) refuses to start on 24.04
(`GLIBC_2.43 not found`). A `make bundle` on a 26.04 workstation is for that workstation.
That is also why Debian 12 (glibc 2.36) is not supported and Debian 13 (2.41) is (ADR 0075);
the build base does not move for an older system.

**Supported distributions** (ADR 0075), x86-64 only: Ubuntu 24.04 and 26.04 and Debian 13 by
the .deb; Arch, Fedora and others by the AppImage, which needs an ordinary desktop from the
system (PipeWire's library, ALSA, X11 or XWayland, Mesa, fontconfig, FreeType, HarfBuzz,
FriBidi, Wayland's client library) and FUSE 2. What a container cannot check waits for a
real machine: [omarchy-checklist.md](omarchy-checklist.md).

If the month turns between the merge and the tag, `make release` refuses: the merged
`2026.10.x` is no longer this month's. Bump again with `make version V=next` in a PR.

No workflow bumps a version or makes a tag. The nightly release below does both, from the
maintainer's own computer and sign-in.

## Nightly

`scripts/nightly-release.sh`, run by a user timer at 02:00 (`make nightly-install`;
`make nightly-status`, `make nightly-remove`), cuts a release only when `main` has
anything the last `v*` tag doesn't, and does nothing otherwise. It works in a clone of its
own (`~/.cache/ghost-nightly/ghost`), never a checkout someone is working in:

1. `make version V=next` on a branch `chore/release-<version>`, committed and pushed, with a
   PR queued to merge once CI passes (the same checks as any PR; nothing is bypassed).
2. It waits for the merge, up to three hours, then runs `make release` on `main` and pushes
   the tag, which starts `release.yml` as above.

It uses the `gh` sign-in of the person who installed it. A run cut short is picked up by
the next: an open release PR is waited for, and a merged version that was never tagged is
tagged. A failure is a desktop notification and a line in `make nightly-status`; a night the
computer was off runs at its next start. `scripts/nightly-release.sh --dry-run` says what it
would do and changes nothing. After changing the script, `make nightly-install` again.

## The bundle

Ghost ships as one desktop bundle with the daemon inside (ADR 0038): `tauri build` makes a
.deb and an AppImage that carry the app and `ghostd`, built from the same Cargo workspace
(ADR 0039). `make bundle` is `pnpm tauri build`; CI builds it on every push and the release
workflow attaches it.

What `tauri build` does, in order (`apps/desktop/src-tauri/tauri.conf.json`):

1. `scripts/sidecars.sh`: first `scripts/onnxruntime.sh stage`, which fetches ONNX Runtime
   1.24.4 once (Microsoft's release archive, pinned by SHA-256, into
   `~/.cache/ghost/onnxruntime/1.24.4/`) and copies the library and its license to
   `apps/desktop/src-tauri/resources/onnxruntime/`; then `scripts/models.sh stage`, which
   fetches the four small model files once (each from its upstream release, pinned by
   SHA-256 to the bytes the Python wheels shipped, into `~/.cache/ghost/models/`; [the
   speech models](#the-speech-models)) and copies them with their licences to
   `apps/desktop/src-tauri/resources/models/`; then `apps/desktop/src-tauri/resources/
   ghost-build.json`, the record of what the build is ([below](#what-each-build-says-it-is));
   then `scripts/espeak.sh stage`, espeak-ng's data for the library the AppImage carries
   (below); then `cargo build --release -p ghostd -p ghost-core --bins` and the three binaries the
   bundle carries, `ghostd`, `ghost-mock-github` and `ghost-scripts` (the two apps
   `apps.json` names), copied to `apps/desktop/src-tauri/binaries/<name>-<target triple>`,
   where Tauri's bundler looks for `bundle.externalBin`. Neither folder is committed.
2. The frontend (`pnpm --filter @ghost/desktop build`).
3. The shell (`cargo build --release` of `heka-ghost-desktop`), then the bundles under
   `target/release/bundle/deb/` and `target/release/bundle/appimage/`. The .deb installs
   the four binaries in `/usr/bin`, the runtime's library in
   `/usr/lib/heka-ghost-desktop/onnxruntime/libonnxruntime.so.1.24.4`, the model files
   in `/usr/lib/heka-ghost-desktop/models/` and the build's record beside them,
   `/usr/lib/heka-ghost-desktop/ghost-build.json` (`bundle.resources`); the echo canceller's installer and its templates in
   `/usr/lib/heka-ghost-desktop/pipewire/` (`ghostd echo-cancel`, ADR 0066); the AppImage
   carries them in its `usr/bin` and `usr/lib`. The .deb depends on
   `libespeak-ng1` (Kokoro's phonemizer; the one system library `ghostd` links that a bare
   Ubuntu lacks; the .deb's `ghostd` loads the system's copy, whose package brings the data
   made for it) and `pulseaudio-utils` (`pactl`, which the echo canceller's installer and
   Ghost's sound checks use; the tools only, not the PulseAudio server), recommends
   `pipewire-bin` and `pkexec` (Update and restart installs the .deb through it; Debian 13's
   minimal systems lack it, and the updater falls back to zenity or kdialog), on top of the
   GTK and WebKit packages Tauri adds.

The shell's build script hides `externalBin` and `resources` from `tauri-build` (the
sidecars are the workspace's own binaries, which `tauri-build` would otherwise copy over
cargo's fresh output in `target/` and demand at every `cargo build`, and it would demand
the staged library the same way), so a plain `cargo build`, `clippy` or `nextest` never
needs `binaries/` or `resources/`; only the bundler reads them.

ONNX Runtime is loaded at run time, not linked (`ort` with `load-dynamic`): the one Ghost
runs is 1.24.4, the build the Python daemon ran, on which every model is bit-exact with
the oracle (`crates/ghost-infer/tests/parity.rs`); the crate's own download, 1.31.0, moves
the int8 kernels and the vocoder. `ghostd` looks for the library in `ORT_DYLIB_PATH`, then
beside itself in the bundle (`/usr/bin/ghostd` finds `/usr/lib/heka-ghost-desktop/onnxruntime/`),
then in the cache (`crates/ghost-infer/src/runtime.rs`); `ghostd check` prints the one it
would load. The four small model files are found the same way (`GHOST_MODELS_DIR`, the
bundle's `models/`, `~/.cache/ghost/models/`; `crates/ghost-infer/src/models.rs`). CI runs
`scripts/onnxruntime.sh` and `scripts/models.sh` before `cargo nextest`, since every test
that opens a session needs the library and the daemon the parent-death tests start reads
Silero, and the release workflow's install test runs `ghostd version` and `ghostd check`
in a clean container, where the daemon must say the recorded commit and find the bundle's
copies on its own.

The installed app supervises the daemon (ADR 0038): at launch it adopts a daemon already
answering on the control socket, else runs `ghostd restore-volumes` and starts `ghostd run`
in its own process group with `~/.config/ghost/settings.env` (non-secret settings only; a
name in it that looks like a password is left out and named in the app's log), its output
through `systemd-cat -t ghostd` (so `journalctl --user -t ghostd` keeps working) or, with
no journal, `~/.local/state/ghost/ghostd.log` turned over at 10 MB. It starts the daemon
again with backoff (5 s doubling to 60 s) when it exits and says "Ghost restarted". Quit in
the tray sends TERM to the group, waits up to 20 s, then KILL, then `restore-volumes`; the
daemon also stops on its own when the app is gone (`GHOST_PARENT_PID`). The app starts at
login, in the tray with its window hidden (`--hidden`), off from the tray's "Start at login"
(`~/.local/state/ghost/autostart`), and a second launch opens the first one's window. Under `make dev` the app only adopts (`GHOST_SHELL_ADOPT_ONLY=1`), since
`scripts/dev.sh` runs the daemon.

## espeak-ng's data

Kokoro's tokenizer is espeak-ng, a C library that reads a data folder made for its own version,
at the path its build chose (#168, ADR 0075). The AppImage carries the build machine's
`libespeak-ng.so.1`, so it carries that library's data too: `scripts/espeak.sh stage` copies
the build machine's `espeak-ng-data` (checked by `dpkg-query` to be the same package version as
`libespeak-ng1`), English's dictionary only (2.6 MB, about 0.5 MB compressed), with its
`COPYRIGHT`, a `SOURCE` note naming the source package, and `GHOST-ESPEAK-NG-VERSION`, into
`resources/espeak-ng-data/` (`/usr/lib/heka-ghost-desktop/espeak-ng-data`). `ghostd` chooses
the folder in this order (`crates/ghost-infer/src/espeak.rs`): `GHOST_ESPEAK_DATA`; the
bundle's copy when its stamp is the loaded library's release; the system's
(`/usr/lib/<arch>-linux-gnu/espeak-ng-data`, `/usr/share/espeak-ng-data`) when the loaded
library is the system's; the library's default. `ghostd check` prints `espeak-ng: <version>,
data at <folder> (<where from>)`, and `ghostd models voice-test` renders one sentence into
memory. The bundle is built on Debian or Ubuntu; the script refuses elsewhere.

## The speech models

Four small model files are in the bundle, and the daemon finds them on its own; the three
large ones are not, and each gets to its place by a step run once on the machine.

| Model | Where `ghostd` reads it | How it gets there |
|---|---|---|
| Silero VAD (`silero_vad.onnx`), Smart Turn v3.2 (`smart-turn-v3.2-cpu.onnx`), the wake front end (`melspectrogram.onnx`, `embedding_model.onnx`) and Ghost's trained "hey ghost" detector (`hey_ghost.onnx`, ADR 0025, since 2026-11-26) | `GHOST_MODELS_DIR`, else the bundle's `/usr/lib/heka-ghost-desktop/models/`, else `~/.cache/ghost/models/` (`crates/ghost-infer/src/models.rs`; `GHOST_SILERO_MODEL` and `GHOST_SMART_TURN_MODEL` name a file of their own) | `scripts/models.sh` (`make models`; `make setup`, `make dev` and CI run it): each from its upstream release, pinned by SHA-256 to the bytes the Python wheels shipped (pipecat-ai 1.12.0, livekit-wakeword 0.3.0; every upstream file matched its wheel's on 2026-10-29). Silero from snakers4/silero-vad at v6.0 (MIT), Smart Turn from the pipecat-ai/smart-turn-v3 Hugging Face repository at `f766f81` (BSD-2-Clause), the two graphs from dscripka/openWakeWord's v0.5.1 release (Apache-2.0), each licence beside its file; the detector from Ghost's own pre-release `wake-hey-ghost-1` (trained as `.scratch/wake-train/pod/` does, ADR 0025's amendment of 2026-11-26). `stage` copies them into the bundle; a file that doesn't match its pin is refused with both hashes printed |
| Parakeet TDT 0.6B v3 at full precision (ADR 0004, ADR 0043) | `GHOST_STT_DIR`, else `~/.cache/ghost/models/parakeet-tdt-0.6b-v3/` (`GHOST_CACHE_DIR` moves the cache). `GHOST_STT_QUANTIZATION=int8` selects the quantized files instead, from the same folders or the Hugging Face cache's snapshot | Installed from a release: the app downloads it in the first run (or Settings › Sound, or `ghostd models fetch`; ADR 0066, `ghostd::speech_models`, the same pins). From a checkout: `scripts/models.sh parakeet` (`make models`; `make dev` runs it): the five files of istupakov/parakeet-tdt-0.6b-v3-onnx at a pinned revision, 2.5 GB, copied from the oracle's snapshot when it has them. The int8 files come with the oracle's first use: `uv run --project tools/oracle python -I -c "import onnx_asr; onnx_asr.load_model('nemo-parakeet-tdt-0.6b-v3', quantization='int8')"` |
| Kokoro v1.0 (ADR 0004) | `GHOST_TTS_MODEL_PATH` and `GHOST_TTS_VOICES_PATH`, else `~/.cache/ghost/kokoro/kokoro-v1.0.onnx` and `voices-v1.0.bin` | Installed from a release: the app's download, with Parakeet's (ADR 0066). From a checkout: `scripts/models.sh kokoro` (`make models`; `make setup` and `make dev` run it): the two files of the `model-files-v1.0` release of thewh1teagle/kokoro-onnx, which the Python daemon fetched through Pipecat (about 340 MB together), each pinned by SHA-256; Apache-2.0. Not in the bundle |
| Kokoro's two halves for the windowed voice (ADR 0053, `GHOST_TTS_STREAM=windowed`) | `GHOST_TTS_STREAM_DIR`, else `~/.cache/ghost/kokoro/windowed/kokoro-encoder.onnx` and `kokoro-decoder.onnx` | `scripts/models.sh kokoro-windowed`: cut from Kokoro v1.0 above (pinned by SHA-256) by `tools/voice-trial/voice_trial/split_kokoro.py` under `uv`, each half pinned by SHA-256 (325 MB together); Apache-2.0 as Kokoro is. Missing, Ghost speaks with the whole render and the waiting list says so |
| The operator's own wake classifiers (ADR 0025, ADR 0065) | `GHOST_WAKE_MODEL_PATH`, else `~/.cache/ghost/wake/hey_ghost.onnx` when there (ahead of the shipped one), and every `ghost_*.onnx` beside it for Ghost by name; a retrained one under `<data>/wake/detectors/` by `GHOST_WAKE_DETECTOR` | The operator's own, trained and copied there as [wake-recording.md](wake-recording.md) says, or by `make wake-train`; nothing fetches them |

`ghostd check` prints the folder of each it finds (`models:`, `parakeet:`, `kokoro:`, and
`wake models:` in onnx wake mode) and, for one that is missing, names the script or the step
above as a problem; nothing panics for a missing file, and a daemon started without one
says so and exits (or, for a classifier, listens by transcript instead). The parity suite
reads the same files (`crates/ghost-infer/tests/parity.rs`).

## Updates and the key

An installed Ghost updates itself (ADR 0066): the app checks
`https://github.com/heka-vault/ghost/releases/latest/download/latest.json` when it starts and
once a day (Settings › About › Updates, "Check for updates", on by default), and the
operator's **Update and restart** downloads the new .deb or AppImage, verifies its signature
against the public key in `apps/desktop/src-tauri/tauri.conf.json` (`plugins.updater.pubkey`),
waits for a session or a run to end, installs it (the .deb with `pkexec dpkg -i`, one password
prompt; the AppImage in place), and restarts the app and the daemon it carries. `latest`
skips drafts and pre-releases, so a pre-release reaches nobody's button.

**The key.** One minisign key pair with no password. The private key is the repository secret
`TAURI_SIGNING_PRIVATE_KEY` (Settings › Secrets and variables › Actions), read by the release
workflow's build step only, with `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` set empty; it is never
printed, committed or copied to a machine. The build step refuses to run without it, and the
workflow checks every signature against the public key the app carries, so a secret that does
not match the app is caught before anything is published. `make bundle` and CI's bundle build
don't sign (the updater's artifacts are asked for only by `tauri.release.conf.json`, which the
release workflow passes), so they need no key.

**Rotating it** (lost or leaked):

1. `pnpm tauri signer generate -w <file> -p "" --ci` on a trusted machine, outside the
   checkout.
2. Put the new public key (the `.pub` file's contents, base64 as it is) in `tauri.conf.json`
   in a PR, and cut a release with it **while the secret is still the old key**: the apps out
   there verify it with the old key and, once updated, trust the new one.
3. Replace the secret with the new private key (`gh secret set TAURI_SIGNING_PRIVATE_KEY <
   <file>`), delete the file, and cut the next release as usual.

If the old key leaked, step 2 is still how the apps out there move on, since they trust only
it; an app that never installs that bridge release has to be updated by hand (download the new
.deb). If the old key is lost, there is no bridge: every installed app must be updated by hand
once.

**A build from the checkout never offers an update** (`make dev`, `cargo build`: debug
assertions or no bundle type): Settings says it is a development build.

## Error reports

A released Ghost sends error reports to the project's PostHog error tracking (ADR 0067,
[error-reports.md](error-reports.md)). The project token is the repository secret
`POSTHOG_PROJECT_TOKEN`; the release workflow's build step passes it as `GHOST_POSTHOG_PROJECT_TOKEN`, which
`ghost-reports` compiles into `ghostd` and the shell (`option_env!`), and refuses to build
without it. Nothing else has it: `make bundle`, CI and a checkout's build have no sender. A dry
run builds with the key too, and its install test only checks that it is there (`ghostd
reports status` says `error reports: on`) with `GHOST_REPORTS_URL` pointing at nothing, so the
dry run sends nothing.

**After a release**, on a machine with the new version installed: `ghostd reports test` sends
one report marked `test` and prints it; it appears in PostHog's Error tracking within a minute,
grouped under the `test` type, with the release's version in `ghost_version`. Settings ›
General › Error reports shows it under What was sent. Check in PostHog's project settings that
the client's IP address is discarded (Ghost sets `$geoip_disable`, but the address a request
comes from is the project's to drop).

**Trying it from the checkout** without the real project: run a stub (anything that answers
`POST /i/v0/e/` with 200) and start the daemon or the app with
`GHOST_POSTHOG_PROJECT_TOKEN=dev GHOST_REPORTS_URL=http://127.0.0.1:<port>`. Never set the real key in
`settings.env` or a unit file.

**Two PostHog secrets, one variable, and what each may do:**

| Name | What it is | Who reads it |
| --- | --- | --- |
| secret `POSTHOG_PROJECT_TOKEN` | the project token (`phc_…`), which can only send events | the build step, as `GHOST_POSTHOG_PROJECT_TOKEN`, compiled into `ghostd` and the shell; refused unless it starts `phc_` |
| secret `POSTHOG_PERSONAL_API_KEY` | a **personal** API key with error tracking write and organization read | the upload step only, for a tag, as `POSTHOG_CLI_API_KEY`; never the build, never compiled in, never printed; refused if it starts `phc_` |
| variable `POSTHOG_PROJECT_ID` | the project's number | the upload step, as `POSTHOG_CLI_PROJECT_ID` |

**Readable page frames** (ADR 0067). `tauri.release.conf.json` builds the pages with
`build:release`: `vite build` with hidden source maps, then `tools/report_chunks.py` gives each
script its chunk id (the two marks `posthog-cli sourcemap inject` writes), writes
`report-chunks.json` into `dist` for the shell, and moves the maps to
`$GHOST_REPORT_MAPS_DIR` (`$RUNNER_TEMP/ghost-maps`), so the shell never embeds one. The step
*no source map ships* fails the run if a `.map` is in `dist`, the .deb, the AppImage or the
shell's embedded assets, or if a kept map's id is not the manifest's. *The source map uploader,
pinned* fetches `posthog-cli` 0.20.0 and checks its SHA-256 on every run; for a tag, *the page
source maps, uploaded* runs `posthog-cli sourcemap upload` on the kept maps as the release
`ghost-desktop` at Ghost's version. A dry run does all of it but the upload. `make dev` and
`make bundle` build the pages as before: no maps, no ids, no manifest, and no key is read.

Bumping the CLI: change `VERSION` and `SHA256` in `scripts/posthog-cli.sh` together (the
digest GitHub shows for `posthog-cli-x86_64-unknown-linux-gnu.tar.gz` on the
`posthog-cli/v<version>` release, which PostHog's installer also carries), and read what its
`sourcemap upload` expects of a chunk id before trusting the build's marks
(`cli/src/sourcemaps/` in PostHog's repository). The CLI sends PostHog its own usage
telemetry from the runner (its command name and an invocation id); it has no switch for it.

**After a release, check that a page error resolves:**

1. In PostHog, Error tracking › Settings › Symbol sets: one per page script, under the release
   `ghost-desktop` at the new version (the run's upload step lists how many pairs it sent).
2. Each symbol set's chunk id is one the run printed in *no source map ships* (one line per
   script: the id, then `assets/<name>.js`, the same as `report-chunks.json` in the bundle).
3. A release has no way to make a page fail on purpose. The first page error that arrives
   (`ghost_kind: page`) shows whether it worked: its frames name `src/…/*.tsx` files and lines,
   and its raw event's frames carry `platform: web:javascript` and a `chunk_id`. A frame PostHog
   could not resolve says so and shows `assets/<name>.js:1:<col>`; if every frame does, the
   symbol sets are missing or their ids are not the build's.

## What each build says it is

The daemon reports its version and its build in the status the control API returns
(`GET /status`, and the `/events` stream), as `version` and `build: {kind, commit, dirty}`:

| Kind | What it is | Where `build` comes from |
|---|---|---|
| `dev` | Ghost from a checkout (`make dev`, `make daemon`, `cargo run -p ghostd`) | The checkout's `HEAD`, and `dirty` when tracked files had uncommitted changes as the daemon started |
| `deploy` | A `make deploy` runtime in `~/.local/share/ghost/runtime/<commit>/` | `scripts/deploy.sh` writes `bin/ghost-build.json` beside the binary |
| `release` | The bundle (the .deb or the AppImage) | `scripts/sidecars.sh` writes `ghost-build.json` into the bundle's resources, `/usr/lib/heka-ghost-desktop/` (the AppImage's `usr/lib/heka-ghost-desktop/`): the commit `tauri build` ran at, `dirty` when tracked files had uncommitted changes, and the version |

A recorded build is `ghost-build.json` beside the executable (a `make deploy` build), else in
the bundle's resources beside it by the same lexical rule as the runtime's (`/usr/bin/ghostd`
reads `/usr/lib/heka-ghost-desktop/ghost-build.json`); a binary with neither is a checkout's
(`ghostd::build_info`). The record names the version it was built at too (`{"kind":
"release", "commit": "<sha>", "dirty": false, "version": "2026.10.0"}`); a daemon whose own
version differs says so in its log and keeps the record. The daemon reads it once when it
starts: a file read, or two `git` calls for a checkout, and nothing on a turn. The version
it reports is the one the crate was built with (`Cargo.toml`'s `[workspace.package]`, a copy
of the root `pyproject.toml`'s).

It reads the same everywhere:

- `ghostd version`: `Ghost 2026.10.0 · dev a1b2c3d` (with `, uncommitted changes` when dirty);
  a release says `Ghost 2026.10.0 · release a1b2c3d`, and the release workflow's install
  test reads the tagged commit from it. `ghostd check` and the daemon's first log line
  start with it, and `make deploy` shows it from the build's check.
- The desktop's sidebar footer: `Ghost 2026.10.0 · dev a1b2c3d`. A release shows the version
  alone, since its version is its tag; About shows its commit.
- Settings › About: the version, the build in words, and the desktop app's own version.

The desktop app's version is its `package.json`'s, the same as every other copy, and its
commit is the checkout's `HEAD` (and whether tracked files were dirty) when Vite built the
window or started its dev server (`vite.config.ts`, read in `src/app/version.ts`). When the
window and the daemon differ, for example a window from a checkout talking to the deployed
Ghost, the sidebar adds a quiet second line ("This window is 2026.10.1") and General shows a
neutral notice. They differ when the versions do, or, at the same version, when both know
their commits and the commits differ ("This window is 2026.10.1 · e54c2a5"); uncommitted
changes aren't compared. A bundled daemon reports its commit from the record, so a window
from a checkout talking to an installed Ghost at the same version sees the commits differ.
A daemon older than this change has no `build` in its status; the app shows its version
alone.

The restart Settings asks for follows the build: `systemctl --user restart ghostd` for a
deploy or a release; for a `dev` daemon, the make target that started it, which it reports as
`build.launcher` from `GHOST_LAUNCHER` (restarting the service would start a second Ghost
against the microphone): `make reload` under `make dev` or `make daemon` (`make-dev`), `make
restart` under `make start` (`make-start`). The desktop app sets `GHOST_LAUNCHER=desktop` on
the daemon it runs (ADR 0038): that daemon restarts with the app, Quit and open. A checkout
started any other way (a unit running it, `cargo run`) has no launcher, and Settings says to
restart Ghost the way it was started.

In the mock (`?mock=passive`), `&build=dev|dirty|start|checkout|deploy|release|behind` sets
what the daemon says it is: `dev`, `dirty`, `start` and `checkout` are at this window's own
commit (`start` is `make start`'s, `checkout` has no launcher); `deploy` and `release` are
this window's version at another commit, so the notice shows the builds differ; `behind` is
last month's deploy, so the notice shows the versions differ.

## What `make deploy` builds

A `make deploy` build is the commit's files (`git archive`) and the daemon compiled from them
(`cargo build --release -p ghostd` from the archived tree, as `bin/ghostd`; the target dir
`~/.local/share/ghost/runtime/.cargo-target` is shared across builds so a deploy only
compiles what changed), with the ONNX Runtime library copied from the cache beside it as
`lib/libonnxruntime.so.1.24.4` when the tree has `scripts/onnxruntime.sh`. The build is
checked with its own `ghostd check` against `~/.config/ghost` before the service switches to
it. The drop-in (`scripts/deploy.sh dropin [commit]` prints it) runs `current/bin/ghostd`
with `settings.env` only, since the daemon opens Ghost's vault itself (ADR 0036), and names
the build's library as `ORT_DYLIB_PATH` when it carries one.

## Rolling back

`make deploy-rollback` switches the service back to the build that ran before and rewrites
the drop-in for it. A build from before the Rust daemon (a venv and no `bin/ghostd`) can't
run any more: the rollback refuses, says so, and changes nothing. Every such build is also
from before the vault, so the drop-in's older form, which rendered `~/.config/ghost/env` from
heka-vault, went with it.

`scripts/deploy.sh off` removes the drop-in and hands the service back to
its unit file. A unit installed before the vault runs `infra/systemd/ghost-render-env.sh`,
which is gone, and reads `~/.config/ghost/env`; `off` refuses that unit and keeps the drop-in.
A pre-step marked `ExecStartPre=-…` doesn't count: systemd starts the unit when it fails.
`make service-install` installs the current unit, then `off` works.
