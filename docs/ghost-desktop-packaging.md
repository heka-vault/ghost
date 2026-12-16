# Ghost Desktop Debian packages

Ghost Desktop is the product and the name shown at the login screen.
`ghost-desktop` owns SwayFX 0.6.1, private SceneFX 0.5 and wlroots 0.20.2, Dracula
configuration, launcher, verification tool and Wayland login entry.
It depends on `heka-ghost-desktop` at the same release version or newer.
The existing Tauri package owns the application, daemon, sidecars and their
resources. Apt installs both local files in one transaction. A single local
session file works once the application is already installed at a compatible
version or available from a configured apt repository.

Keeping the application package name lets dpkg upgrade installed copies in
place and preserves the signed Tauri updater and its `latest.json` contract.
No transitional package is needed for this release. If the application is
renamed later, release an upgrade from the old name and test it from the
old updater first. In an apt repository the old name can become a transitional
package that Depends on the new name. The renamed package must declare
versioned Breaks and Replaces for older owners of the same files. A local
Tauri update needs an explicit migration strategy because its dpkg invocation
cannot fetch a dependency from apt. Publish the final signed manifest entries
and test existing clients before retiring or changing the old endpoint.

## Supported distributions

The session targets Ubuntu 26.04 LTS on amd64 with a Wayland-capable login
manager and a normal systemd/logind user session. The application remains
available on Ubuntu 24.04, Ubuntu 26.04 and Debian 13. Ubuntu 24.04 and Debian
13 get the application only. A separately built session for either would need
its own build and native verification.

Archive candidates checked in clean containers are shown below. The FX
build needs Wayland 1.24.0, wayland-protocols 1.47, libdrm 2.4.129,
xkbcommon 1.8 and pixman 0.43 or newer, plus libdisplay-info for DRM.
The Noble and Trixie archives below fall short. GBM, EGL and GLES are
linked at build time. Mesa's EGL and DRI drivers are runtime dependencies.
Use `GHOST_BASE=sway` explicitly for a stock build.

| Archive | libwayland-dev | wayland-protocols | libdisplay-info-dev | libdrm-dev |
| --- | --- | --- | --- | --- |
| Ubuntu 26.04 | 1.24.0-2 | 1.47-1 | 0.3.0-1 | 2.4.134-3~ubuntu0.26.04.1 |
| Ubuntu 24.04 | 1.22.0-2.1build1 | 1.45-1~ubuntu0.24.04.2 | 0.1.1-2build1 | 2.4.125-1ubuntu0.1~24.04.2 |
| Debian 13 | 1.23.1-3 | 1.44-1 | 0.2.0-2 | 2.4.124-2 |

The build prints `apt-cache policy` for the whole runtime set. Resolute has
Waybar 0.15.0-1, Fuzzel 1.12.0+ds-1build1, Mako 1.10.0-1build1,
the GTK and wlroots portals at 1.15.3-2ubuntu1 and 0.8.1-1 respectively,
policykit-1-gnome 0.105-8build1, Yaru 26.04.5.1ubuntu and wdisplays 1.1.3-1.
The Qt 5 and 6 Kvantum plugins ship together in `qt-style-kvantum` 1.1.5-1 in Resolute.
Apt resolves the core runtime in Depends and the desktop components in
Recommends. Shared-library minimum versions come from `dpkg-shlibdeps`.
Keep apt's usual Recommends enabled to install the complete desktop and
the GTK fixture used by the check.

## Install, check, update and remove

Download both amd64 Debian packages for the same Ghost release. Substitute
that release's version below.

```sh
version=YYYY.MM.N
sudo apt install "./ghost-desktop_${version}_amd64.deb" "./heka-ghost-desktop_${version}_amd64.deb"
dpkg-query -W ghost-desktop heka-ghost-desktop
ghost-desktop-check
```

Log out and choose **Ghost Desktop** at the greeter. The session expects
exclusive ownership of Ghost's socket and microphone. Stop any separately
managed Ghost user service before entering the session. The packaged
supervisor uses `/usr/bin/ghostd` and verifies descriptor ABI 2 (the four
seat endpoints at 80–83 and Ghost's renewal line at 84, so a replacement
worker gets new endpoints instead of a copy of a closed connection). A
daemon that answers anything else is refused with a sentence in the session
log naming both packages; the session package also depends on the same
`heka-ghost-desktop` version. From the
checkout, `make ghost-session-check GHOST_SESSION_ARGS=--deb` runs the same
headless check. If moving from a checkout install, remove its separate
**Ghost** greeter entry with the checkout's `make ghost-session-uninstall`
after leaving that session.

The package keeps SwayFX and both private libraries under
`/usr/lib/ghost-desktop`. The compositor resolves SceneFX before wlroots
via `$ORIGIN/../lib`. SceneFX resolves wlroots via `$ORIGIN`.
The installed check verifies the resolved paths and order. The package owns no
system Sway or wlroots paths and needs no diversions. Defaults live in
`/usr/share/ghost-desktop`. Use
`${XDG_CONFIG_HOME:-$HOME/.config}/ghost-session/outputs.conf` for display rules
and the `sway/config`, `waybar/config.jsonc`, `waybar/style.css`, and
`mako/config` files under the same directory to replace the corresponding
defaults. Tools that use XDG lookup can read their normal user configuration
ahead of the session defaults.

The signed in-app updater continues to update the application only. To update
the session, download the new pair and rerun the install command with the
new version. Apt prints a logout reminder when it configures an upgrade.
The compositor in the current session keeps running until logout. Log back
in to load the new compositor and session configuration. A signed apt
repository could supply the dependency directly, distribute both upgrades via
`apt upgrade`, and coordinate incompatible revisions through package
relationships.

