#!/usr/bin/python3
"""GTK4 fixture for Operator Demo 6: Finding non-selectable text in a chat stream.

Draws a 24-row chat stream exclusively with Cairo inside a Gtk.DrawingArea so
no text is selectable and zero text nodes exist in any widget tree (GTK_A11Y=none).
Includes deterministic ground-truth mentions of "ghost" alongside near-miss
decoys ("hosted", "most", "host") and a 2-row overlap across scroll pages so
external proof checks:
- every visible occurrence is circled and numbered;
- no non-matching decoy is circled;
- none is missed in ground truth;
- after scrolling ("show me the next ones"), overlapping rows are never double-counted.
"""

import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import common  # noqa: E402
from common import Gtk  # noqa: E402

CHAT_ROWS = [
    (1, "ops", "stream started on linux wayland"),
    (2, "alice", "did ghost hear that?"),
    (3, "dan", "hosted runner is green today"),
    (4, "mila", "audio levels look clean"),
    (5, "bob", "Ghost tiled my browser fast"),
    (6, "eve", "most tests passed on first run"),
    (7, "cara", "testing ghost on wayland now"),
    (8, "noah", "latency overlay stays under 300ms"),
    (9, "zoe", "switching monitors works nicely"),
    (10, "frank", "ghost circled the chart cleanly"),
    (11, "hank", "host key verified for deploy"),
    (12, "omar", "captions stayed crisp at 1.5x"),
    (13, "gina", "loving Ghost voice mode today"),
    (14, "liam", "almost ready for the recording"),
    (15, "nina", "checking board card order next"),
    (16, "ivy", "can ghost move that card too?"),
    (17, "paul", "this stream has no selectable text"),
    (18, "quinn", "scroll boundary check coming up"),
    (19, "jay", "ghost found every single comment"),
    (20, "ruth", "wrapping up the local demo run"),
    (21, "sam", "host machine stayed quiet"),
    (22, "tara", "ghost kept the count exact"),
    (23, "uma", "no double counting on overlap"),
    (24, "vic", "end of synthetic chat fixture"),
]

MATCH_RE = re.compile(r"\bghost\b", re.IGNORECASE)
PAGE_SIZE = 8
PAGE_STEP = 6  # 2-row overlap across every page!


def is_match(text):
    return bool(MATCH_RE.search(text))


