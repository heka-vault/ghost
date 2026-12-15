#!/usr/bin/python3 -IB
"""Exercise GTK Entry and GNOME Text Editor in the disposable AT-SPI lab.

Run directly to check the fixture with system GI. The ignored native_editing
Rust test passes --rust-probe to run the worker implementation instead.
"""

import os
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import smoke

INSERT = "café 東京 Tuesday "
EDITED = "Meet café 東京 Tuesday on Tuesday."


def field_for(child):
    import gi

    gi.require_version("Atspi", "2.0")
    from gi.repository import Atspi, GLib

    def walk(node):
        yield node
        for index in range(node.get_child_count()):
            if item := node.get_child_at_index(index):
                yield from walk(item)

    end = time.monotonic() + 5
    while time.monotonic() < end and child.poll() is None:
        while GLib.MainContext.default().iteration(False):
            pass
        desktop = Atspi.get_desktop(0)
        for index in range(desktop.get_child_count()):
            app = desktop.get_child_at_index(index)
            if app and app.get_process_id() == child.pid:
                fields = [
                    node
                    for node in walk(app)
                    if "EditableText" in node.get_interfaces()
                    and Atspi.Text.get_text(node, 0, -1) == smoke.DRAFT
                ]
                if len(fields) == 1:
                    return fields[0]
        time.sleep(0.03)
    sys.exit("Missing unique synthetic text field in the lab child")


def exercise(child):
    field = field_for(child)
    from gi.repository import Atspi

    def check(text, caret):
        if (
            Atspi.Text.get_text(field, 0, -1) != text
            or field.get_character_count() != len(text)
            or field.get_caret_offset() != caret
            or Atspi.Text.get_n_selections(field)
        ):
            sys.exit("Unexpected buffer, caret or selection")

    def replace(start, end, text):
        before = Atspi.Text.get_text(field, 0, -1)
        if not field.insert_text(end, text, len(text.encode())):
            sys.exit("Insert refused")
        if Atspi.Text.get_text(field, 0, -1) != before[:end] + text + before[end:]:
            sys.exit("Cannot verify insertion before deletion")
        if end > start and not field.delete_text(start, end):
            sys.exit("Delete refused")
        if Atspi.Text.get_text(field, 0, -1) != before[:start] + text + before[end:]:
            sys.exit("Cannot verify replacement before moving the caret")
        if not field.set_caret_offset(start + len(text)):
            sys.exit("Caret refused")

    if not field.set_caret_offset(5) or not Atspi.Text.add_selection(field, 5, 7):
        sys.exit("Cannot select the synthetic word")
    if binary := os.getenv("DESKTOP_LAB_PROBE"):
        subprocess.run(
            [
                binary,
                "--ignored",
                "--exact",
                "desktop::atspi::editing::native_editing",
                "--nocapture",
            ],
            env=dict(os.environ, DESKTOP_LAB_BUS=field.app.bus_name),
            check=True,
            timeout=10,
        )
    else:
        replace(5, 7, "日")
        check("Meet 日 Tuesday.", 6)
        replace(5, 6, "on")
        check(smoke.DRAFT, 7)
        if not field.set_caret_offset(5):
            sys.exit("Cannot position the synthetic caret")
        replace(5, 5, INSERT)
        check(EDITED, 5 + len(INSERT))
        start = EDITED.rindex("Tuesday")
        replace(start, start + 7, "木曜")
        check(EDITED[:start] + "木曜.", start + 2)
        replace(start, start + 2, "Tuesday")
        if not field.set_caret_offset(5 + len(INSERT)):
            sys.exit("Cannot restore the synthetic caret")
    check(EDITED, 5 + len(INSERT))


def probe(gtk):
    exercise(gtk)
    path = Path("synthetic.txt")
    path.write_text(smoke.DRAFT)
    with subprocess.Popen(["gnome-text-editor", "--standalone", path]) as editor:
        try:
            exercise(editor)
        finally:
            editor.terminate()
    if path.read_text() != smoke.DRAFT:
        sys.exit("Unexpected write to the synthetic file")
    backend = "Rust" if os.getenv("DESKTOP_LAB_PROBE") else "GI"
    Path("result").write_text(f"PASS · {backend} · GTK and GNOME Text Editor · {EDITED}")


if __name__ == "__main__":
    # Reuse the private launcher, isolation checks and GTK fixture unchanged.
    smoke.SCRIPT = ["/usr/bin/python3", "-IB", str(Path(__file__).resolve())]
    smoke.probe = probe
    smoke.main()
