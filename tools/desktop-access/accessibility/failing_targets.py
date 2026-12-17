"""How many of a run's failing targets have a usable accessibility node.

Two steps (docs/benchmarks/2026-12-17-accessibility-evidence.md):

1. probe, as the owner of a disposable session with the switch on:
     GHOST_DESKTOP_ACCESSIBILITY=on compositor/session PREFIX /usr/bin/python3 -B \\
       tools/desktop-access/accessibility/failing_targets.py probe REPO OUT.json
   starts each fixture application once and keeps, per fixture, the names of
   its showing controls and how many editable areas it has (fixture text
   only, in a scratch file; never commit it).
2. count, anywhere:
     python3 -B tools/desktop-access/accessibility/failing_targets.py count LEDGER RUN OUT.json
   matches each failing step's target (the words the person said) against
   those names and prints counts only.

A real application's tree comes from the lab (structure_lab): GTK 4 apps and
Chrome and Electron (with the browser switch) have one; foot has none.
"""

import ast
import json
import os
import re
import subprocess
import sys
import time

FIXTURES = [
    "attachment_review",
    "calendar_app",
    "canvas_studio",
    "checkout_cart",
    "comment_thread",
    "declaration_form",
    "demo_chat_stream",
    "demo_debate_video",
    "demo_file_browser",
    "demo_kanban_board",
    "demo_launcher_browser",
    "demo_verify_headless",
    "demo_window_manager",
    "doc_editor",
    "intent_traps",
    "mail_drafts",
    "media_timeline",
    "phone_launcher",
    "route_map",
    "save_launcher",
    "spreadsheet_grid",
    "t3_threads",
    "verify_headless",
]

CONTROL_ROLES = {
    "push button",
    "button",
    "toggle button",
    "check box",
    "radio button",
    "menu item",
    "link",
    "combo box",
    "page tab",
    "list item",
    "table cell",
    "label",
    "spin button",
}


def probe(repo, out):
    import gi

    gi.require_version("Atspi", "2.0")
    from gi.repository import Atspi

    Atspi.set_timeout(800, 3000)
    desktop = Atspi.get_desktop(0)
    home = os.environ["HOME"]
    found = {}
    for name in FIXTURES:
        path = os.path.join(repo, "tools/desktop-access/day/fixtures", name + ".py")
        argv = [
            "/usr/bin/python3",
            path,
            "--log",
            f"{home}/{name}.jsonl",
            "--state-out",
            f"{home}/{name}.json",
        ]
        p = subprocess.Popen(
            argv, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True
        )
        app = None
        end = time.monotonic() + 12
        while app is None and time.monotonic() < end:
            time.sleep(0.3)
            for i in range(desktop.get_child_count()):
                a = desktop.get_child_at_index(i)
                try:
                    if a is not None and a.get_process_id() == p.pid and a.get_child_count():
                        app = a
                except Exception:
                    pass
        names, editable, nodes = set(), 0, 0
        if app is not None:
            time.sleep(1.5)
            stack = [app]
            while stack and nodes < 3000:
                n = stack.pop()
                nodes += 1
                try:
                    states = n.get_state_set()
                    if not states.contains(Atspi.StateType.SHOWING) and n is not app:
                        continue
                    role = n.get_role_name()
                    if states.contains(Atspi.StateType.EDITABLE) and role != "paragraph":
                        editable += 1
                    if role in CONTROL_ROLES:
                        label = (n.get_name() or "").strip().lower()
                        if label:
                            names.add(label[:120])
                    for i in range(min(n.get_child_count(), 400)):
                        c = n.get_child_at_index(i)
                        if c is not None:
                            stack.append(c)
                except Exception:
                    continue
        found[name] = {
            "tree": app is not None,
            "names": sorted(names),
            "editable": editable,
            "nodes": nodes,
        }
        print(
            name,
            "tree" if app else "no tree",
            len(names),
            "names",
            editable,
            "editable",
            flush=True,
        )
        os.killpg(p.pid, 15)
        time.sleep(0.5)
    with open(out, "w", encoding="utf-8") as f:
        json.dump(found, f)


REAL = {
    # A real application's tree, from the lab's per-application table.
    "gnome-calculator": True,
    "gnome-text-editor": True,
    "nautilus": True,
    "google-chrome": True,
    "chromium": True,
    "firefox": None,
    "foot": False,
    "gnome-terminal": None,
}


def words(s):
    return [w for w in re.split(r"[^a-z0-9]+", s.lower()) if len(w) > 2]


def count(ledger, run, probed):
    trees = json.load(open(probed, encoding="utf-8"))
    rows = [json.loads(line) for line in open(ledger, encoding="utf-8") if run in line]
    rows = [r for r in rows if r.get("run") == run and r.get("blocked_kind")]
    totals = {}
    for r in rows:
        text = open(r["file"], encoding="utf-8").read() if os.path.exists(r["file"]) else ""
        m = re.search(r'fixture_app\s*=\s*"[^"]*/([a-z_]+)\.py"', text)
        did = str(r["ghost_did"])
        stage = r.get("stage")
        if stage == "hearing":
            bucket = "hearing (no target)"
        elif m and m.group(1) in trees:
            t = trees[m.group(1)]
            said = r["said"]
            if isinstance(said, str) and said.startswith("["):
                said = ast.literal_eval(said)
            if isinstance(said, list):
                said = " ".join(said)
            want = set(words(said))
            named = any(set(words(n)) & want for n in t["names"])
            typing = (
                "'kind': 'type'" in did
                or "'kind': 'compose'" in did
                or "type" in (r.get("family") or "")
            )
            if not t["tree"]:
                bucket = "fixture: no tree"
            elif typing:
                bucket = "fixture: editable node" if t["editable"] else "fixture: no editable node"
            else:
                bucket = (
                    "fixture: node named like the target"
                    if named
                    else "fixture: no node named like the target"
                )
        elif "real_app = true" in text:
            bins = (
                re.findall(
                    r'"([a-z-]+)"',
                    (re.search(r"requires_any_bin\s*=\s*\[([^\]]*)\]", text) or [None, ""])[1],
                )
                if re.search(r"requires_any_bin", text)
                else []
            )
            known = [REAL.get(b) for b in bins if b in REAL]
            if (
                "launch" in (r.get("family") or "")
                or "'kind': 'open'" in did
                or "'kind': 'window'" in did
            ):
                bucket = "real app: window or launch (no in-window target)"
            elif any(k is True for k in known):
                bucket = "real app: toolkit with a tree"
            elif known and all(k is False for k in known):
                bucket = "real app: no tree (terminal)"
            else:
                bucket = "real app: unknown"
        else:
            bucket = "other"
        key = (bucket, r["blocked_kind"])
        totals[key] = totals.get(key, 0) + 1
    for (bucket, kind), n in sorted(totals.items()):
        print(f"{n:4}  {kind:22}  {bucket}")
    print(f"{sum(totals.values()):4}  total")


if __name__ == "__main__":
    if sys.argv[1] == "probe":
        probe(sys.argv[2], sys.argv[3])
    else:
        count(sys.argv[2], sys.argv[3], sys.argv[4])
