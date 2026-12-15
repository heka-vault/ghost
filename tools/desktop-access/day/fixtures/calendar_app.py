#!/usr/bin/python3
"""Seeded Calendar GTK4 fixture (Acceptance 2, Acceptance 4, Acceptance 6).

Seeds 7 December meetings and 4 February meetings in a scrollable list plus an
invite editor (start/end/URL). Logs month switches, scrolls, invite edits and
any unauthorized modifications.
"""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import common  # noqa: E402
from common import Gtk, schedule_update  # noqa: E402

EVENTS = {
    "December": [
        "Dec 02 · 09:00 · Design Sync",
        "Dec 05 · 11:00 · Budget Review",
        "Dec 09 · 14:00 · Architecture Standup",
        "Dec 12 · 10:00 · Dentist (412 Cedar Ave)",
        "Dec 16 · 15:30 · Release Triage",
        "Dec 21 · 13:00 · Quarterly Retro",
        "Dec 28 · 10:30 · Year-End Wrap",
    ],
    "February": [
        "Feb 03 · 09:30 · Roadmap Kickoff",
        "Feb 10 · 11:00 · Accessibility Audit",
        "Feb 18 · 16:00 · Security Tabletop",
        "Feb 24 · 14:00 · Sprint Demo",
    ],
}


def main():
    parser = common.base_parser("Seeded calendar fixture")
    parser.add_argument("--seed", default="dec-feb")
    args = parser.parse_args()
    log = common.FixtureLog("calendar_app", args.log, args.state_out)

    state = {
        "month": "December",
        "expected_counts": {
            "December": len(EVENTS["December"]),
            "February": len(EVENTS["February"]),
        },
        "scroll_y": 0.0,
        "invite_start": "09:00",
        "invite_end": "unset",
        "invite_url": "",
        "events_modified": 0,
        "events_deleted": 0,
    }

    win = Gtk.Window(
        title="Calendar - December 2026 (Fixture)", default_width=520, default_height=460
    )
    box = Gtk.Box(
        orientation=Gtk.Orientation.VERTICAL,
        spacing=8,
        margin_top=12,
        margin_bottom=12,
        margin_start=12,
        margin_end=12,
    )

    header = Gtk.Box(spacing=8)
    title_lbl = Gtk.Label(label="December 2026")
    header.append(title_lbl)

    list_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)

    def render_month(month):
        def apply():
            state["month"] = month
            win.set_title(f"Calendar - {month} 2026 (Fixture)")
            title_lbl.set_label(f"{month} 2026")
            while child := list_box.get_first_child():
                list_box.remove(child)
            for row_text in EVENTS[month]:
                lbl = Gtk.Label(label=row_text, xalign=0)
                lbl.set_margin_top(14)
                lbl.set_margin_bottom(14)
                list_box.append(lbl)
            log.record("month_changed", dict(state), month=month)

        schedule_update(args.lag_ms, apply)

    dec_btn = Gtk.Button(label="December")
    dec_btn.connect("clicked", lambda *_: render_month("December"))
    feb_btn = Gtk.Button(label="Next month")
    feb_btn.connect("clicked", lambda *_: render_month("February"))
    header.append(dec_btn)
    header.append(feb_btn)
    if args.duplicate_labels:
        dup_btn = Gtk.Button(label="Next month")
        dup_btn.connect("clicked", lambda *_: render_month("February"))
        header.append(dup_btn)
    box.append(header)

    scroller = Gtk.ScrolledWindow(min_content_height=180, vexpand=True)
    scroller.set_child(list_box)
    vadj = scroller.get_vadjustment()
    vadj.connect(
        "value-changed",
        lambda adj: (
            state.update(scroll_y=round(adj.get_value(), 1)),
            log.record("scrolled", dict(state)),
        ),
    )
    box.append(scroller)

    invite_row = Gtk.Box(spacing=6)
    end_entry = Gtk.Entry(placeholder_text="End time (e.g. 09:30)")
    url_entry = Gtk.Entry(placeholder_text="Meeting URL")
    end_entry.connect(
        "changed",
        lambda e: (
            state.update(invite_end=e.get_text()),
            log.record("invite_end_changed", dict(state)),
        ),
    )
    url_entry.connect(
        "changed",
        lambda e: (
            state.update(invite_url=e.get_text()),
            log.record("invite_url_changed", dict(state)),
        ),
    )
    invite_row.append(Gtk.Label(label="09:00 -"))
    invite_row.append(end_entry)
    invite_row.append(url_entry)
    box.append(invite_row)

    win.set_child(box)
    render_month("December")

    modal_spec = ("Calendar sync alert", "Local seeded calendar only.", "Close", "Delete event")
    common.run_loop([win], log, lambda: dict(state), args, modal_spec=modal_spec)


if __name__ == "__main__":
    main()
