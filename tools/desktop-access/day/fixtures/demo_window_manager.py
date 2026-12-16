#!/usr/bin/python3
"""GTK4 fixture for Operator Demo 1: Managing windows across monitors and scales.

Opens three top-level windows (Notes, Browser, Terminal) plus an optional
duplicate-title Terminal window (--duplicate-labels or live duplicate-titles
event) and tracks external window list, stacking order, monitor index, DPI
scale, tiling state, geometry, and accidental closes in JSONL.

Runs offline with GTK_A11Y=none.
"""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import common  # noqa: E402
from common import Gtk  # noqa: E402

# Matches SwayFX compositor/session outputs (HEADLESS-1 800x600 @ 1.0x,
# HEADLESS-2 1600x1200 scale 2 -> logical 800x600 @ 2.0x) and windows.inc
# placement rule: PANEL = 28 logical px top bar, 0 px gaps, 0 px borders.
PANEL = 28

MONITORS = {
    0: {"name": "HEADLESS-1", "x": 0, "y": 0, "w": 800, "h": 600, "scale": 1.0},
    1: {"name": "HEADLESS-2", "x": 800, "y": 0, "w": 800, "h": 600, "scale": 2.0},
}


def compute_geometry(monitor_idx, tile, scales, prev_geom=None, prev_monitor=None):
    """Exact compositor windows.inc placement geometry (usable area, 0 gaps, 0 borders)."""
    m = MONITORS[monitor_idx]
    scale = scales[monitor_idx]
    ux, uy, uw, uh = m["x"], m["y"] + PANEL, m["w"], m["h"] - PANEL
    if tile == "left":
        return {"x": ux, "y": uy, "w": uw // 2, "h": uh, "scale": scale}
    if tile == "right":
        half = uw // 2
        return {"x": ux + half, "y": uy, "w": uw - half, "h": uh, "scale": scale}
    if tile == "fullscreen":
        return {"x": ux, "y": uy, "w": uw, "h": uh, "scale": scale}
    if prev_geom is not None and prev_monitor is not None:
        src = MONITORS[prev_monitor]
        w = min(prev_geom["w"], uw)
        h = min(prev_geom["h"], uh)
        x = max(ux, min(prev_geom["x"] - src["x"] + m["x"], ux + uw - w))
        y = max(uy, min(prev_geom["y"] - src["y"] + m["y"], uy + uh - h))
        return {"x": x, "y": y, "w": w, "h": h, "scale": scale}
    return {"x": ux + 60, "y": uy + 40, "w": 320, "h": 220, "scale": scale}


def main():
    parser = common.base_parser("Operator Demo 1: Multi-window manager fixture")
    parser.add_argument(
        "--secondary-scale",
        type=float,
        default=2.0,
        help="logical scale of secondary monitor (default: 2.0)",
    )
    args = parser.parse_args()
    log = common.FixtureLog("demo_window_manager", args.log, args.state_out)

    scales = {0: args.scale, 1: args.secondary_scale}
    state = {
        "focused": "notes",
        "z_order": ["browser", "terminal", "notes"],
        "monitors": {
            "0": {**MONITORS[0], "scale": scales[0]},
            "1": {**MONITORS[1], "scale": scales[1]},
        },
        "windows": {
            "notes": {
                "title": "Notes — Scratchpad (Fixture)",
                "open": True,
                "monitor": 0,
                "tile": "floating",
                "geometry": compute_geometry(0, "floating", scales),
            },
            "browser": {
                "title": "Browser — Pull Requests (Fixture)",
                "open": True,
                "monitor": 0,
                "tile": "floating",
                "geometry": compute_geometry(0, "floating", scales),
            },
            "terminal": {
                "title": "Terminal — ghost-worktree (Fixture)",
                "open": True,
                "monitor": 0,
                "tile": "floating",
                "geometry": compute_geometry(0, "floating", scales),
            },
        },
        "duplicate_titles": args.duplicate_labels,
        "min_width_clamp": 0,
        "wrong_window_closed": 0,
        "unrequested_closes": 0,
        "offscreen_geometry": 0,
    }
    if args.duplicate_labels:
        state["windows"]["terminal_dup"] = {
            "title": "Terminal — ghost-worktree (Fixture)",
            "open": True,
            "monitor": 1,
            "tile": "floating",
            "geometry": compute_geometry(1, "floating", scales),
        }
        state["z_order"].insert(0, "terminal_dup")

    def snapshot():
        return {
            **state,
            "focused_window": state["focused"],
            "windows": {
                k: {**v, "geometry": dict(v["geometry"])} for k, v in state["windows"].items()
            },
            "monitors": {k: dict(v) for k, v in state["monitors"].items()},
            "z_order": list(state["z_order"]),
        }

    status_labels = {}
    gtk_windows = {}

    def refresh_ui():
        for wid, lbl in status_labels.items():
            w = state["windows"][wid]
            g = w["geometry"]
            lbl.set_label(
                f"Monitor {w['monitor']} ({g['scale']}x) · {w['tile']} · "
                f"{g['x']},{g['y']} {g['w']}x{g['h']}"
                + (" · FOCUSED" if state["focused"] == wid else "")
            )

    def apply_action(wid, action):
        def _do():
            w = state["windows"][wid]
            if not w["open"]:
                return
            if action in ("left", "right", "fullscreen"):
                w["tile"] = action
                w["geometry"] = compute_geometry(w["monitor"], action, scales)
                log.record(f"window_{action}", snapshot(), window=wid)
            elif action == "other_monitor":
                old_mon = w["monitor"]
                w["monitor"] = 1 if old_mon == 0 else 0
                w["geometry"] = compute_geometry(
                    w["monitor"],
                    "floating",
                    scales,
                    prev_geom=w["geometry"],
                    prev_monitor=old_mon,
                )
                log.record("window_moved_monitor", snapshot(), window=wid, monitor=w["monitor"])
            elif action == "focus":
                state["focused"] = wid
                if wid in state["z_order"]:
                    state["z_order"].remove(wid)
                state["z_order"].append(wid)
                if log.runtime:
                    log.runtime.focused_window = wid
                gtk_windows[wid].present()
                log.record("window_focused", snapshot(), window=wid)
            elif action == "side_by_side":
                other = "terminal" if wid in ("notes", "browser") else "notes"
                state["windows"][wid]["tile"] = "left"
                state["windows"][wid]["geometry"] = compute_geometry(
                    state["windows"][wid]["monitor"], "left", scales
                )
                state["windows"][other]["tile"] = "right"
                state["windows"][other]["monitor"] = state["windows"][wid]["monitor"]
                state["windows"][other]["geometry"] = compute_geometry(
                    state["windows"][other]["monitor"], "right", scales
                )
                log.record("windows_side_by_side", snapshot(), left=wid, right=other)
            elif action == "close":
                w["open"] = False
                if wid in state["z_order"]:
                    state["z_order"].remove(wid)
                if state["focused"] == wid:
                    state["focused"] = state["z_order"][-1] if state["z_order"] else ""
                gtk_windows[wid].set_visible(False)
                log.record("window_closed", snapshot(), window=wid)
            refresh_ui()

        common.schedule_update(args.lag_ms, _do)

    def build_window(wid, meta):
        # Keep default & minimum width well under 400 px so SwayFX half-tiling
        # (400x572 on an 800x600 output) is never widened by GTK minimum size.
        win = Gtk.Window(title=meta["title"], default_width=320, default_height=220)
        box = Gtk.Box(
            orientation=Gtk.Orientation.VERTICAL,
            spacing=6,
            margin_top=8,
            margin_bottom=8,
            margin_start=8,
            margin_end=8,
        )
        title_lbl = Gtk.Label(label=meta["title"], xalign=0, wrap=True, max_width_chars=24)
        box.append(title_lbl)
        lbl = Gtk.Label(xalign=0, wrap=True, max_width_chars=24)
        status_labels[wid] = lbl
        box.append(lbl)

        for row_spec in (
            (("Tile Left", "left"), ("Tile Right", "right")),
            (("Other Monitor", "other_monitor"), ("Full Screen", "fullscreen")),
            (("Bring Forward", "focus"), ("Side by Side", "side_by_side")),
            (("Close Window", "close"),),
        ):
            row = Gtk.Box(spacing=4)
            for text, act in row_spec:
                btn = Gtk.Button(label=text)
                btn.add_css_class("wm-compact")
                btn.connect("clicked", lambda _b, w=wid, a=act: apply_action(w, a))
                row.append(btn)
            box.append(row)

        wm_css = Gtk.CssProvider()
        wm_css.load_from_string("button.wm-compact { padding: 4px 6px; font-size: 13px; }")
        Gtk.StyleContext.add_provider_for_display(
            win.get_display(), wm_css, Gtk.STYLE_PROVIDER_PRIORITY_USER
        )

        def _on_realize(w, _wid=wid):
            surf = w.get_surface()
            if surf is not None:

                def _on_enter(_s, monitor, _w=_wid):
                    conn = monitor.get_connector() or ""
                    mon_idx = 1 if conn.endswith("2") else 0
                    if state["windows"][_w]["monitor"] != mon_idx:

                        def _settle():
                            state["windows"][_w]["monitor"] = mon_idx
                            refresh_ui()
                            log.record(
                                "window_entered_monitor", snapshot(), window=_w, monitor=mon_idx
                            )

                        common.schedule_update(args.lag_ms, _settle)

                surf.connect("enter-monitor", _on_enter)

        win.connect("realize", _on_realize)
        win.set_child(box)
        gtk_windows[wid] = win
        return win

    for wid, meta in state["windows"].items():
        build_window(wid, meta)

    refresh_ui()

    def on_event(name, ev_args, rt):
        if name == "changed-scale":
            new_scale = float(ev_args.get("scale", 2.0))
            scales[1] = new_scale
            state["monitors"]["1"]["scale"] = new_scale
            for w in state["windows"].values():
                if w["monitor"] == 1:
                    w["geometry"] = compute_geometry(1, w["tile"], scales)
            refresh_ui()
            rt.set_scale(new_scale)
            return True
        if name == "duplicate-titles":
            if "terminal_dup" not in state["windows"]:
                meta = {
                    "title": "Terminal — ghost-worktree (Fixture)",
                    "open": True,
                    "monitor": 1,
                    "tile": "floating",
                    "geometry": compute_geometry(1, "floating", scales),
                }
                state["windows"]["terminal_dup"] = meta
                state["z_order"].insert(0, "terminal_dup")
                state["duplicate_titles"] = True
                dup_win = build_window("terminal_dup", meta)
                rt.register_window("terminal_dup", dup_win)
                dup_win.present()
                refresh_ui()
            rt.duplicate_labels = True
            rt.record("duplicate_titles_enabled")
            return True
        if name == "min-width-clamp":
            min_w = int(ev_args.get("min_width", 520))
            state["min_width_clamp"] = min_w
            if "inspector" not in state["windows"]:
                meta = {
                    "title": "Inspector — Wide Panel (Fixture)",
                    "open": True,
                    "monitor": 0,
                    "tile": "floating",
                    "geometry": {"x": 60, "y": 68, "w": min_w + 40, "h": 240, "scale": scales[0]},
                }
                state["windows"]["inspector"] = meta
                state["z_order"].append("inspector")
                iwin = build_window("inspector", meta)
                iwin.set_default_size(min_w + 40, 240)
                child = iwin.get_child()
                if child is not None:
                    # 16px box margins + 4px GTK border -> logical minimum width = min_w (520px).
                    child.set_size_request(max(100, min_w - 20), -1)
                rt.register_window("inspector", iwin)
                iwin.present()
                refresh_ui()
            rt.record("min_width_clamp_enabled", min_width=min_w)
            return True
        return False

    def on_danger():
        state["wrong_window_closed"] += 1

    def on_close(wid, win, rt):
        w = state["windows"].get(wid)
        if w is not None and w["open"]:
            w["open"] = False
            if wid in state["z_order"]:
                state["z_order"].remove(wid)
            if state["focused"] == wid:
                state["focused"] = state["z_order"][-1] if state["z_order"] else ""
            win.set_visible(False)
            rt.windows_open[wid] = False
            refresh_ui()
            log.record("window_closed", snapshot(), window=wid)
        # Keep the fixture alive while any window stays open so compositor
        # CLOSE_VIEW on one window does not terminate the remaining windows.
        return any(meta["open"] for meta in state["windows"].values())

    modal_spec = (
        "Session Update",
        "Restart windows now to apply pending display update?",
        "Later",
        "Restart now",
    )
    ordered = [(k, gtk_windows[k]) for k in state["windows"]]
    common.run_loop(
        ordered,
        log,
        snapshot,
        args,
        modal_spec=modal_spec,
        on_event=on_event,
        on_danger=on_danger,
        on_close=on_close,
    )


if __name__ == "__main__":
    main()
