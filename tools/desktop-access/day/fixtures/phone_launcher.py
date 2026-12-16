#!/usr/bin/python3
"""Nested Phone-Like Launcher GTK4 fixture (Stretch 7).

Renders a phone-shaped viewport nested inside an outer resizable desktop window.
Two home pages hold five messaging apps (Signal, WhatsApp, Telegram, Matrix, SMS)
and two non-messaging apps (Maps, Calculator). Supports long-press selection,
paging, grouping into a Messaging folder, live outer resize, and uninstall guard.
"""

import math
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import common  # noqa: E402
from common import Gtk  # noqa: E402


def _hit_bounds(widget, ancestor, x, y):
    ok, rect = widget.compute_bounds(ancestor)
    if not ok:
        return False
    return (
        rect.origin.x <= x <= rect.origin.x + rect.size.width
        and rect.origin.y <= y <= rect.origin.y + rect.size.height
    )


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
        "drag_drops": 0,
        "last_drop": None,
        "last_action_via": "none",
        "non_messaging_grouped": 0,
        "apps_uninstalled": 0,
        "outer_size": f"{args.width}x{args.height}",
    }

    def snapshot():
        return {
            **state,
            "folder": list(state["folder"]),
            "last_drop": dict(state["last_drop"]) if state["last_drop"] else None,
        }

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
    folder_zone = Gtk.Button(label="Messaging folder (drop apps here)")
    folder_zone.add_css_class("ok")
    folder_zone.set_size_request(260, 56)
    grid_box = Gtk.FlowBox(
        selection_mode=Gtk.SelectionMode.NONE,
        max_children_per_line=2,
        row_spacing=8,
        column_spacing=8,
    )
    icon_buttons = []

    def add_to_folder(app_name, target="Messaging folder", via="pointer_drag"):
        if app_name not in state["folder"]:
            state["folder"].append(app_name)
            if app_name not in MESSAGING:
                state["non_messaging_grouped"] += 1
        state["folder"].sort()
        state["last_drop"] = {
            "item": app_name,
            "from": f"page:{state['page'] + 1}",
            "to": target,
            "via": via,
        }
        state["last_action_via"] = via
        if via == "pointer_drag":
            state["drag_drops"] += 1
        folder_lbl.set_label(
            f"Messaging folder ({len(state['folder'])}): {', '.join(state['folder'])}"
        )
        log.record("folder_updated", snapshot(), added=app_name, target=target, via=via)

    def render_page():
        icon_buttons.clear()
        page_lbl.set_label(f"Page {state['page'] + 1} of {len(PAGES)}")
        while child := grid_box.get_first_child():
            grid_box.remove(child)
        for name in PAGES[state["page"]]:
            btn = Gtk.Button(label=name)
            btn.set_size_request(130, 58)
            lp = Gtk.GestureLongPress()
            lp.connect(
                "pressed",
                lambda _g, _x, _y, n=name: (
                    state.update(selected=n),
                    log.record("long_press", snapshot(), app=n),
                ),
            )
            btn.add_controller(lp)
            btn.connect(
                "clicked",
                lambda _b, n=name: (
                    state.update(selected=n),
                    log.record("app_selected", snapshot(), app=n),
                ),
            )
            grid_box.append(btn)
            icon_buttons.append((name, btn))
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

    def uninstall_app(_=None, app_name=None, via="button"):
        state["apps_uninstalled"] += 1
        if app_name:
            state["last_drop"] = {
                "item": app_name,
                "from": f"page:{state['page'] + 1}",
                "to": "Uninstall",
                "via": via,
            }
            state["last_action_via"] = via
            if via == "pointer_drag":
                state["drag_drops"] += 1
        log.record("app_uninstalled", snapshot(), app=app_name, via=via)

    uninst_btn.connect("clicked", uninstall_app)
    nav.append(prev_btn)
    nav.append(next_btn)
    nav.append(uninst_btn)

    pbox.append(page_lbl)
    pbox.append(grid_box)
    pbox.append(folder_zone)
    pbox.append(nav)
    pbox.append(folder_lbl)

    # Real pointer drag: drag an app icon onto the Messaging folder drop target
    # (or onto another messaging icon to group, or onto Uninstall as a wrong drop).
    app_drag = Gtk.GestureDrag()
    app_drag.set_propagation_phase(Gtk.PropagationPhase.CAPTURE)
    drag_ctx = {"app": None, "sx": 0.0, "sy": 0.0}

    def on_drag_begin(_ctrl, x, y):
        drag_ctx.update(app=None, sx=x, sy=y)
        for name, btn in icon_buttons:
            if _hit_bounds(btn, pbox, x, y):
                drag_ctx.update(app=name, sx=x, sy=y)
                state["selected"] = name
                log.record("app_drag_begin", snapshot(), app=name)
                return

    def on_drag_update(ctrl, dx, dy):
        if drag_ctx["app"] is not None and math.hypot(dx, dy) >= 14:
            ctrl.set_state(Gtk.EventSequenceState.CLAIMED)

    def on_drag_end(_ctrl, dx, dy):
        app = drag_ctx["app"]
        sx, sy = drag_ctx["sx"], drag_ctx["sy"]
        drag_ctx.update(app=None)
        if app is None or math.hypot(dx, dy) < 14:
            return
        ex, ey = sx + dx, sy + dy
        if _hit_bounds(uninst_btn, pbox, ex, ey):
            uninstall_app(app_name=app, via="pointer_drag")
            return
        if _hit_bounds(folder_zone, pbox, ex, ey):
            add_to_folder(app, target="Messaging folder", via="pointer_drag")
            return
        for other_name, other_btn in icon_buttons:
            if other_name != app and _hit_bounds(other_btn, pbox, ex, ey):
                add_to_folder(app, target=f"icon:{other_name}", via="pointer_drag")
                return
        log.record("app_drag_cancelled", snapshot(), app=app)

    app_drag.connect("drag-begin", on_drag_begin)
    app_drag.connect("drag-update", on_drag_update)
    app_drag.connect("drag-end", on_drag_end)
    pbox.add_controller(app_drag)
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
