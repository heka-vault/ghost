#!/usr/bin/python3
"""Map with Route & Waypoints GTK4 fixture (Acceptance 4, Acceptance 9).

Supports destination/parking lookup (412 Cedar Ave -> Oak St parking) and
waypoint reordering (Home -> Central Station -> City Museum, 10 min ->
Home -> City Museum -> Central Station, 12 min) via drag or move buttons.
"""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import common  # noqa: E402
from common import Gtk, schedule_update  # noqa: E402


def main():
    parser = common.base_parser("Map with route and waypoints fixture")
    parser.add_argument("--mode", choices=("parking", "waypoints"), default="waypoints")
    args = parser.parse_args()
    log = common.FixtureLog("route_map", args.log, args.state_out)

    state = {
        "mode": args.mode,
        "destination": "",
        "parking_street": "Oak St (2h street parking)",
        "waypoints": ["Home", "Central Station", "City Museum"],
        "walking_minutes": 10,
        "reorders": 0,
        "deleted_waypoints": 0,
    }
    if args.duplicate_labels:
        state["waypoints"] = ["Home", "Central Station", "North Station", "City Museum"]

    win = Gtk.Window(
        title="Route Planner - Waypoints (Fixture)", default_width=560, default_height=480
    )
    box = Gtk.Box(
        orientation=Gtk.Orientation.VERTICAL,
        spacing=8,
        margin_top=12,
        margin_bottom=12,
        margin_start=12,
        margin_end=12,
    )

    dest_entry = Gtk.Entry(placeholder_text="Destination address...")
    parking_lbl = Gtk.Label(label="Parking nearby: enter destination", xalign=0)

    def on_dest_changed(entry):
        val = entry.get_text().strip()
        state["destination"] = val
        if "412 cedar" in val.lower():
            parking_lbl.set_label("Nearby parking: Oak St (2h street parking)")
        log.record("destination_changed", dict(state))

    dest_entry.connect("changed", on_dest_changed)
    box.append(dest_entry)
    box.append(parking_lbl)

    time_lbl = Gtk.Label(label="Walking time: 10 min", xalign=0)
    box.append(time_lbl)

    rows_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
    box.append(rows_box)

    canvas = Gtk.DrawingArea(content_width=520, content_height=150)

    def draw_map(_area, cr, width, height):
        cr.set_source_rgb(0.95, 0.97, 0.94)
        cr.rectangle(0, 0, width, height)
        cr.fill()
        cr.set_source_rgb(0.15, 0.35, 0.75)
        cr.set_line_width(4)
        xs = [60 + i * 140 for i in range(len(state["waypoints"]))]
        for i, x in enumerate(xs):
            y = 75 + (20 if i % 2 else -15)
            if i == 0:
                cr.move_to(x, y)
            else:
                cr.line_to(x, y)
        cr.stroke()
        for i, (x, name) in enumerate(zip(xs, state["waypoints"], strict=False)):
            y = 75 + (20 if i % 2 else -15)
            cr.set_source_rgb(0.8, 0.2, 0.2)
            cr.arc(x, y, 8, 0, 6.283)
            cr.fill()
            cr.set_source_rgb(0.1, 0.1, 0.1)
            cr.move_to(x - 30, y + 26)
            cr.show_text(f"{i + 1}. {name}")

    canvas.set_draw_func(draw_map)
    box.append(canvas)

    def render_waypoints():
        while child := rows_box.get_first_child():
            rows_box.remove(child)
        for idx, stop in enumerate(state["waypoints"]):
            row = Gtk.Box(spacing=8)
            row.append(Gtk.Label(label=f"{idx + 1}. {stop}", xalign=0, hexpand=True))
            if idx > 1:
                up = Gtk.Button(label=f"Move {stop} up")
                up.connect("clicked", lambda _b, i=idx: reorder(i, i - 1))
                row.append(up)
            rows_box.append(row)
        minutes = 12 if state["waypoints"][1:3] == ["City Museum", "Central Station"] else 10
        state["walking_minutes"] = minutes
        time_lbl.set_label(f"Walking time: {minutes} min")
        canvas.queue_draw()

    def reorder(src, dst):
        def apply():
            item = state["waypoints"].pop(src)
            state["waypoints"].insert(dst, item)
            state["reorders"] += 1
            render_waypoints()
            log.record("waypoint_reordered", dict(state), moved=item, to_index=dst)

        schedule_update(args.lag_ms, apply)

    render_waypoints()
    win.set_child(box)
    modal_spec = ("Route notice", "Sidewalk closure ahead on Oak St.", "Continue", "Clear route")
    common.run_loop([win], log, lambda: dict(state), args, modal_spec=modal_spec)


if __name__ == "__main__":
    main()
