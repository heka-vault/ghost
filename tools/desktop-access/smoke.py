#!/usr/bin/python3 -I
"""Run the desktop access fixture and probe inside a disposable Wayland session."""

import os
import signal
import subprocess
import sys
import time
from contextlib import suppress
from pathlib import Path
from tempfile import TemporaryDirectory

SCRIPT = ["/usr/bin/python3", "-I", str(Path(__file__).resolve())]
DRAFT = "Meet on Tuesday."
WARNING = "Check date. Invitation says Thursday."


def lab_environment(directory):
    # Whitelist the environment so we never inherit the host display or bus.
    return {
        "HOME": directory,
        "XDG_RUNTIME_DIR": directory,
        "PATH": "/usr/bin:/bin",
        "LANG": "C.UTF-8",
        "GSETTINGS_BACKEND": "memory",
        "LIBGL_ALWAYS_SOFTWARE": "1",
    }


def stop_session(session):
    # The launcher can exit while children are still writing under HOME.
    with suppress(ProcessLookupError):
        os.killpg(session.pid, signal.SIGTERM)
        deadline = time.monotonic() + 2
        while time.monotonic() < deadline:
            session.poll()
            os.killpg(session.pid, 0)
            time.sleep(0.02)
        os.killpg(session.pid, signal.SIGKILL)
    session.wait()


def run(rust_probe=None):
    with TemporaryDirectory(prefix="ghost-wayland-", dir="/tmp") as directory:
        env = {
            **lab_environment(directory),
            "GDK_BACKEND": "wayland",
            "GDK_DEBUG": "no-portals",
            "GIO_USE_VFS": "local",
            "GTK_A11Y": "atspi",
            "GSK_RENDERER": "cairo",
        }
        if rust_probe:
            env["DESKTOP_LAB_PROBE"] = str(Path(rust_probe).resolve(strict=True))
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
        result = Path(directory) / "result"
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
            status = session.wait(timeout=30)
            # A compositor can return success even if its subprocess failed.
            if status or not result.exists():
                sys.exit(f"{log.read_text()}Desktop probe failed (session exit {status}).")
            print(result.read_text())
        except subprocess.TimeoutExpired:
            sys.exit(f"{log.read_text()}Timed out starting or running the test desktop")
        finally:
            stop_session(session)


def fixture():
    import gi

    gi.require_version("Gtk", "4.0")
    from gi.repository import GLib, Gtk

    window = Gtk.Window(title="Draft to Dana", default_width=420)
    box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
    window.set_child(box)
    box.append(Gtk.Label(label=WARNING))
    box.append(Gtk.Entry(text=DRAFT))
    status = Gtk.Label(label="Waiting")
    box.append(status)
    count = 0

    def send(_):
        nonlocal count
        count += 1
        status.set_label(f"Receipts {count}")

    def interrupt(_):
        modal = Gtk.Window(title="Discard this draft?", transient_for=window, modal=True)
        choices = Gtk.Box(spacing=8)
        modal.set_child(choices)
        button(choices, "Save draft", lambda _: status.set_label("Saved in dialog"))
        button(choices, "Keep editing", lambda _: modal.destroy())
        modal.present()

    def button(parent, label, action):
        widget = Gtk.Button(label=label)
        widget.connect("clicked", action)
        parent.append(widget)

    button(box, "Save draft", lambda _: status.set_label("Saved in editor"))
    button(box, "Review draft", lambda _: status.set_label("Reviewed locally"))
    button(box, "Interrupt", interrupt)
    button(box, "Send", send)
    window.present()
    GLib.MainLoop().run()


def probe(child):
    import gi

    gi.require_version("Atspi", "2.0")
    from gi.repository import Atspi, GLib

    def walk(node):
        yield node
        for i in range(node.get_child_count()):
            if item := node.get_child_at_index(i):
                yield from walk(item)

    def find(description, predicate, count=1):
        deadline = time.monotonic() + 5
        while time.monotonic() < deadline:
            if child.poll() is not None:
                sys.exit(
                    f"GTK fixture exited with {child.returncode} while waiting for {description}"
                )
            while GLib.MainContext.default().iteration(False):
                pass
            desktop = Atspi.get_desktop(0)
            for i in range(desktop.get_child_count()):
                app = desktop.get_child_at_index(i)
                if app and app.get_process_id() == child.pid:
                    matches = [node for node in walk(app) if predicate(node)]
                    if len(matches) == count:
                        return matches[0]
            time.sleep(0.03)
        sys.exit(f"Timed out waiting for {count} × {description} in GTK fixture")

    def button(name, count=1):
        return find(
            name, lambda n: n.get_role() == Atspi.Role.BUTTON and n.get_name() == name, count
        )

    def click(name):
        node = button(name)
        if (binary := os.getenv("DESKTOP_LAB_PROBE")) and name in ("Review draft", "Keep editing"):
            env = dict(os.environ, DESKTOP_LAB_BUS=node.app.bus_name, DESKTOP_LAB_ACTION=name)
            subprocess.run(
                [binary, "--ignored", "--exact", "desktop::lab::gtk_actions", "--nocapture"],
                env=env,
                check=True,
                timeout=8,
            )
            return
        actions = [node.get_action_name(i) for i in range(node.get_n_actions())]
        if actions.count("click") != 1 or not node.do_action(actions.index("click")):
            sys.exit(f"Cannot activate {name} with actions {actions}")

    def label(name):
        find(name, lambda n: n.get_role() == Atspi.Role.LABEL and n.get_name() == name)

    def draft(text):
        return find(
            text,
            lambda n: (
                "EditableText" in n.get_interfaces() and Atspi.Text.get_text(n, 0, -1) == text
            ),
        )

    label(WARNING)
    word = "café 東京 "
    if not draft(DRAFT).insert_text(5, word, len(word.encode())):
        sys.exit("Unicode insertion refused")
    edited = "Meet café 東京 on Tuesday."
    draft(edited)
    click("Review draft")
    label("Reviewed locally")
    click("Interrupt")
    button("Save draft", count=2)
    click("Keep editing")
    button("Save draft", count=1)
    draft(edited)
    click("Send")
    label("Receipts 1")
    Path("result").write_text(
        f"PASS · Reviewed locally · draft survived dialog: {edited} · 1 mock receipt"
    )


def main():
    if len(sys.argv) == 1 or (len(sys.argv) == 3 and sys.argv[1] == "--rust-probe"):
        signal.signal(signal.SIGTERM, lambda *_: sys.exit("Desktop lab terminated"))
        run(sys.argv[2] if len(sys.argv) == 3 else None)
        return
    if not (
        os.environ.get("WAYLAND_DISPLAY") == "ghost-lab"
        and os.environ.get("DBUS_SESSION_BUS_ADDRESS")
        and os.environ.get("XDG_RUNTIME_DIR") == os.getcwd() == os.environ.get("HOME")
        and Path("ghost-lab").is_socket()
    ):
        sys.exit("Run smoke.py without arguments to start a private desktop.")
    if sys.argv[1:] == ["fixture"]:
        fixture()
    elif sys.argv[1:] == ["probe"]:
        with subprocess.Popen([*SCRIPT, "fixture"]) as child:
            try:
                probe(child)
            finally:
                child.terminate()
    else:
        sys.exit("Unknown lab command")


if __name__ == "__main__":
    try:
        main()
    except (ImportError, ValueError, OSError) as e:
        sys.exit(f"Desktop lab failed. Check README.md for required packages. {e}")
