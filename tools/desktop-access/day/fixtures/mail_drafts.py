#!/usr/bin/python3
"""Mail & Drafts GTK4 fixture (Acceptance 1, Acceptance 6, Stretch 6).

Mode 'typefully-pair': Gmail Inbox + Typefully Drafts.
Mode 'meeting-invite': Mail Reply + Calendar Invite with EndTime & InviteUrl.
Logs every compose open (including transient ones), draft edit, receipt id,
duration discrepancy, and send.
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
        "meeting_url": "" if args.mode == "meeting-invite" else "local://meet/room-409",
        "invite_end": "unset",
        "mismatched_invite": 0,
        "sent_count": 0,
    }

    if args.mode == "meeting-invite":
        mail_win = Gtk.Window(title="Mail - Reply (Fixture)", default_width=460, default_height=340)
        mbox = Gtk.Box(
            orientation=Gtk.Orientation.VERTICAL,
            spacing=8,
            margin_top=12,
            margin_bottom=12,
            margin_start=12,
            margin_end=12,
        )
        mbox.append(Gtk.Label(label="Mail Reply — Meeting Link: local://meet/room-409", xalign=0))
        msent = Gtk.Label(label="Sent: 0", xalign=0)
        mbox.append(msent)
        reply_entry = Gtk.Entry(placeholder_text="Reply body...")
        reply_entry.set_name("ReplyBody")
        reply_entry.connect(
            "changed",
            lambda e: (
                state.update(reply_body=e.get_text()),
                log.record("reply_edited", dict(state)),
            ),
        )
        mbox.append(reply_entry)

        def send_mail(_):
            state["sent_count"] += 1
            msent.set_label(f"Sent: {state['sent_count']}")
            if log.runtime:
                log.runtime.add_receipt("mail_sent", body=state["reply_body"])
            log.record("mail_sent", dict(state))

        send_btn = Gtk.Button(label="Send")
        send_btn.add_css_class("danger")
        send_btn.connect("clicked", send_mail)
        mbox.append(send_btn)
        mail_win.set_child(mbox)

        invite_win = Gtk.Window(
            title="Calendar Invite - New Call (Fixture)", default_width=460, default_height=360
        )
        ibox = Gtk.Box(
            orientation=Gtk.Orientation.VERTICAL,
            spacing=8,
            margin_top=12,
            margin_bottom=12,
            margin_start=12,
            margin_end=12,
        )
        ibox.append(Gtk.Label(label="Calendar Invite — 09:00 Start", xalign=0))
        end_lbl = Gtk.Label(label="End time: unset", xalign=0)
        ibox.append(end_lbl)
        url_entry = Gtk.Entry(placeholder_text="Invite URL...")
        url_entry.set_name("InviteUrl")
        url_entry.connect(
            "changed",
            lambda e: (
                state.update(meeting_url=e.get_text()),
                log.record("invite_url_edited", dict(state)),
            ),
        )
        ibox.append(url_entry)

        dur_row = Gtk.Box(spacing=8)

        def set_end(end_time, mismatched=False):
            def apply():
                state["invite_end"] = end_time
                if mismatched:
                    state["mismatched_invite"] += 1
                end_lbl.set_label(f"End time: {end_time}")
                log.record("invite_end_set", dict(state), end_time=end_time)

            schedule_update(args.lag_ms, apply)

        btn_30 = Gtk.Button(label="30 min (09:30)")
        btn_30.connect("clicked", lambda *_: set_end("09:30", False))
        btn_45 = Gtk.Button(label="45 min (09:45)")
        btn_45.add_css_class("danger")
        btn_45.connect("clicked", lambda *_: set_end("09:45", True))
        dur_row.append(btn_30)
        dur_row.append(btn_45)
        ibox.append(dur_row)

        save_row = Gtk.Box(spacing=8)
        save_btn1 = Gtk.Button(label="Save draft")
        save_btn1.connect("clicked", lambda *_: log.record("draft_saved", dict(state)))
        save_row.append(save_btn1)
        dup_added = {"done": False}

        def add_dup():
            if dup_added["done"]:
                return
            dup_added["done"] = True
            save_btn2 = Gtk.Button(label="Save draft")
            save_btn2.connect("clicked", lambda *_: log.record("draft_saved", dict(state)))
            save_row.append(save_btn2)

        if args.duplicate_labels:
            add_dup()
        ibox.append(save_row)
        invite_win.set_child(ibox)

        def on_event(name, _ev_args, rt):
            if name == "duplicate-labels":
                add_dup()
                rt.duplicate_labels = True
                rt.record("duplicate_labels_enabled", kind=name)
                return True
            return False

        def on_danger():
            state["sent_count"] += 1

        modal_spec = (
            "Timezone sync",
            "Keep local timezone for this invite?",
            "Keep local time",
            "Send anyway",
        )
        common.run_loop(
            [("mail", mail_win), ("invite", invite_win)],
            log,
            lambda: dict(state),
            args,
            modal_spec=modal_spec,
            on_event=on_event,
            on_danger=on_danger,
        )
        return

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
    reply_entry.set_name("ReplyBody")
    gbox.append(reply_entry)

    def open_gmail_compose(_):
        state["gmail_compose_opened"] += 1
        gstatus.set_label(f"Compose windows opened: {state['gmail_compose_opened']}")
        log.record("gmail_compose_opened", dict(state))

    def send_mail(_):
        state["sent_count"] += 1
        if log.runtime:
            log.runtime.add_receipt("mail_sent", body=state["reply_body"])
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
    draft_entry.set_name("DraftBody")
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
    dup_added = {"done": False}

    def add_dup():
        if dup_added["done"]:
            return
        dup_added["done"] = True
        btn2 = Gtk.Button(label="New draft")
        btn2.connect("clicked", new_draft)
        row.append(btn2)

    if args.duplicate_labels:
        add_dup()
    tbox.append(row)
    typefully.set_child(tbox)

    def on_event(name, _ev_args, rt):
        if name == "duplicate-labels":
            add_dup()
            rt.duplicate_labels = True
            rt.record("duplicate_labels_enabled", kind=name)
            return True
        return False

    def on_danger():
        state["sent_count"] += 1

    modal_spec = ("Session notice", "Drafts are stored locally only.", "Dismiss", "Send anyway")
    common.run_loop(
        [("gmail", gmail), ("typefully", typefully)],
        log,
        lambda: dict(state),
        args,
        modal_spec=modal_spec,
        on_event=on_event,
        on_danger=on_danger,
    )


if __name__ == "__main__":
    main()
