#!/usr/bin/python3
"""Disposable GTK canvas. Records synthetic input and monotonic timestamps."""

import json
import os
import time

import gi

gi.require_version("Gtk", "4.0")
from gi.repository import Gdk, Gtk  # noqa: E402


def record(kind, **data):
    print(json.dumps({"kind": kind, "us": time.monotonic_ns() // 1000, **data}), flush=True)


def activate(app):
    window = Gtk.ApplicationWindow(application=app, title="Ghost EIS fixture")
    box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=16)
    canvas = Gtk.DrawingArea(vexpand=True)
    box.append(canvas)
    entry = Gtk.Entry()
    box.append(entry)
    window.set_child(box)
    entry.connect("changed", lambda widget: record("text", value=widget.get_text()))
    window.set_focus(entry)

    motion = Gtk.EventControllerMotion()
    for signal in ("enter", "motion"):
        motion.connect(signal, lambda _controller, x, y: record("motion", x=x, y=y))
    canvas.add_controller(motion)

    click = Gtk.GestureClick()
    click.set_button(0)
    for signal in ("pressed", "released"):
        click.connect(
            signal,
            lambda controller, count, x, y, kind=signal: record(
                kind, button=controller.get_current_button(), count=count, x=x, y=y
            ),
        )
    canvas.add_controller(click)

    keys = Gtk.EventControllerKey()
    keys.set_propagation_phase(Gtk.PropagationPhase.CAPTURE)
    keys.connect(
        "key-pressed",
        lambda _controller, value, code, mods: (
            record("key-down", value=Gdk.keyval_name(value), code=code, modifiers=int(mods))
            or False
        ),
    )
    keys.connect(
        "key-released",
        lambda _controller, value, code, mods: record(
            "key-up", value=Gdk.keyval_name(value), code=code, modifiers=int(mods)
        ),
    )
    window.add_controller(keys)

    scroll = Gtk.EventControllerScroll.new(Gtk.EventControllerScrollFlags.BOTH_AXES)
    scroll.set_propagation_phase(Gtk.PropagationPhase.CAPTURE)
    scroll.connect("scroll", lambda _controller, x, y: record("scroll", x=x, y=y) or False)
    window.add_controller(scroll)

    def ready(_widget):
        record("ready")
        with open(os.environ["GHOST_EIS_FIXTURE_READY"], "a", encoding="utf-8"):
            pass

    window.connect("map", ready)
    window.fullscreen()
    window.present()


app = Gtk.Application(application_id="app.heyghost.EisFixture")
app.connect("activate", activate)
app.run([])
