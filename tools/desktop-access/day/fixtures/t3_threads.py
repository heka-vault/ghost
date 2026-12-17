#!/usr/bin/python3
"""Launcher wrapper for the Electron T3 stand-in (issue #258).

Speaks the same --log / --state-out / --control CLI as the GTK4 fixtures so
`e2e.rs`, `perfect.py`, and `t3.desktop` ("Open T3.") can launch and observe
the real Electron `threads.html` stand-in cleanly without accessibility.
"""

import argparse
import json
import os
import signal
import subprocess
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
ELECTRON_DIR = HERE.parents[1] / "electron"


def find_electron():
    env_bin = os.environ.get("GHOST_E2E_ELECTRON")
    if env_bin and Path(env_bin).is_file():
        return Path(env_bin)
    for var in ("GHOST_E2E_PREFIX", "GHOST_SHELL_PREFIX"):
        val = os.environ.get(var)
        if val:
            cand = Path(val) / "electron/electron"
            if cand.is_file():
                return cand
    for entry in os.environ.get("PATH", "").split(":"):
        if entry:
            cand = Path(entry).parent / "electron/electron"
            if cand.is_file():
                return cand
    raise FileNotFoundError("Electron binary not found; set GHOST_E2E_ELECTRON")


def main():
    parser = argparse.ArgumentParser(description="T3 stand-in Electron fixture launcher")
    parser.add_argument("--log", required=True, help="JSONL event log path")
    parser.add_argument("--state-out", required=True, help="JSON latest-state path")
    parser.add_argument("--control", help="JSONL control path for quit/ping commands")
    parser.add_argument("--width", type=int, default=760)
    parser.add_argument("--height", type=int, default=540)
    args = parser.parse_args()

    electron = find_electron()
    log_path = Path(args.log)
    state_path = Path(args.state_out)
    log_path.parent.mkdir(parents=True, exist_ok=True)
    state_path.parent.mkdir(parents=True, exist_ok=True)

    env = dict(os.environ)
    env.update(
        CHROME_DESKTOP="t3.desktop",
        LAB_APP_NAME="T3",
        LAB_DESKTOP_NAME="t3.desktop",
        LAB_PAGE="threads.html",
        LAB_TITLE="T3 — Lab threads",
        LAB_WIDTH=str(args.width),
        LAB_HEIGHT=str(args.height),
        LAB_LOG=str(log_path),
        LAB_STATE=str(state_path),
    )

    proc = subprocess.Popen(
        [
            str(electron),
            "--no-sandbox",
            "--class=T3",
            "--ozone-platform=wayland",
            "--enable-wayland-ime",
            "--wayland-text-input-version=3",
            # The session's accessibility switch: Electron builds its tree
            # only when told (docs/benchmarks/2026-12-17-accessibility-evidence.md).
            *(
                ["--force-renderer-accessibility"]
                if os.environ.get("GHOST_DESKTOP_ACCESSIBILITY") == "on"
                else []
            ),
            str(ELECTRON_DIR / "main.js"),
        ],
        env=env,
        stdin=subprocess.PIPE,
        stdout=subprocess.DEVNULL,
    )

    def stop(*_):
        if proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=3)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()
        raise SystemExit(0)

    signal.signal(signal.SIGTERM, stop)
    signal.signal(signal.SIGINT, stop)

    ctrl = Path(args.control) if args.control else None
    offset = 0
    try:
        while proc.poll() is None:
            if ctrl and ctrl.exists():
                try:
                    data = ctrl.read_text(encoding="utf-8")
                except OSError:
                    data = ""
                if len(data) > offset and "\n" in data[offset:]:
                    complete, _ = data[offset:].rsplit("\n", 1)
                    offset += len(complete) + 1
                    for line in complete.splitlines():
                        line = line.strip()
                        if not line:
                            continue
                        try:
                            cmd = json.loads(line)
                        except json.JSONDecodeError:
                            continue
                        if cmd.get("op") == "quit":
                            stop()
            time.sleep(0.05)
    finally:
        if proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=3)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()


if __name__ == "__main__":
    main()
