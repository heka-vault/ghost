"""Read only disposable fixture events and the daemon's desktop outcomes."""

import json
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
    if s.startswith("seat:") or "audio out:" in s or "wake phrase:" in s or "ERROR" in s
]
print(json.dumps(dict(events=events, journal=journal, attached=attached, lines=lines)))
