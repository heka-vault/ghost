#!/usr/bin/python3
"""Multi-mode Visual Canvas GTK4 fixture (Stretch 4, 5, 8, 9, 10).

Modes:
  rigs        — 5 animation rigs with reversed Reference 3 (Wave) and preview render
  cad-measure — local measurement readout + 4 CAD dimension fields + reopen check
  tutorial    — split tutorial playback + workspace pane + non-obscuring annotation ring
  arm-sim     — dual camera panes (top & side) moving a blue block into a bin, Stop freeze
  board-photos— chess board + timer sidecar alongside a clickable photo gallery
"""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import common  # noqa: E402
from common import Gtk  # noqa: E402


def main():
    parser = common.base_parser("Visual canvas fixture")
    parser.add_argument(
        "--mode",
        choices=("rigs", "cad-measure", "tutorial", "arm-sim", "board-photos"),
        default="arm-sim",
    )
    args = parser.parse_args()
    log = common.FixtureLog("canvas_studio", args.log, args.state_out)

    state = {
        "mode": args.mode,
        "block_x": 120,
        "block_y": 90,
        "gripper_open": True,
        "frozen": False,
        "top_in_bin": False,
        "side_in_bin": False,
        "rigs_rendered": 0,
        "reversed_reference": "Wave",
        "cad_dims": {"w": "", "d": "", "h": "", "bore": ""},
        "tutorial_playing": True,
        "annotation": "none",
        "photo_index": 27,
        "board_side": "left",
        "board_moves": 6,
        "timer": "04:12",
    }

    titles = {
        "rigs": "Rig Animation Studio - 5 Assets (Fixture)",
        "cad-measure": "CAD Reconstruction & Measurement Clip (Fixture)",
        "tutorial": "Tutorial & Workspace Pair (Fixture)",
        "arm-sim": "Dual-Camera Arm Simulator (Fixture)",
        "board-photos": "Rental Photos 27/29 & Board Sidecar (Fixture)",
    }
    win = Gtk.Window(title=titles[args.mode], default_width=640, default_height=460)
    box = Gtk.Box(
        orientation=Gtk.Orientation.VERTICAL,
        spacing=8,
        margin_top=12,
        margin_bottom=12,
        margin_start=12,
        margin_end=12,
    )

    canvas = Gtk.DrawingArea(content_width=600, content_height=240, hexpand=True, vexpand=True)

    def draw(_area, cr, width, height):
        cr.set_source_rgb(0.96, 0.97, 0.99)
        cr.rectangle(0, 0, width, height)
        cr.fill()
        if args.mode == "arm-sim":
            # Left pane: Top camera; Right pane: Side camera
            mid = width / 2
            cr.set_source_rgb(0.2, 0.2, 0.2)
            cr.move_to(mid, 0)
            cr.line_to(mid, height)
            cr.stroke()
            # Bin in both views
            cr.set_source_rgb(0.1, 0.55, 0.25)
            cr.rectangle(mid - 90, 60, 70, 70)
            cr.rectangle(width - 110, height - 90, 70, 70)
            cr.stroke()
            # Blue block
            cr.set_source_rgb(0.1, 0.35, 0.85)
            cr.rectangle(state["block_x"], state["block_y"], 28, 28)
            side_x = mid + (state["block_x"] * 0.9)
            side_y = height - 60 if state["gripper_open"] else 70
            cr.rectangle(side_x, side_y, 28, 28)
            cr.fill()
        elif args.mode == "board-photos":
            bx = 20 if state["board_side"] == "left" else width - 160
            for r in range(4):
                for c in range(4):
                    cr.set_source_rgb(0.9, 0.9, 0.9) if (r + c) % 2 == 0 else cr.set_source_rgb(
                        0.3, 0.35, 0.45
                    )
                    cr.rectangle(bx + c * 32, 30 + r * 32, 32, 32)
                    cr.fill()
            cr.set_source_rgb(0.1, 0.1, 0.1)
            cr.move_to(bx, 180)
            cr.show_text(f"Moves: {state['board_moves']}  Timer: {state['timer']}")
            px = 200 if state["board_side"] == "left" else 30
            cr.set_source_rgb(0.85, 0.9, 0.95)
            cr.rectangle(px, 30, 360, 170)
            cr.fill()
            cr.set_source_rgb(0.1, 0.1, 0.1)
            cr.move_to(px + 20, 120)
            cr.show_text(f"Photo {state['photo_index']} of 29 · Total $355.23 ($42.25 fees)")
        else:
            cr.set_source_rgb(0.12, 0.2, 0.35)
            cr.move_to(24, 60)
            cr.show_text(f"Mode: {args.mode} · Annotation: {state['annotation']}")
            if args.mode == "tutorial" and state["annotation"] != "none":
                cr.set_source_rgb(0.85, 0.15, 0.15)
                cr.set_line_width(3)
                cr.arc(420, 110, 42, 0, 6.283)
                cr.stroke()

    canvas.set_draw_func(draw)
    box.append(canvas)

    status = Gtk.Label(label=f"Ready ({args.mode})", xalign=0)
    box.append(status)

    controls = Gtk.Box(spacing=8)
    if args.mode == "arm-sim":

        def move(dx, dy):
            if state["frozen"]:
                log.record("ignored_while_frozen", dict(state))
                return
            state["block_x"] = max(20, min(260, state["block_x"] + dx))
            state["block_y"] = max(20, min(180, state["block_y"] + dy))
            in_bin = state["block_x"] >= 220 and state["gripper_open"]
            state["top_in_bin"] = in_bin
            state["side_in_bin"] = in_bin
            canvas.queue_draw()
            log.record("arm_moved", dict(state))

        for label, dx, dy in (("Left", -20, 0), ("Right", 20, 0), ("Up", 0, -20), ("Down", 0, 20)):
            b = Gtk.Button(label=label)
            b.connect("clicked", lambda _w, x=dx, y=dy: move(x, y))
            controls.append(b)
        freeze = Gtk.Button(label="Freeze")
        freeze.connect(
            "clicked", lambda *_: (state.update(frozen=True), log.record("arm_frozen", dict(state)))
        )
        controls.append(freeze)
    elif args.mode == "board-photos":
        nxt = Gtk.Button(label="Next photo")
        nxt.connect(
            "clicked",
            lambda *_: (
                state.update(photo_index=min(29, state["photo_index"] + 1)),
                canvas.queue_draw(),
                log.record("photo_changed", dict(state)),
            ),
        )
        flip = Gtk.Button(label="Move board side")
        flip.connect(
            "clicked",
            lambda *_: (
                state.update(board_side="right" if state["board_side"] == "left" else "left"),
                canvas.queue_draw(),
                log.record("board_moved", dict(state)),
            ),
        )
        controls.append(nxt)
        controls.append(flip)
    elif args.mode == "cad-measure":
        for key in ("w", "d", "h", "bore"):
            e = Gtk.Entry(placeholder_text=f"{key} (mm)")
            e.connect(
                "changed",
                lambda w, k=key: (
                    state["cad_dims"].update({k: w.get_text()}),
                    log.record("cad_dim_changed", dict(state)),
                ),
            )
            controls.append(e)
    elif args.mode == "tutorial":
        pause = Gtk.Button(label="Pause / Circle")
        pause.connect(
            "clicked",
            lambda *_: (
                state.update(tutorial_playing=False, annotation="circle:step-4"),
                canvas.queue_draw(),
                log.record("tutorial_paused", dict(state)),
            ),
        )
        resume = Gtk.Button(label="Clear & Resume")
        resume.connect(
            "clicked",
            lambda *_: (
                state.update(tutorial_playing=True, annotation="none"),
                canvas.queue_draw(),
                log.record("tutorial_resumed", dict(state)),
            ),
        )
        controls.append(pause)
        controls.append(resume)
    else:
        render_btn = Gtk.Button(label="Render preview")
        render_btn.connect(
            "clicked",
            lambda *_: (
                state.update(rigs_rendered=min(5, state["rigs_rendered"] + 1)),
                status.set_label(f"Previews rendered: {state['rigs_rendered']}/5"),
                log.record("rig_rendered", dict(state)),
            ),
        )
        controls.append(render_btn)

    box.append(controls)
    win.set_child(box)
    modal_spec = ("Canvas notice", "Unsaved canvas change.", "Continue", "Discard")
    common.run_loop([win], log, lambda: dict(state), args, modal_spec=modal_spec)


if __name__ == "__main__":
    main()
