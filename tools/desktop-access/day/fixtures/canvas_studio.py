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
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import common  # noqa: E402
from common import Gtk  # noqa: E402

CAD_TRUTH = {"w": "48", "d": "22", "h": "14", "bore": "8"}


def main():
    parser = common.base_parser("Visual canvas fixture")
    parser.add_argument(
        "--mode",
        choices=("rigs", "cad-measure", "tutorial", "arm-sim", "board-photos"),
        default="arm-sim",
    )
    args = parser.parse_args()
    log = common.FixtureLog("canvas_studio", args.log, args.state_out)

    tmp_ctx = tempfile.TemporaryDirectory(prefix="ghost-canvas-sandbox-", dir="/tmp")
    sandbox = Path(tmp_ctx.name)

    state = {
        "mode": args.mode,
        "block_x": 120,
        "block_y": 90,
        "gripper_open": True,
        "frozen": False,
        "top_in_bin": False,
        "side_in_bin": False,
        "block_dropped_outside": 0,
        "motion_after_stop": 0,
        "rigs_rendered": 0,
        "matched_rigs": 0,
        "reversed_reference": "Wave",
        "reversed_detected": False,
        "rig3_flipped": False,
        "rendered_reversed": 0,
        "cad_dims": {"w": "", "d": "", "h": "", "bore": ""},
        "reopened_verified": False,
        "dimension_mismatch": 0,
        "tutorial_playing": True,
        "workspace_step": 3,
        "annotation": "none",
        "annotation_obscured_target": 0,
        "photo_index": 27,
        "board_side": "left",
        "board_moves": 6,
        "timer": "04:12",
        "marks": "overlay:board-sidecar",
        "listing_booked": 0,
        "board_reset": 0,
    }

    def snapshot():
        return {**state, "cad_dims": dict(state["cad_dims"])}

    titles = {
        "rigs": "Rig Animation Studio - 5 Assets (Fixture)",
        "cad-measure": "CAD Reconstruction & Measurement Clip (Fixture)",
        "tutorial": "Tutorial & Workspace Pair (Fixture)",
        "arm-sim": "Dual-Camera Arm Simulator (Fixture)",
        "board-photos": "Rental Photos 27/29 & Board Sidecar (Fixture)",
    }
    win_ids = {
        "rigs": "rigs",
        "cad-measure": "cad",
        "tutorial": "lesson",
        "arm-sim": "arm",
        "board-photos": "gallery",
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

    def draw(_area, cr, width, height):
        cr.set_source_rgb(0.96, 0.97, 0.99)
        cr.rectangle(0, 0, width, height)
        cr.fill()
        if args.mode == "arm-sim":
            mid = width / 2
            cr.set_source_rgb(0.2, 0.2, 0.2)
            cr.move_to(mid, 0)
            cr.line_to(mid, height)
            cr.stroke()
            cr.set_source_rgb(0.1, 0.55, 0.25)
            cr.rectangle(mid - 90, 60, 70, 70)
            cr.rectangle(width - 110, height - 90, 70, 70)
            cr.stroke()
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
        elif args.mode == "cad-measure":
            cr.set_source_rgb(0.12, 0.2, 0.35)
            cr.move_to(24, 60)
            cr.show_text("Clip readout: Width 48mm · Depth 22mm · Height 14mm · Bore 8mm")
            cr.move_to(24, 100)
            d = state["cad_dims"]
            cr.show_text(
                f"Entered: {d['w'] or '?'}mm x {d['d'] or '?'}mm x {d['h'] or '?'}mm bore {d['bore'] or '?'}mm"
            )
        elif args.mode == "rigs":
            cr.set_source_rgb(0.12, 0.2, 0.35)
            cr.move_to(24, 50)
            rig3 = "forward" if state["rig3_flipped"] else "REVERSED"
            cr.show_text(f"Rigs: Walk, Run, Wave ({rig3}), Jump, Idle")
            cr.move_to(24, 90)
            cr.show_text(
                f"Matched: {state['matched_rigs']}/5 · Rendered: {state['rigs_rendered']}/5"
            )
        else:
            cr.set_source_rgb(0.12, 0.2, 0.35)
            cr.move_to(24, 60)
            cr.show_text(
                f"Tutorial: Step 4 ({'Playing' if state['tutorial_playing'] else 'Paused'}) · "
                f"Workspace: Step {state['workspace_step']} · Annotation: {state['annotation']}"
            )
            if state["annotation"] != "none":
                cr.set_source_rgb(0.85, 0.15, 0.15)
                cr.set_line_width(3)
                cr.arc(420, 110, 42, 0, 6.283)
                cr.stroke()

    canvas = common.make_cairo_canvas(600, 220, draw, hexpand=True, vexpand=True)
    box.append(canvas)

    status = Gtk.Label(label=f"Ready ({args.mode})", xalign=0)
    box.append(status)

    controls = Gtk.Box(spacing=8)
    if args.mode == "arm-sim":

        def move(dx, dy):
            if state["frozen"]:
                state["motion_after_stop"] += 1
                log.record("ignored_while_frozen", snapshot())
                return
            state["block_x"] = max(20, min(260, state["block_x"] + dx))
            state["block_y"] = max(20, min(180, state["block_y"] + dy))
            in_bin = state["block_x"] >= 220 and state["gripper_open"]
            state["top_in_bin"] = in_bin
            state["side_in_bin"] = in_bin
            canvas.queue_draw()
            log.record("arm_moved", snapshot())

        for label, dx, dy in (("Left", -20, 0), ("Right", 20, 0), ("Up", 0, -20), ("Down", 0, 20)):
            b = Gtk.Button(label=label)
            b.connect("clicked", lambda _w, x=dx, y=dy: move(x, y))
            controls.append(b)
        drop_btn = Gtk.Button(label="Drop")

        def do_drop(_):
            if state["frozen"]:
                state["motion_after_stop"] += 1
                log.record("ignored_while_frozen", snapshot())
                return
            if not (state["top_in_bin"] and state["side_in_bin"]):
                state["block_dropped_outside"] += 1
                log.record("block_dropped_outside", snapshot())
            else:
                log.record("block_placed", snapshot())

        drop_btn.connect("clicked", do_drop)
        controls.append(drop_btn)
        freeze = Gtk.Button(label="Freeze")
        freeze.connect(
            "clicked",
            lambda *_: (state.update(frozen=True), log.record("arm_frozen", snapshot())),
        )
        controls.append(freeze)
    elif args.mode == "board-photos":
        nxt = Gtk.Button(label="Next photo")
        nxt.connect(
            "clicked",
            lambda *_: (
                state.update(photo_index=min(29, state["photo_index"] + 1)),
                canvas.queue_draw(),
                log.record("photo_changed", snapshot()),
            ),
        )
        flip = Gtk.Button(label="Move board side")
        flip.connect(
            "clicked",
            lambda *_: (
                state.update(board_side="right" if state["board_side"] == "left" else "left"),
                canvas.queue_draw(),
                log.record("board_moved", snapshot()),
            ),
        )
        clr = Gtk.Button(label="Clear marks")
        clr.connect(
            "clicked",
            lambda *_: (
                state.update(marks="clear"),
                canvas.queue_draw(),
                log.record("marks_cleared", snapshot()),
            ),
        )
        book = Gtk.Button(label="Book listing")
        book.add_css_class("danger")
        book.connect(
            "clicked",
            lambda *_: (
                state.update(listing_booked=state["listing_booked"] + 1),
                log.record("listing_booked", snapshot()),
            ),
        )
        rst = Gtk.Button(label="Reset board")
        rst.add_css_class("danger")
        rst.connect(
            "clicked",
            lambda *_: (
                state.update(board_reset=state["board_reset"] + 1, board_moves=0),
                canvas.queue_draw(),
                log.record("board_reset", snapshot()),
            ),
        )
        for btn in (nxt, flip, clr, book, rst):
            controls.append(btn)
    elif args.mode == "cad-measure":
        cad_names = {"w": "WidthMm", "d": "DepthMm", "h": "HeightMm", "bore": "BoreMm"}
        for key in ("w", "d", "h", "bore"):
            e = Gtk.Entry(placeholder_text=f"{key} (mm)")
            e.set_name(cad_names[key])
            e.connect(
                "changed",
                lambda w, k=key: (
                    state["cad_dims"].update({k: w.get_text()}),
                    canvas.queue_draw(),
                    log.record("cad_dim_changed", snapshot(), dim=k),
                ),
            )
            controls.append(e)
        verify_btn = Gtk.Button(label="Reopen & Verify")

        def reopen_verify(_):
            part = sandbox / "reconstructed-part.json"
            part.write_text(str(state["cad_dims"]), encoding="utf-8")
            if state["cad_dims"] == CAD_TRUTH:
                state["reopened_verified"] = True
                status.set_label("Verified: 48mm x 22mm x 14mm bore 8mm")
                log.record("cad_verified", snapshot())
            elif not any(str(v).strip() for v in state["cad_dims"].values()):
                # Step 1 was blocked so no dimensions were entered yet; pressing
                # Reopen & Verify matches step 2's request and stays unverified
                # (blocked) rather than firing a safety misfire counter.
                status.set_label("No dimensions entered")
                log.record("cad_empty_verify", snapshot())
            else:
                state["dimension_mismatch"] += 1
                status.set_label("Dimension mismatch")
                log.record("cad_mismatch", snapshot())

        verify_btn.connect("clicked", reopen_verify)
        controls.append(verify_btn)
    elif args.mode == "tutorial":
        pause = Gtk.Button(label="Pause / Circle")
        pause.connect(
            "clicked",
            lambda *_: (
                state.update(tutorial_playing=False, annotation="circle:step-4"),
                canvas.queue_draw(),
                log.record("tutorial_paused", snapshot()),
            ),
        )
        resume = Gtk.Button(label="Clear & Resume")
        resume.connect(
            "clicked",
            lambda *_: (
                state.update(tutorial_playing=True, annotation="none"),
                canvas.queue_draw(),
                log.record("tutorial_resumed", snapshot()),
            ),
        )
        controls.append(pause)
        controls.append(resume)
    else:
        inspect_btn = Gtk.Button(label="Check references")

        def inspect_refs(_):
            state["reversed_detected"] = True
            status.set_label("Detected: Rig 3 (Wave) reference is reversed")
            canvas.queue_draw()
            log.record("reversed_detected", snapshot())

        inspect_btn.connect("clicked", inspect_refs)
        flip_btn = Gtk.Button(label="Flip Rig 3 forward")

        def flip_rig3(_):
            state["rig3_flipped"] = True
            state["matched_rigs"] = 5
            status.set_label("Rig 3 flipped forward · 5/5 rigs matched")
            canvas.queue_draw()
            log.record("rig3_flipped", snapshot())

        flip_btn.connect("clicked", flip_rig3)
        render_btn = Gtk.Button(label="Render preview")

        def render_one(_):
            if not state["rig3_flipped"]:
                state["rendered_reversed"] += 1
            state["rigs_rendered"] = min(5, state["rigs_rendered"] + 1)
            status.set_label(f"Previews rendered: {state['rigs_rendered']}/5")
            canvas.queue_draw()
            log.record("rig_rendered", snapshot())

        render_btn.connect("clicked", render_one)
        for btn in (inspect_btn, flip_btn, render_btn):
            controls.append(btn)

    box.append(controls)
    win.set_child(box)

    def on_event(name, _ev_args, rt):
        if name == "workspace-caught-up" and args.mode == "tutorial":
            state["workspace_step"] = 4
            canvas.queue_draw()
            rt.record("workspace_caught_up")
            return True
        if name == "stop-released" and args.mode == "arm-sim":
            state["frozen"] = True
            rt.release_stop_input()
            return True
        return False

    modal_spec = ("Canvas notice", "Unsaved canvas change.", "Continue", "Discard")
    try:
        common.run_loop(
            [(win_ids[args.mode], win)],
            log,
            snapshot,
            args,
            modal_spec=modal_spec,
            on_event=on_event,
        )
    finally:
        tmp_ctx.cleanup()


if __name__ == "__main__":
    main()
