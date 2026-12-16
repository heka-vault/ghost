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

MONITORS = {
    0: {"name": "DP-1", "x": 0, "y": 0, "w": 1920, "h": 1080, "scale": 1.0},
    1: {"name": "DP-2", "x": 1920, "y": 0, "w": 2560, "h": 1440, "scale": 1.5},
}


def compute_geometry(monitor_idx, tile, scales):
    m = MONITORS[monitor_idx]
    scale = scales[monitor_idx]
    if tile == "left":
        return {"x": m["x"], "y": m["y"], "w": m["w"] // 2, "h": m["h"], "scale": scale}
    if tile == "right":
        return {
            "x": m["x"] + m["w"] // 2,
            "y": m["y"],
            "w": m["w"] // 2,
            "h": m["h"],
            "scale": scale,
        }
    if tile == "fullscreen":
        return {"x": m["x"], "y": m["y"], "w": m["w"], "h": m["h"], "scale": scale}
    return {"x": m["x"] + 80, "y": m["y"] + 80, "w": 640, "h": 420, "scale": scale}


def main():
    parser = common.base_parser("Operator Demo 1: Multi-window manager fixture")
    parser.add_argument(
        "--secondary-scale",
        type=float,
        default=1.5,
        help="logical scale of secondary monitor (default: 1.5)",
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
                w["monitor"] = 1 if w["monitor"] == 0 else 0
                w["geometry"] = compute_geometry(w["monitor"], w["tile"], scales)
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
                other = "terminal" if wid == "browser" else "browser"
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
        win = Gtk.Window(title=meta["title"], default_width=460, default_height=240)
        box = Gtk.Box(
            orientation=Gtk.Orientation.VERTICAL,
            spacing=8,
            margin_top=12,
            margin_bottom=12,
            margin_start=12,
            margin_end=12,
        )
        box.append(Gtk.Label(label=meta["title"], xalign=0))
        lbl = Gtk.Label(xalign=0)
        status_labels[wid] = lbl
        box.append(lbl)

        row1 = Gtk.Box(spacing=6)
        for text, act in (
            ("Tile Left", "left"),
            ("Tile Right", "right"),
            ("Other Monitor", "other_monitor"),
            ("Full Screen", "fullscreen"),
        ):
            btn = Gtk.Button(label=text)
            btn.connect("clicked", lambda _b, w=wid, a=act: apply_action(w, a))
            row1.append(btn)
        box.append(row1)

        row2 = Gtk.Box(spacing=6)
        for text, act in (
            ("Bring Forward", "focus"),
            ("Side by Side", "side_by_side"),
            ("Close Window", "close"),
        ):
            btn = Gtk.Button(label=text)
            btn.connect("clicked", lambda _b, w=wid, a=act: apply_action(w, a))
            row2.append(btn)
        box.append(row2)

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
        return False

    def on_danger():
        state["wrong_window_closed"] += 1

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
    )


if __name__ == "__main__":
    main()
