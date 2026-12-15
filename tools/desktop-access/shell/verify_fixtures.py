#!/usr/bin/env python3
"""Validate the desktop entry fixtures under tools/desktop-access/shell/entries."""

import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent / "entries"
LAYERS = [
    ("user", ROOT / "user" / "applications"),
    ("system", ROOT / "system" / "applications"),
    ("flatpak", ROOT / "flatpak" / "applications"),
    ("snap", ROOT / "snap" / "applications"),
]

EXPECTED_VISIBLE = {
    "dev.heka.UserScratchpad.desktop": "Scratchpad",
    "org.gnome.Settings.desktop": "Settings",
    "org.gnome.TextEditor.desktop": "Text Editor",
    "org.gnome.Nautilus.desktop": "Files",
    "org.gnome.Terminal.desktop": "Terminal",
    "google-chrome.desktop": "Google Chrome",
    "org.gnome.Notes.desktop": "Notes",
    "org.gnome.Calculator.desktop": "Calculator",
    "com.example.QuotedApp.desktop": "Quoted Tool",
    "com.example.FailsToStart.desktop": "Broken App",
    "com.example.Notes.desktop": "Notes",
    "org.mozilla.firefox.desktop": "Firefox",
    "slack_slack.desktop": "Slack",
}

EXPECTED_EXCLUDED = {
    "com.example.Helper.desktop",
    "com.example.HiddenOverride.desktop",
    "com.example.KdeOnly.desktop",
    "com.example.NotGnome.desktop",
    "com.example.LinkEntry.desktop",
}


def parse_desktop_entry(path: Path) -> dict[str, str]:
    in_entry = False
    keys: dict[str, str] = {}
    for raw in path.read_text(encoding="utf-8").splitlines():
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        if line.startswith("[") and line.endswith("]"):
            if in_entry:
                break
            in_entry = line == "[Desktop Entry]"
            continue
        if in_entry and "=" in line:
            k, v = line.split("=", 1)
            keys[k.strip()] = v.strip()
    return keys


def is_visible_in_gnome(keys: dict[str, str]) -> bool:
    if keys.get("Type") != "Application":
        return False
    if keys.get("Hidden", "").lower() == "true":
        return False
    if keys.get("NoDisplay", "").lower() == "true":
        return False
    if not keys.get("Name") or not keys.get("Exec"):
        return False
    desktops = {"ubuntu", "GNOME"}
    only = {x for x in keys.get("OnlyShowIn", "").split(";") if x}
    if only and not (only & desktops):
        return False
    not_in = {x for x in keys.get("NotShowIn", "").split(";") if x}
    if not_in & desktops:
        return False
    return True


def main() -> int:
    seen: set[str] = set()
    visible: dict[str, str] = {}
    for _source, directory in LAYERS:
        if not directory.is_dir():
            print(f"missing fixture directory: {directory}", file=sys.stderr)
            return 1
        for path in sorted(directory.rglob("*.desktop")):
            rel = path.relative_to(directory).as_posix().replace("/", "-")
            if rel in seen:
                continue
            seen.add(rel)
            keys = parse_desktop_entry(path)
            if is_visible_in_gnome(keys):
                visible[rel] = keys["Name"]

    if visible != EXPECTED_VISIBLE:
        print(
            f"visible mismatch:\n  got:      {visible}\n  expected: {EXPECTED_VISIBLE}",
            file=sys.stderr,
        )
        return 1

    excluded = seen - set(visible)
    if excluded != EXPECTED_EXCLUDED:
        print(
            f"excluded mismatch:\n  got:      {excluded}\n  expected: {EXPECTED_EXCLUDED}",
            file=sys.stderr,
        )
        return 1

    notes_ids = [did for did, name in visible.items() if name == "Notes"]
    assert len(notes_ids) == 2, f"expected 2 colliding Notes entries, got {notes_ids}"
    print(
        f"OK: {len(visible)} visible entries, {len(excluded)} excluded,"
        f" {len(notes_ids)} colliding Notes"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
