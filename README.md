<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/lockup-dark.png">
    <img src="docs/brand/lockup-light.png" alt="Ghost" height="56">
  </picture>
</h1>

[![ci](https://github.com/heka-vault/ghost/actions/workflows/ci.yml/badge.svg)](https://github.com/heka-vault/ghost/actions/workflows/ci.yml)

**Ghost Desktop is a voice-controlled desktop for Linux, in development.** You pick
**Ghost** at the login screen and run the computer by talking: open applications, arrange
windows, dictate into any field, find things on the screen and have them circled, draw on
the screen, and work in the browser, the terminal and your editor. No keyboard, no mouse.

It is built into the desktop itself. A Sway-based compositor with Ghost's own hooks gives
Ghost every frame and real pointer and keyboard input. Speech is recognised on the machine.
Each judgment ("was that for me", "which button") is a short typed question to a fast
decision engine, [Jev](https://docs.typesafe.ai/models.md) through TypeSafe's API, not a large
language model. Stop is local and always works. Linux only, open source, MIT.

The comparison people will make is OpenAI's Skydive, which runs on macOS and streams the
desktop to a hosted model. Ghost Desktop is that idea for Linux, local-first and voice from
start to finish. It is not affiliated with OpenAI, TypeSafe or the Sway project.
[The Skydive research](docs/research/skydive-for-linux.md) has the facts behind that comparison.

<p align="center">
  <a href="docs/research/desktop-choice/desktop.mp4"><img src="docs/research/desktop-choice/desktop.png" width="800" alt="The Ghost Desktop in a test session: a browser, a terminal and the Files app, with Ghost's numbers 1 to 3 on three folders and an arrow pointing at a notes file"></a>
</p>
<p align="center"><sub>The Ghost Desktop in a nested test session, 15 December 2026. A script drives a virtual
mouse; there is no speech in the 35-second recording (click the still). At the end Ghost draws numbered marks and an arrow.</sub></p>

## Status

Ghost is mid-rebuild. The parts exist and are measured on their own in disposable test
sessions. **A spoken request does not yet travel the whole loop on Ghost Desktop, and there
is no installable Ghost Desktop package.** Every figure below comes from headless or nested
sessions and generated fixtures; none was measured with a live microphone.

| Part | State | Measured so far |
|---|---|---|
| Compositor: patched Sway 1.11 and wlroots 0.19.2, private protocol, clean capture, guarded input, exact text, drawing, crash recovery | Works in test sessions | 16.1 ms median from a screen change to pointer motion in a GTK app; Stop to released input 0.17 ms median ([ghost-seat](docs/benchmarks/2026-12-15-ghost-seat.md), headless pixman) |
| Floating desktop session (panel, launcher, notifications, portals) at the login screen | Works, installed from source | `make ghost-session-check` starts it headless and checks a client |
| Decision layer: Jev 1.14, direct TypeSafe route by default | Works in replay | 279 of 312 held-out judgments right, 0 wrongly accepted; 81–108 ms warm median per question ([desktop-jev](docs/benchmarks/2026-12-15-desktop-jev.md), generated GTK layouts) |
| Screen map: evidence recorder, OCR, icon descriptions | Works in replay | 0 stale answers in 6,876 replayed queries ([evidence-recorder](docs/benchmarks/2026-12-15-evidence-recorder.md), generated frames) |
| Partial words while speaking | Works in a probe, not in the live loop | Stable words about 0.8 s after spoken, median ([partial-words](docs/benchmarks/2026-12-15-partial-words.md), synthetic speech, no microphone) |
| Voice routing: windows, browser, notes, reading, editing, terminal drafts, icons, memory phrases | Works in tests | Scored by the day harness's fake driver ([hands-free-day](docs/benchmarks/2026-12-15-hands-free-day.md); an upper bound, not a measurement) |
| Dictation | Works today in the Ghost app on GNOME | [docs/dictation.md](docs/dictation.md) |
| Desktop memory: journal, aliases, skills, "forget that" | Store and tests exist | Not yet fed by live actions |
| One request end to end: speech → partial words → Jev → screen map → compositor | In progress | Target: last syllable to pointer motion under 300 ms at p95 |
| Proof of concept: work on Ghost in T3 Code by voice from inside Ghost Desktop | In progress | [#258](https://github.com/heka-vault/ghost/issues/258) |
| Debian package `ghost-desktop_<version>_amd64.deb` | In progress | Not released |
| Skydive parity: ten acceptance scenarios by voice | Planned | 2.9% on the simulated baseline ([skydive-parity](docs/benchmarks/2026-12-15-skydive-parity.md)) |
| A full day with zero keyboard and pointer events | Planned | [North star](docs/design/ghost-north-star.md) milestone 6 |

## How it works

One spoken request, six stages, one owner of the input. Stop sits outside the loop.

```text
            microphone                                         screens
                │                                                  ▲
                ▼                                                  │
  ┌──────────────────────── ghostd (Rust) ────────────────────────┐│
  │  Hear      Parakeet on the CPU, partial words while speaking  ││
  │  Decide    Jev: addressed? command or dictation? target? risk ││
  │  See       evidence map of each clean frame: regions, text    ││
  │  Act       one owner, one-use permit per input, never retried ││
  │  Verify    a fresh frame, the expected change, Jev's "did it" ││
  │  Remember  journal, aliases, skills (local store)             ││
  └───────────────┬───────────────────────────────▲───────────────┘│
       inherited private descriptors (fds 80–83, no socket)        │
                  ▼                               │                │
  ┌──────────────── Ghost compositor ─────────────┴───────────────┐│
  │  Sway 1.11 + wlroots 0.19.2, two patches (compositor/)        ││
  │  hooks: SAMPLE · INSPECT · input seat · TEXT · DRAW · WINDOWS ├┘
  │         LAUNCH · FIND · DRAG · SCAN · Stop eventfd            │
  └───────────────────────────────┬───────────────────────────────┘
                                  │ Wayland / XWayland
  desktop pieces: Waybar panel, Fuzzel launcher, Mako, portals, Foot, theme (compositor/session.d/)
  applications: T3 Code, Chrome, Files, editors, terminals …

  session: GDM → /usr/share/wayland-sessions/ghost.desktop → ghost-wayland-session
           (supervisor starts the compositor, then ghostd with the descriptors)
```

| Layer | Where | Read |
|---|---|---|
| Compositor and its hooks | [`compositor/`](compositor/) | [compositor/README.md](compositor/README.md) (private protocol v1, requests 17–24) |
| Desktop pieces and session install | [`compositor/session.d/`](compositor/session.d/), [`compositor/install/`](compositor/install/) | [docs/ghost-desktop-session.md](docs/ghost-desktop-session.md) |
| The daemon's desktop side | [`crates/ghostd/src/desktop/`](crates/ghostd/src/desktop/) (coordinator, compositor client, capture, decide, evidence, memory, shell, windows, browser, terminal) | [docs/design/ghost-see-decide-act.md](docs/design/ghost-see-decide-act.md) |
| Voice pipeline and speech models | [`crates/ghost-voice`](crates/ghost-voice/), [`crates/ghost-infer`](crates/ghost-infer/), [`crates/ghost-audio`](crates/ghost-audio/) | [docs/architecture.md](docs/architecture.md) |
| Test harnesses, fixtures, research tools | [`tools/desktop-access/`](tools/desktop-access/) | [tools/desktop-access/day/README.md](tools/desktop-access/day/README.md) |

## Try it

### Requirements

- **Ghost Desktop:** Ubuntu 26.04, amd64, GDM. A microphone and speakers or a headset. A
  TypeSafe API key for Jev, kept in Ghost's vault. No graphics card is needed; the
  measurements were taken on an Intel Core i5-11600K with integrated graphics.
- **The Ghost app and daemon** that the session runs are released for Ubuntu 24.04 and 26.04
  and Debian 13 as a `.deb`, and for other x86-64 distributions (Arch, Fedora) as an
  AppImage (ADR 0066, ADR 0075). Debian 12 and older are not supported (glibc 2.39). The
  Ghost Desktop session itself is built and checked on Ubuntu 26.04 only.

### The package (coming, not released)

There is no Ghost Desktop release yet. Once there is:

```bash
sudo apt install ./ghost-desktop_<version>_amd64.deb ./heka-ghost-desktop_<version>_amd64.deb
```

then log out, choose **Ghost Desktop** in the login screen's gear menu and sign in.

### From source today

The session needs a matching Ghost daemon: install the current Ghost `.deb`, or build one with
`make deploy`. A coding agent can set up the Ghost app and daemon for you; paste this into it:

```text
Read https://heyghost.app/agents.md in full before you do anything, then set up Ghost on this computer by following it. Before you install anything, tell me what Ghost will do on this computer and wait for my yes. Ask me before any step that needs my password, and never ask me to paste a key or password into this chat.
```

Then, from this checkout on Ubuntu 26.04:

```bash
make ghost-session-install GHOST_SESSION_ARGS=--dry-run   # prints the exact root commands
make ghost-session-system      # Ubuntu packages and the GDM entry (asks for sudo)
make ghost-session-install     # builds the pinned compositor into ~/.local/share/ghost-session
make ghost-session-check       # starts the installed build headless and checks a client
```

Run `make service-off` first if the headless Ghost user service is on. Log out, choose
**Ghost** in GDM's gear menu, sign in, and say "Hey Ghost". To go back, log out with
**Super+Shift+E** and choose **Ubuntu**; `make ghost-session-uninstall` removes the session.
Audio, keyring, locking, scaling and the rest are in
[docs/ghost-desktop-session.md](docs/ghost-desktop-session.md).

### Connect a model

Desktop commands never wait on a large language model: Jev decides and the compositor acts.
Ghost's conversation (questions, the linked T3 Code thread's replies read aloud) still uses one
model connection (ADR 0037), set in **Settings › Model** of the Ghost app. Ghost can use your own
Claude Code as its model: when Claude Code is installed and signed in on this computer, choose
it there, or set `GHOST_LLM_PROVIDER=claude-code` in `~/.config/ghost/settings.env`. Ghost runs
the program as it is, with its own tools off, and never reads its sign-in
([ADR 0069](docs/adr/0069-ghost-can-run-the-operators-own-claude-code-as-its-model.md)); replies
count against your Claude plan. An Anthropic, OpenRouter or OpenAI key, or a local Ollama or LM
Studio, works too; the key goes into Ghost's vault (`ghostd passwords set ANTHROPIC_API_KEY`),
never into a file.

### Without a display: the harnesses

None of these needs a microphone, the network or your desktop.

```bash
tools/desktop-access/day/day.py                                # the hands-free day scorecard (fake driver)
python3 -B tools/desktop-access/day/scenarios/skydive/run.py   # twenty Skydive scenarios
python3 -B tools/desktop-access/day/scenarios/demos/run.py     # six operator demos
python3 -I tools/desktop-access/evidence/run.py test           # the screen map's tests
```

The paired lab (a disposable compositor with real GTK, Electron and X11 fixtures, the
native driver `tools/desktop-access/day/native/run.py`, crash recovery) is set up in
[compositor/README.md](compositor/README.md). The fake driver's latencies are fixed costs,
not measurements; each scorecard says which numbers are simulated.

## Privacy

- **Before the wake word nothing leaves the machine.** Ghost listens for its name with local
  models; passive audio and transcripts without the wake phrase are discarded, not stored.
- **Speech is recognised locally** (Parakeet through ONNX Runtime). Audio is not sent anywhere.
- **Jev sees only what a decision needs:** after the wake, the request's words and small PNG
  crops of the screen, one typed question at a time. A field an app marks as a password or
  PIN is masked before the screen is read and never sent. An unmarked field is judged from
  pixels, which missed about one secret in ten on a held-out set
  ([measurements](docs/benchmarks/2026-12-16-seat-safety.md)): assume an unmasked secret
  visible near a request may be sent. Jev never gets a tool that acts.
- **Words for a coding agent** go to the linked T3 Code thread (ADR 0081), and from there to
  the model that thread uses.
- **Memory stays on the machine:** what Ghost did, what worked, aliases and skills, never
  offered to outside clients or the phone. Passwords and protected fields are never kept.
  "Forget that" and "forget everything about …" work by voice. The north star extends memory
  to dictated text and what was on screen; the rules in [CLAUDE.md](CLAUDE.md) are being
  amended with it.
- **Passwords** live in Ghost's own encrypted vault, its key in the login keyring, and never
  come back out to a log, a model or the API.
- **Error reports** from released builds carry no words, audio or screen content, and can be
  turned off (ADR 0067). A build from the checkout sends none.

## Design and research

| Document | What |
|---|---|
| [docs/design/ghost-north-star.md](docs/design/ghost-north-star.md) | What is decided, the loop, milestones, the demonstrations to reproduce |
| [docs/research/skydive-for-linux.md](docs/research/skydive-for-linux.md) | What Skydive does, field evidence, the Linux mapping and acceptance scenarios |
| [docs/design/ghost-see-decide-act.md](docs/design/ghost-see-decide-act.md) | One voice command on a desktop made of pixels |
| [docs/design/ghost-display-stack.md](docs/design/ghost-display-stack.md), [docs/research/desktop-choice.md](docs/research/desktop-choice.md) | Why Ghost owns the compositor and stays on Sway |
| [docs/ghost-desktop-session.md](docs/ghost-desktop-session.md) | Installing and using the session |
| [docs/adr/0082-local-desktop-access-by-voice.md](docs/adr/0082-local-desktop-access-by-voice.md), [docs/adr/](docs/adr/) | The decisions, one short file each |
| [docs/benchmarks/](docs/benchmarks/) | Every measurement, with how it was taken |
| [docs/dictation.md](docs/dictation.md) | Dictation |
| [docs/architecture.md](docs/architecture.md), [GLOSSARY.md](GLOSSARY.md) | The daemon's design and the words |
| [docs/site.md](docs/site.md) | heyghost.app and how it is deployed |
| [docs/original/](docs/original/) | The first product documents (working title VoiceTriage), kept as history |

## Contributing

Work is tracked in [epic #216](https://github.com/heka-vault/ghost/issues/216). Claim an
unassigned `ready-for-agent` issue with no open blockers. Every change reaches `main` through
a pull request that passes the `ci` workflow and the merge queue; run `make ci` before you
push. Filing an issue and what to put in it: [CONTRIBUTING.md](CONTRIBUTING.md). `make help`
lists every developer target.

## Uninstall

`make ghost-session-uninstall` removes the private session and its GDM entry; shared APT
packages stay. The Ghost app and daemon remove themselves with `ghostd uninstall`
(`--dry-run` shows what Ghost left, by kind; your data and passwords default to No), which
ends with the one line that finishes: `sudo apt remove heka-ghost-desktop`, or which
AppImage to delete.

**Already removed the package?** Quit anything of Ghost's still running, then delete what you
want gone:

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
  `~/.local/share/ghost/wake/takes`, `~/.local/share/ghost/debug-audio.log`,
  `~/.local/state/ghost-desktop/trace`, `~/.local/share/ghost/hear`,
  `~/.local/share/ghost/reports`, and the rest of `~/.local/share/ghost`.
- Your passwords: `~/.local/share/ghost/passwords.vault`,
  `~/.local/share/ghost/passwords.vault.lock`, and the key in your login keyring
  (`secret-tool clear application ghost ghost passwords-vault-key`, or "Ghost passwords vault
  key" in Passwords and Keys).
<!-- /uninstall-by-hand -->

Ghost's log lines are in your journal (`journalctl --user -t ghostd`); the session's log is
`${XDG_STATE_HOME:-$HOME/.local/state}/ghost-session/session.log`.

## License

[MIT](LICENSE).
