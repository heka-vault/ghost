#!/usr/bin/python3 -IB
"""Probe VTE's real AT-SPI surface inside an isolated Xvfb and D-Bus session."""

import subprocess
import sys
import tempfile
import time
from pathlib import Path

import gi

TEXT = "synthetic output only"
FEED = f"\033]133;C\007{TEXT}\r\n\033]133;D;0\007\033]133;A\007demo$ \033]133;B\007"


def show():
    gi.require_version("Gtk", "3.0")
    gi.require_version("Vte", "2.91")
    from gi.repository import GLib, Gtk, Vte

    window = Gtk.Window(title="Synthetic VTE probe")
    terminal = Vte.Terminal()
    window.add(terminal)
    window.show_all()

    def feed():
        terminal.feed(FEED.encode())
        return GLib.SOURCE_REMOVE

    GLib.idle_add(feed)
    Gtk.main()


def probe():
    gi.require_version("Atspi", "2.0")
    from gi.repository import Atspi, GLib

    def walk(node):
        yield node
        for i in range(node.get_child_count()):
            if child := node.get_child_at_index(i):
                yield from walk(child)

    with subprocess.Popen([sys.executable, __file__, "--show"]) as child:
        try:
            deadline = time.monotonic() + 5
            while child.poll() is None and time.monotonic() < deadline:
                while GLib.MainContext.default().iteration(False):
                    pass
                for node in walk(Atspi.get_desktop(0)):
                    if node.get_role() != Atspi.Role.TERMINAL or node.get_process_id() != child.pid:
                        continue
                    interfaces = node.get_interfaces()
                    assert "Text" in interfaces, interfaces
                    assert "EditableText" not in interfaces, interfaces
                    contents = Atspi.Text.get_text(node, 0, -1)
                    if TEXT not in contents or "demo$ " not in contents:
                        continue
                    assert "133;" not in contents, contents
                    print(
                        "VTE AT-SPI: Terminal role, readable rendered Text,"
                        " no EditableText or OSC 133 boundaries in Text."
                    )
                    return
                time.sleep(0.02)
            raise RuntimeError("Synthetic VTE terminal text was not visible through AT-SPI")
        finally:
            child.terminate()


def main():
    if sys.argv[1:] == ["--show"]:
        show()
    elif sys.argv[1:] == ["--probe"]:
        probe()
    else:
        with tempfile.TemporaryDirectory(prefix="ghost-terminal-vte-") as directory:
            env = {
                "HOME": directory,
                "PATH": "/usr/bin:/bin",
                "GDK_BACKEND": "x11",
                "GIO_USE_VFS": "local",
                "GTK_MODULES": "atk-bridge",
                "XDG_DATA_HOME": str(Path(directory) / "data"),
                "XDG_CONFIG_HOME": str(Path(directory) / "config"),
            }
            subprocess.run(
                ["dbus-run-session", "--", "xvfb-run", "-a", sys.executable, __file__, "--probe"],
                env=env,
                check=True,
                timeout=15,
            )


if __name__ == "__main__":
    main()
