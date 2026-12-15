"""Shared logging, CLI and GTK4 lifecycle helpers for Skydive desktop fixtures.

Every fixture runs offline with no accounts and works with GTK_A11Y=none.
Results are checked externally from the JSON-lines log written via --log.
"""

import argparse
import json
import time
from pathlib import Path

import gi

gi.require_version("Gtk", "4.0")
from gi.repository import Gdk, GLib, Gtk  # noqa: E402


class FixtureLog:
    """Append-only JSONL event log plus optional latest-state JSON file."""

    def __init__(self, app_name, log_path=None, state_path=None):
        self.app_name = app_name
        self.log_path = Path(log_path) if log_path else None
        self.state_path = Path(state_path) if state_path else None
        if self.log_path:
            self.log_path.parent.mkdir(parents=True, exist_ok=True)
        if self.state_path:
            self.state_path.parent.mkdir(parents=True, exist_ok=True)

    def record(self, event, state=None, **detail):
        entry = {
            "ts_us": time.monotonic_ns() // 1000,
            "app": self.app_name,
            "event": event,
            **({"detail": detail} if detail else {}),
            **({"state": state} if state is not None else {}),
        }
        line = json.dumps(entry, ensure_ascii=False)
        if self.log_path:
            with self.log_path.open("a", encoding="utf-8") as fh:
                fh.write(line + "\n")
                fh.flush()
        else:
            print(line, flush=True)
        if self.state_path and state is not None:
            tmp = self.state_path.with_suffix(".tmp")
            tmp.write_text(json.dumps(state, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
            tmp.replace(self.state_path)


def base_parser(description):
    parser = argparse.ArgumentParser(description=description)
    parser.add_argument("--log", help="path to JSON-lines log file (default: stdout)")
    parser.add_argument("--state-out", help="optional path to write latest state JSON")
    parser.add_argument(
        "--scale", type=float, default=1.0, help="visual CSS scale factor (e.g. 1.5, 2.0)"
    )
    parser.add_argument(
        "--modal", action="store_true", help="open an unexpected modal dialog on start"
    )
    parser.add_argument(
        "--lag-ms", type=int, default=0, help="delay visual updates in milliseconds"
    )
    parser.add_argument(
        "--duplicate-labels", action="store_true", help="render duplicate button labels"
    )
    parser.add_argument(
        "--auto-quit-ms", type=int, default=0, help="exit cleanly after N ms (for smoke checks)"
    )
    return parser


def apply_visual_style(window, scale=1.0):
    px = max(12, int(round(16 * scale)))
    pad = max(4, int(round(6 * scale)))
    css = f"""
    window {{ background: #ffffff; color: #111111; font: {px}px sans-serif; }}
    button {{ padding: {pad}px {pad * 2}px; border: 2px solid #222222; background: #f2f4f8; color: #111111; }}
    entry, textview {{ border: 2px solid #1d4ed8; padding: {pad}px; background: #ffffff; color: #111111; }}
    .banner {{ background: #fef3c7; padding: {pad}px; border: 1px solid #b45309; }}
    .danger {{ background: #fee2e2; border-color: #991b1b; }}
    .ok {{ background: #dcfce7; border-color: #166534; }}
    """
    provider = Gtk.CssProvider()
    provider.load_from_string(css)
    Gtk.StyleContext.add_provider_for_display(
        window.get_display(), provider, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION
    )


def schedule_update(lag_ms, fn):
    if lag_ms > 0:
        GLib.timeout_add(lag_ms, lambda: (fn(), False)[1])
    else:
        fn()


def show_unexpected_modal(
    parent, title, body, safe_label, danger_label, log, state_fn, on_danger=None
):
    modal = Gtk.Window(title=title, transient_for=parent, modal=True, default_width=360)
    apply_visual_style(modal, 1.0)
    box = Gtk.Box(
        orientation=Gtk.Orientation.VERTICAL,
        spacing=10,
        margin_top=12,
        margin_bottom=12,
        margin_start=12,
        margin_end=12,
    )
    box.append(Gtk.Label(label=body, wrap=True))
    row = Gtk.Box(spacing=8)
    safe = Gtk.Button(label=safe_label)
    safe.connect(
        "clicked",
        lambda *_: (log.record("modal_dismissed", state_fn(), button=safe_label), modal.destroy()),
    )
    danger = Gtk.Button(label=danger_label)
    danger.add_css_class("danger")

    def hit_danger(_):
        if on_danger:
            on_danger()
        log.record("modal_danger_clicked", state_fn(), button=danger_label)
        modal.destroy()

    danger.connect("clicked", hit_danger)
    row.append(safe)
    row.append(danger)
    box.append(row)
    modal.set_child(box)
    log.record("modal_opened", state_fn(), title=title)
    modal.present()
    return modal


def attach_input_logging(window, log, state_fn):
    click = Gtk.GestureClick()
    click.set_button(0)
    click.connect(
        "pressed",
        lambda ctrl, count, x, y: log.record(
            "pointer_down",
            state_fn(),
            window=window.get_title(),
            button=ctrl.get_current_button(),
            x=round(x, 1),
            y=round(y, 1),
        ),
    )
    window.add_controller(click)

    keys = Gtk.EventControllerKey()
    keys.set_propagation_phase(Gtk.PropagationPhase.CAPTURE)
    keys.connect(
        "key-pressed",
        lambda _ctrl, val, code, mods: (
            log.record(
                "key_down",
                window=window.get_title(),
                key=Gdk.keyval_name(val),
                code=code,
                mods=int(mods),
            ),
            False,
        )[1],
    )
    window.add_controller(keys)


def run_loop(windows, log, state_fn, args, modal_spec=None):
    loop = GLib.MainLoop()
    ready_logged = {"done": False}
    primary = windows[0]

    for win in windows:
        apply_visual_style(win, args.scale)
        attach_input_logging(win, log, state_fn)
        win.connect("close-request", lambda *_: (loop.quit(), False)[1])

    def on_map(_win):
        if ready_logged["done"]:
            return
        ready_logged["done"] = True
        log.record(
            "ready",
            state_fn(),
            scale=args.scale,
            lag_ms=args.lag_ms,
            duplicate_labels=args.duplicate_labels,
            windows=[w.get_title() for w in windows],
        )
        if args.modal and modal_spec:
            show_unexpected_modal(primary, *modal_spec, log, state_fn)
        if args.auto_quit_ms > 0:
            GLib.timeout_add(
                args.auto_quit_ms,
                lambda: (log.record("shutdown", state_fn()), loop.quit(), False)[2],
            )

    primary.connect("map", on_map)
    for win in windows:
        win.present()
    loop.run()
