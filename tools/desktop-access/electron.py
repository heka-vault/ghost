#!/usr/bin/python3 -IB
"""Probe what Electron exposes over AT-SPI for a T3-style rich composer.

Each accessibility mode runs in its own disposable Wayland session with a
private session bus and AT-SPI registry. The page is a local file; Electron's
own session refuses every other request. Nothing reaches a real T3 thread.
"""

import argparse
import json
import os
import signal
import subprocess
import sys
import time
from pathlib import Path
from tempfile import TemporaryDirectory

sys.path.insert(0, str(Path(__file__).resolve().parent))
from smoke import lab_environment, stop_session

HERE = Path(__file__).resolve().parent
SCRIPT = ["/usr/bin/python3", "-IB", str(Path(__file__).resolve())]
MODES = ("none", "env", "flag", "api", "screen-reader")
OBJECT = "￼"


def electron_binary():
    binary = os.environ.get("ELECTRON", "")
    path = Path(binary)
    if not binary or not path.is_absolute() or not path.is_file() or not os.access(path, os.X_OK):
        raise FileNotFoundError(
            "Set ELECTRON to the absolute path of an unpacked Electron executable "
            "(see README.md, Electron composer)"
        )
    return str(path)


def run(mode, electron, chrome=None):
    with TemporaryDirectory(prefix="ghost-electron-", dir="/tmp") as directory:
        env = {**lab_environment(directory), "LAB_ELECTRON": electron, "LAB_A11Y": mode}
        if chrome:
            env["LAB_CHROME"] = chrome
        command = [
            "dbus-run-session",
            "--",
            "mutter",
            "--wayland",
            "--headless",
            "--no-x11",
            "--virtual-monitor",
            "1280x720",
            "--wayland-display",
            "ghost-lab",
            "--",
            *SCRIPT,
            "probe",
        ]
        log = Path(directory) / "session.log"
        result = Path(directory) / "result.json"
        with log.open("w") as output:
            session = subprocess.Popen(
                command,
                env=env,
                cwd=directory,
                start_new_session=True,
                stdout=output,
                stderr=subprocess.STDOUT,
            )
        try:
            status = session.wait(timeout=60)
            if status or not result.exists():
                tail = log.read_text()[-4000:]
                return {
                    "mode": mode,
                    "status": "failed",
                    "error": f"session exit {status}",
                    "log": tail,
                }
            return json.loads(result.read_text())
        except subprocess.TimeoutExpired:
            return {
                "mode": mode,
                "status": "failed",
                "error": "timeout",
                "log": log.read_text()[-4000:],
            }
        finally:
            stop_session(session)


class App:
    """The Electron main process and its line protocol."""

    def __init__(self, mode):
        args = [
            os.environ["LAB_ELECTRON"],
            str(HERE / "electron" / "main.js"),
            "--no-sandbox",
            "--ozone-platform=wayland",
            "--disable-gpu",
            f"--user-data-dir={os.getcwd()}/profile",
            "--disable-background-networking",
            "--disable-component-update",
            "--host-resolver-rules=MAP * ~NOTFOUND",
            "--password-store=basic",
        ]
        env = dict(os.environ)
        if mode == "flag":
            args.append("--force-renderer-accessibility")
        if mode == "env":
            env["ACCESSIBILITY_ENABLED"] = "1"
        self.child = subprocess.Popen(
            args,
            env=env,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=open("electron.log", "w"),
            text=True,
            start_new_session=False,
        )
        self.serial = 0
        self.ready = json.loads(self.child.stdout.readline() or "{}")
        if not self.ready.get("ready"):
            sys.exit(f"Electron did not start: {Path('electron.log').read_text()[-2000:]}")

    def eval(self, expression):
        self.serial += 1
        self.child.stdin.write(json.dumps({"id": self.serial, "eval": expression}) + "\n")
        self.child.stdin.flush()
        while True:
            line = self.child.stdout.readline()
            if not line:
                sys.exit("Electron closed its pipe")
            reply = json.loads(line)
            if reply.get("id") == self.serial:
                if "error" in reply:
                    raise RuntimeError(reply["error"])
                return reply.get("value")


