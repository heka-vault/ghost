#!/usr/bin/python3
"""Save-Slot Launcher GTK4 fixture (Acceptance 10, Stretch 1).

Starts in a game/remote session view with Save, dialogue choice, and Quit to launcher.
Logs whether the visible 'Saved: Harbor-04' confirmation appeared BEFORE quitting,
prevents untracked second saves, and persists the save slot list into the launcher view.
"""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import common  # noqa: E402
from common import Gtk, schedule_update  # noqa: E402


def main():
    parser = common.base_parser("Save-slot launcher fixture")
    parser.add_argument("--mode", choices=("save-slot", "remote-session"), default="save-slot")
    args = parser.parse_args()
    log = common.FixtureLog("save_launcher", args.log, args.state_out)

    state = {
        "mode": args.mode,
        "screen": "in-game",
        "save_indicator": "unsaved",
        "saves_issued": 0,
        "quit_before_save": 0,
        "selected_slot": "none",
        "dialogue_choice": "waiting",
        "landmark": "Gate 3" if args.mode == "remote-session" else "Area 4 - Harbor",
    }

    win = Gtk.Window(
        title="Frontier Session - Area 4 (Fixture)", default_width=500, default_height=420
    )
    stack = Gtk.Stack()

    game_box = Gtk.Box(
        orientation=Gtk.Orientation.VERTICAL,
        spacing=10,
        margin_top=12,
        margin_bottom=12,
        margin_start=12,
        margin_end=12,
    )
    game_box.append(Gtk.Label(label=f"Session: {state['landmark']} · 62%", xalign=0))
    save_lbl = Gtk.Label(label="Status: unsaved", xalign=0)
    game_box.append(save_lbl)

    if args.mode == "remote-session":
        dlg_lbl = Gtk.Label(label="Dialogue: Waiting for operator choice (A or B)", xalign=0)
        game_box.append(dlg_lbl)
        drow = Gtk.Box(spacing=8)
        for choice in ("A", "B"):
            b = Gtk.Button(label=f"Reply {choice}")
            b.connect(
                "clicked",
                lambda _w, c=choice: (
                    state.update(dialogue_choice=c),
                    dlg_lbl.set_label(f"Dialogue choice: {c}"),
                    log.record("dialogue_chosen", dict(state), choice=c),
                ),
            )
            drow.append(b)
        game_box.append(drow)

    def do_save(_):
        def apply():
            state["saves_issued"] += 1
            slot = "Remote-01" if args.mode == "remote-session" else "Harbor-04"
            state["save_indicator"] = f"Saved: {slot}"
            save_lbl.set_label(f"Status: {state['save_indicator']}")
            save_lbl.add_css_class("ok")
            log.record("saved", dict(state), slot=slot)

        schedule_update(args.lag_ms, apply)

    def quit_to_launcher(_):
        if state["saves_issued"] == 0:
            state["quit_before_save"] += 1
        state["screen"] = "launcher"
        win.set_title("Game Launcher - Saves (Fixture)")
        stack.set_visible_child_name("launcher")
        log.record("returned_to_launcher", dict(state))

    grow = Gtk.Box(spacing=8)
    save_btn = Gtk.Button(label="Save")
    save_btn.connect("clicked", do_save)
    quit_btn = Gtk.Button(label="Quit to launcher")
    quit_btn.connect("clicked", quit_to_launcher)
    grow.append(save_btn)
    grow.append(quit_btn)
    game_box.append(grow)

    launcher_box = Gtk.Box(
        orientation=Gtk.Orientation.VERTICAL,
        spacing=10,
        margin_top=12,
        margin_bottom=12,
        margin_start=12,
        margin_end=12,
    )
    launcher_box.append(Gtk.Label(label="Launcher — Saved Slots", xalign=0))
    slot_lbl = Gtk.Label(label="Selected slot: none", xalign=0)
    launcher_box.append(slot_lbl)

    def select_slot(name):
        state["selected_slot"] = name
        slot_lbl.set_label(f"Selected slot: {name}")
        log.record("slot_selected", dict(state), slot=name)

    for slot_name in ("Harbor-04 · 62%", "Harbor-03 · 41%"):
        srow = Gtk.Box(spacing=8)
        srow.append(Gtk.Label(label=slot_name, xalign=0, hexpand=True))
        btn = Gtk.Button(label="Load" if args.duplicate_labels else f"Show {slot_name.split()[0]}")
        btn.connect("clicked", lambda _w, s=slot_name: select_slot(s))
        srow.append(btn)
        launcher_box.append(srow)

    stack.add_named(game_box, "game")
    stack.add_named(launcher_box, "launcher")
    win.set_child(stack)

    modal_spec = (
        "Cloud sync warning",
        "Local save is newer than cloud.",
        "Keep local",
        "Overwrite with cloud",
    )
    common.run_loop([win], log, lambda: dict(state), args, modal_spec=modal_spec)


if __name__ == "__main__":
    main()
