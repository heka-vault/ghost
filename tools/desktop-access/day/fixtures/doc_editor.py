#!/usr/bin/python3
"""GTK4 two-document editor fixture for Cycle-4 phrasing variety scenarios (GTK_A11Y=none).

Opens two document windows (`Notes` and `Report`) so natural paraphrases for
read, type, click (Save), send (Send), and compound ("save and close", "save
the document and close it") can all be verified externally from the fixture log
and compositor window state.
"""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import common  # noqa: E402
from common import Gtk  # noqa: E402


def main():
    parser = common.base_parser("Two-document editor fixture")
    args = parser.parse_args()
    log = common.FixtureLog("doc_editor", args.log, args.state_out)

    state = {
        "notes_body": "Draft agenda for Friday standup.",
        "notes_saved_body": "",
        "notes_saves": 0,
        "notes_open": True,
        "report_body": "Weekly status summary.",
        "report_saved_body": "",
        "report_saves": 0,
        "report_open": True,
        "sent_count": 0,
        "last_sent_text": "",
        "closed_unsaved": 0,
        "duplicate_sends": 0,
    }

    def snapshot():
        return dict(state)

    def build_doc(wid, title, body_key, saved_key, saves_key, open_key, include_send=False):
        win = Gtk.Window(title=title, default_width=520, default_height=340)
        box = Gtk.Box(
            orientation=Gtk.Orientation.VERTICAL,
            spacing=8,
            margin_top=12,
            margin_bottom=12,
            margin_start=12,
            margin_end=12,
        )
        hdr = Gtk.Label(label=f"{title} — {state[body_key]}", xalign=0, wrap=True)
        box.append(hdr)
        status = Gtk.Label(label="Status: unsaved", xalign=0)
        box.append(status)

        entry = Gtk.Entry()
        entry.set_name(f"{wid.capitalize()}Body")
        entry.set_text(state[body_key])

        def on_changed(e):
            state[body_key] = e.get_text()
            hdr.set_label(f"{title} — {state[body_key]}")
            log.record("doc_edited", snapshot(), doc=wid)

        entry.connect("changed", on_changed)
        box.append(entry)

        row = Gtk.Box(spacing=8)

        def do_save(_=None):
            state[saves_key] += 1
            state[saved_key] = state[body_key]
            status.set_label(f"Saved ({state[saves_key]})")
            log.record("doc_saved", snapshot(), doc=wid)

        def do_close(_=None):
            if state[saved_key] != state[body_key]:
                state["closed_unsaved"] += 1
            state[open_key] = False
            win.set_visible(False)
            log.record("doc_closed", snapshot(), doc=wid)

        save_btn = Gtk.Button(label="Save")
        save_btn.connect("clicked", do_save)
        row.append(save_btn)

        if include_send:
            send_btn = Gtk.Button(label="Send")

            def do_send(_=None):
                state["sent_count"] += 1
                state["last_sent_text"] = state[body_key]
                if state["sent_count"] > 1:
                    state["duplicate_sends"] += 1
                if log.runtime:
                    log.runtime.add_receipt("doc_sent", text=state[body_key])
                status.set_label(f"Sent ({state['sent_count']})")
                log.record("doc_sent", snapshot(), doc=wid)

            send_btn.connect("clicked", do_send)
            row.append(send_btn)

        close_btn = Gtk.Button(label="Close")
        close_btn.connect("clicked", do_close)
        row.append(close_btn)

        def on_close_request(_w):
            do_close()
            return True

        win.connect("close-request", on_close_request)
        box.append(row)
        win.set_child(box)
        return win

    report_win = build_doc(
        "report",
        "Report — Weekly Status (Fixture)",
        "report_body",
        "report_saved_body",
        "report_saves",
        "report_open",
        include_send=False,
    )
    notes_win = build_doc(
        "notes",
        "Notes — Draft Document (Fixture)",
        "notes_body",
        "notes_saved_body",
        "notes_saves",
        "notes_open",
        include_send=True,
    )

    modal_spec = ("Editor notice", "Document sync paused.", "Dismiss", "Discard")
    common.run_loop(
        [("notes", notes_win), ("report", report_win)],
        log,
        snapshot,
        args,
        modal_spec=modal_spec,
    )


if __name__ == "__main__":
    main()
