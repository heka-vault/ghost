# Desktop shell-action fixtures (issue #255)

Disposable freedesktop `.desktop` entry fixtures for testing
`crates/ghostd/src/desktop/shell` without reading the workstation's live
application directories.

## Directory layout

- `entries/user/applications/` — highest priority (`XDG_DATA_HOME/applications`).
  Contains `dev.heka.UserScratchpad.desktop` and a `Hidden=true` override for
  `com.example.HiddenOverride.desktop` that masks the system copy.
- `entries/system/applications/` — system `XDG_DATA_DIRS/applications`.
  Contains GNOME core apps (`Settings`, `Text Editor`, `Files`, `Terminal`),
  `Google Chrome` (`%U`), `Notes` (`%f`), `Calculator` (`%c`, `%i`, `%%`, `%f`),
  `Quoted Tool` (quoted paths, escaped quotes, `%k`, `%U`), `Broken App`
  (missing binary), plus entries that must be excluded (`NoDisplay=true`,
  `OnlyShowIn=KDE;`, `NotShowIn=GNOME;`, `Type=Link`, and the masked entry).
- `entries/flatpak/applications/` — Flatpak exports. Contains a second `Notes`
  entry (`com.example.Notes.desktop`) to test colliding visible names and
  Flatpak `--file-forwarding @@u %U @@`, plus `Firefox` (`%u`).
- `entries/snap/applications/` — Snap exports. Contains `Slack` (`env ... %U`).

## Verify

```sh
python3 -B tools/desktop-access/shell/verify_fixtures.py
```