class Chrome:
    """A Chromium browser on the lab's Wayland display, driven over its pipe."""

    def __init__(self, mode):
        from chromium import Browser

        args = [
            "/bin/sh",
            "-c",
            'exec "$@" 3<&0 4>&1 </dev/null 2>chrome.log',
            "lab",
            os.environ["LAB_CHROME"],
            "--ozone-platform=wayland",
            "--disable-gpu",
            "--remote-debugging-pipe",
            f"--user-data-dir={os.getcwd()}/profile",
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-extensions",
            "--disable-background-networking",
            "--disable-component-update",
            "--disable-sync",
            "--host-resolver-rules=MAP * ~NOTFOUND",
            "--password-store=basic",
            (HERE / "electron" / "composer.html").as_uri(),
        ]
        env = dict(os.environ)
        if mode == "flag":
            args.append("--force-renderer-accessibility")
        if mode in ("env", "api"):
            env["ACCESSIBILITY_ENABLED"] = "1"
        self.child = subprocess.Popen(args, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        self.browser = Browser(self.child)
        deadline = time.monotonic() + 10
        page = None
        while page is None and time.monotonic() < deadline:
            targets = self.browser.call("Target.getTargets")["targetInfos"]
            page = next(
                (t for t in targets if t["type"] == "page" and t["url"].endswith("composer.html")),
                None,
            )
            time.sleep(0.1)
        self.browser.session = self.browser.call(
            "Target.attachToTarget", targetId=page["targetId"], flatten=True
        )["sessionId"]
        while not self.browser.evaluate("typeof lab === 'object'"):
            time.sleep(0.05)
        version = self.browser.evaluate("navigator.userAgent")
        self.ready = {"electron": None, "chrome": version.split("Chrome/")[1].split()[0]}

    def eval(self, expression):
        if expression == "@accessibility":
            return None
        return self.browser.evaluate(expression)


def probe():
    import gi

    gi.require_version("Atspi", "2.0")
    from gi.repository import Atspi, GLib

    mode = os.environ["LAB_A11Y"]
    if mode == "screen-reader":
        subprocess.run(
            [
                "gdbus",
                "call",
                "--session",
                "--dest",
                "org.a11y.Bus",
                "--object-path",
                "/org/a11y/bus",
                "--method",
                "org.freedesktop.DBus.Properties.Set",
                "org.a11y.Status",
                "ScreenReaderEnabled",
                "<true>",
            ],
            check=True,
            stdout=subprocess.DEVNULL,
            timeout=5,
        )
    counted = {}

    def on_event(event):
        key = event.type
        counted[key] = counted.get(key, 0) + 1

    listener = Atspi.EventListener.new(on_event)
    for kind in (
        "object:text-changed",
        "object:text-caret-moved",
        "object:state-changed:focused",
        "object:text-selection-changed",
        "object:children-changed",
        "object:property-change",
    ):
        listener.register(kind)

    def pump(seconds=0.0):
        deadline = time.monotonic() + seconds
        while True:
            while GLib.MainContext.default().iteration(False):
                pass
            if time.monotonic() >= deadline:
                return
            time.sleep(0.02)

    app = Chrome(mode) if os.environ.get("LAB_CHROME") else App(mode)
    out = {
        "mode": mode,
        "status": "passed",
        "electron": app.ready.get("electron"),
        "chrome": app.ready.get("chrome"),
        "steps": [],
    }

    def walk(node, depth=0):
        yield node, depth
        if depth > 40:
            return
        for i in range(node.get_child_count()):
            if child := node.get_child_at_index(i):
                yield from walk(child, depth + 1)

    def application():
        desktop = Atspi.get_desktop(0)
        for i in range(desktop.get_child_count()):
            node = desktop.get_child_at_index(i)
            if node and node.get_process_id() == app.child.pid:
                return node
        return None

    def nodes():
        root = application()
        return [n for n, _ in walk(root)] if root else []

    def describe(node):
        interfaces = list(node.get_interfaces())
        entry = {
            "role": node.get_role_name(),
            "name": node.get_name(),
            "path": node.path,
            "interfaces": interfaces,
            "states": sorted(s.value_nick for s in node.get_state_set().get_states()),
            "attributes": dict(node.get_attributes() or {}),
        }
        if "Text" in interfaces:
            count = Atspi.Text.get_character_count(node)
            entry["text"] = Atspi.Text.get_text(node, 0, -1)
            entry["count"] = count
            entry["caret"] = Atspi.Text.get_caret_offset(node)
            entry["selections"] = [
                (r.start_offset, r.end_offset)
                for r in (
                    Atspi.Text.get_selection(node, i)
                    for i in range(Atspi.Text.get_n_selections(node))
                )
            ]
        if "Action" in interfaces:
            entry["actions"] = [
                Atspi.Action.get_action_name(node, i)
                for i in range(Atspi.Action.get_n_actions(node))
            ]
        return entry

    def find(predicate, seconds=6):
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            pump()
            for node in nodes():
                try:
                    # Chromium turns its web tree on once an assistive
                    # technology asks for more than role and name.
                    node.get_interfaces()
                    node.get_attributes()
                    if predicate(node):
                        return node
                except GLib.Error:
                    continue
            time.sleep(0.05)
        return None

    def step(name, **detail):
        pump(0.25)
        state = app.eval("lab.state()")
        out["steps"].append({"step": name, **detail, "dom": state, "events": dict(counted)})
        counted.clear()
        return state

    pump(1.0)
    out["tree_initial"] = len(nodes())
    started = time.monotonic()
    composer = find(lambda n: n.get_role_name() == "entry" and n.get_name() == "Ask anything", 12)
    out["composer_after_ms"] = round((time.monotonic() - started) * 1000)
    out["tree_after_query"] = len(nodes())
    out["accessibility_enabled"] = app.eval("@accessibility")
    out["editables"] = [
        describe(n) for n in nodes() if n.get_state_set().contains(Atspi.StateType.EDITABLE)
    ]
    observed = {"composer_visible": composer is not None}
    if composer is None:
        out["roles"] = sorted({n.get_role_name() for n in nodes()})
        finish(out, observed, app)
        return

    out["composer"] = describe(composer)
    paragraph = composer.get_child_at_index(0)
    out["paragraph"] = describe(paragraph) if paragraph else None
    app.eval("lab.focusComposer(5)")
    step("dom-caret-5", composer=describe(composer), paragraph=describe(paragraph))
    app.eval("lab.select(5, 7)")
    step("dom-select-5-7", composer=describe(composer), paragraph=describe(paragraph))
    selection = [tuple(r) for r in describe(paragraph)["selections"]]

    # Ghost moves the caret and the selection through AT-SPI, on the
    # paragraph that holds the characters, and the DOM must follow exactly.
    Atspi.Text.set_caret_offset(paragraph, 3)
    caret = step("atspi-caret-3", paragraph=describe(paragraph))["selection"]
    if Atspi.Text.get_n_selections(paragraph):
        Atspi.Text.set_selection(paragraph, 0, 0, 4)
    else:
        Atspi.Text.add_selection(paragraph, 0, 4)
    selected = step("atspi-select-0-4", paragraph=describe(paragraph))["selection"]
    observed.update(
        editable_text=any("EditableText" in n.get_interfaces() for n in (composer, paragraph)),
        selection_read=selection == [(5, 7)],
        caret_set=caret == [3, 3],
        selection_set=selected == [0, 4],
        hypertext_objects=Atspi.Text.get_text(composer, 0, -1) == OBJECT,
        mention_reads_as_text="@notes.md" in Atspi.Text.get_text(paragraph, 0, -1),
    )

    # The same element now shows another thread with the same-looking draft.
    path_before, text_before = composer.path, Atspi.Text.get_text(composer, 0, -1)
    child_before = describe(composer.get_child_at_index(0))["text"]
    app.eval("lab.switchThread('b')")
    state = step("switch-thread-b", composer=describe(composer))
    observed["switch_is_invisible"] = (
        state["thread"] == "b"
        and composer.path == path_before
        and Atspi.Text.get_text(composer, 0, -1) == text_before
        and describe(composer.get_child_at_index(0))["text"] == child_before
    )
    app.eval("lab.switchThread('a')")
    step("switch-thread-a")

    send = find(lambda n: n.get_role_name() == "button" and n.get_name() == "Send", 2)
    if send:
        app.eval("lab.hold(true)")
        actions = describe(send)["actions"]
        observed["send_verb"] = next((v for v in ("press", "click") if v in actions), None)
        if observed["send_verb"]:
            Atspi.Action.do_action(send, actions.index(observed["send_verb"]))
        held = step("send-held")
        released = app.eval("lab.release()")
        done = step("send-released", released=released)
        observed["receipts"] = [len(held["requests"]), held["receipts"], done["receipts"]]
        observed["requests_after"] = len(done["requests"])

    for label in ("Plain note", "Code lines"):
        node = find(lambda n, label=label: n.get_name() == label, 1)
        out[label] = describe(node) if node else None
    finish(out, observed, app)


# What each mode must show. A change here is news: record it, then update.
REGISTERED = {
    "composer_visible": True,
    "editable_text": False,
    "selection_read": True,
    "caret_set": True,
    "selection_set": True,
    "hypertext_objects": True,
    "mention_reads_as_text": True,
    "switch_is_invisible": True,
    "send_verb": "press",
    "receipts": [1, 0, 1],
    "requests_after": 1,
}
EXPECTED = {
    "none": {"composer_visible": False},
    "flag": {"composer_visible": False},
    "api": {"composer_visible": False},
    "env": REGISTERED,
    "screen-reader": REGISTERED,
}


def finish(out, observed, app):
    expected = EXPECTED[out["mode"]]
    if out["electron"] is None and out["mode"] == "api":
        # A browser has no Electron API: the launcher sets the environment.
        expected = REGISTERED
    out["observed"] = observed
    out["differences"] = {
        key: {"expected": value, "observed": observed.get(key)}
        for key, value in expected.items()
        if observed.get(key) != value
    }
    out["status"] = "failed" if out["differences"] else "passed"
    Path("result.json").write_text(json.dumps(out, ensure_ascii=False))
    app.child.stdin.close()
    try:
        app.child.wait(timeout=5)
    except subprocess.TimeoutExpired:
        app.child.kill()


def main():
    if sys.argv[1:2] == ["probe"]:
        if not (
            os.environ.get("WAYLAND_DISPLAY") == "ghost-lab"
            and os.environ.get("XDG_RUNTIME_DIR") == os.getcwd() == os.environ.get("HOME")
        ):
            sys.exit("Run electron.py without the probe argument to start a private desktop.")
        probe()
        return
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--mode", choices=MODES, action="append")
    parser.add_argument("--chrome", help="probe this Chromium executable instead of Electron")
    args = parser.parse_args()
    try:
        electron = "" if args.chrome else electron_binary()
    except FileNotFoundError as e:
        print(
            json.dumps({"version": 1, "status": "missing-dependency", "error": str(e), "runs": []})
        )
        sys.exit(2)
    signal.signal(signal.SIGTERM, lambda *_: sys.exit("Electron lab terminated"))
    runs = [run(mode, electron, args.chrome) for mode in args.mode or MODES]
    failed = [r for r in runs if r.get("status") == "failed"]
    print(
        json.dumps(
            {"version": 1, "status": "failed" if failed else "passed", "runs": runs},
            ensure_ascii=False,
            indent=1,
        )
    )
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
