"""Native Wayland data-device drag fixture for the disposable seat action lab."""

import os
from pathlib import Path

import gi

gi.require_version("Gdk", "4.0")
gi.require_version("Gtk", "4.0")
from gi.repository import Gdk, GLib, GObject, Gtk  # noqa: E402

root = Path.cwd()
assert root.name.startswith("ghost-seat-") and root == Path(os.environ["XDG_RUNTIME_DIR"])
assert os.environ["GTK_A11Y"] == "none"

GLib.set_prgname("org.ghost.native-drop-lab")
loop = GLib.MainLoop()
window = Gtk.Window(title="Native Drop Lab")
window.set_decorated(False)
window.set_default_size(620, 420)
layout = Gtk.Fixed()
window.set_child(layout)
css = Gtk.CssProvider()
css.load_from_data(b"button { font-size: 20px; }", -1)
Gtk.StyleContext.add_provider_for_display(
    window.get_display(), css, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION
)


def log(event):
    with Path("data-drag.jsonl").open("a") as file:
        print(event, file=file)


def button(text, left):
    widget = Gtk.Button(label=text)
    widget.set_size_request(145, 85)
    layout.put(widget, left, 100)
    return widget


origin = button("Move card", 70)
destination = button("Drop here", 350)
source = Gtk.DragSource()
source.set_actions(Gdk.DragAction.MOVE)
source.connect("prepare", lambda *_: Gdk.ContentProvider.new_for_value("card"))
source.connect("drag-begin", lambda *_: log("drag-begin"))
origin.add_controller(source)


def deliver(_drop, text, _x, _y):
    if text != "card":
        return False
    origin.set_label("Moved")
    destination.set_label("Move card")
    log("drop")
    return True


drop = Gtk.DropTarget.new(GObject.TYPE_STRING, Gdk.DragAction.MOVE)
drop.connect("drop", deliver)
destination.add_controller(drop)
window.connect("close-request", lambda *_: loop.quit())
window.present()
log("open")
loop.run()