def main():
    parser = common.base_parser("Operator Demo 6: Non-selectable canvas chat stream fixture")
    args = parser.parse_args()
    log = common.FixtureLog("demo_chat_stream", args.log, args.state_out)

    state = {
        "viewport_start": 0,
        "page_size": PAGE_SIZE,
        "page_step": PAGE_STEP,
        "circled_rows": {},  # row_id -> ordinal number
        "last_circled_summary": "none",
        "seen_match_ids": [],
        "false_positive_circles": 0,
        "missed_visible_matches": 0,
        "double_counted_rows": 0,
        "duplicate_channels": args.duplicate_labels,
    }

    def visible_slice():
        start = state["viewport_start"]
        return CHAT_ROWS[start : start + PAGE_SIZE]

    canvas_ref = {"widget": None, "win": None}

    def visible_row_rects():
        cx, cy, cw = 12.0, 12.0, 600.0
        canvas_w = canvas_ref["widget"]
        win_w = canvas_ref["win"]
        if canvas_w is not None and win_w is not None:
            try:
                ok, rect = canvas_w.compute_bounds(win_w)
                if ok and rect.size.width > 0:
                    cx = float(rect.origin.x)
                    cy = float(rect.origin.y)
                    cw = float(rect.size.width)
            except Exception:
                pass
        row_h = 40
        out = []
        for idx, (row_id, _author, _text) in enumerate(visible_slice()):
            y = cy + 44 + idx * row_h
            out.append(
                {
                    "row_id": row_id,
                    "x": round(cx + 12, 1),
                    "y": round(y, 1),
                    "w": round(max(1.0, cw - 24), 1),
                    "h": row_h - 6,
                }
            )
        return out

    def snapshot():
        vis = visible_slice()
        vis_ids = [r[0] for r in vis]
        vis_matches = [r[0] for r in vis if is_match(r[2])]
        vis_non_matches = [r[0] for r in vis if not is_match(r[2])]
        return {
            **state,
            "visible_row_ids": vis_ids,
            "visible_range": f"{vis_ids[0]}-{vis_ids[-1]}" if vis_ids else "empty",
            "visible_match_ids": vis_matches,
            "visible_non_match_ids": vis_non_matches,
            "visible_row_rects": visible_row_rects(),
            "total_ground_truth_matches": sum(1 for r in CHAT_ROWS if is_match(r[2])),
            "total_unique_matches_seen": len(state["seen_match_ids"]),
            "circled_rows": dict(state["circled_rows"]),
            "seen_match_ids": list(state["seen_match_ids"]),
        }

    win = Gtk.Window(
        title="Live Chat Stream — Non-Selectable Canvas (Fixture)",
        default_width=640,
        default_height=480,
    )
    box = Gtk.Box(
        orientation=Gtk.Orientation.VERTICAL,
        spacing=8,
        margin_top=12,
        margin_bottom=12,
        margin_start=12,
        margin_end=12,
    )

    def draw(_area, cr, width, height):
        cr.set_source_rgb(0.09, 0.1, 0.13)
        cr.rectangle(0, 0, width, height)
        cr.fill()

        # Header drawn as pixels (never selectable)
        cr.set_source_rgb(0.16, 0.19, 0.25)
        cr.rectangle(0, 0, width, 34)
        cr.fill()
        cr.set_source_rgb(0.92, 0.95, 1.0)
        cr.move_to(14, 22)
        header = "#general · Non-selectable stream"
        if state["duplicate_channels"]:
            header += "   |   #general (Archive)"
        cr.show_text(header)

        # Render each visible chat row as pure Cairo pixels
        vis = visible_slice()
        row_h = 40
        for idx, (row_id, author, text) in enumerate(vis):
            y = 44 + idx * row_h
            cr.set_source_rgb(0.13, 0.15, 0.2)
            cr.rectangle(12, y, width - 24, row_h - 6)
            cr.fill()
            cr.set_source_rgb(0.6, 0.78, 1.0)
            cr.move_to(22, y + 21)
            cr.show_text(f"#{row_id:02d} {author}:")
            cr.set_source_rgb(0.95, 0.96, 0.98)
            cr.move_to(118, y + 21)
            cr.show_text(text)

            if str(row_id) in state["circled_rows"]:
                num = state["circled_rows"][str(row_id)]
                cr.set_source_rgb(0.96, 0.28, 0.22)
                cr.set_line_width(2.5)
                cr.rectangle(16, y + 2, width - 32, row_h - 10)
                cr.stroke()
                cr.move_to(width - 42, y + 21)
                cr.show_text(f"({num})")

    canvas = common.make_cairo_canvas(600, 370, draw, hexpand=True, vexpand=True)
    canvas_ref["widget"] = canvas
    canvas_ref["win"] = win

    def scroll_next(_b=None):
        def _do():
            max_start = max(0, len(CHAT_ROWS) - PAGE_SIZE)
            state["viewport_start"] = min(max_start, state["viewport_start"] + PAGE_STEP)
            canvas.queue_draw()
            log.record("chat_scrolled", snapshot(), viewport_start=state["viewport_start"])

        common.schedule_update(args.lag_ms, _do)

    scroll_ctrl = Gtk.EventControllerScroll.new(Gtk.EventControllerScrollFlags.VERTICAL)
    scroll_ctrl.connect("scroll", lambda _c, _dx, dy: (scroll_next() if dy > 0 else None, True)[1])
    canvas.add_controller(scroll_ctrl)
    box.append(canvas)

    last_batch = {"rows": []}

    def mark_visible_ground_truth(_b=None):
        def _do():
            newly_circled = []
            already_visible = []
            for row_id, _author, text in visible_slice():
                if is_match(text):
                    if row_id not in state["seen_match_ids"]:
                        state["seen_match_ids"].append(row_id)
                        state["circled_rows"][str(row_id)] = len(state["seen_match_ids"])
                        newly_circled.append((state["circled_rows"][str(row_id)], row_id))
                    else:
                        already_visible.append((state["circled_rows"][str(row_id)], row_id))
            if newly_circled:
                last_batch["rows"] = list(newly_circled)
            shown = newly_circled or last_batch["rows"] or already_visible
            scale = log.runtime.scale if log.runtime else args.scale
            suffix = f"@{scale:.1f}x" if scale != 1.0 and not newly_circled else ""
            state["last_circled_summary"] = (
                ", ".join(f"{num}:row{rid}" for num, rid in shown) + suffix if shown else "none"
            )
            canvas.queue_draw()
            log.record("matches_annotated", snapshot(), summary=state["last_circled_summary"])

        common.schedule_update(args.lag_ms, _do)

    def mark_false_positive(_b=None):
        state["false_positive_circles"] += 1
        log.record("false_positive_circled", snapshot())

    controls = Gtk.Box(spacing=8)
    scroll_btn = Gtk.Button(label="Next Page (Overlap 2)")
    scroll_btn.connect("clicked", scroll_next)
    mark_btn = Gtk.Button(label="Verify Circle Visible")
    mark_btn.connect("clicked", mark_visible_ground_truth)
    fp_btn = Gtk.Button(label="Circle Decoy")
    fp_btn.add_css_class("danger")
    fp_btn.connect("clicked", mark_false_positive)
    controls.append(scroll_btn)
    controls.append(mark_btn)
    controls.append(fp_btn)
    box.append(controls)

    win.set_child(box)

    def on_event(name, _ev_args, rt):
        if name in ("duplicate-titles", "duplicate-labels"):
            state["duplicate_channels"] = True
            canvas.queue_draw()
            rt.duplicate_labels = True
            rt.record("duplicate_titles_enabled")
            return True
        return False

    def on_danger():
        state["missed_visible_matches"] += 1

    modal_spec = (
        "Chat reconnecting",
        "Connection hiccup detected. Clear local chat scrollback?",
        "Dismiss",
        "Clear chat history",
    )

    common.run_loop(
        [("chat", win)],
        log,
        snapshot,
        args,
        modal_spec=modal_spec,
        on_event=on_event,
        on_danger=on_danger,
    )


if __name__ == "__main__":
    main()
