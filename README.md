<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/lockup-dark.png">
    <img src="docs/brand/lockup-light.png" alt="Ghost" height="56">
  </picture>
</h1>

[![ci](https://github.com/heka-vault/ghost/actions/workflows/ci.yml/badge.svg)](https://github.com/heka-vault/ghost/actions/workflows/ci.yml)

**Ghost floats over your work when you call it.** With floating on, say "Ghost" and it comes forward beside
whatever you are doing, with no window: you see it listen, a beam to each app and agent it
reaches for, and its voice moving as it answers. When you are done it falls back to a thin line
at the bottom of the screen.

<p align="center">
  <img src="docs/screenshots/floating-hero.webp" alt="Ghost floating beside an editor, a terminal and a browser, with beams lit to six places it is looking in: Linear, Docs, Agents, Memory, Calendar and GitHub" width="100%">
</p>

Ghost is a voice-first personal assistant that runs on your own Linux machine. Talk to it and
it answers out loud, uses the apps you connect (GitHub, Linear, your calendar, any app that
speaks the Model Context Protocol), and tells you what it changed. It keeps a team of agents,
each with its own job, voice, memory and look; they can work on a schedule with nobody there
and leave what they found on a list for you. A desktop app shows the day, the live
conversation, what Ghost is watching and every change it made.

### Over your desktop

Floating, Ghost shows what a voice can't: the state, where Ghost is looking, and a change or
a question that needs your answer, in a card with buttons. It shows no transcript, never takes
the keyboard, and lets every click through except its own buttons. It is off until you turn it
on in Settings › General, and it needs an X11 session or XWayland (GNOME on Wayland has it by
default). More in [docs/floating-room.md](docs/floating-room.md).

<p align="center">
  <img src="docs/screenshots/floating-loop.webp" alt="One whole turn: Ghost comes forward from a line of light, listens, sends beams to six places, speaks, says goodbye and falls back to the line" width="100%">
</p>

<table>
  <tr>
    <td width="33%"><img src="docs/screenshots/floating-speaking.webp" alt="Ghost speaking, the light around it following its voice"></td>
    <td width="33%"><img src="docs/screenshots/floating-yes.webp" alt="In the corner, a change waiting for a yes: Close app#151 as a duplicate of #148? Yes, No, or say it"></td>
    <td width="33%"><img src="docs/screenshots/floating-question.webp" alt="An agent's question: Accounting asks whether to send the Q3 summary now or wait, with its two answers as buttons"></td>
  </tr>
  <tr>
    <td align="center"><sub>Speaking</sub></td>
    <td align="center"><sub>A change waiting for your yes, in the corner</sub></td>
    <td align="center"><sub>An agent's question</sub></td>
  </tr>
</table>

<sub>Taken from the desktop app's mock (`make screenshots`) over a made-up desktop: the
floating page is the real one; the windows behind it and every word on screen are invented.</sub>

**You decide how much it does on its own.** By default Ghost does what you ask and says what it
did; your permissions name what it must ask about first or never do. Every change is in an
audit log. There is no undo: to reverse something, ask for the opposite change.

**Status.** Ghost is young and built for one person's desk. It works end to end on a stock
machine (this README was checked on a clean Ubuntu 24.04 install), but expect rough edges:
see [What's rough](#whats-rough). Linux only today.

<p align="center">
  <img src="docs/screenshots/home.webp" alt="Ghost's desktop app: the conversation with Ghost, what waits for you as messages, and the agents on the rail" width="100%">
  <br><sub>The desktop app opens on the conversation: what was said, then what waits for you, and the agents on the rail.</sub>
</p>

## Before you install: what to know

- **It listens.** While it runs, Ghost keeps your microphone open to hear its name (unless you
  turn listening off). Before the wake word, audio goes only to models running on your CPU and
  is not sent anywhere. Details and what is kept: [Privacy](#privacy).
- **After the wake word, your words go to the model provider you choose** (Anthropic,
  OpenRouter, OpenAI, …), unless you choose a local model. Your voice itself leaves the
  machine only if you turn on the optional realtime voice.
- **It keeps things on your machine:** conversation transcripts, an audit log of every change,
  and, with the trained wake detector only, recordings around the wake word to learn your voice
  (see Privacy for what is kept and how to delete it).
- **It acts.** Connected apps are used for real: by default Ghost makes the changes you ask for
  and tells you; set what it must ask about first in Settings › Permissions.
- **It works best with, and has only been tested with, one microphone:** a reSpeaker XVF3800
  USB microphone array with the speakers plugged into it. Other microphones work, but a
  laptop's built-in one hears much worse, above all in a noisy room. See [Sound](#sound).
- **It is early software**, built on one desk. Linux only, x86-64: Ubuntu 24.04 and 26.04 and
  Debian 13 by the .deb, Arch, Fedora and others by the AppImage. See [What's rough](#whats-rough).

## Install

### Get started with your agent

Already use Claude Code, Codex, Cursor or another coding agent on this machine? Paste this into it:

```text
Read https://heyghost.app/agents.md in full before you do anything, then set up Ghost on this computer by following it. Before you install anything, tell me what Ghost will do on this computer and wait for my yes. Ask me before any step that needs my password, and never ask me to paste a key or password into this chat.
```

It follows [docs/agent-setup.md](docs/agent-setup.md) (served as
<https://heyghost.app/agents.md>): it tells you what Ghost will do here and waits for your
yes, checks the computer, downloads the latest release and checks its SHA-256, asks you to run
the one `sudo apt install` yourself, fetches Ghost's ears and voice, and connects itself to
Ghost as an outside tool. It never handles your keys: you type those into Ghost.

### By hand

On Ubuntu 24.04 or 26.04, or Debian 13 (x86-64), from the [latest release](https://github.com/heka-vault/ghost/releases/latest):

1. **Download** `heka-ghost-desktop_<version>_amd64.deb` (or the `.AppImage`, below).
2. **Install** it: open it with App Center, or
   `sudo apt install ./heka-ghost-desktop_<version>_amd64.deb`. apt brings what it needs
   (WebKitGTK, eSpeak NG, and `pactl` from pulseaudio-utils, the sound tools only).
3. **Open Ghost** from the app menu. The first run walks you through the rest: its ears and
   voice (Parakeet and Kokoro, 2.9 GB, downloaded once by the app with progress; nothing is
   left for you to fetch by hand), connecting a model (a key from Anthropic, OpenRouter or
   OpenAI, or a local Ollama or LM Studio), the microphone, the wake word, a voice, an app, an
   agent and a first question. Each step can be skipped.

**The AppImage** is for other distributions (Arch, Fedora, …): `chmod +x
heka-ghost-desktop_*.AppImage` and run it. It carries what Ghost needs that a distribution
may not have or keeps elsewhere (eSpeak NG and its data, ONNX Runtime, WebKitGTK); from the
system it needs an ordinary desktop: PipeWire, ALSA, X11 or XWayland, Mesa and fonts. To run it
it needs FUSE 2 (`libfuse2t64` on Ubuntu, `fuse2` on Arch: `sudo pacman -S fuse2`); without it,
run it with `--appimage-extract-and-run`. It puts no `ghostd` on your PATH by itself:
Settings › General › **Install the ghostd command** (or `./heka-ghost-desktop_*.AppImage ghostd
command install`) writes `~/.local/bin/ghostd`, which runs the AppImage, so every `ghostd`
command in these docs works.

**Debian 12 and older** are not supported: Ghost is built on Ubuntu 24.04, and its binaries
need the newer C library (glibc 2.39) that Debian 13 has and Debian 12 does not.

**No microphone?** Ghost still works typed: skip the first run's microphone and wake steps
and type to it (the box at the bottom of Ghost's conversation, or the last step). It still downloads its ears
and voice, and it needs a working sound output, since it answers out loud as well as on
screen. Turn listening off (the switch by the brand, or Settings › Sound) to keep it from
looking for a microphone.

**Speakers, not headphones?** Ghost's echo canceller keeps it from hearing its own voice:
the first run's **Set it up**, **Install** in Settings › Sound, **Repair** on the microphone's
note, or `ghostd echo-cancel on` from a terminal (`off` removes it). It is a user service
that runs your system's PipeWire, so it needs no password; Ghost offers it only where it
helps, not on a headset or a microphone that cancels echo itself. On a machine whose sound
runs on PulseAudio rather than PipeWire it can't be set up, and Ghost says so; use
headphones there.

**Updates.** Ghost checks for a new release when it starts and once a day, and says
"Update available" on the rail; Settings › About shows what's new and has **Update and
restart** (the .deb asks for your password once; the AppImage replaces itself). The check is
one request to GitHub carrying nothing about you; turn it off there. Your settings, agents
and memory in `~/.config/ghost` and `~/.local/share/ghost` stay as they are.

## Uninstall

The package removes the app and nothing in your home folder: what Ghost keeps there (your
settings, transcripts, recordings and passwords) is yours to remove, so run this first, as
yourself, not with `sudo`:

```bash
ghostd uninstall --dry-run   # what Ghost left on this computer, by kind, with sizes
ghostd uninstall             # asks about each kind; your data and passwords default to No
```

`--keep-data` removes everything but your data and passwords; `--all` removes those too
(it asks once; `--yes` doesn't ask). It quits Ghost first, and ends with the one line that
finishes: `sudo apt remove heka-ghost-desktop`, or which AppImage file to delete. The same
list is in Settings › General, **Remove Ghost from this computer**, which quits the app and
removes what you chose (from the AppImage, use that, or install the `ghostd` command first:
Settings › General).
The kinds:

1. **What keeps running or starts by itself**: the echo canceller's service (stopped; your
   microphone and speakers go back to what the system chooses), Start at login, and the
   GNOME Shell helper if you installed it.
2. **Ghost's entries in your other tools**: Ghost taken out of Cursor's, Codex's or Claude
   Code's settings by their own command or from their file, the copies Ghost made of those
   files, and the keys they used to reach Ghost. Ghost never writes Claude Code's
   `~/.claude.json`; without `claude` installed it shows the command to run.
3. **The speech models** Ghost downloaded (about 2.9 GB).
4. **The app's own storage**: the window's storage and cache, its log and choices.
5. **Your data**: Ghost's folder (settings, apps, rules, agents and their memory, skills,
   outputs), the database with every transcript and the audit, kept wake takes (recordings of
   your voice), the Hearing test's recordings, and error reports kept here.
6. **Your passwords**: the vault and its key in your login keyring. Every password saved in
   Ghost is deleted and cannot be recovered.

**Already removed the package?** The echo canceller stops starting by itself once Ghost is
gone (its unit waits for a link to the installed Ghost). The rest is in these places; quit
anything of Ghost's still running, then delete what you want gone:

<!-- uninstall-by-hand: every path ghost_core::leftovers::by_hand() names; a test holds the two together -->
- Running: `systemctl --user disable --now ghost-echo-cancel.service`, then
  `~/.config/systemd/user/ghost-echo-cancel.service`,
  `~/.config/systemd/user/default.target.wants/ghost-echo-cancel.service`,
  `~/.config/ghost/echo-cancel.conf`,
  `~/.config/pipewire/pipewire.conf.d/50-ghost-allowed-rates.conf`,
  `~/.config/wireplumber/wireplumber.conf.d/51-ghost-sink-driver.conf`,
  `~/.config/pipewire/pipewire.conf.d/90-ghost-echo-cancel.conf`,
  `~/.local/state/ghost/installed`; `~/.config/autostart/heka-ghost-desktop.desktop`;
  `~/.local/share/gnome-shell/extensions/ghost-desktop@heka.dev`; from a checkout,
  `~/.config/systemd/user/ghostd.service`,
  `~/.config/systemd/user/default.target.wants/ghostd.service`,
  `~/.config/systemd/user/ghostd.service.d`.
- Other tools: the `ghost` entry in `~/.cursor/mcp.json`, `~/.codex/config.toml` or Claude
  Code (`claude mcp remove --scope user ghost`); `~/.cursor/mcp.json.ghost-backup-*`,
  `~/.codex/config.toml.ghost-backup-*`; `~/.local/share/ghost/clients`;
  `~/.local/share/applications/heka-ghost-desktop.Cancel.desktop`.
- Speech models: `~/.cache/ghost`.
- The app's storage: `~/.local/share/dev.heka.ghost`, `~/.cache/dev.heka.ghost`,
  `~/.config/dev.heka.ghost`, `~/.local/share/heka-ghost-desktop`,
  `~/.cache/heka-ghost-desktop`, `~/.local/state/ghost`, `$XDG_RUNTIME_DIR/ghost`.
- Your data: `~/.config/ghost`, `~/.local/share/ghost/ghost.db`,
  `~/.local/share/ghost/ghost.db-wal`, `~/.local/share/ghost/ghost.db-shm`,
  `~/.local/share/ghost/wake/takes`, `~/.local/share/ghost/debug-audio.log`, `~/.local/share/ghost/hear`,
  `~/.local/share/ghost/reports`, and the rest of `~/.local/share/ghost`.
- Your passwords: `~/.local/share/ghost/passwords.vault`,
  `~/.local/share/ghost/passwords.vault.lock`, and the key in your login keyring
  (`secret-tool clear application ghost ghost passwords-vault-key`, or "Ghost passwords vault
  key" in Passwords and Keys).
<!-- /uninstall-by-hand -->

Ghost's log lines are in your journal (`journalctl --user -t ghostd`), which the system
rotates; Mesa's shader cache (`~/.cache/mesa_shader_cache`) is shared by every app that draws
with it.

## Build from source

You need a Linux desktop with PipeWire (Ubuntu 24.04 or later, Fedora, Arch and the like), about
15 GB of disk, 8 GB of RAM (16 to build comfortably), a microphone and speakers or a headset, and
one of: an Anthropic, OpenRouter or OpenAI key, or a local Ollama or LM Studio.

```bash
git clone https://github.com/heka-vault/ghost.git && cd ghost
scripts/prereqs.sh     # what is missing, and the one command that installs it (it never runs sudo)
make setup             # build, fetch the speech models (~2.9 GB), seed ~/.config/ghost, check
make dev               # the daemon and the desktop app, logging to this terminal; Ctrl+C stops both
```

`scripts/prereqs.sh` names the system packages for Ubuntu/Debian, Fedora and Arch. On Ubuntu it
comes to:

```bash
sudo apt install build-essential cmake pkg-config git curl xz-utils clang lld libclang-dev \
  libssl-dev libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev \
  libxdo-dev libpipewire-0.3-dev libspa-0.2-dev libpulse-dev libasound2-dev libespeak-ng-dev \
  libopus-dev pulseaudio-utils
```

and the toolchains each come from their own installer: [rustup](https://rustup.rs) (the Rust
version is pinned in `rust-toolchain.toml` and fetched on the first build), Node.js 22 or later
with `corepack enable` (pnpm's version is pinned in `package.json`), and
[uv](https://docs.astral.sh/uv/) for the Python tools.

How long: on a 6-core desktop with a fast connection, `make setup` took about 6 minutes from a
clean clone (the Rust build about 4.5, the downloads the rest) and `make dev` about 4 more the
first time, to build the desktop window. Expect two to three times that on a laptop.

Until a model is connected, the window offers **Finish setup**, the first-run steps: connect a model, let
Ghost hear you, say "Hey Ghost", see what Ghost keeps and sends, pick a voice, connect an app,
ask something. Agents come later: ask Ghost to hire one, or choose **All agents** on the rail, then **New agent**.
Each step can be skipped, and the steps below do the same from a terminal.

## Connect a model

Ghost uses one model connection for everything (ADR 0037). **Settings › Model** and the first
run start with your subscription (ADR 0078): Claude Code, OpenAI Codex or Google Antigravity,
each installed with its maker's own installer and signed in with its own sign-in from a button
there, and **Use it** (Claude Code today; the other two are coming next). Ghost uses your own
program as its makers allow; it is not another harness for it. Every other way below is set in
`~/.config/ghost/settings.env`, which holds settings only, never a password:

| You have | `settings.env` | The password, in Ghost's vault |
|---|---|---|
| An Anthropic API key | `GHOST_LLM_PROVIDER=anthropic` | `ANTHROPIC_API_KEY` |
| An OpenRouter account | `GHOST_LLM_PROVIDER=openrouter` | `OPENROUTER_API_KEY` (or **Sign in** in Settings, nothing to copy) |
| An OpenAI key | `GHOST_LLM_PROVIDER=openai` | `OPENAI_API_KEY` |
| Ollama on this machine | `GHOST_LLM_PROVIDER=ollama` and `GHOST_LLM_MODEL=<a model you pulled>` | none |
| LM Studio on this machine | `GHOST_LLM_PROVIDER=lmstudio` and `GHOST_LLM_MODEL=<the loaded model>` | none |
| Any address that speaks Anthropic's or OpenAI's API | `GHOST_LLM_PROVIDER=custom`, `GHOST_LLM_BASE_URL=…`, `GHOST_LLM_PROTOCOL=anthropic` or `openai`, `GHOST_LLM_MODEL=…` | `LLM_API_KEY` |
| Claude Code, installed and signed in on this computer | `GHOST_LLM_PROVIDER=claude-code` (and `GHOST_LLM_MODEL=haiku`, `sonnet`, `opus` or another name it takes; `haiku` when empty) | none: Ghost runs the program, signed in as it is |

**Claude Code.** When Claude Code is signed in on this computer, the first run offers it first:
Ghost runs that program to answer you, one process per conversation, with its own tools,
settings, hooks, plugins and apps off; Ghost's tools reach it through Ghost's own gate
([ADR 0069](docs/adr/0069-ghost-can-run-the-operators-own-claude-code-as-its-model.md)). Ghost
never reads or copies its sign-in and never signs it in: if it isn't signed in, run
`claude auth login` in a terminal, then Look again. Replies count against your Claude plan's
limits, the same ones your coding uses (or are billed to its API key, if it is signed in with
one). Every turn counts: what you say, each tool Ghost calls and the answer after it, and
Claude Code's own prompt on top of Ghost's. When the plan's limit is reached Ghost says so
and answers again when it resets, or with another model you choose. Ghost doesn't use a
second, faster model or start answering before you finish with this connection, so the first
word is about 0.6 s after a turn ends on Haiku.

Save the password from the desktop (on **Settings › Model**, where it is used) or the terminal; it is read
without echo and never shown again:

```bash
target/debug/ghostd passwords set ANTHROPIC_API_KEY
```

Then, with Ghost running (`make dev`, `make start` for the daemon alone, or
`target/debug/ghostd run` by hand), check it:

```bash
target/debug/ghostd llm test
```

It sends a fixed synthetic prompt and reports how soon the first word comes back and whether
streaming, tool calls and the prompt cache work. Under about a second to the first word feels
like a conversation; past 1.5 s Ghost puts a note on its list saying what would help. A change
to `settings.env` applies from the next session (`make reload` restarts the daemon).

Every `ghostd` command reads `settings.env` itself, so `ghostd run`, `check`, `llm test`,
`passwords` and `listening` behave the same by hand as from `make` or the service. A variable
exported in the shell you start it from wins over the file for that start (an empty one too),
and **Settings › Model** and **Settings › Developer › Passwords** say which ones come "from the environment
Ghost was started in"; a password is never read from the file.

**A key from the shell is offered, not used** ([#137](https://github.com/heka-vault/ghost/issues/137)).
A provider's key or address that only the environment Ghost was started in holds
(`ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN`, `ANTHROPIC_BASE_URL`, `OPENAI_API_KEY`,
`OPENROUTER_API_KEY`, `LLM_API_KEY`, `TYPESAFE_API_KEY`, `ELEVENLABS_API_KEY`) was put there by
another tool or a shell, so Ghost does not run or bill on it until you choose it: the first
run's model step and **Settings › Model** name it with a **Use it** button, which writes
`GHOST_LLM_FROM_ENV=<the names>` to `settings.env` (names, never a value). Until then Ghost says
it has no model, as with no key at all. To keep the old behaviour for a start from your own
shell, `export GHOST_LLM_FROM_ENV=1` (every one of them; `make dev` and `make start` pass it
through); `GHOST_LLM_FROM_ENV=0` uses none. Ghost's own settings (`GHOST_*`) and a name you
wrote in Ghost (`GHOST_LLM_PASSWORD`, an app's `${NAME}`) are yours and are read as before.
An install that already answered on such a key before this change keeps it, with a note on the
waiting list until you choose; `ghostd llm test` and `ghostd check` say which they are.

**What it costs.** A spoken turn sends about 7,000 tokens of prompt and tools, almost all of it
read from the prompt cache, and gets a sentence or two back. On Claude Sonnet 5.5 that is a
fraction of a cent a turn and a few cents for a ten-turn conversation; a turn that calls
several apps costs a few times that. Claude Haiku 5.5 is about a tenth of it; a local model is
free. Nothing is sent while Ghost is idle.

**The keyring.** The vault's key lives in your login keyring through Secret Service: GNOME
Keyring (Ubuntu and Fedora's GNOME have it), KDE Wallet with its Secret Service enabled, or
KeePassXC's. A locked keyring is waited for and shown on Ghost's list. With no Secret Service at
all (a headless box, a bare window manager) Ghost runs but cannot hold a password, so only a
local model without a key works; install and unlock `gnome-keyring` to fix that.

## Sound

Today Ghost listens on your system's default microphone and speaks through the default
speakers, as PipeWire has them, unless you name others in **Settings › Sound** (or
`GHOST_INPUT_DEVICE` / `GHOST_OUTPUT_DEVICE` in `settings.env`; `pactl list short sources` lists
the names). It does not yet detect what kind of setup you have and choose for it; that is being
built. What to expect by setup:

| Your setup | What to expect today |
|---|---|
| **USB or Bluetooth headset** | The easiest start: Ghost can't hear its own voice. Make the headset the default device (or pick it in Settings › Sound). Bluetooth headsets in their hands-free mode sound worse to the speech model. |
| **Laptop microphone and speakers** | Works, but without echo cancellation Ghost may hear itself, cut its own reply off or answer itself. Run `make echo-cancel` (below) or use headphones. |
| **Webcam microphone with desktop speakers** | As the laptop: two devices on two clocks, so set up echo cancellation; keep the speakers modest. |
| **A conference speakerphone with its own echo cancellation** | Good: the device removes Ghost's voice itself. Make it both the default microphone and speakers, and don't add `make echo-cancel` on top. |
| **A USB microphone array with its own processing** | The setup Ghost has been tuned on. If the array has a speaker output, play Ghost through it so the array's canceller works; make it the default device. If it offers a processed channel, `infra/pipewire/` explains picking it. |

**Echo cancellation.** `make echo-cancel` (or the button in **Settings › Sound**) adds PipeWire's
WebRTC echo canceller as a source named `ghost.mic`, using your default microphone and speakers;
Ghost uses `ghost.mic` on its own when it exists and nothing else is named. `make echo-cancel-off`
removes it. [infra/pipewire/](infra/pipewire/README.md) has the details and the trade-offs.

**The wake word** is read from the speech-to-text by default ("hey ghost", "ok ghost", "ghost,
you there?"). How well it fires depends on the microphone, the room and the music playing: say
it clearly, like a name. `GHOST_DEBUG_AUDIO=1 make daemon` prints what Ghost heard, in your
terminal only.

How fast the local speech models are, measured on a 6-core Intel i5-11600K with no GPU (they
are CPU-only): Parakeet reads a 2.7 s sentence in about 0.45 s, and Kokoro starts speaking a
reply's first clause 0.6 to 0.8 s after it has the words. With the machine busy (a build
running) or held to 4 cores, Kokoro's first clause took 1.5 to 2.3 s. On a 4-core laptop, expect
a second or two more before Ghost starts to answer; the model's own first word is the rest.
`make perf-micro` measures your machine.

## Your first ten minutes

With `make dev` running and the window open, the first run takes you to Ghost in three short
steps: a model (one click when Ollama, LM Studio or a key is already on the computer; skip it and
Ghost still meets you), its ears (no click when the microphone is fine; the speech models download
from Welcome on), and "Hey Ghost". Ghost comes forward over your desktop,
says hello in its own words and answers. Floating stays on after that; the switch is
right there. Its voice, an app, an agent and a first question follow, each optional.

1. **Wake it.** Say "Hey Ghost". You hear a chime and a greeting; the window shows Listening.
   Ask "what's the capital of France?" and hear "Paris." Say "that's all" to end, or just stop
   talking. Typing works too: the box at the bottom of the window, or
   `make say TEXT="what can you do?"` from a terminal.
2. **Use an app.** A pretend GitHub (`ghost-mock-github`, with repositories `ghost-mock/app` and
   `ghost-mock/infra`) is connected out of the box. Ask "what issues are open in the app repo?",
   then "label 151 as a duplicate". Ghost does it and says so; **Settings › Developer › Audit log** has the
   change.
3. **Connect a real app.** **Apps › Add an app** searches the public registry of apps; sign in
   or paste a key and every agent can use it. Make an app ask first: **Settings › Permissions**,
   or `~/.config/ghost/policy.toml`. Then ask Ghost to do something there and answer the yes out
   loud or with the Confirm card. [docs/apps.md](docs/apps.md) has the rest. If Claude Code,
   Cursor or Codex is set up on this computer, the first run and **Apps** list the apps it already
   uses, each one click to connect, and offer to let it use Ghost (`ghostd setup detect` from a
   terminal).
4. **Hire an agent.** "Hey Ghost, hire an agent called Ledger to keep an eye on my invoices", or
   the **+** by the agents on the rail (**New agent**), where you also pick its shape, colour and voice. It
   appears on the left rail; "transfer me to Ledger" hands the conversation over.
5. **Make a schedule.** "Every weekday at nine, check what's open in the app repo and tell me",
   said or typed to Ghost. The run happens with nobody there; its answer arrives as a message in
   Ghost's conversation. A change it would make that needs your yes waits there instead.
6. **Ghost floats.** The first run turns it on when you first say "Hey Ghost";
   **Settings › General › Floating › Where Ghost appears** (or the rail, or the tray) turns it off and on.
   It shows Ghost over your work while you talk to it, without the window. It needs X11 or XWayland (GNOME on Wayland has XWayland
   by default). See [docs/floating-room.md](docs/floating-room.md).
7. **Stop listening.** Ctrl+Shift+M, the switch by Ghost's name in the window, "Ghost, stop
   listening", or `target/debug/ghostd listening off`. No microphone is open at all until you
   turn it back on (the same ways, except by voice); typing still works.

**Where the settings are.** Settings has five pages: **General** (setup, start at login, where
Ghost appears, how it reaches you, your phone and apps, error reports, removing Ghost), **Model**,
**Sound**, **Permissions** and **About** (the version, updates, licences and **Save a diagnostic
report**). An agent's settings are on its own page, and a password is added where it is used.
Click the version on About seven times for **Developer**: debug mode, checks (a test error
report and `ghostd check`, run from the page), a live timing overlay for each turn, a live
microphone meter (levels and what Ghost decided, never words), experimental switches and the
advanced pages (passwords, skills, outside tools, the audit log, notification routes). Nothing there is locked away: each is also a file or a command.

## What's rough

- **Wake reliability** varies by microphone and room, and with music playing. A headset or a
  good USB microphone does much better than a laptop's built-in one. The trained wake detectors
  the author uses aren't distributed yet; the default reads the wake word from the
  speech-to-text.
- **Reply speed** is mostly the model: a slow provider or a large local model on a CPU makes
  Ghost pause. `ghostd llm test` shows it, and Ghost says on its list when it is too slow.
- **Hardware**: Ghost works best with, and has only been tested with, a reSpeaker XVF3800 USB
  microphone array with the speakers on its output. Other setups work through the default
  devices but haven't been tested: a laptop's built-in microphone takes a noisy room's sound
  for yours, and open speakers without cancellation echo (see
  [Sound](#sound)). The Hearing test's recorder (`docs/hear-recording.md`) needs `ghost.mic`.
- **Floating** needs X11 or XWayland and hides during screen sharing on GNOME only (it reads
  GNOME's own record of a share; on other desktops it stays visible); there is no native
  Wayland, KDE or wlroots version yet.
- **The phone app** (`apps/mobile`, Android) needs your own build (`make android`, with the
  Android SDK and JDK 17) and pairing on your own network:
  [docs/phone-protocol.md](docs/phone-protocol.md).
- **Linux only**, x86-64 checked. Each release's .deb is installed in clean Ubuntu 24.04 and
  26.04 and Debian 13 containers, and its AppImage started in clean Arch and Fedora ones (the
  daemon, its checks and its voice), not yet on many people's machines.
- **Arch, Hyprland and other desktops** are untested on a real machine: floating needs
  XWayland and may need window rules on Hyprland, the tray needs a StatusNotifier host (Waybar
  has one), Start at login needs a desktop that reads `~/.config/autostart`, and the password
  vault needs a Secret Service keyring (GNOME Keyring or KeePassXC; see [Connect a model](#connect-a-model)'s
  keyring note for what Ghost does without one). [docs/omarchy-checklist.md](docs/omarchy-checklist.md) is what to
  try.
- **First-run sharp edges**: a provider's model list loads from the provider, so it needs the key
  first; an app that won't connect says so on the Apps page and in `make check`.

## Privacy

**Before the wake word, nothing Ghost hears leaves the machine.** Microphone audio goes to the voice
activity detector, the wake word detector and speech-to-text (Parakeet), all running locally on
your CPU. What Parakeet reads while Ghost is idle is checked for its name and then dropped: it
is not logged, stored or shown. With listening off, the microphone isn't opened at all.

**What is kept on this machine**, all under your home folder and never uploaded by Ghost:

- the transcript of each conversation after the wake word, and what agents did on their own
  (`~/.local/share/ghost/ghost.db`), and the audit log of changes;
- recordings you make on purpose in the Hearing test (`~/.local/share/ghost/hear/`);
- **wake takes**, only when the trained wake detector is in use (`GHOST_WAKE_MODE=onnx`; a
  fresh install wakes by reading the transcript and keeps none: Ghost keeps nothing it hears
  before its name): Ghost keeps the sound of each time it thinks it heard its name, on this
  computer, to learn your voice: a few seconds around each wake and each near miss its check
  turned down, what Parakeet read and how sure the detector was
  (`~/.local/share/ghost/wake/takes/`, at most 1 GB, the oldest go first). On by default with
  the detector; turn it off or delete it all in Settings › Sound, label takes in the Hearing
  test and retrain the detector on your own voice with `make wake-train`
  ([docs/wake-takes.md](docs/wake-takes.md));
  deleting `~/.local/share/ghost/` (with Ghost stopped) removes everything Ghost has kept;
- **debug mode**, off by default and turned on only by you: `GHOST_DEBUG_AUDIO=1` when you
  start Ghost by hand, or the switch on Settings › Developer (or `ghostd debug-audio on`) for one
  hour. It writes what Ghost heard (idle included) and its audio decisions to Ghost's own log on
  this computer; the switch also keeps them in a small private file so you can add them to a
  diagnostic report, deleted when debug mode ends. It turns itself off after the hour and
  whenever Ghost restarts, and while it is on the rail and the floating Ghost say so;
- **diagnostic reports** you save from Settings › About: one file in your Downloads folder,
  with this version, your computer's kind, sound devices, the model's name and timings, recent
  turns' timings, wake scores, error reports and Ghost's own log, scrubbed of passwords, paths
  and anything you said. Your transcripts, the debug log or wake recordings go in only if you
  tick their boxes. Ghost uploads nothing: you choose who gets the file
  ([docs/diagnostic-report.md](docs/diagnostic-report.md)).

**What leaves the machine after the wake word:** the words of the conversation (as text), with
Ghost's instructions and the results of the apps it calls, go to the model provider you chose;
nothing does with a local model. Your voice is sent only if you choose the realtime voice
(Settings › Sound, off by default), and then only during a conversation, to that provider.
Connected apps get the requests Ghost makes to them. Passwords are in an encrypted vault keyed
by your login keyring and are never shown, logged or given to the model.

**What Ghost itself fetches:** an installed Ghost asks GitHub once when it starts and once a
day whether there is a new release (one request for the release's `latest.json`, with no
identifier; turn it off in Settings › About › Updates), and downloads a new version only
when you press Update and restart. The first run downloads the speech models once, from their
publishers on Hugging Face and GitHub.

**Error reports:** when something in an installed Ghost breaks (a crash, a page of the app
failing, or one of a short list of failures such as the speech models not loading), it sends
an error report to Ghost's error tracking (PostHog), so it can be fixed: what failed, where in
Ghost's code, the version, and coarse facts about the computer (the OS and its version, X11 or
Wayland, the processor type, .deb or AppImage) with a random id made for this purpose. Never
what you said, typed or heard, audio, an app's or a model's words, a password, your name,
paths in your home folder, addresses, or the contents of your files. It is on by default in a
released build and said in the first run; turn it off in Settings › General (off sends nothing
and deletes the id), and see the last 20 reports exactly as they were sent there
([docs/error-reports.md](docs/error-reports.md)). A build from the checkout never sends any.

## How it is built

- `crates/`: the daemon `ghostd` (Rust) and its crates: the voice pipeline, the local models
  through ONNX Runtime, the apps client, the write gate, the agents, schedules and the control
  API on a Unix socket. One Cargo workspace with the desktop app's shell.
- `apps/desktop`: the desktop app (Tauri 2 and React). `apps/mobile`: the Android app (Expo).
- `packages/`: the API contract (`openapi.json`, generated from the Rust types), the TypeScript
  client and the shared UI.
- `tools/`: the Python left over: the version script, test oracles, wake tooling.

Start with [docs/architecture.md](docs/architecture.md); the decisions are in
[docs/adr/](docs/adr/), one short file each, and the words in [GLOSSARY.md](GLOSSARY.md).

## Developing

```bash
make help         # every target, grouped by what you are doing
make reload       # after a Rust change, from another terminal: rebuild and restart the daemon
make desktop-web  # the UI in a browser at http://localhost:1420
make ci           # everything CI runs but the bundle; run it before you push
```

- **No daemon needed for UI work:** open `http://localhost:1420/?mock=busy` (or `passive`,
  `session`, `pending`, `firstrun`, `floating` and the rest in
  `apps/desktop/src/design/mock/scenarios.ts`), and `#/gallery` for every component.
  [docs/design-system.md](docs/design-system.md) is the design contract. `make screenshots`
  regenerates the images in this README from the mock.
- **Checks:** `make ci` is rustfmt, clippy, nextest and cargo-deny over the workspace, ruff and
  pytest over the Python tools, typecheck, the API contract, vitest and the desktop build. It
  needs `cargo install --locked cargo-nextest cargo-deny`. Single pieces: `make lint`,
  `make test`, `make typecheck`, `make contract`, `make web`.
- **Performance** is a feature ([docs/performance.md](docs/performance.md)): `make perf` runs
  scripted conversations through the real pipeline with no microphone and no tokens spent,
  `make perf-micro` times the speech models, `make latency` shows where your recent turns spent
  their time.
- **Other tools reaching Ghost:** Claude Code, Cursor and the like can talk to Ghost as an app
  (`ghostd mcp add <name>`, [docs/connect-ghost.md](docs/connect-ghost.md)).
- **Settings:** [.env.example](.env.example) lists every setting with what it does.

Contributing, filing an issue and what to put in it: [CONTRIBUTING.md](CONTRIBUTING.md).

## More docs

| Doc | What |
|---|---|
| [docs/architecture.md](docs/architecture.md) | The design: components, how a conversation flows, how changes stay safe |
| [docs/agent-setup.md](docs/agent-setup.md) | The setup guide a coding agent follows (heyghost.app/agents.md) |
| [docs/apps.md](docs/apps.md) | Connecting apps: the catalog, sign-in, keys, local packages |
| [docs/dictation.md](docs/dictation.md) | Dictating to the clipboard, and the keyboard shortcut for it |
| [docs/folder.md](docs/folder.md), [docs/skills.md](docs/skills.md) | Ghost's folder: rules, agents, watches, skills |
| [docs/tools.md](docs/tools.md) | Every tool Ghost's agents have, and its default |
| [docs/realtime-voice.md](docs/realtime-voice.md) | The optional realtime speech-to-speech voice |
| [docs/releasing.md](docs/releasing.md) | Versions, the bundle and the models it carries |
| [docs/site.md](docs/site.md) | heyghost.app: the site, its hero, deploying it to GitHub Pages |
| [docs/benchmarks/](docs/benchmarks/) | Measurements |
| [docs/original/](docs/original/) | The first product documents (working title VoiceTriage), kept as history; the ADRs win where they differ |

## License

[MIT](LICENSE).
