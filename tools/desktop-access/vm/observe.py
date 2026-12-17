"""Read only disposable fixture events and the daemon's desktop outcomes."""

import json
import os
import sqlite3
import subprocess
from pathlib import Path

home = Path.home()
log = home / ".local/state/ghost-session/session.log"
events = {}
for f in (home / "ghost-seat-fixtures").glob("*.jsonl"):
    events[f.stem] = [json.loads(s) for s in f.read_text().splitlines()]
db = sqlite3.connect(f"file:{home}/.local/share/ghost/ghost.db?mode=ro", uri=True)
journal = db.execute(
    "select verb, name, outcome, verified, duration_ms from desktop_journal order by id"
).fetchall()
worker = subprocess.run(
    ["pgrep", "-xf", "/usr/bin/ghostd --desktop-worker --seat"], capture_output=True, text=True
).stdout.strip()
attached = False
if worker:
    sockets = subprocess.check_output(["sudo", "ss", "-xnp"], text=True)
    attached = all(
        any(
            f"pid={worker}," in line and f"fd={fd})" in line and "ESTAB" in line
            for line in sockets.splitlines()
        )
        for fd in (80, 81)
    )
lines = [
    s
    for s in log.read_text(errors="replace").splitlines()
    if s.startswith("seat:")
    or "audio out:" in s
    or "wake phrase:" in s
    or "ERROR" in s
    or (" session " in s and " start (" in s)
]
# The real applications the package depends on, by process, and what the
# real-install checks leave behind: saved text files, the terminal's file and
# the pages the stand-in sites served. Fixture content only.
# By executable, not by name: the kernel cuts a process name to 15 characters
# ("gnome-text-edit"), so `pgrep -x gnome-text-editor` never matches.
apps = ("gnome-calculator", "gnome-text-editor", "foot", "nautilus", "firefox", "chrome")
procs = dict.fromkeys(apps, 0)
# Chrome's browser process (not its helpers): how the session started it.
chrome = []
for proc in Path("/proc").iterdir():
    try:
        exe = Path(os.readlink(proc / "exe")).name
    except OSError:
        continue
    if exe in procs:
        procs[exe] += 1
    if exe == "chrome":
        try:
            args = (proc / "cmdline").read_bytes().split(b"\0")
        except OSError:
            continue
        args = [a.decode(errors="replace") for a in args if a]
        # Chrome rewrites its own command line as one string.
        if len(args) == 1:
            args = args[0].split()
        if not any(a.startswith("--type=") for a in args):
            chrome.append(args)
# Where an editor saves by default: the home folder and its usual folders.
saved = [
    p
    for d in (home, home / "Documents", home / "Desktop")
    if d.is_dir()
    for p in d.iterdir()
    if p.is_file() and p.suffix in ("", ".txt", ".md") and not p.name.startswith(".")
]
texts = {
    str(p.relative_to(home)): p.read_text(errors="replace")[:400]
    for p in saved
    if p.stat().st_size <= 4096
}
# A GTK application publishes each open window on the session bus
# (/org/gnome/<App>/window/<n>). A process alone is not a window: a service
# started over D-Bus may never show one. Never start a service to ask:
# `busctl tree` activates an activatable name even with --auto-start=no, so
# only a name with an owner process (a PID in `busctl list`) is asked.
running = {
    row.split()[0]
    for row in subprocess.run(
        ["busctl", "--user", "list", "--no-legend", "--acquired"],
        capture_output=True,
        text=True,
        timeout=5,
    ).stdout.splitlines()
    if len(row.split()) > 1 and row.split()[1].isdigit()
}
windows = {}
for app in ("TextEditor", "Nautilus"):
    if f"org.gnome.{app}" not in running:
        windows[app] = 0
        continue
    tree = subprocess.run(
        ["busctl", "--user", "--auto-start=no", "--list", "tree", f"org.gnome.{app}"],
        capture_output=True,
        text=True,
        timeout=5,
    ).stdout.split()
    windows[app] = sum(1 for p in tree if p.startswith(f"/org/gnome/{app}/window/"))
sites = home / "sites.log"
world = dict(
    procs=procs,
    windows=windows,
    texts=texts,
    hello=(home / "hello").exists(),
    chrome=chrome,
    chrome_profile=(home / ".config/google-chrome").exists(),
    files=sorted(str(p.relative_to(home)) for p in saved),
    sites=sites.read_text().splitlines() if sites.exists() else [],
)
print(json.dumps(dict(events=events, journal=journal, attached=attached, lines=lines, world=world)))
