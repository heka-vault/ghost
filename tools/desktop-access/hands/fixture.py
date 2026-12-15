#!/usr/bin/python3
"""Disposable GTK window with no accessibility. Logs clicks and text, nothing else."""

import json
import os
import sys
import time

import gi

gi.require_version("Gtk", "4.0")
from gi.repository import Gtk  # noqa: E402

CSS = b"""
* { font-size: 28px; }
entry { min-width: 520px; }
button { padding: 8px 24px; }
"""


def record(kind, **data):
    print(json.dumps({"kind": kind, "us": time.monotonic_ns() // 1000, **data}), flush=True)


def activate(app):
    settings = Gtk.Settings.get_default()
    settings.set_property("gtk-cursor-blink", False)
    provider = Gtk.CssProvider()
    provider.load_from_data(CSS, len(CSS))
    window = Gtk.ApplicationWindow(application=app, title="Ghost hands fixture")
    window.set_default_size(760, 520)
    Gtk.StyleContext.add_provider_for_display(
        window.get_display(), provider, Gtk.STYLE_PROVIDER_PRIORITY_USER
    )
    box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=40)
    box.set_margin_top(40)
    box.set_margin_start(40)
    entry = Gtk.Entry(text="Note")
    entry.connect("changed", lambda widget: record("text", value=widget.get_text()))
    box.append(entry)
    row = Gtk.Box(spacing=60)
    for label in ("Save draft", "Send"):
        button = Gtk.Button(label=label)
        button.connect("clicked", lambda _b, name=label: record("clicked", widget=name))
        row.append(button)
    box.append(row)
    window.set_child(box)
    motion = Gtk.EventControllerMotion()
    motion.connect("motion", lambda _c, x, y: record("motion", x=round(x), y=round(y)))
    window.add_controller(motion)
    window.present()
    entry.grab_focus()
    entry.set_position(-1)
    with open(os.environ["GHOST_HANDS_FIXTURE_READY"], "w") as ready:
        ready.write("ready\n")


app = Gtk.Application(application_id="dev.heka.GhostHandsFixture")
app.connect("activate", activate)
sys.exit(app.run([]))
