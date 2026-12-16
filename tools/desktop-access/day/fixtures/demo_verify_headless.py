#!/usr/bin/python3
"""Launch and verify all 6 Operator Demo GTK4 fixtures in a headless Mutter session.

Runs with GTK_A11Y=none, isolated HOME/XDG_RUNTIME_DIR in /tmp, and zero access
to the operator's live desktop session. Verifies each demo_* fixture maps cleanly,
writes its JSONL lifecycle log ('ready' and 'shutdown'), writes its state JSON
snapshot, and exercises disturbance flags (--scale, --modal, --lag-ms,
--duplicate-labels).
"""

import json
import os
import signal
import subprocess
import sys
import time
from contextlib import suppress
from pathlib import Path
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent

CASES = [
    ("demo_window_manager.py", ["--scale", "1.0", "--secondary-scale", "1.5"]),
    (
        "demo_window_manager.py",
        ["--scale", "1.0", "--secondary-scale", "2.0", "--modal", "--duplicate-labels"],
    ),
    ("demo_debate_video.py", ["--scale", "1.0"]),
    ("demo_debate_video.py", ["--scale", "1.5", "--modal", "--lag-ms", "20"]),
    ("demo_launcher_browser.py", []),
    ("demo_launcher_browser.py", ["--scale", "1.5", "--modal", "--duplicate-labels"]),
    ("demo_file_browser.py", []),
    ("demo_file_browser.py", ["--scale", "1.5", "--modal", "--duplicate-labels", "--lag-ms", "20"]),
    ("demo_kanban_board.py", []),
    ("demo_kanban_board.py", ["--scale", "2.0", "--modal", "--duplicate-labels", "--lag-ms", "20"]),
    ("demo_chat_stream.py", []),
    ("demo_chat_stream.py", ["--scale", "1.5", "--modal", "--duplicate-labels", "--lag-ms", "20"]),
]


def stop_session(proc):
    with suppress(ProcessLookupError):
        os.killpg(proc.pid, signal.SIGTERM)
        deadline = time.monotonic() + 2
        while time.monotonic() < deadline:
            proc.poll()
            os.killpg(proc.pid, 0)
            time.sleep(0.02)
        os.killpg(proc.pid, signal.SIGKILL)
    proc.wait()


def run_inside_session(out_dir):
    results = []
    for idx, (script, extra) in enumerate(CASES, 1):
        log_path = out_dir / f"{idx:02d}-{Path(script).stem}.jsonl"
        state_path = out_dir / f"{idx:02d}-{Path(script).stem}.state.json"
        cmd = [
            "/usr/bin/python3",
            "-B",
            str(HERE / script),
            "--log",
            str(log_path),
            "--state-out",
            str(state_path),
            "--auto-quit-ms",
            "180",
            *extra,
        ]
        proc = subprocess.run(cmd, capture_output=True, text=True, timeout=15)
        if proc.returncode != 0:
            raise RuntimeError(
                f"{script} {' '.join(extra)} exited {proc.returncode}: {proc.stderr}"
            )
        if "Couldn't find foreign struct converter" in proc.stderr or "TypeError:" in proc.stderr:
            raise RuntimeError(
                f"{script} {' '.join(extra)} logged Python/Cairo error on stderr: {proc.stderr}"
            )
        if not log_path.exists():
            raise RuntimeError(f"{script} wrote no log file")
        entries = [
            json.loads(line)
            for line in log_path.read_text(encoding="utf-8").splitlines()
            if line.strip()
        ]
        events = [e["event"] for e in entries]
        if "ready" not in events or "shutdown" not in events:
            raise RuntimeError(f"{script} missing lifecycle events: {events}")
        if "--modal" in extra and "modal_opened" not in events:
            raise RuntimeError(f"{script} --modal did not log modal_opened: {events}")
        if not state_path.exists():
            raise RuntimeError(f"{script} wrote no state snapshot")
        state_data = json.loads(state_path.read_text(encoding="utf-8"))
        # For the live debate video, verify frames ticked, marks are reported, and zero stray inputs occurred.
        if script == "demo_debate_video.py":
            if not state_data.get("playing") or state_data.get("frame_count", 0) < 1:
                raise RuntimeError(f"{script} did not advance live playback frames: {state_data}")
            if state_data.get("video_stray_inputs", 0) != 0:
                raise RuntimeError(f"{script} recorded stray video inputs: {state_data}")
            if "marks" not in state_data or "marks_anchor" not in state_data:
                raise RuntimeError(f"{script} did not report marks fields: {state_data}")
        results.append(
            {
                "script": script,
                "args": extra,
                "events": events,
                "windows": next(e["detail"]["windows"] for e in entries if e["event"] == "ready"),
            }
        )
    (out_dir / "summary.json").write_text(json.dumps(results, indent=2) + "\n", encoding="utf-8")


def main():
    if sys.argv[1:] == ["--inside"]:
        run_inside_session(Path.cwd())
        return 0

    with TemporaryDirectory(prefix="ghost-demo-fixtures-", dir="/tmp") as directory:
        env = {
            "HOME": directory,
            "XDG_RUNTIME_DIR": directory,
            "PATH": "/usr/bin:/bin",
            "LANG": "C.UTF-8",
            "GSETTINGS_BACKEND": "memory",
            "LIBGL_ALWAYS_SOFTWARE": "1",
            "GDK_BACKEND": "wayland",
            "GDK_DEBUG": "no-portals",
            "GIO_USE_VFS": "local",
            "GTK_A11Y": "none",
            "GSK_RENDERER": "cairo",
        }
        cmd = [
            "dbus-run-session",
            "--",
            "mutter",
            "--wayland",
            "--headless",
            "--no-x11",
            "--virtual-monitor",
            "1920x1080",
            "--virtual-monitor",
            "2560x1440",
            "--wayland-display",
            "ghost-demo-lab",
            "--",
            "/usr/bin/python3",
            "-B",
            str(Path(__file__).resolve()),
            "--inside",
        ]
        log = Path(directory) / "mutter.log"
        summary = Path(directory) / "summary.json"
        with log.open("w", encoding="utf-8") as fh:
            proc = subprocess.Popen(
                cmd,
                env=env,
                cwd=directory,
                start_new_session=True,
                stdout=fh,
                stderr=subprocess.STDOUT,
            )
        try:
            rc = proc.wait(timeout=90)
            if rc != 0 or not summary.exists():
                sys.exit(
                    f"{log.read_text(encoding='utf-8')}\nHeadless demo fixture verification failed (rc={rc})."
                )
            results = json.loads(summary.read_text(encoding="utf-8"))
            distinct = sorted({r["script"] for r in results})
            print(
                f"PASS: {len(results)} launches across {len(distinct)} distinct demo_* GTK4 fixtures (GTK_A11Y=none, dual virtual monitors)"
            )
            for r in results:
                print(
                    f"  - {r['script']} {' '.join(r['args'])}: windows={r['windows']} events={r['events']}"
                )
            return 0
        finally:
            stop_session(proc)


if __name__ == "__main__":
    sys.exit(main())
