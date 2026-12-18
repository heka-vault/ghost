# Set up Ghost: a guide for the person's coding agent

You are a coding agent (Claude Code, Codex, Cursor or another) on a person's Linux computer.
They asked you to set up Ghost, a 100% local dictation companion for Linux
(<https://heyghost.app>, source at <https://github.com/heka-vault/ghost>). Read all of this
before you run anything. Do the steps in order. Each step gives the exact command, run as the
person's own user, and what a correct result looks like.

## Never do these

1. Never read, copy, move or type any password, API key or token into Ghost, a file or a
   command line. That includes your own sign-in or subscription. Never ask the person to paste a
   key into this chat.
2. Never change Ghost's `~/.config/ghost/` or `~/.local/share/ghost/` permissions or files by hand.
3. Never open the microphone or trigger a dictation yourself.
4. Never run `curl … | sh`, add an apt repository, or edit a system file. Never type or see
   the person's login password.
5. If something is not in this guide, or a result is not what it says, stop and ask.

## 1. Tell the person what Ghost is, and get a yes

Say this in your own words, then ask whether to go ahead. Do nothing else until they say yes.

- Ghost is a local dictation app for Linux: your microphone stays closed at rest, and only opens
  when you hold/tap your dictation key or trigger it manually.
- Speech recognition runs 100% locally on your CPU using Parakeet TDT 0.6B v3 and Silero VAD via
  ONNX Runtime. Audio never leaves your computer.
- Text is inserted directly at your active cursor (via GNOME Shell helper or Wayland
  RemoteDesktop portal) or copied to your clipboard on fallback.
- Optional post-pass Tidy can clean up text via Claude Code or OpenRouter if you enable it, or
  stay completely off.
- Text-only dictation History (never audio) is stored locally with `0600` permissions and
  configurable retention (including Off).
- Released builds send scrubbed opt-out crash/error reports containing no words or audio; you
  can turn this off in Settings.
- The download is ~180 MB (`.deb`) or ~240 MB (AppImage), plus ~2.5 GB once for Parakeet.
- Installing the `.deb` needs their password once, typed by them in their own terminal.

## 2. Check the computer

```bash
uname -sm; . /etc/os-release; echo "$ID $VERSION_ID"
echo "session: ${XDG_SESSION_TYPE:-none} ${WAYLAND_DISPLAY:-} ${DISPLAY:-}"
pactl info 2>/dev/null | grep '^Server Name' || ps -C pipewire,pulseaudio -o comm= || echo "no sound server"
df -h --output=target,avail "$HOME" /tmp
command -v ghostd heka-ghost-desktop || echo "Ghost: not installed"
```

Read the result:

- **`Linux x86_64`** is required.
- **`ubuntu 24.04`, `ubuntu 26.04` or `debian 13`**: use the `.deb`. Other x86-64 Linux
  distros (Arch, Fedora, …): use the AppImage (needs FUSE 2, or run with
  `--appimage-extract-and-run`).
- **Display session**: `wayland` or `x11` is required.
- **Disk space**: at least 4 GB free in `$HOME` and 500 MB in `/tmp`.
- **Already installed**: stop, run `ghostd version`, and tell the person they can check for
  updates in **Settings › Privacy & App**.

## 3. Download the latest release and verify SHA-256

```bash
dir=$(mktemp -d) && chmod 755 "$dir" && cd "$dir" &&
curl -fsSL https://api.github.com/repos/heka-vault/ghost/releases/latest -o release.json &&
read -r tag name size sha url < <(python3 -I -c '
import json, sys
r = json.load(open(sys.argv[1]))
a = next(a for a in r["assets"] if a["name"].endswith(sys.argv[2]))
print(r["tag_name"], a["name"], a["size"], a["digest"].removeprefix("sha256:"), a["browser_download_url"])
' release.json _amd64.deb) &&
case "$url" in https://github.com/heka-vault/ghost/releases/download/*) ;; *) echo "unexpected URL: $url"; false;; esac &&
echo "release $tag: $name, $((size / 1000000)) MB" &&
curl -fL --progress-bar -o "$name" "$url" &&
echo "$sha  $name" | sha256sum -c - &&
echo "ready: $dir/$name"
```

For the AppImage, replace `_amd64.deb` with `_amd64.AppImage`.

## 4. Install

Ask the person to run this in their own terminal (with the path from step 3):

```bash
sudo apt install /tmp/tmp.XXXXXXXXXX/heka-ghost-desktop_VERSION_amd64.deb
```

Then verify:

```bash
ghostd version
```

**AppImage instead**: move the file to `~/Applications/`, `chmod +x` it, and run
`~/Applications/<file> ghostd command install` to install `~/.local/bin/ghostd`.

## 5. Download Parakeet Speech Model

```bash
ghostd models status; nohup ghostd models fetch > /tmp/ghost-models.log 2>&1 &
```

Monitor progress with `tail -1 /tmp/ghost-models.log`. You can open Ghost right away; the app
picks up the in-progress download automatically.

## 6. Open Ghost & Complete Guided Setup

Ask the person to launch **Ghost** from their application menu (do not launch it from your
shell). Ghost's 3-step onboarding walks them through:

1. Verifying the local Parakeet speech engine.
2. Enabling their global dictation hotkey, auto-typing permission, and Escape-to-cancel via
   GNOME's desktop portals (plus the optional GNOME Shell helper for native UTF-8 commit).
3. Testing live dictation in the built-in sandbox.

Once open, verify the daemon is healthy:

```bash
ghostd status
```

## Undo / Uninstall

Run `ghostd uninstall --dry-run` to preview every file Ghost created, or use **Settings ›
Privacy & App › Uninstall Ghost**. `ghostd uninstall --keep-data --yes` removes app storage
and models while preserving dictation settings and passwords; `--all` removes everything after
explicit confirmation.
