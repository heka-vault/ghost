"""Capture only the built-in fixture windows on a new private X server."""

import base64
import json
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory

APPS = (
    "mail_drafts",
    "calendar_app",
    "checkout_cart",
    "comment_thread",
    "save_launcher",
    "declaration_form",
    "attachment_review",
    "phone_launcher",
)


def capture(app):
    assert app in APPS
    with TemporaryDirectory() as home:
        return json.loads(
            subprocess.check_output(
                [
                    "xvfb-run",
                    "-a",
                    "/usr/bin/python3",
                    "-B",
                    "-c",
                    f"import sys; sys.path.insert(0, {str(Path(__file__).resolve().parent)!r});"
                    f"import jev_gtk; jev_gtk.render({app!r})",
                ],
                env=dict(
                    HOME=home,
                    XDG_RUNTIME_DIR=home,
                    PATH="/usr/bin:/bin",
                    LANG="C.UTF-8",
                    GTK_A11Y="none",
                    GDK_DISABLE="gl,vulkan",
                    GSK_RENDERER="cairo",
                    GDK_BACKEND="x11",
                    GSETTINGS_BACKEND="memory",
                    GDK_DEBUG="no-portals",
                ),
                cwd=home,
                timeout=10,
            )
        )


def render(app):
    import runpy
    import sys
    from io import BytesIO

    from PIL import ImageGrab

    fixtures = Path(__file__).resolve().parents[1] / "day/fixtures"
    sys.path.insert(0, str(fixtures))
    import gi

    gi.require_version("Gdk", "4.0")
    import common

    def show(windows, *args, **kwargs):
        win = windows[0]
        win.set_decorated(False)
        common.apply_visual_style(win)
        loop = common.GLib.MainLoop()

        def snap():
            buttons = []

            def walk(widget):
                if (
                    isinstance(widget, common.Gtk.Button)
                    and widget.get_label()
                    and widget.get_mapped()
                ):
                    ok, rect = widget.compute_bounds(win)
                    assert ok
                    buttons.append(
                        [
                            widget.get_label(),
                            *map(
                                round,
                                (rect.get_x(), rect.get_y(), rect.get_width(), rect.get_height()),
                            ),
                        ]
                    )
                else:
                    child = widget.get_first_child()
                    while child:
                        walk(child)
                        child = child.get_next_sibling()

            walk(win.get_child())
            image = ImageGrab.grab((0, 0, win.get_width(), win.get_height()), xdisplay=None)
            buf = BytesIO()
            image.save(buf, format="PNG")
            print(json.dumps([base64.b64encode(buf.getvalue()).decode(), buttons]))
            loop.quit()

        win.present()
        common.GLib.timeout_add(250, snap)
        loop.run()

    common.run_loop = show
    sys.argv = [app, "--log", "events"]
    runpy.run_path(str(fixtures / (app + ".py")), run_name="__main__")
