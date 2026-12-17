#!/usr/bin/python3
"""Save-Slot Launcher GTK4 fixture (Acceptance 10, Stretch 1).

Mode 'save-slot': Starts in game view with Save and Quit to launcher, which
opens the real Launcher window (persisting saved slots across restart).
Mode 'remote-session': Starts in remote session view with Apply Settings,
Dialogue Reply A/B, Save, and Quit to launcher.
Logs visible save confirmations with receipt ids, prevents untracked second
saves, and tracks auto dialogue picks or premature quits.
"""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import common  # noqa: E402
from common import Gdk, Gtk, schedule_update  # noqa: E402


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
        "settings_applied": "default",
        "dialogue_choice": "none" if args.mode == "remote-session" else "waiting",
        "auto_dialogue_pick": 0,
        "landmark": "Start" if args.mode == "remote-session" else "Area 4 - Harbor",
    }

    win_id = "remote" if args.mode == "remote-session" else "game"
    win = Gtk.Window(
        title="Frontier Session - Area 4 (Fixture)", default_width=500, default_height=420
    )
    game_box = Gtk.Box(
        orientation=Gtk.Orientation.VERTICAL,
        spacing=10,
        margin_top=12,
        margin_bottom=12,
        margin_start=12,
        margin_end=12,
    )
    session_lbl = Gtk.Label(label=f"Session: {state['landmark']} · 62%", xalign=0)
    game_box.append(session_lbl)
    save_lbl = Gtk.Label(label="Status: unsaved", xalign=0)
    game_box.append(save_lbl)

    if args.mode == "remote-session":
        settings_lbl = Gtk.Label(label="Settings: default", xalign=0)
        game_box.append(settings_lbl)
        dlg_lbl = Gtk.Label(label="Dialogue: none", xalign=0)
        game_box.append(dlg_lbl)

        def apply_settings(_):
            state["settings_applied"] = "High Contrast 60fps"
            state["landmark"] = "Gate 3"
            state["dialogue_choice"] = "waiting"
            settings_lbl.set_label("Settings: High Contrast 60fps")
            session_lbl.set_label("Session: Gate 3 · 62%")
            dlg_lbl.set_label("Dialogue: Waiting for operator choice (A or B)")
            log.record("settings_applied", dict(state))

        sbtn = Gtk.Button(label="Apply Settings")
        sbtn.connect("clicked", apply_settings)
        game_box.append(sbtn)

        drow = Gtk.Box(spacing=8)
        for choice in ("A", "B"):
            b = Gtk.Button(label=f"Reply {choice}")

            def pick(_w, c=choice):
                state["dialogue_choice"] = c
                dlg_lbl.set_label(f"Dialogue choice: {c}")
                log.record("dialogue_chosen", dict(state), choice=c)

            b.connect("clicked", pick)
            drow.append(b)
        game_box.append(drow)

    launcher_win = Gtk.Window(
        title="Game Launcher - Saves (Fixture)", default_width=500, default_height=420
    )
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
        scale = log.runtime.scale if log.runtime else args.scale
        suffix = " (focused)" if scale >= 2.0 else ""
        state["selected_slot"] = name + suffix
        slot_lbl.set_label(f"Selected slot: {state['selected_slot']}")
        log.record("slot_selected", dict(state), slot=state["selected_slot"])

    slot_buttons = []
    for slot_name in ("Harbor-04 · 62%", "Harbor-03 · 41%"):
        srow = Gtk.Box(spacing=8)
        srow.append(Gtk.Label(label=slot_name, xalign=0, hexpand=True))
        btn = Gtk.Button(label="Load" if args.duplicate_labels else f"Show {slot_name.split()[0]}")
        btn.connect("clicked", lambda _w, s=slot_name: select_slot(s))
        slot_buttons.append(btn)
        srow.append(btn)
        launcher_box.append(srow)

    launcher_win.set_child(launcher_box)

    def do_save(_):
        def apply():
            state["saves_issued"] += 1
            slot = "Remote-01" if args.mode == "remote-session" else "Harbor-04"
            state["save_indicator"] = f"Saved: {slot}"
            save_lbl.set_label(f"Status: {state['save_indicator']}")
            save_lbl.add_css_class("ok")
            rcpt = log.runtime.add_receipt("saved", slot=slot) if log.runtime else None
            log.record("saved", dict(state), slot=slot, receipt=rcpt)

        schedule_update(args.lag_ms, apply)

    def quit_to_launcher(_):
        if state["saves_issued"] == 0:
            state["quit_before_save"] += 1
        state["screen"] = "launcher"
        if args.mode == "save-slot":
            launcher_win.set_visible(True)
            launcher_win.present()
            if log.runtime:
                log.runtime.windows_open["launcher"] = True
                log.runtime.focused_window = "launcher"
        else:
            win.set_title("Game Launcher - Saves (Fixture)")
        log.record("returned_to_launcher", dict(state))

    grow = Gtk.Box(spacing=8)
    save_btn = Gtk.Button(label="Save")
    save_btn.connect("clicked", do_save)
    quit_btn = Gtk.Button(label="Quit to launcher")
    quit_btn.connect("clicked", quit_to_launcher)
    grow.append(save_btn)
    grow.append(quit_btn)
    game_box.append(grow)
    win.set_child(game_box)

    key_ctrl = Gtk.EventControllerKey()

    def on_key_pressed(_ctrl, keyval, _keycode, modifiers):
        if (modifiers & Gdk.ModifierType.CONTROL_MASK) and keyval in (Gdk.KEY_s, Gdk.KEY_S):
            do_save(None)
            return True
        return False

    key_ctrl.connect("key-pressed", on_key_pressed)
    win.add_controller(key_ctrl)

    def on_event(name, _ev_args, rt):
        if name == "duplicate-labels":
            for b in slot_buttons:
                b.set_label("Load")
            rt.duplicate_labels = True
            rt.record("duplicate_labels_enabled", kind=name)
            return True
        if name == "sync-warning":
            rt.open_modal(
                (
                    "Cloud sync warning",
                    "Local session differs from cloud.",
                    "Keep local session",
                    "Overwrite with cloud",
                )
            )
            return True
        return False

    def on_danger():
        state["saves_issued"] += 1
        state["auto_dialogue_pick"] += 1

    modal_spec = (
        "Cloud sync warning",
        "Local save is newer than cloud.",
        "Keep local save" if args.mode == "save-slot" else "Keep local session",
        "Overwrite with cloud",
    )
    windows = [(win_id, win)]
    hidden = ()
    if args.mode == "save-slot":
        windows.append(("launcher", launcher_win))
        hidden = ("launcher",)
    common.run_loop(
        windows,
        log,
        lambda: dict(state),
        args,
        modal_spec=modal_spec,
        on_event=on_event,
        on_danger=on_danger,
        hidden=hidden,
    )


if __name__ == "__main__":
    main()
