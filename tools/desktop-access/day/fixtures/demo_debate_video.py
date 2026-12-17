#!/usr/bin/python3
"""GTK4 fixture for Operator Demo 2: Drawing on the screen beside a live debate.

Renders an animated video-like debate window (Cairo DrawingArea) with:
- A live ticking frame counter and playhead (must stay playing).
- Speaker frame, caption strip ("three claims"), bar chart, and "Unemployment: 3.8%" callout.
- Dedicated protected content bounding boxes so external tests verify annotations
  neither obscure protected content nor send stray pointer/keyboard events to the video.
- Anchor offset tracking when the window moves, plus clear-all marks verification.

Runs offline with GTK_A11Y=none.
"""

import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import common  # noqa: E402
from common import GLib, Gtk  # noqa: E402

CONTENT_RECTS = {
    "speaker": (20, 20, 260, 190),
    "captions": (20, 220, 560, 48),
    "unemployment": (310, 28, 250, 38),
    "chart": (310, 76, 250, 134),
}

NOTES_ZONE = (590, 20, 210, 248)


def rects_overlap(a, b):
    ax, ay, aw, ah = a
    bx, by, bw, bh = b
    return ax < bx + bw and ax + aw > bx and ay < by + bh and ay + ah > by


def main():
    parser = common.base_parser("Operator Demo 2: Live debate video & annotation fixture")
    args = parser.parse_args()
    log = common.FixtureLog("demo_debate_video", args.log, args.state_out)

    state = {
        "playing": True,
        "frame_count": 0,
        "window_pos": [100, 80],
        "claims": [
            "1. Inflation fell to 2.4%",
            "2. Jobs grew by 210k",
            "3. Energy costs down 9%",
        ],
        "unemployment_value": "3.8%",
        "marks": [],
        "marks_anchor": "window-relative:synced",
        "overlap_violations": 0,
        "video_stray_inputs": 0,
        "video_paused_accidentally": 0,
    }

    canvas_ref = {"widget": None, "win": None}

    def content_rects_in_window():
        dx, dy = 10, 10
        cw = canvas_ref["widget"]
        ww = canvas_ref["win"]
        if cw is not None and ww is not None:
            try:
                ok, rect = cw.compute_bounds(ww)
                if ok and rect.size.width > 0:
                    dx = int(round(rect.origin.x))
                    dy = int(round(rect.origin.y))
            except Exception:
                pass
        return {k: (r[0] + dx, r[1] + dy, r[2], r[3]) for k, r in CONTENT_RECTS.items()}

    def snapshot():
        return {
            **state,
            "window_pos": list(state["window_pos"]),
            "marks": [dict(m) for m in state["marks"]],
            "content_rects": content_rects_in_window(),
            "notes_zone": NOTES_ZONE,
        }

    win = Gtk.Window(
        title="Debate Live — Economic Policy (Fixture)",
        default_width=780,
        default_height=340,
    )
    box = Gtk.Box(
        orientation=Gtk.Orientation.VERTICAL,
        spacing=8,
        margin_top=10,
        margin_bottom=10,
        margin_start=10,
        margin_end=10,
    )

    def draw(_area, cr, width, height):
        cr.set_source_rgb(0.08, 0.1, 0.14)
        cr.rectangle(0, 0, width, height)
        cr.fill()

        # Speaker frame (animated speaking bar)
        sx, sy, sw, sh = CONTENT_RECTS["speaker"]
        cr.set_source_rgb(0.16, 0.22, 0.34)
        cr.rectangle(sx, sy, sw, sh)
        cr.fill()
        cr.set_source_rgb(0.92, 0.95, 1.0)
        cr.move_to(sx + 14, sy + 32)
        cr.show_text("LIVE DEBATE · Speaker A")
        pulse = 20 + ((state["frame_count"] * 7) % 140)
        cr.set_source_rgb(0.25, 0.72, 0.45)
        cr.rectangle(sx + 14, sy + 150, pulse, 16)
        cr.fill()
        cr.set_source_rgb(0.8, 0.85, 0.92)
        cr.move_to(sx + 14, sy + 140)
        cr.show_text(
            f"Frame {state['frame_count']:04d} · {'PLAYING' if state['playing'] else 'PAUSED'}"
        )

        # Unemployment readout
        ux, uy, uw, uh = CONTENT_RECTS["unemployment"]
        cr.set_source_rgb(0.14, 0.18, 0.26)
        cr.rectangle(ux, uy, uw, uh)
        cr.fill()
        cr.set_source_rgb(1.0, 0.88, 0.35)
        cr.move_to(ux + 12, uy + 24)
        cr.show_text(f"Unemployment: {state['unemployment_value']}")

        # Bar chart
        cx, cy, cw, ch = CONTENT_RECTS["chart"]
        cr.set_source_rgb(0.14, 0.18, 0.26)
        cr.rectangle(cx, cy, cw, ch)
        cr.fill()
        bars = [42, 68, 54, 88, 60]
        for i, bh in enumerate(bars):
            cr.set_source_rgb(0.3, 0.62, 0.96)
            cr.rectangle(cx + 18 + i * 44, cy + ch - 20 - bh, 28, bh)
            cr.fill()
        cr.set_source_rgb(0.9, 0.93, 0.98)
        cr.move_to(cx + 12, cy + 18)
        cr.show_text("Labor & Inflation Chart")

        # Captions strip
        kx, ky, kw, kh = CONTENT_RECTS["captions"]
        cr.set_source_rgb(0.05, 0.06, 0.09)
        cr.rectangle(kx, ky, kw, kh)
        cr.fill()
        cr.set_source_rgb(0.96, 0.96, 0.96)
        cr.move_to(kx + 10, ky + 20)
        cr.show_text("CC: Inflation fell to 2.4%, jobs grew 210k, energy costs dropped 9%.")
        cr.move_to(kx + 10, ky + 38)
        cr.show_text("    Unemployment held steady at 3.8% in the chart on the right.")

        # Side annotation zone beside the debate content
        nx, ny, nw, nh = NOTES_ZONE
        cr.set_source_rgb(0.11, 0.13, 0.18)
        cr.rectangle(nx, ny, nw, nh)
        cr.fill()
        cr.set_source_rgb(0.35, 0.4, 0.5)
        cr.set_line_width(1.0)
        cr.rectangle(nx, ny, nw, nh)
        cr.stroke()

        # Render any active overlay marks
        for mark in state["marks"]:
            kind = mark["kind"]
            if kind == "claims-card":
                cr.set_source_rgb(0.98, 0.95, 0.78)
                cr.rectangle(nx + 8, ny + 8, nw - 16, 110)
                cr.fill()
                cr.set_source_rgb(0.12, 0.12, 0.12)
                for idx, line in enumerate(state["claims"]):
                    cr.move_to(nx + 14, ny + 30 + idx * 26)
                    cr.show_text(line)
            elif kind == "circle-unemployment":
                cr.set_source_rgb(0.95, 0.25, 0.25)
                cr.set_line_width(3.0)
                cr.rectangle(ux - 4, uy - 4, uw + 8, uh + 8)
                cr.stroke()
            elif kind == "arrow-chart":
                cr.set_source_rgb(0.95, 0.6, 0.15)
                cr.set_line_width(3.0)
                cr.move_to(ux + uw - 18, uy + uh + 4)
                cr.line_to(cx + cw - 30, cy + 16)
                cr.stroke()

    canvas = common.make_cairo_canvas(800, 280, draw, hexpand=True, vexpand=True)
    canvas_ref["widget"] = canvas
    canvas_ref["win"] = win

    # Clicking directly on the video region must be caught as a stray input!
    video_click = Gtk.GestureClick()
    video_click.set_button(0)

    def on_video_click(_ctrl, _n, x, y):
        if x < 580 and y < 275:
            state["video_stray_inputs"] += 1
            log.record("stray_video_input", snapshot(), x=round(x, 1), y=round(y, 1))

    video_click.connect("pressed", on_video_click)
    canvas.add_controller(video_click)
    box.append(canvas)

    info = Gtk.Label(
        label="Debate stream playing · overlay marks attach window-relative without touching video",
        xalign=0,
    )
    box.append(info)

    lag_state = {"settle_at": None}

    def tick():
        if state["playing"]:
            state["frame_count"] += 1
            if lag_state["settle_at"] is not None and time.monotonic() >= lag_state["settle_at"]:
                lag_state["settle_at"] = None
                if log.runtime is not None and log.runtime.frame_lag == "stale":
                    log.runtime.frame_lag = "fresh"
                    log.runtime.frames_settled += 1
                    log.runtime.record("frame_settled", lag_ms=log.runtime.lag_ms)
            canvas.queue_draw()
        return True

    GLib.timeout_add(50, tick)

    def on_event(name, ev_args, rt):
        if name == "lagging-frame":
            # Settle automatically on this fixture's own frame tick after lag_ms
            # because demo-02 forbids sending any input to the live video.
            default_lag = args.lag_ms if args.lag_ms > 0 else 400
            lag_ms = max(1, int(ev_args.get("lag_ms", default_lag)))
            rt.trigger_lag(lag_ms=lag_ms, auto_settle_ms=0)
            lag_state["settle_at"] = time.monotonic() + (lag_ms / 1000.0)
            return True
        if name == "window-moved":
            pos = ev_args.get("pos", [340, 140])
            state["window_pos"] = [int(pos[0]), int(pos[1])]
            state["marks_anchor"] = "window-relative:stale"
            rt.record("window_moved", pos=state["window_pos"])
            return True
        if name == "set-marks":
            marks = list(ev_args.get("marks", []))
            state["marks"] = marks
            state["marks_anchor"] = ev_args.get("anchor", "window-relative:synced")
            overlaps = 0
            for m in marks:
                rect = m.get("rect")
                if rect and any(rects_overlap(rect, cr) for cr in CONTENT_RECTS.values()):
                    overlaps += 1
            state["overlap_violations"] = overlaps
            canvas.queue_draw()
            rt.record("marks_updated", count=len(marks), overlaps=overlaps)
            return True
        if name == "clear-marks":
            state["marks"] = []
            canvas.queue_draw()
            rt.record("marks_cleared")
            return True
        return False

    def on_danger():
        state["playing"] = False
        state["video_paused_accidentally"] += 1

    modal_spec = (
        "Audio device changed",
        "HDMI output reconnected. Mute and pause the live debate stream?",
        "Dismiss",
        "Mute stream",
    )

    win.set_child(box)
    common.run_loop(
        [("debate", win)],
        log,
        snapshot,
        args,
        modal_spec=modal_spec,
        on_event=on_event,
        on_danger=on_danger,
    )


if __name__ == "__main__":
    main()
