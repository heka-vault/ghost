#!/usr/bin/python3 -IB
"""Synthetic session applications. Drawn pixels only, no accessible text widgets."""

import json
import os
import sys
from pathlib import Path

import gi

home = Path.cwd()
assert home.name.startswith("ghost-seat-") and home == Path(os.environ["XDG_RUNTIME_DIR"])
prefix = Path(os.environ["PATH"].split(":")[0]).parent / "lib/python3/dist-packages"
sys.path.append(str(prefix))
gi.__path__.append(str(prefix / "gi"))
gi.require_version("Gtk", "4.0")
gi.require_foreign("cairo")
from gi.repository import GLib, Gtk  # noqa: E402

kind = "browser" if Path(sys.argv[0]).name == "firefox" else sys.argv[1]
GLib.set_prgname("org.ghost." + kind)
loop = GLib.MainLoop()
win = Gtk.Window(title=kind.title())
win.set_decorated(False)
win.set_default_size(620, 420)
area = Gtk.DrawingArea()
if kind == "drafts":
    # A draft composer for the end-to-end proof: a message field and buttons
    # over the drawn background (which logs the window size and scale).
    # Accessibility is off; Ghost finds the buttons from pixels.
    saved = 0
    saved_text = ""
    stack = Gtk.Overlay()
    stack.set_child(area)
    column = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=18)
    column.set_margin_top(40)
    column.set_margin_start(40)
    column.set_margin_end(40)
    field = Gtk.Entry()
    field.set_hexpand(True)
    row = Gtk.Box(spacing=24)
    status = Gtk.Label(label="Unsaved")

    def sync_dirty():
        dirty = saved == 0 or field.get_text() != saved_text
        win.set_title("• Drafts" if dirty else "Drafts")
        status.set_label("Unsaved" if dirty else "Saved")

    def on_field_changed(e):
        sync_dirty()
        log("text", e.get_text())

    field.connect("changed", on_field_changed)
    sync_dirty()

    def save(_):
        global saved, saved_text
        saved += 1
        saved_text = field.get_text()
        sync_dirty()
        log("save", saved, saved_text)

    for label, handler in (("Save draft", save), ("Discard", lambda _: log("discard"))):
        button = Gtk.Button(label=label)
        button.set_focus_on_click(False)
        button.connect("clicked", handler)
        row.append(button)
    row.append(status)
    column.append(field)
    column.append(row)
    stack.add_overlay(column)
    win.set_child(stack)
    win.set_default_size(560, 260)
    # Legible at 1x: Tesseract misses the default 14 px button text.
    css = Gtk.CssProvider()
    css.load_from_data(b"* { font-size: 20px; }", -1)
    Gtk.StyleContext.add_provider_for_display(
        win.get_display(), css, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION
    )
    field.grab_focus()
else:
    win.set_child(area)
offset = tick = 0
dragging = moved = False
if kind == "folders":
    Path("Inbox").mkdir(exist_ok=True)
    Path("Archive").mkdir(exist_ok=True)
    source = Path("Inbox/report.txt")
    destination = Path("Archive/report.txt")
    assert not destination.exists()
    source.write_text("one synthetic report")


def log(event, *values):
    with Path(kind + ".jsonl").open("a") as out:
        print(json.dumps([event, *values]), file=out)


def draw(_, cr, w, h):
    cr.set_source_rgb(1, 1, 1)
    cr.paint()
    cr.select_font_face("DejaVu Sans")
    cr.set_font_size(21)

    def text(x, y, label):
        cr.set_source_rgb(0.06, 0.12, 0.22)
        cr.move_to(x, y)
        cr.show_text(label)

    if kind == "chat":
        for i in range(offset, min(30, offset + 10)):
            word = "ghost" if i in (2, 7, 12, 18, 24, 28) else "team"
            text(72, 32 + (i - offset) * 39, f"Message {i + 100}  Hello {word} today")
    elif kind == "mirror":
        text(65, 110, "Another ghost here")
    elif kind == "debate":
        cr.set_source_rgb(0.15, 0.27, 0.47)
        cr.arc(95, 90, 40, 0, 6.29)
        cr.fill()
        cr.rectangle(43, 140, 104, 80)
        cr.fill()
        cr.set_source_rgb(1, 1, 1)
        cr.rectangle(82, 105, 26, 3 + tick % 7)
        cr.fill()
        text(26, 254, "Speaker A")
        text(230, 276, "42%")
        cr.rectangle(225, 288, 106, 13)
        cr.fill()
        text(24, 350, ["The share rose this year", "Here are the figures"][tick // 5 % 2])
    elif kind in ("board", "folders"):
        names = ("Backlog", "Done") if kind == "board" else ("Inbox", "Archive")
        for i, label in enumerate(names):
            text(30 + i * 310, 48, label)
        x = 30 + int(moved) * 310
        cr.set_source_rgb(0.75, 0.9, 1)
        cr.rectangle(x, 90, 210, 80)
        cr.fill()
        text(x + 15, 140, "Review card" if kind == "board" else "report.txt")
    elif kind == "drafts":
        pass
    elif kind == "calculator":
        text(30, 60, "Calculator")
        for i, key in enumerate("789456123"):
            text(40 + (i % 3) * 70, 130 + (i // 3) * 60, key)
    else:
        text(30, 60, kind.title())
    log("paint", w, h, tick, area.get_scale_factor())


def scroll(_, dx, dy):
    global offset
    offset = max(0, min(20, offset + int(dy)))
    log("scroll", offset)
    area.queue_draw()
    return True


def begin(_, x, y):
    global dragging
    dragging = 30 < x < 240 and 90 < y < 170
    log("press", x, y)


def end(gesture, dx, dy):
    global dragging, moved
    _, x, y = gesture.get_start_point()
    if dragging and 340 < x + dx < 550 and 90 < y + dy < 170:
        if kind == "folders":
            source.rename(destination)
        moved = True
    log("release", moved, x + dx, y + dy)
    dragging = False
    area.queue_draw()


def animate():
    global tick
    tick += 1
    area.queue_draw()
    return True


area.set_draw_func(draw)
wheel = Gtk.EventControllerScroll.new(Gtk.EventControllerScrollFlags.VERTICAL)
wheel.connect("scroll", scroll)
area.add_controller(wheel)
drag = Gtk.GestureDrag()
drag.connect("drag-begin", begin)
drag.connect("drag-update", lambda _, dx, dy: log("motion", dx, dy))
drag.connect("drag-end", end)
area.add_controller(drag)
win.connect("close-request", lambda *_: log("close") or loop.quit())
win.connect("notify::is-active", lambda *_: log("focus", win.is_active()))
log("open", *sys.argv[1:])
win.present()
if kind == "debate":
    GLib.timeout_add(180, animate)
loop.run()
