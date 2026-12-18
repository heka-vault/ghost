# Ghost's Local Files

Ghost keeps all configuration, speech models, text-only History, and encrypted secrets strictly
in standard XDG directories under your user account.

## Configuration & Settings

```text
~/.config/ghost/
└── settings.env              # Optional non-secret environment overrides (never passwords)
```

Secrets (such as `OPENROUTER_API_KEY` and the Wayland RemoteDesktop typing restore token) live
in Ghost's encrypted vault, never in `settings.env`.

## User Data (`~/.local/share/ghost/`)

```text
~/.local/share/ghost/
├── dictation.json            # Dictation settings, dictionary, snippets, per-app styles (0600)
├── dictation-history.json    # Searchable text-only dictation History when retention != off (0600)
├── passwords.vault           # AES-GCM encrypted secret vault (key stored in Secret Service keyring)
├── passwords.vault.lock      # Vault lock file
└── reports/                  # Scrubbed opt-out error reports (released builds only; 0600)
```

- Audio is **never** written to disk.
- When History retention is set to **Off**, `dictation-history.json` is deleted and zero
  dictated words ever touch disk.
- Protected password/PIN fields are never written to History.

## Speech Models & Runtime Cache (`~/.cache/ghost/`)

```text
~/.cache/ghost/
├── models/
│   ├── silero_vad.onnx               # Silero VAD (bundled in releases; cached in checkouts)
│   └── parakeet-tdt-0.6b-v3/         # Parakeet TDT 0.6B v3 (~2.5 GB, downloaded once)
└── onnxruntime/
    └── 1.24.4/                       # ONNX Runtime shared library (bundled in releases)
```

## Runtime, Autostart & Desktop Integration

- **Control API socket**: `$XDG_RUNTIME_DIR/ghost/api.sock` (`0600` local Unix socket)
- **Autostart entry**: `~/.config/autostart/heka-ghost-desktop.desktop` (toggled via the tray's
  **Start at login: On / Off**)
- **Optional GNOME Shell helper**: `~/.local/share/gnome-shell/extensions/ghost-desktop@heka.dev`
- **AppImage CLI shim**: `~/.local/bin/ghostd` (created by `ghostd command install`)
- **Logs**: user systemd journal (`journalctl --user -t ghostd`) or
  `~/.local/state/ghost/ghostd.log` when no journal is present

## Clean Uninstall

Run `ghostd uninstall --dry-run` to inspect every file Ghost created grouped by category
(running integration, cache/models, app storage, user data, and vault). User data and passwords
default to **No** unless explicitly confirmed. You can also run uninstall from **Settings ›
Privacy & App › Uninstall Ghost**.
