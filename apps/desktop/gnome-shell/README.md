# Ghost’s GNOME Shell dictation helper

The session bus service `dev.heka.Ghost.Desktop` exports a narrow dictation-only
interface at `/dev/heka/Ghost/Desktop`:

- `Where() -> s`: JSON with pointer, caret, focused window geometry, `app_id`, `wm_class`,
  `workspace`, `overview`, and text-input purpose/hints/sensitivity for the floating bubble
  and fallback focus checks.
- `BeginDictation() -> s`: starts a generation-bound, sender-scoped dictation lease and
  returns `{ generation, app_id, wm_class, has_text_input, sensitive, caret }`. Marks
  `sensitive = true` when Shell is locked/in overview, input purpose is `PASSWORD` or `PIN`,
  or `hidden-text` / `sensitive-data` hints are set (covering Mutter 50.1's unmapped `PIN`).
- `CommitText(generation: t, text: s) -> b`: validates caller sender, unlocked/non-overview
  state, matching generation, unchanged window/input focus, and `sensitive == false`, then
  calls `Main.inputMethod.commit(text)` for instant native UTF-8 insertion.
- `CancelDictation(generation: t)`: invalidates the caller's active generation.

## Check without a running desktop

From the repository root run `apps/desktop/gnome-shell/check.sh`. It exercises the actual
GJS extension on a private D-Bus session with stub Shell objects.

## Install on GNOME 48–50

```sh
apps/desktop/gnome-shell/install.sh
```

Log out and back in on Wayland, then run `gnome-extensions enable ghost-desktop@heka.dev`.
Remove with `gnome-extensions uninstall ghost-desktop@heka.dev`.
