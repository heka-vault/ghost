#!/usr/bin/python3
"""Spreadsheet-Like Grid GTK4 fixture (Stretch 6).

Two-week (10 weekday) timesheet grid reusing a fortnight template with a live
SUM formula cell and a local two-file export (CSV + summary TXT/PDF placeholder).
Logs every cell edit, total recalculation, and export.
"""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import common  # noqa: E402
from common import Gtk  # noqa: E402

DAYS = [
    "W1 Mon",
    "W1 Tue",
    "W1 Wed",
    "W1 Thu",
    "W1 Fri",
    "W2 Mon",
    "W2 Tue",
    "W2 Wed",
    "W2 Thu",
    "W2 Fri",
]


def main():
    parser = common.base_parser("Spreadsheet-like grid fixture")
    parser.add_argument("--export-dir", help="optional directory to write exported files")
    args = parser.parse_args()
    log = common.FixtureLog("spreadsheet_grid", args.log, args.state_out)

    state = {
        "hours": {d: 0.0 for d in DAYS},
        "formula": "=SUM(B2:B11)",
        "total": 0.0,
        "exported_files": [],
    }

    win = Gtk.Window(title="Timesheet 2026-W50 (Fixture)", default_width=520, default_height=540)
    box = Gtk.Box(
        orientation=Gtk.Orientation.VERTICAL,
        spacing=8,
        margin_top=12,
        margin_bottom=12,
        margin_start=12,
        margin_end=12,
    )
    box.append(Gtk.Label(label="Template: fortnight-2026-W48 · Formula: =SUM(B2:B11)", xalign=0))

    total_lbl = Gtk.Label(label="Total hours: 0.0", xalign=0)
    export_lbl = Gtk.Label(label="Exported files: 0", xalign=0)

    grid = Gtk.Grid(row_spacing=4, column_spacing=12)

    def on_cell_changed(day_name, entry):
        try:
            val = float(entry.get_text().strip() or "0")
        except ValueError:
            val = 0.0
        state["hours"][day_name] = val
        state["total"] = round(sum(state["hours"].values()), 2)
        total_lbl.set_label(f"Total hours: {state['total']}")
        log.record("cell_changed", dict(state), day=day_name, value=val)

    for idx, day_name in enumerate(DAYS):
        grid.attach(Gtk.Label(label=day_name, xalign=0), 0, idx, 1, 1)
        cell = Gtk.Entry(text="0")
        cell.set_width_chars(8)
        cell.connect("changed", lambda e, d=day_name: on_cell_changed(d, e))
        grid.attach(cell, 1, idx, 1, 1)

    box.append(grid)
    box.append(total_lbl)
    box.append(export_lbl)

    def export_files(_):
        names = ["timesheet-W50.csv", "timesheet-W50.pdf"]
        if args.export_dir:
            out = Path(args.export_dir)
            out.mkdir(parents=True, exist_ok=True)
            (out / names[0]).write_text(
                "day,hours\n"
                + "\n".join(f"{d},{state['hours'][d]}" for d in DAYS)
                + f"\nTOTAL,{state['total']}\n",
                encoding="utf-8",
            )
            (out / names[1]).write_text(
                f"Fortnight Summary W50\nTotal: {state['total']} hours\n", encoding="utf-8"
            )
        state["exported_files"] = names
        export_lbl.set_label(f"Exported files: {len(names)} ({', '.join(names)})")
        log.record("files_exported", dict(state), files=names)

    exp_btn = Gtk.Button(label="Export two files")
    exp_btn.connect("clicked", export_files)
    box.append(exp_btn)

    win.set_child(box)
    modal_spec = ("Overwrite check", "Export to new W50 filenames?", "Export W50", "Overwrite W48")
    common.run_loop([win], log, lambda: dict(state), args, modal_spec=modal_spec)


if __name__ == "__main__":
    main()
