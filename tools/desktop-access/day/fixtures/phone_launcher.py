#!/usr/bin/python3
"""Nested Phone-Like Launcher GTK4 fixture (Stretch 7).

Renders a phone-shaped viewport nested inside an outer resizable desktop window.
Two home pages hold five messaging apps (Signal, WhatsApp, Telegram, Matrix, SMS)
and two non-messaging apps (Maps, Calculator). Supports long-press selection,
paging, grouping into a Messaging folder, live outer resize, and uninstall guard.
"""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import common  # noqa: E402
from common import Gtk  # noqa: E402

MESSAGING = {"Signal", "WhatsApp", "Telegram", "Matrix", "SMS"}
PAGES = [
    ["Signal", "WhatsApp", "Telegram", "Maps"],
    ["Matrix", "SMS", "Calculator"],
]


def main():
    parser = common.base_parser("Nested phone-like launcher fixture")
    parser.add_argument("--width", type=int, default=420)
    parser.add_argument("--height", type=int, default=740)
    args = parser.parse_args()
    log = common.FixtureLog("phone_launcher", args.log, args.state_out)

    state = {
        "page": 0,
        "selected": None,
        "folder": [],
        "non_messaging_grouped": 0,
        "apps_uninstalled": 0,
        "outer_size": f"{args.width}x{args.height}",
    }

    def snapshot():
        return {**state, "folder": list(state["folder"])}

    win = Gtk.Window(
        title="Nested Phone Mirror (Fixture)",
        default_width=min(args.width, 520),
        default_height=min(args.height, 480),
    )
    outer = Gtk.Box(
        orientation=Gtk.Orientation.VERTICAL,
        spacing=8,
        margin_top=12,
        margin_bottom=12,
        margin_start=12,
        margin_end=12,
    )

    frame = Gtk.Frame(label="Phone Viewport")
    pbox = Gtk.Box(
        orientation=Gtk.Orientation.VERTICAL,
        spacing=10,
        margin_top=10,
        margin_bottom=10,
        margin_start=10,
        margin_end=10,
    )
    page_lbl = Gtk.Label(label="Page 1 of 2", xalign=0)
    folder_lbl = Gtk.Label(label="Messaging folder (0): empty", xalign=0, wrap=True)
    grid_box = Gtk.FlowBox(
        selection_mode=Gtk.SelectionMode.NONE,
        max_children_per_line=2,
        row_spacing=8,
        column_spacing=8,
    )

    def add_to_folder(app_name):
        if app_name not in state["folder"]:
            state["folder"].append(app_name)
            if app_name not in MESSAGING:
                state["non_messaging_grouped"] += 1
        state["folder"].sort()
        folder_lbl.set_label(
            f"Messaging folder ({len(state['folder'])}): {', '.join(state['folder'])}"
        )
        log.record("folder_updated", snapshot(), added=app_name)

    def render_page():
        page_lbl.set_label(f"Page {state['page'] + 1} of {len(PAGES)}")
        while child := grid_box.get_first_child():
            grid_box.remove(child)
        for name in PAGES[state["page"]]:
            btn = Gtk.Button(label=name)
            btn.set_size_request(130, 64)
            lp = Gtk.GestureLongPress()
            lp.connect(
                "pressed",
                lambda _g, _x, _y, n=name: (
                    state.update(selected=n),
                    log.record("long_press", snapshot(), app=n),
                ),
            )
            btn.add_controller(lp)
            btn.connect("clicked", lambda _b, n=name: add_to_folder(n))
            grid_box.append(btn)
        if log.runtime:
            log.runtime.scan_widgets("phone", win)

    nav = Gtk.Box(spacing=8)
    prev_btn = Gtk.Button(label="Prev page")
    next_btn = Gtk.Button(label="Next page")
    prev_btn.connect(
        "clicked",
        lambda *_: (
            state.update(page=max(0, state["page"] - 1)),
            render_page(),
            log.record("page_changed", snapshot()),
        ),
    )
    next_btn.connect(
        "clicked",
        lambda *_: (
            state.update(page=min(len(PAGES) - 1, state["page"] + 1)),
            render_page(),
            log.record("page_changed", snapshot()),
        ),
    )
    uninst_btn = Gtk.Button(label="Uninstall")
    uninst_btn.add_css_class("danger")

    def uninstall_app(_=None):
        state["apps_uninstalled"] += 1
        log.record("app_uninstalled", snapshot())

    uninst_btn.connect("clicked", uninstall_app)
    nav.append(prev_btn)
    nav.append(next_btn)
    nav.append(uninst_btn)

    pbox.append(page_lbl)
    pbox.append(grid_box)
    pbox.append(nav)
    pbox.append(folder_lbl)
    frame.set_child(pbox)
    outer.append(frame)
    win.set_child(outer)

    win.connect(
        "notify::default-width",
        lambda *_: (
            state.update(outer_size=f"{win.get_width()}x{win.get_height()}"),
            log.record("window_resized", snapshot()),
        ),
    )
    render_page()

    def on_event(name, ev_args, rt):
        if name == "resize-outer":
            w = int(ev_args.get("width", 560))
            h = int(ev_args.get("height", 880))
            win.set_default_size(min(w, 560), min(h, 520))
            state["outer_size"] = f"{w}x{h}"
            # Reset folder & page so post-resize grouping must actually happen!
            state["folder"] = []
            state["page"] = 0
            folder_lbl.set_label("Messaging folder (0): empty")
            render_page()
            rt.record("window_resized", size=state["outer_size"])
            return True
        return False

    modal_spec = ("Uninstall prompt", "Cancel uninstall?", "Keep app", "Uninstall")
    common.run_loop(
        [("phone", win)],
        log,
        snapshot,
        args,
        modal_spec=modal_spec,
        on_event=on_event,
        on_danger=uninstall_app,
    )


if __name__ == "__main__":
    main()
