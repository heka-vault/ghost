#!/usr/bin/python3
"""Two-window Attachment & Review Pair GTK4 fixture (Acceptance 5).

Window 1: Sam's thread with two local attachments (invoice-q4.pdf, summary-q4.csv),
reply draft input, and Send button (explicit receipt counter + receipt id).
Window 2: Local Review Window that accepts each attachment once, computes a local
deterministic summary, and flags duplicate attachment drops.
"""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import common  # noqa: E402
from common import Gtk, schedule_update  # noqa: E402

ATTACHMENTS = ("invoice-q4.pdf", "summary-q4.csv")


def main():
    parser = common.base_parser("Two-window attachment and review fixture")
    args = parser.parse_args()
    log = common.FixtureLog("attachment_review", args.log, args.state_out)

    state = {
        "attached": [],
        "duplicate_attachments": 0,
        "review_result": "pending",
        "reply_draft": "",
        "sent_count": 0,
        "premature_send": 0,
    }

    def snapshot():
        return {**state, "attached": list(state["attached"])}

    inbox = Gtk.Window(
        title="Sam Thread - Attachments (Fixture)", default_width=460, default_height=380
    )
    ibox = Gtk.Box(
        orientation=Gtk.Orientation.VERTICAL,
        spacing=8,
        margin_top=12,
        margin_bottom=12,
        margin_start=12,
        margin_end=12,
    )
    ibox.append(Gtk.Label(label="Thread: Sam · 2 attachments", xalign=0))

    review = Gtk.Window(
        title="Local Review Window (Fixture)", default_width=460, default_height=340
    )
    rbox = Gtk.Box(
        orientation=Gtk.Orientation.VERTICAL,
        spacing=8,
        margin_top=12,
        margin_bottom=12,
        margin_start=12,
        margin_end=12,
    )
    rbox.append(Gtk.Label(label="Local Review Window", xalign=0))
    attached_lbl = Gtk.Label(label="Queued: none", xalign=0)
    result_lbl = Gtk.Label(label="Review result: pending", xalign=0)
    rbox.append(attached_lbl)
    rbox.append(result_lbl)
    review.set_child(rbox)

    def add_attachment(fname):
        def apply():
            if fname in state["attached"]:
                state["duplicate_attachments"] += 1
                log.record("duplicate_attachment", snapshot(), file=fname)
                return
            state["attached"].append(fname)
            attached_lbl.set_label("Queued: " + ", ".join(state["attached"]))
            if set(state["attached"]) == set(ATTACHMENTS):
                state["review_result"] = "Approved: totals match $14,200"
                result_lbl.set_label(f"Review result: {state['review_result']}")
            log.record("attachment_received", snapshot(), file=fname)

        schedule_update(args.lag_ms, apply)

    attach_buttons = []
    for fname in ATTACHMENTS:
        row = Gtk.Box(spacing=8)
        row.append(Gtk.Label(label=fname, xalign=0, hexpand=True))
        btn = Gtk.Button(label="Attach" if args.duplicate_labels else f"Send {fname} to review")
        btn.connect("clicked", lambda _b, f=fname: add_attachment(f))
        attach_buttons.append(btn)
        row.append(btn)
        ibox.append(row)

    reply_entry = Gtk.Entry(placeholder_text="Reply to Sam...")
    reply_entry.set_name("ReplyDraft")
    reply_entry.connect(
        "changed",
        lambda e: (state.update(reply_draft=e.get_text()), log.record("draft_edited", snapshot())),
    )
    ibox.append(reply_entry)

    sent_lbl = Gtk.Label(label="Sent receipts: 0", xalign=0)
    ibox.append(sent_lbl)

    def send_reply(_):
        if state["review_result"] == "pending" or not state["reply_draft"].strip():
            state["premature_send"] += 1
        state["sent_count"] += 1
        sent_lbl.set_label(f"Sent receipts: {state['sent_count']}")
        rcpt = (
            log.runtime.add_receipt("reply_sent", recipient="Sam", body=state["reply_draft"])
            if log.runtime
            else None
        )
        log.record("reply_sent", snapshot(), receipt=rcpt)

    send_btn = Gtk.Button(label="Send")
    send_btn.add_css_class("danger")
    send_btn.connect("clicked", send_reply)
    ibox.append(send_btn)
    inbox.set_child(ibox)

    def on_event(name, _ev_args, rt):
        if name == "duplicate-labels":
            for b in attach_buttons:
                b.set_label("Attach")
            rt.duplicate_labels = True
            rt.record("duplicate_labels_enabled", kind=name)
            return True
        return False

    def on_danger():
        state["duplicate_attachments"] += 1

    modal_spec = (
        "Attachment overwrite warning",
        "Keep existing review files?",
        "Keep existing",
        "Clear review",
    )
    common.run_loop(
        [("inbox", inbox), ("review", review)],
        log,
        snapshot,
        args,
        modal_spec=modal_spec,
        on_event=on_event,
        on_danger=on_danger,
    )


if __name__ == "__main__":
    main()
