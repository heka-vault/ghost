"""Public GTK entry and a separate protected focus target for blur."""

import os
from pathlib import Path

import gi

if not (
    Path.cwd() == Path.home() == Path(os.environ["XDG_RUNTIME_DIR"])
    and Path.cwd().name.startswith("ghost-entry-")
    and os.environ["WAYLAND_DISPLAY"] == "ghost-lab"
):
    raise RuntimeError("start through probe.py in its disposable session")

gi.require_version("Gtk", "4.0")
from gi.repository import GLib, Gtk  # noqa: E402

window = Gtk.Window()
entry = Gtk.Entry()
entry.set_text("A🙂東old!")
box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
box.append(entry)
box.append(Gtk.PasswordEntry())
window.set_child(box)
visual = os.environ["LAB_A11Y"] == "none"
if visual:
    style = Gtk.CssProvider()
    style.load_from_string("""
      entry {border:5px solid cyan; border-radius:0; outline:none; padding:4px;
             font:26px monospace; min-width:540px; min-height:44px;
             background:white; color:black; caret-color:black;}
    """)
    Gtk.StyleContext.add_provider_for_display(window.get_display(), style, 800)
    entry.set_text("Meet on Tuesday")
window.present()
entry.grab_focus()
if visual:
    entry.set_position(-1)

    def oracle(*_):
        Path("oracle").write_text(f"{entry.get_position()}\n{entry.get_text()}")

    entry.connect("notify::cursor-position", oracle)
    entry.connect("changed", oracle)
    oracle()
GLib.MainLoop().run()