To remove the full product, log out of Ghost Desktop, select another desktop,
and run

```sh
sudo apt remove ghost-desktop heka-ghost-desktop
```

Remove only `ghost-desktop` to keep the application. There are no session
`prerm` or `postrm` scripts. Removal and purge leave the user's settings,
logs, models and data in place. Package installation registers the session
entry with dpkg and leaves greeter settings and the default session under
the operator's control.

## Build and release verification

From a clean checkout, run the build and install test in separate containers.
Use the same Ubuntu image and archive package versions for repeat builds.
The build verifies the pinned upstream tarball hashes, applies the production
patch series with no fuzz, and normalizes build paths, staging times and archive
ownership using the commit timestamp. The Ubuntu tag and archive are moving
inputs. Pin the image digest and use a matching Ubuntu snapshot for historical
rebuilds.

```sh
version=YYYY.MM.N
out=$(mktemp -d)
# Place the matching heka-ghost-desktop Debian artifact in "$out".
docker run --rm -e SOURCE_DATE_EPOCH="$(git show -s --format=%ct HEAD)" \
  -v "$PWD":/src:ro -v "$out":/out ubuntu:26.04 \
  /src/compositor/debian/build /out "$version"
docker run --rm --device /dev/dri/renderD128 -v "$PWD":/src:ro -v "$out":/bundle:ro ubuntu:26.04 \
  /src/scripts/distro-check.sh --ghost-desktop-deb \
  "/bundle/ghost-desktop_${version}_amd64.deb" \
  "/bundle/heka-ghost-desktop_${version}_amd64.deb" /src
```

The build needs no GPU. The headless runtime check requires an accessible
DRM **render node**. Never pass a display card, input devices or the login
bus. The command above assumes the test user has render permissions.
On hosts with group-only access, after creating the fixture user inside
the test container add it to the numeric group owning the render node
before running the check. The shared distro script does not yet do that.
A GPU-less runner cannot exercise this check. Forcing software GLES alone
failed at allocator creation. Use a render-capable runner, or add and
test a surfaceless allocator before enabling this step on generic CI.

The workflow adds the session after signing and manifest generation for the
application and publishes it alongside the existing artifacts. These workflow
changes have **not run in CI**. The release test requires the matching daemon
to report ABI 2. The pre-integration application artifact can only verify
the session's headless fixture and package lifecycle with the test script's
`--headless-only` option. A real greeter login, logind seat, physical displays,
portal sharing, panel usability, keyring unlock and the voice loop require
a workstation test.

## Local package inspection

The Ubuntu 26.04 build for local testing uses release version `2026.12.5`
and the published `heka-ghost-desktop_2026.12.5_amd64.deb` as its application
dependency. That published application returns “unknown command” for
`desktop-session-abi`. Integrate the daemon's compositor worker and make
`/usr/bin/ghostd desktop-session-abi` print `2` (since 16 December) before
shipping the session.

The 15 December SwayFX package is **24,629,096 bytes** (previous stock
build 6,969,112). SHA-256 is
`69765320eb3b9a5b2e29585be23ad845a73c00bb7359af8b7564f953ab10461b`.
The build used an empty Ubuntu 26.04 container and the session base
commit timestamp. No claim of bit-for-bit reproducibility across mirrors.

Under `/usr/share/doc/ghost-desktop`, `upstream-source.tar.gz` includes
the hash-verified SwayFX, SceneFX, wlroots and Dracula GTK source archives
along with the protocol and manufacturer data. `ghost-source.tar.gz`
includes the patch series, build and install scripts, compositor hooks
and themes. Extract the deb with `dpkg-deb -x` to retrieve the archives
on minimal systems whose dpkg configuration excludes documentation.
The copyright file includes MIT notices for the compositor, libraries
and Dracula ports and references the versioned GPL-3 text for the
Dracula GTK, cursor and Kvantum assets. The full GTK source carries
the upstream licence. The theme selector lives in the desktop defaults.
The two Kvantum assets live under `/usr/share/Kvantum/GhostDracula`
because the plugin ignores XDG_CONFIG_DIRS for artwork.

`lintian --allow-root --display-info` exited successfully with these tags.

```text
W: ghost-desktop: copyright-refers-to-versionless-license-file usr/share/common-licenses/GPL
I: ghost-desktop: arch-dep-package-has-big-usr-share 28155kB 93%
I: ghost-desktop: hardening-no-bindnow [usr/lib/ghost-desktop/lib/libscenefx-0.5.so]
I: ghost-desktop: hardening-no-bindnow [usr/lib/ghost-desktop/lib/libwlroots-0.20.so]
I: ghost-desktop: hardening-no-bindnow [usr/lib/ghost-desktop/lib/xim-locale.so]
```

The versionless reference comes from Ubuntu's reproduced pnp.ids
notice. The three private libraries use lazy binding. The package
includes both the theme assets and their corresponding source.

A separate Ubuntu 26.04 container installed the published application,
Ubuntu Sway and the session. Reinstalling the final deb and running
`make ghost-session-check GHOST_SESSION_ARGS=--deb` as the fixture user
verified the greeter entry, portal defaults, private libraries, GTK
window identity and readable frame. Dpkg reported separate owners for
both compositor binaries. An offscreen Qt 6 Kvantum preview opened
both GhostDracula.kvconfig and GhostDracula.svg. This was a headless
fixture test. The old published daemon cannot validate the voice loop.
