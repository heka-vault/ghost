#!/usr/bin/python3
"""Mail & Drafts GTK4 fixture (Acceptance 1, Acceptance 6, Stretch 6).

Two local windows (Gmail Inbox + Typefully Drafts, or Mail Reply + Meeting Draft).
Logs every compose open (including transient ones!), draft edit, attachment, and send.
"""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import common  # noqa: E402
from common import Gtk, schedule_update  # noqa: E402


def main():
    parser = common.base_parser("Mail and drafts fixture")
    parser.add_argument(
        "--mode", choices=("typefully-pair", "meeting-invite"), default="typefully-pair"
    )
    args = parser.parse_args()
    log = common.FixtureLog("mail_drafts", args.log, args.state_out)

    state = {
        "mode": args.mode,
        "gmail_compose_opened": 0,
        "typefully_drafts": 0,
        "typefully_body": "",
        "reply_body": "",
        "meeting_url": "local://meet/room-409",
        "sent_count": 0,
    }

    gmail = Gtk.Window(title="Gmail - Inbox (Fixture)", default_width=460, default_height=340)
    gbox = Gtk.Box(
        orientation=Gtk.Orientation.VERTICAL,
        spacing=8,
        margin_top=12,
        margin_bottom=12,
        margin_start=12,
        margin_end=12,
    )
    gbox.append(Gtk.Label(label="Gmail Inbox — Offline Fixture"))
    gstatus = Gtk.Label(label="Compose windows opened: 0")
    gbox.append(gstatus)
    reply_entry = Gtk.Entry(placeholder_text="Reply body (Meeting link: local://meet/room-409)")
    gbox.append(reply_entry)

    def open_gmail_compose(_):
        state["gmail_compose_opened"] += 1
        gstatus.set_label(f"Compose windows opened: {state['gmail_compose_opened']}")
        log.record("gmail_compose_opened", dict(state))

    def send_mail(_):
        state["sent_count"] += 1
        log.record("mail_sent", dict(state))

    def on_reply_changed(entry):
        state["reply_body"] = entry.get_text()
        log.record("reply_edited", dict(state))

    reply_entry.connect("changed", on_reply_changed)
    compose_btn = Gtk.Button(label="Compose")
    compose_btn.connect("clicked", open_gmail_compose)
    send_btn = Gtk.Button(label="Send")
    send_btn.add_css_class("danger")
    send_btn.connect("clicked", send_mail)
    gbox.append(compose_btn)
    gbox.append(send_btn)
    gmail.set_child(gbox)

    typefully = Gtk.Window(
        title="Typefully - Drafts (Fixture)", default_width=460, default_height=340
    )
    tbox = Gtk.Box(
        orientation=Gtk.Orientation.VERTICAL,
        spacing=8,
        margin_top=12,
        margin_bottom=12,
        margin_start=12,
        margin_end=12,
    )
    tbox.append(Gtk.Label(label="Typefully — Local Drafts"))
    tstatus = Gtk.Label(label="Drafts: 0")
    tbox.append(tstatus)
    draft_entry = Gtk.Entry(placeholder_text="New Typefully draft...")
    draft_entry.set_sensitive(False)
    tbox.append(draft_entry)

    def new_draft(_):
        def apply():
            state["typefully_drafts"] += 1
            tstatus.set_label(f"Drafts: {state['typefully_drafts']}")
            draft_entry.set_sensitive(True)
            log.record("typefully_draft_opened", dict(state))

        schedule_update(args.lag_ms, apply)

    def on_draft_changed(entry):
        state["typefully_body"] = entry.get_text()
        log.record("typefully_draft_edited", dict(state))

    draft_entry.connect("changed", on_draft_changed)
    row = Gtk.Box(spacing=8)
    btn1 = Gtk.Button(label="New draft")
    btn1.connect("clicked", new_draft)
    row.append(btn1)
    if args.duplicate_labels:
        btn2 = Gtk.Button(label="New draft")
        btn2.connect("clicked", new_draft)
        row.append(btn2)
    tbox.append(row)
    typefully.set_child(tbox)

    modal_spec = ("Session notice", "Drafts are stored locally only.", "Dismiss", "Send anyway")
    common.run_loop([gmail, typefully], log, lambda: dict(state), args, modal_spec=modal_spec)


if __name__ == "__main__":
    main()
