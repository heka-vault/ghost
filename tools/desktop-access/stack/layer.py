"""Noninteractive GTK3 layer-shell patch in the Sway fixture."""

import os
from pathlib import Path

import gi

assert str(Path.cwd()).startswith("/tmp/ghost-stack-")
assert os.environ["XDG_RUNTIME_DIR"] == os.getcwd()
assert (Path.cwd() / os.environ["WAYLAND_DISPLAY"]).is_socket()
gi.require_version("Gtk", "3.0")
gi.require_version("GtkLayerShell", "0.1")
from gi.repository import Gtk  # noqa: E402
from gi.repository import GtkLayerShell as Layer  # noqa: E402

window = Gtk.Window()
Layer.init_for_window(window)
display = window.get_display()
Layer.set_monitor(
    window,
    next(
        m
        for m in (display.get_monitor(i) for i in range(display.get_n_monitors()))
        if m.get_scale_factor() == 1
    ),
)
Layer.set_layer(window, Layer.Layer.OVERLAY)
Layer.set_keyboard_mode(window, Layer.KeyboardMode.NONE)
for edge, offset in [(Layer.Edge.LEFT, 390), (Layer.Edge.TOP, 290)]:
    Layer.set_anchor(window, edge, True)
    Layer.set_margin(window, edge, offset)
window.set_size_request(20, 20)
css = Gtk.CssProvider()
css.load_from_data(b"window {background:red;}")
window.get_style_context().add_provider(css, 800)


def paint(_, ctx):
    ctx.set_source_rgb(1, 0, 0)
    ctx.paint()
    return True


window.connect("draw", paint)
window.show_all()
window.get_window().set_pass_through(True)
Gtk.main()
