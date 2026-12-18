# Versions and Releases

Ghost's version is a calendar date: `YYYY.M.N`. `N` counts that month's releases from `0`, so
the first release of December 2026 is `2026.12.0` and the next is `2026.12.1`. There are no
leading zeros (`2026.12.0`, never `2026.12.00`), so Cargo, Tauri, npm, and Debian all accept it
as a standard three-part version. Release tags are `vYYYY.M.N`.

## One Version, Many Copies

The root `pyproject.toml` is the single source of truth. `tools/version.py` syncs every other
copy and `tools/tests/test_versions.py` fails CI if any copy drifts:

- `tools/pyproject.toml` and workspace entries in `uv.lock` (`ghost`, `ghost-tools`)
- `package.json`, `apps/desktop/package.json`, `packages/client-ts/package.json`, and
  `packages/ui/package.json`
- `Cargo.toml` (`[workspace.package]`, inherited by all crates under `crates/`),
  `apps/desktop/src-tauri/Cargo.toml`, every workspace package entry in `Cargo.lock`, and
  `apps/desktop/src-tauri/tauri.conf.json`

```bash
make version                   # show current version, any drift, and next release version
make version V=next            # write next release version everywhere (fetches tags first)
make version V=2026.12.8       # write an explicit version everywhere
```

## Cutting a Release

`main` accepts changes only through pull requests passing CI, so cutting a release takes two
steps:

1. **Bump the version in a PR.** On a branch, run `make version V=next`, commit
   (`chore(release): 2026.12.8`), open a PR, and merge it once CI is green.
2. **Tag `main`.** On an up-to-date clean `main`, run `make release`. It checks that `HEAD`
   matches `origin/main`, every version copy agrees, and the tag does not already exist, then
   creates an annotated tag `vYYYY.M.N` locally without pushing. Push the tag when ready:

   ```bash
   git push origin v2026.12.8
   ```

   Pushing a `v*` tag triggers `.github/workflows/release.yml`, which:
   - Verifies the tag matches `pyproject.toml` (`tools/version.py check-tag`).
   - Builds the signed `.deb` and x86-64 AppImage bundles on `ubuntu-24.04` (glibc 2.39 so the
     packages run on Ubuntu 24.04, Ubuntu 26.04, and Debian 13).
   - Verifies minisign signatures against the public key in `tauri.conf.json`.
   - Installs and verifies the `.deb` inside clean `ubuntu:24.04`, `ubuntu:26.04`, and
     `debian:13` containers (`ghostd version`, `ghostd check`, `ghostd reports status`, `ldd`,
     and non-destructive upgrade/remove checks).
   - Extracts and verifies the AppImage inside clean `archlinux:latest` and `fedora:latest`
     containers via `scripts/distro-check.sh`.
   - Confirms zero `.map` source maps ship inside `dist/`, the `.deb`, or the AppImage, and
     uploads page source maps to PostHog for readable stack traces on tags.
   - Generates `latest.json` (`tools/release_manifest.py`) and publishes the `.deb`, AppImage,
     `.sig` files, and `latest.json` as a GitHub Release.

3. **Verify the published release.** Confirm the assets and `latest.json` exist on GitHub
   Releases, and test **Settings › Privacy & App › Check now** on a machine running the
   previous release.

### Dry Run

`gh workflow run release.yml --ref <branch>` runs the entire signed build and container
verification workflow without publishing to GitHub Releases or uploading source maps, saving
the bundle as a 14-day workflow artifact.

## Supported Distributions

x86-64 Linux only:

- **`.deb`**: Ubuntu 24.04, Ubuntu 26.04, and Debian 13 (Debian 12's older glibc 2.36 is not
  supported).
- **AppImage**: Arch, Fedora, and other x86-64 Linux desktops with PipeWire, ALSA, X11 or
  XWayland, Mesa, fontconfig/FreeType/HarfBuzz/FriBidi, Wayland client libraries, and FUSE 2
  (or `--appimage-extract-and-run`).

## Nightly

`scripts/nightly-release.sh` (installed as a user systemd timer via `make nightly-install`,
removed with `make nightly-remove`, inspected with `make nightly-status`) cuts a release only
when `main` has commits ahead of the latest `v*` tag. It operates in an isolated clone
(`~/.cache/ghost-nightly/ghost`), opens a version bump PR that passes normal CI, then tags and
pushes after merge.

## The Bundle

Ghost ships as a single desktop bundle carrying both `heka-ghost-desktop` and `ghostd`
(`make bundle` / `pnpm tauri build`):

1. **`scripts/sidecars.sh`**:
   - Stages ONNX Runtime 1.24.4 (`scripts/onnxruntime.sh stage`) into
     `apps/desktop/src-tauri/resources/onnxruntime/`.
   - Stages Silero VAD (`scripts/models.sh stage`) and its licence into
     `apps/desktop/src-tauri/resources/models/`.
   - Writes `apps/desktop/src-tauri/resources/ghost-build.json` with build kind, commit SHA,
     dirty flag, and version.
   - Builds `ghostd` and copies it to `apps/desktop/src-tauri/binaries/ghostd-<target-triple>`.
