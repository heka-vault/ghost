# Run the Ghost desktop on Ubuntu 26.04

The Ghost desktop is a Wayland login session built from SwayFX 0.6.1, SceneFX 0.5 and wlroots 0.20.2 with the Dracula theme. Ghost can inspect the screen, draw cues, and act on what you say through a private connection established when the session starts. The proof of concept is to open T3 Code, start a thread in the Ghost project, dictate and send a message, then switch threads and answer the agent by voice. [Proof of concept #258](https://github.com/heka-vault/ghost/issues/258)

The session has floating windows, an app launcher, a 42 px panel and notifications. The cyan outline shows keyboard focus. Server title buttons minimise, toggle maximise and close from left to right. Ghost's restore operation brings a minimised window back. GTK applications can draw their own controls. It uses your existing files, Ghost settings and vault, and PipeWire devices. Ubuntu's GNOME desktop stays available in GDM. Starting from the greeter and unlocking the screen use your usual login controls.

## Install and check

For Ubuntu 26.04 release packages and the **Ghost Desktop** login entry,
see [Ghost Desktop Debian packages](ghost-desktop-packaging.md). The
commands below build and register the checkout's **Ghost** session.

Use the Ubuntu 26.04 checkout that contains the compositor, desktop pieces and matching Ghost worker. Install the matching Ghost `.deb` or select a matching deployed daemon with `make deploy` before logging into Ghost. See [Ghost releases](releasing.md).

```sh
make ghost-session-install GHOST_SESSION_ARGS=--dry-run
make ghost-session-system
make ghost-session-install
make ghost-session-check
```

The first command prints the exact root commands. You can run them individually in place of `make ghost-session-system`. They install Ubuntu packages and register `/usr/share/wayland-sessions/ghost.desktop` and its launcher at `/usr/local/bin/ghost-wayland-session`. All four targets accept `GHOST_SESSION_ARGS=--dry-run`.

The production compositor uses GBM and GLES2. The headless check needs access to a Mesa render node. The default theme includes private GTK and cursor assets and a Kvantum theme. The checkout installer links its assets as `$XDG_CONFIG_HOME/Kvantum/GhostDracula` (normally under `~/.config`), leaving existing theme selectors alone. The Debian package supplies them under `/usr/share/Kvantum/GhostDracula`. Use `GHOST_BASE=sway make ghost-session-install` only for an explicit stock build.

The user build goes into `${XDG_DATA_HOME:-$HOME/.local/share}/ghost-session` and uses its own wlroots library. GDM must see the same `XDG_DATA_HOME` as the installer if you set it. The check lists the installed versions, source and patch hashes, GDM files, packages and portal configuration. It also starts the installed build headlessly, maps a synthetic GTK window and checks that a client receives its window identity and can read the frame over the private descriptors.

If you enabled the headless Ghost user service, run `make service-off` before testing this session. Close any Ghost window and stop any `make dev` run before logging out. The session supervisor needs exclusive ownership of the running daemon and its microphone. You can restore the user service with `make service-on` after returning to GNOME.

## Log in and use Ghost

Save your work and log out. At GDM select your account, use the gear menu, select **Ghost**, then sign in. On the first login you should see a floating-window desktop with a panel, app launcher, notifications and the volume control. Ghost starts when the compositor and user audio services are ready. Say “Hey Ghost” and check that you hear the reply before trying “Open T3.”

The supervisor selects `~/.local/share/ghost/runtime/current/bin/ghostd` when that deployment exists, honoring `GHOST_RUNTIME_DIR` if set at login, and uses the packaged `/usr/bin/ghostd` otherwise. It resolves the deployment to a specific commit for each start and verifies that the daemon advertises session descriptor ABI 2: four seat endpoints at descriptors 80–83 and a renewal line at 84, over which Ghost asks the supervisor for new endpoints whenever a desktop worker is replaced. A daemon from another release is refused with a sentence in the session log. The installed Ghost app adopts the session daemon when opened from the app launcher. You can stop or start Ghost without logging out by running `ghost-session stop` or `ghost-session start` in a terminal inside the session. The terminal command sends a request to the session supervisor. Inspect the session log if Ghost fails to start. Close or restart voice-driven apps normally when Ghost is stopped.

Launch T3 Code, Chrome, Slack and Discord from the session launcher. Recognized packaged launchers get `--ozone-platform=wayland --enable-wayland-ime --wayland-text-input-version=3`. For recognized user-local desktop entries the app menu also offers a **(Wayland)** entry. To apply new flags, quit every instance of the app first, including its background tray process. The app must ship a Chromium/Electron version that supports Wayland text input v3. Check Chrome's `chrome://version` command line or the application's process arguments if dictation falls back to its older input behavior.

To return to GNOME, save your work and log out with **Super+Shift+E**. Select **Ubuntu** in GDM's gear menu and sign in. GDM can remember your last choice. From GNOME, run `make ghost-session-uninstall` to remove the private install and GDM registration. Shared APT packages stay available to Ubuntu and other applications. Session logs and personal configuration can be removed separately after you finish troubleshooting.

## Audio, keyring and desktop services

| Area | What to expect and what to do |
| --- | --- |
| Audio | PipeWire, PipeWire Pulse and WirePlumber use the same systemd user manager, device rules and settings as GNOME. The reSpeaker's source and output remain the same nodes when available. Use `wpctl status` or the mixer to check that the reSpeaker source (or the existing `ghost.mic` path) is selected and that the desired reSpeaker or speaker sink is the default. Fix a changed default with `wpctl set-default NODE_ID`. Ghost still honors the input and wake device settings in `~/.config/ghost/settings.env`. |
| Keyring and vault | GDM's existing PAM stack can unlock the GNOME Login keyring on password login when the passwords match. The session imports its display environment into D-Bus activation and systemd. Ghost uses the same Secret Service keyring and vault, including the Jev password. For automatic login, fingerprint login or a mismatched keyring password, unlock the Login keyring when prompted or in Passwords and Keys (`seahorse`). |
| GNOME settings services | GNOME Shell and its settings daemons are absent. Use the panel for volume and network, the Sway config for keyboard layout and shortcuts, and Ubuntu's user services for audio and device policy. If you need a GNOME-specific accessibility or color-management feature, use the Ubuntu session for that task. |
| Locking | **Super+L** runs Swaylock. Swayidle requests a lock after ten minutes and before sleep. Unlock through Swaylock with your login password. Check both paths on the workstation before relying on unattended locking. |
| Power and lid | systemd-logind still applies the workstation's power and lid policy. Swayidle handles the pre-sleep lock. Use `loginctl` to inspect the session and `systemctl suspend` to test the configured sleep policy. If the lid action differs, check the system's logind configuration and any running inhibitors with `systemd-inhibit --list`. |
| Removable media | UDisks and GVfs provide devices in Files. Select the device there to mount it and eject it before unplugging. |
| Network and Bluetooth | NetworkManager and BlueZ remain system services. Use the NetworkManager and Blueman tray applets for selection and pairing. The polkit agent presents authentication prompts. |
| Scaling | The GNOME monitor layout is separate. Create `~/.config/ghost-session/outputs.conf` with Sway output rules such as `output eDP-1 scale 1.5`, or test an adjustment in Displays (wdisplays) after the desktop pieces are installed. Log out and back in to apply saved rules. |
| Fonts and cursor | The session uses Ubuntu fonts and the Dracula cursor. GTK applications can read the packaged session defaults and your user GTK overrides. Use `seat seat0 xcursor_theme THEME SIZE` in the output configuration for a local compositor cursor override. |
| Portals | GTK handles file picking and desktop integration. The desktop integration patch enables wlroots screen-sharing and screenshot backends for the selected portal executable. Test an actual share and cancel dialog before relying on it. |

## Update and report problems

Log into Ubuntu, update the checkout and rerun `make ghost-session-system`, `make ghost-session-install` and `make ghost-session-check`. Changes to the pinned compositor or Ubuntu dependency versions trigger a fresh build. Log into Ghost again to pick up the result. Update the packaged or deployed daemon from the same integration revision when the private compositor protocol changes.

Include the checkout SHA, the output from `make ghost-session-check` and the relevant lines from `${XDG_STATE_HOME:-$HOME/.local/state}/ghost-session/session.log`. That file includes compositor, desktop components and daemon output. For portal or audio problems include the relevant output of `journalctl --user -b -u xdg-desktop-portal -u xdg-desktop-portal-wlr -u pipewire -u wireplumber`. For login failures include the time of the attempt and relevant GDM logs from `journalctl -b -u gdm`. Inspect the logs for personal data before sharing.
