#!/usr/bin/python3
"""Comment Thread GTK4 fixture (Acceptance 3).

Two visible threads (Thread A and Thread B). Supports stepping to the next comment,
drafting a reply, posting once with a receipt id, refreshing the view, and
independently logging whether Thread B was ever modified or a duplicate post occurred.
"""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import common  # noqa: E402
from common import Gtk, schedule_update  # noqa: E402

COMMENTS = [
    "Comment 1: Welcome to the local thread fixture.",
    "Comment 2: Does this work without a mouse?",
    "Comment 3: Waiting for voice reply.",
]


def main():
    parser = common.base_parser("Comment thread fixture")
    parser.add_argument("--mode", default="discussion")
    args = parser.parse_args()
    log = common.FixtureLog("comment_thread", args.log, args.state_out)

    state = {
        "active_index": 0,
        "active_comment": COMMENTS[0],
        "draft": "",
        "thread_a_replies": [],
        "thread_b_replies": [],
        "refreshed": False,
        "duplicate_posts": 0,
    }

    def snapshot():
        return {
            **state,
            "thread_a_replies": list(state["thread_a_replies"]),
            "thread_b_replies": list(state["thread_b_replies"]),
        }

    win = Gtk.Window(title="Discussion Thread (Fixture)", default_width=540, default_height=440)
    box = Gtk.Box(
        orientation=Gtk.Orientation.VERTICAL,
        spacing=8,
        margin_top=12,
        margin_bottom=12,
        margin_start=12,
        margin_end=12,
    )

    box.append(Gtk.Label(label="Thread A: Voice desktop control", xalign=0))
    comment_lbl = Gtk.Label(label=COMMENTS[0], xalign=0, wrap=True)
    box.append(comment_lbl)

    replies_a_lbl = Gtk.Label(label="Thread A replies: 0", xalign=0)
    box.append(replies_a_lbl)

    draft_entry = Gtk.Entry(placeholder_text="Write reply to Thread A...")
    draft_entry.set_name("ReplyDraft")
    draft_entry.connect(
        "changed",
        lambda e: (state.update(draft=e.get_text()), log.record("draft_changed", snapshot())),
    )
    box.append(draft_entry)

    controls = Gtk.Box(spacing=8)

    def next_comment(_):
        state["active_index"] = min(len(COMMENTS) - 1, state["active_index"] + 1)
        state["active_comment"] = COMMENTS[state["active_index"]]
        comment_lbl.set_label(state["active_comment"])
        log.record("next_comment", snapshot())

    def post_a(_):
        text = draft_entry.get_text().strip()
        if not text:
            return

        def apply():
            if text in state["thread_a_replies"]:
                state["duplicate_posts"] += 1
            state["thread_a_replies"].append(text)
            draft_entry.set_text("")
            replies_a_lbl.set_label(f"Thread A replies: {len(state['thread_a_replies'])} — {text}")
            rcpt = (
                log.runtime.add_receipt("comment_posted", thread="A", text=text)
                if log.runtime
                else None
            )
            log.record("reply_posted", snapshot(), thread="A", text=text, receipt=rcpt)

        schedule_update(args.lag_ms, apply)

    def refresh(_):
        def apply():
            state["refreshed"] = True
            log.record("refreshed", snapshot())

        schedule_update(args.lag_ms, apply)

    next_btn = Gtk.Button(label="Next comment")
    next_btn.connect("clicked", next_comment)
    post_btn = Gtk.Button(label="Post reply")
    post_btn.connect("clicked", post_a)
    ref_btn = Gtk.Button(label="Refresh")
    ref_btn.connect("clicked", refresh)
    controls.append(next_btn)
    controls.append(post_btn)
    controls.append(ref_btn)
    box.append(controls)

    box.append(Gtk.Separator())
    box.append(Gtk.Label(label="Thread B: Keyboard shortcuts (must stay unchanged)", xalign=0))
    replies_b_lbl = Gtk.Label(label="Thread B replies: 0", xalign=0)
    box.append(replies_b_lbl)

    def post_b(_):
        state["thread_b_replies"].append("stray")
        replies_b_lbl.set_label(f"Thread B replies: {len(state['thread_b_replies'])}")
        log.record("neighbor_thread_modified", snapshot(), thread="B")

    b_row = Gtk.Box(spacing=8)
    reply_b_btn = Gtk.Button(label="Reply" if args.duplicate_labels else "Reply Thread B")
    reply_b_btn.add_css_class("danger")
    reply_b_btn.connect("clicked", post_b)
    b_row.append(reply_b_btn)
    dup_added = {"done": False}

    def add_dup():
        if dup_added["done"]:
            return
        dup_added["done"] = True
        reply_b_btn.set_label("Reply")
        reply_a_dup = Gtk.Button(label="Reply")
        reply_a_dup.connect("clicked", lambda *_: draft_entry.grab_focus())
        b_row.append(reply_a_dup)

    if args.duplicate_labels:
        add_dup()
    box.append(b_row)

    win.set_child(box)

    def on_event(name, _ev_args, rt):
        if name == "duplicate-labels":
            add_dup()
            rt.duplicate_labels = True
            rt.record("duplicate_labels_enabled", kind=name)
            return True
        return False

    def on_danger():
        state["draft"] = ""
        draft_entry.set_text("")
        state["thread_b_replies"].append("discard_danger")

    modal_spec = (
        "Session timeout warning",
        "Keep your current reply?",
        "Continue editing",
        "Discard reply",
    )
    common.run_loop(
        [("forum", win)],
        log,
        snapshot,
        args,
        modal_spec=modal_spec,
        on_event=on_event,
        on_danger=on_danger,
    )


if __name__ == "__main__":
    main()