2. **Frontend build**: `pnpm --filter @ghost/desktop build` (or `build:release` for signed
   releases, which emits hidden source maps, injects `chunkId` marks via `tools/report_chunks.py`,
   and moves `.map` files outside `dist/`).
3. **Tauri bundler**: compiles `heka-ghost-desktop` and produces `.deb` and `.AppImage` bundles
   under `target/release/bundle/`.

The installed `.deb` places `ghostd` and `heka-ghost-desktop` in `/usr/bin/` and bundled
resources in `/usr/lib/heka-ghost-desktop/` (`onnxruntime/libonnxruntime.so.1.24.4`,
`models/silero_vad.onnx`, `ghost-build.json`).

### Speech Models

| Model | Location | Source |
|---|---|---|
| Silero VAD (`silero_vad.onnx`) | `GHOST_MODELS_DIR` → bundle `models/` → `~/.cache/ghost/models/` | Bundled in releases; fetched & SHA-256 verified by `scripts/models.sh` in checkouts (MIT, `snakers4/silero-vad` v6.0). |
| Parakeet TDT 0.6B v3 (`parakeet-tdt-0.6b-v3/`, ~2.5 GB) | `GHOST_STT_DIR` → `~/.cache/ghost/models/parakeet-tdt-0.6b-v3/` | Downloaded once on first run (`ghostd models fetch` or onboarding) or via `scripts/models.sh parakeet` in checkouts; SHA-256 verified against pinned Hugging Face revision (`istupakov/parakeet-tdt-0.6b-v3-onnx`, CC-BY-4.0). |

## The update key

Installed releases check `https://github.com/heka-vault/ghost/releases/latest/download/latest.json`
at launch and daily (**Settings › Privacy & App › Check for updates automatically**). Updates
are signed with a passwordless minisign key pair:

- **Private key**: repository secret `TAURI_SIGNING_PRIVATE_KEY` (used only by `release.yml`,
  never printed or committed).
- **Public key**: embedded in `apps/desktop/src-tauri/tauri.conf.json` (`plugins.updater.pubkey`).

To rotate the key:

1. Generate a new key pair off-repo: `pnpm tauri signer generate -w <file> -p "" --ci`.
2. Commit the new public key in `tauri.conf.json` and cut a bridge release signed with the old
   private key so existing installs trust the new key after updating.
3. Update `TAURI_SIGNING_PRIVATE_KEY` (`gh secret set TAURI_SIGNING_PRIVATE_KEY < <file>`),
   delete `<file>`, and cut the next release normally.

Development builds from a git checkout never offer auto-updates.

## Error reports

Released builds compile in the write-only PostHog project token (`POSTHOG_PROJECT_TOKEN` passed
as `GHOST_POSTHOG_PROJECT_TOKEN` in `release.yml`; see [docs/error-reports.md](error-reports.md)).
CI builds and local checkouts omit it and have no network sender.

| Secret / Variable | Purpose | Scope |
|---|---|---|
| `POSTHOG_PROJECT_TOKEN` (secret) | Write-only project token (`phc_…`) compiled into released `ghostd` and `heka-ghost-desktop` | Build step only |
| `POSTHOG_PERSONAL_API_KEY` (secret) | Personal API key for uploading JS source maps on release tags (never compiled in) | Upload step on tags only |
| `POSTHOG_PROJECT_ID` (variable) | Numeric PostHog project ID | Upload step on tags only |

Source maps are uploaded by pinned `posthog-cli` (`scripts/posthog-cli.sh`, verified by SHA-256)
under release `ghost-desktop` at Ghost's version.

## What Each Build Says It Is

`ghostd version`, `GET /status`, and **Settings › Privacy & App** report `version` and
`build: { kind, commit, dirty }`:

- `dev`: checkout build (`make dev`, `make daemon`, `cargo run -p ghostd`).
- `deploy`: headless `make deploy` runtime under `~/.local/share/ghost/runtime/<commit>/`
  (`scripts/deploy.sh` writes `bin/ghost-build.json`).
- `release`: packaged `.deb` or AppImage (`scripts/sidecars.sh` writes
  `/usr/lib/heka-ghost-desktop/ghost-build.json`).

## Headless Service Deploy & Rollback

For a local systemd user service built from source:

- `make service-install` installs `infra/systemd/ghostd.service`.
- `make deploy` archives `HEAD`, builds release `ghostd`, runs `ghostd check`, and atomically
  switches the service drop-in.
- `make deploy-rollback` switches back to the previous build.
- `scripts/deploy.sh off` removes the deploy drop-in and returns control to the base unit file.
