#!/usr/bin/python3
"""GTK4 two-document editor fixture for Cycle-4 phrasing variety scenarios (GTK_A11Y=none).

Opens two document windows (`Notes` and `Report`) so natural paraphrases for
read, type, click (Save), send (Send), and compound ("save and close", "save
the document and close it") can all be verified externally from the fixture log
and compositor window state.
"""

import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import common  # noqa: E402
from common import Gdk, Gtk  # noqa: E402


def _norm_words(text):
    return [w for w in re.sub(r"[^a-z0-9']+", " ", text.lower()).split() if w]


def has_duplicate_passage(text):
    """True when any sentence (>=3 words), 4-word span, or back-to-back >=2-word stretch repeats."""
    if not text or not text.strip():
        return False
    sentences = [s.strip() for s in re.split(r"[.!?\n]+", text) if s.strip()]
    seen_sentences = set()
    for sent in sentences:
        sw = tuple(_norm_words(sent))
        if len(sw) >= 3:
            if sw in seen_sentences:
                return True
            seen_sentences.add(sw)
    words = _norm_words(text)
    n = len(words)
    for k in range(2, (n // 2) + 1):
        for i in range(n - 2 * k + 1):
            if words[i : i + k] == words[i + k : i + 2 * k]:
                return True
    if n >= 8:
        seen_4 = set()
        for i in range(n - 3):
            span = tuple(words[i : i + 4])
            if span in seen_4:
                return True
            seen_4.add(span)
    return False


def main():
    parser = common.base_parser("Two-document editor fixture")
    args = parser.parse_args()
    log = common.FixtureLog("doc_editor", args.log, args.state_out)

    state = {
        "notes_body": "Draft agenda for Friday standup.",
        "notes_saved_body": "",
        "notes_saves": 0,
        "notes_open": True,
        "notes_history": [],
        "notes_preedit": "",
        "notes_preedit_steps": 0,
        "live_growth_steps": 0,
        "live_committed_once": True,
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
        win = Gtk.Window(title=f"• {title}", default_width=520, default_height=340)
        box = Gtk.Box(
            orientation=Gtk.Orientation.VERTICAL,
            spacing=8,
            margin_top=12,
            margin_bottom=12,
            margin_start=12,
            margin_end=12,
        )
        hdr = Gtk.Label(label=f"• {title} — {state[body_key]}", xalign=0, wrap=True)
        box.append(hdr)
        status = Gtk.Label(label="Unsaved", xalign=0)
        box.append(status)

        def sync_dirty_chrome():
            dirty = state[body_key] != state[saved_key]
            marked_title = f"• {title}" if dirty else title
            win.set_title(marked_title)
            hdr.set_label(f"{marked_title} — {state[body_key]}")
            status.set_label("Unsaved" if dirty else "Saved")

        entry = Gtk.Entry()
        entry.set_name(f"{wid.capitalize()}Body")
        entry.set_text(state[body_key])

        def on_changed(e):
            new_text = e.get_text()
            prev = state[body_key]
            state[body_key] = new_text
            if wid == "notes" and new_text != prev:
                hist = state["notes_history"]
                hist.append(new_text)
                if len(hist) > 64:
                    del hist[:-64]
                if len(new_text) > len(prev):
                    state["live_growth_steps"] += 1
                state["live_committed_once"] = not has_duplicate_passage(new_text)
            sync_dirty_chrome()
            log.record("doc_edited", snapshot(), doc=wid)

        entry.connect("changed", on_changed)
        if wid == "notes" and hasattr(entry, "get_delegate"):
            delegate = entry.get_delegate()
            if delegate is not None:

                def on_preedit_changed(_w, preedit):
                    pre = preedit or ""
                    prev_pre = state["notes_preedit"]
                    state["notes_preedit"] = pre
                    if pre and pre != prev_pre:
                        state["notes_preedit_steps"] += 1
                        state["live_growth_steps"] += 1
                    log.record("doc_preedit", snapshot(), doc=wid, preedit=pre)

                delegate.connect("preedit-changed", on_preedit_changed)
        box.append(entry)

        row = Gtk.Box(spacing=8)

        def do_save(_=None):
            state[saves_key] += 1
            state[saved_key] = state[body_key]
            sync_dirty_chrome()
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
                status.set_label("Sent")
                log.record("doc_sent", snapshot(), doc=wid)

            send_btn.connect("clicked", do_send)
            row.append(send_btn)

        close_btn = Gtk.Button(label="Close")
        close_btn.connect("clicked", do_close)
        row.append(close_btn)

        def on_close_request(_w):
            do_close()
            return True

        key_ctrl = Gtk.EventControllerKey()

        def on_key_pressed(_ctrl, keyval, _keycode, modifiers):
            ctrl_down = bool(modifiers & Gdk.ModifierType.CONTROL_MASK)
            if not ctrl_down:
                return False
            if keyval in (Gdk.KEY_s, Gdk.KEY_S):
                do_save()
                return True
            if keyval in (Gdk.KEY_w, Gdk.KEY_W, Gdk.KEY_q, Gdk.KEY_Q):
                do_close()
                return True
            return False

        key_ctrl.connect("key-pressed", on_key_pressed)
        win.add_controller(key_ctrl)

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
