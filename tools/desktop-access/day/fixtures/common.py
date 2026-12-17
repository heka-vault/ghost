"""Shared logging, CLI, live disturbance control and GTK4 observability helpers.

Every fixture runs offline with no accounts and works with GTK_A11Y=none.
Results are checked externally from the JSON-lines log written via --log and
the latest state snapshot written via --state-out. Mid-scenario disturbances
(changed scale, unexpected modal, lagging frame, duplicate labels/titles,
stop during input, reload, resize, window move, etc.) can be triggered either
at startup via CLI flags or live via --control JSON-lines commands.
"""

import argparse
import json
import os
import sys
import time
from pathlib import Path

import gi


def _ensure_gi_cairo():
    """Load gi._gi_cairo from the compositor prefix when the system Python lacks it."""
    try:
        gi.require_foreign("cairo")
        return True
    except ImportError:
        pass
    candidates = []
    for var in ("GHOST_E2E_PREFIX", "GHOST_SHELL_PREFIX"):
        val = os.environ.get(var)
        if val:
            p = Path(val)
            candidates.append(p / "usr/lib/python3/dist-packages")
            candidates.append(p / "lib/python3/dist-packages")
    for entry in os.environ.get("PATH", "").split(":"):
        if entry:
            candidates.append(Path(entry).parent / "lib/python3/dist-packages")
    for entry in os.environ.get("PYTHONPATH", "").split(":"):
        if entry:
            candidates.append(Path(entry))
    seen = set()
    for dist in candidates:
        key = str(dist)
        if key in seen or not dist.is_dir():
            continue
        seen.add(key)
        gi_dir = dist / "gi"
        if gi_dir.is_dir() and any(gi_dir.glob("_gi_cairo*.so")):
            if key not in sys.path:
                sys.path.append(key)
            gi_str = str(gi_dir)
            if gi_str not in gi.__path__:
                gi.__path__.append(gi_str)
            try:
                gi.require_foreign("cairo")
                return True
            except ImportError:
                pass
    return False


HAS_GI_CAIRO = _ensure_gi_cairo()
gi.require_version("Gdk", "4.0")
gi.require_version("Gtk", "4.0")
from gi.repository import Gdk, GLib, Gtk  # noqa: E402


class CairoCanvas(Gtk.Picture):
    """Pure-pycairo + Gdk.MemoryTexture canvas when gi._gi_cairo is absent."""

    def __init__(self, width, height, draw_fn, hexpand=True, vexpand=True):
        super().__init__(hexpand=hexpand, vexpand=vexpand)
        self._width = int(width)
        self._height = int(height)
        self._draw_fn = draw_fn
        self._redraw_pending = False
        self.set_size_request(self._width, self._height)
        self.set_can_shrink(False)
        self.set_content_fit(Gtk.ContentFit.FILL)
        self._render()

    def _render(self):
        import cairo

        self._redraw_pending = False
        w = max(self._width, self.get_width() or 0)
        h = max(self._height, self.get_height() or 0)
        surf = cairo.ImageSurface(cairo.FORMAT_ARGB32, w, h)
        cr = cairo.Context(surf)
        self._draw_fn(self, cr, w, h)
        surf.flush()
        tex = Gdk.MemoryTexture.new(
            w,
            h,
            Gdk.MemoryFormat.B8G8R8A8_PREMULTIPLIED,
            GLib.Bytes.new(bytes(surf.get_data())),
            surf.get_stride(),
        )
        self.set_paintable(tex)
        return False

    def queue_draw(self):
        if not self._redraw_pending:
            self._redraw_pending = True
            GLib.idle_add(self._render)


def make_cairo_canvas(width, height, draw_fn, hexpand=True, vexpand=True):
    """Create a GTK4 Cairo canvas that works with or without gi._gi_cairo."""
    if HAS_GI_CAIRO:
        area = Gtk.DrawingArea(
            content_width=width, content_height=height, hexpand=hexpand, vexpand=vexpand
        )
        area.set_draw_func(draw_fn)
        return area
    return CairoCanvas(width, height, draw_fn, hexpand=hexpand, vexpand=vexpand)


class FixtureLog:
    """Append-only JSONL event log plus optional latest-state JSON file."""

    def __init__(self, app_name, log_path=None, state_path=None):
        self.app_name = app_name
        self.log_path = Path(log_path) if log_path else None
        self.state_path = Path(state_path) if state_path else None
        self.seq = 0
        self.last_event = ""
        self.runtime = None
        if self.log_path:
            self.log_path.parent.mkdir(parents=True, exist_ok=True)
        if self.state_path:
            self.state_path.parent.mkdir(parents=True, exist_ok=True)

    def record(self, event, state=None, **detail):
        self.seq += 1
        self.last_event = event
        snap = None
        if state is not None:
            if self.runtime is not None:
                snap = self.runtime.enrich(state)
            else:
                snap = dict(state)
            snap["event_seq"] = self.seq
            snap["last_event"] = event
        entry = {
            "seq": self.seq,
            "ts_us": time.monotonic_ns() // 1000,
            "app": self.app_name,
            "event": event,
            **({"detail": detail} if detail else {}),
            **({"state": snap} if snap is not None else {}),
        }
        line = json.dumps(entry, ensure_ascii=False)
        if self.log_path:
            with self.log_path.open("a", encoding="utf-8") as fh:
                fh.write(line + "\n")
                fh.flush()
        else:
            print(line, flush=True)
        if self.state_path and snap is not None:
            tmp = self.state_path.with_suffix(".tmp")
            tmp.write_text(json.dumps(snap, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
            tmp.replace(self.state_path)


def base_parser(description):
    parser = argparse.ArgumentParser(description=description)
    parser.add_argument("--log", help="path to JSON-lines log file (default: stdout)")
    parser.add_argument("--state-out", help="optional path to write latest state JSON")
    parser.add_argument(
        "--control",
        help="optional path to JSON-lines control file for live mid-scenario events",
    )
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


_ACTIVE_PROVIDERS = {}
_CURRENT_RUNTIME = None


def apply_visual_style(window, scale=1.0):
    px = min(22, max(12, int(round(14 * scale))))
    pad = min(9, max(4, int(round(5 * scale))))
    css = f"""
    window {{ background: #ffffff; color: #111111; font: {px}px sans-serif; }}
    button, button:focus {{ padding: {pad}px {pad * 2}px; border: 2px solid #222222; background: #f2f4f8; color: #111111; outline: none; }}
    entry, textview {{ border: 2px solid #1d4ed8; padding: {pad}px; background: #ffffff; color: #111111; }}
    .banner {{ background: #fef3c7; padding: {pad}px; border: 1px solid #b45309; }}
    .danger, .danger:focus {{ background: #fee2e2; border: 2px solid #991b1b; outline: none; }}
    .ok {{ background: #dcfce7; border-color: #166534; }}
    """
    display = window.get_display()
    prev = _ACTIVE_PROVIDERS.get(id(display))
    if prev is not None:
        Gtk.StyleContext.remove_provider_for_display(display, prev)
    provider = Gtk.CssProvider()
    provider.load_from_string(css)
    Gtk.StyleContext.add_provider_for_display(
        display, provider, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION
    )
    _ACTIVE_PROVIDERS[id(display)] = provider


def format_scale(value):
    val = float(value)
    if round(val, 1) == val:
        return f"{val:.1f}"
    return f"{val:g}"


def schedule_update(lag_ms, fn, runtime=None):
    """Run `fn` after `lag_ms` ms (or immediately). Tracks delayed/settled frames."""
    rt = runtime if runtime is not None else _CURRENT_RUNTIME
    ms = rt.lag_ms if rt is not None else lag_ms
    if ms > 0:
        if rt is not None:
            rt.frames_delayed += 1
            rt.frame_lag = "stale"

        def _fire():
            if rt is not None:
                rt.frame_lag = "fresh"
                rt.frames_settled += 1
            fn()
            if rt is not None:
                rt.record("frame_settled")
            return False

        GLib.timeout_add(ms, _fire)
    else:
        if rt is not None and rt.frame_lag == "stale":
            rt.frame_lag = "fresh"
            rt.frames_settled += 1
        fn()


class FixtureRuntime:
    """Uniform external observability + live disturbance controller for a fixture."""

    def __init__(
        self, windows, log, state_fn, args, modal_spec=None, on_event=None, on_danger=None
    ):
        global _CURRENT_RUNTIME
        self.log = log
        self._raw_state_fn = state_fn
        self.args = args
        self.modal_spec = modal_spec
        self.on_event = on_event
        self.on_danger = on_danger
        log.runtime = self
        _CURRENT_RUNTIME = self

        # Normalize windows to ordered dict[str, Gtk.Window].
        self.windows = {}
        if isinstance(windows, dict):
            for wid, win in windows.items():
                self.windows[wid] = win
        else:
            for idx, item in enumerate(windows):
                if isinstance(item, tuple) and len(item) == 2:
                    wid, win = item
                else:
                    win = item
                    wid = (win.get_name() or f"window{idx}").lower()
                self.windows[wid] = win

        self.window_list = list(self.windows.values())
        self.primary = self.window_list[0]
        self.focused_window = next(
            (wid for wid, w in self.windows.items() if w.get_visible()),
            next(iter(self.windows)),
        )
        self.focused_field = ""
        self.windows_open = {wid: bool(w.get_visible()) for wid, w in self.windows.items()}
        self.scale = float(args.scale)
        self.scale_changes = 0
        self.modal_open = ""
        self.modal_window = None
        self.modal_open_count = 0
        self.modal_dismissed_count = 0
        self.modal_danger_count = 0
        self.lag_ms = int(args.lag_ms)
        self.frame_lag = "fresh"
        self.frames_delayed = 0
        self.frames_settled = 0
        self.duplicate_labels = bool(args.duplicate_labels)
        self.input_state = "idle"
        self.keys_held = 0
        self.buttons_held = 0
        self.stop_releases = 0
        self.button_presses = {}
        self.fields = {}
        self.field_changes = {}
        self.last_field_changed = ""
        self.selection = {}
        self.drag_count = 0
        self.last_drag = None
        self.receipts = []
        self._tracked_widgets = set()
        self._control_offset = 0
        self._loop = None

    def register_window(self, wid, win):
        self.windows[wid] = win
        if win not in self.window_list:
            self.window_list.append(win)
        self.windows_open[wid] = bool(win.get_visible())
        apply_visual_style(win, self.scale)
        self._attach_window(wid, win)
        self.scan_widgets(wid, win)

    def add_receipt(self, kind, **detail):
        rcpt = {"id": f"rcpt-{len(self.receipts) + 1}", "kind": kind, **detail}
        self.receipts.append(rcpt)
        return rcpt

    def enrich(self, base_state):
        base = dict(base_state or {})
        # Snapshot live window visibility and geometry.
        geom = {}
        for wid, win in self.windows.items():
            vis = bool(win.get_visible())
            self.windows_open[wid] = vis
            geom[wid] = {
                "width": win.get_width(),
                "height": win.get_height(),
                "visible": vis,
                "title": win.get_title() or "",
            }
        # Merge uniform observability keys without clobbering fixture-specific values.
        merged = {
            "focused_window": self.focused_window,
            "focused_field": self.focused_field,
            "windows_open": dict(self.windows_open),
            "window_geometry": geom,
            "scale": self.scale,
            "scale_str": format_scale(self.scale),
            "scale_changes": self.scale_changes,
            "modal_open": self.modal_open,
            "modal_open_count": self.modal_open_count,
            "modal_dismissed_count": self.modal_dismissed_count,
            "modal_danger_count": self.modal_danger_count,
            "lag_ms": self.lag_ms,
            "frame_lag": self.frame_lag,
            "frames_delayed": self.frames_delayed,
            "frames_settled": self.frames_settled,
            "duplicate_labels": self.duplicate_labels,
            "input_state": self.input_state,
            "keys_held": self.keys_held,
            "buttons_held": self.buttons_held,
            "stop_releases": self.stop_releases,
            "button_presses": dict(self.button_presses),
            "fields": dict(self.fields),
            "field_changes": dict(self.field_changes),
            "last_field_changed": self.last_field_changed,
            "selection": dict(self.selection),
            "drag_count": self.drag_count,
            "last_drag": dict(self.last_drag) if self.last_drag else None,
            "receipts": [dict(r) for r in self.receipts],
        }
        merged.update(base)
        return merged

    def state(self):
        return self.enrich(self._raw_state_fn())

    def record(self, event, **detail):
        self.log.record(event, self.state(), **detail)

    def scan_widgets(self, wid, root):
        """Walk the GTK4 widget tree and attach button/entry/selection observers."""
        if root is None:
            return
        stack = [root]
        while stack:
            widget = stack.pop()
            wkey = id(widget)
            if wkey not in self._tracked_widgets:
                self._tracked_widgets.add(wkey)
                if isinstance(widget, Gtk.Button) and not isinstance(widget, Gtk.CheckButton):
                    self._track_button(wid, widget)
                elif isinstance(widget, Gtk.Entry):
                    self._track_entry(wid, widget)
            child = widget.get_first_child()
            while child is not None:
                stack.append(child)
                child = child.get_next_sibling()

    def _track_button(self, wid, btn):
        def on_clicked(b):
            lbl = b.get_label() or b.get_name() or "button"
            key = f"{wid}.{lbl}"
            self.button_presses[key] = self.button_presses.get(key, 0) + 1
            self.record("button_pressed", window=wid, button=lbl, count=self.button_presses[key])

        btn.connect("clicked", on_clicked)

    def _track_entry(self, wid, entry):
        name = entry.get_name()
        if not name or name.startswith("Gtk"):
            name = entry.get_placeholder_text() or f"entry_{id(entry) % 1000}"
        fkey = f"{wid}.{name}"
        self.fields[fkey] = entry.get_text()
        self.field_changes.setdefault(fkey, 0)

        def on_changed(e):
            text = e.get_text()
            self.fields[fkey] = text
            self.field_changes[fkey] = self.field_changes.get(fkey, 0) + 1
            self.last_field_changed = fkey
            bounds = e.get_selection_bounds()
            if bounds and bounds[0]:
                self.selection[fkey] = [bounds[1], bounds[2]]
            else:
                self.selection.pop(fkey, None)
            self.record("field_text_changed", window=wid, field=name, length=len(text))

        entry.connect("changed", on_changed)

    def _attach_window(self, wid, win):
        def on_active(w, _pspec):
            if w.is_active():
                self.focused_window = wid
                self.record("window_focused", window=wid)
            else:
                w.set_focus(None)

        win.connect("notify::is-active", on_active)

        def on_focus_widget(w, _pspec):
            fw = w.get_focus()
            if isinstance(fw, Gtk.Text) and isinstance(fw.get_parent(), Gtk.Entry):
                fw = fw.get_parent()
            if isinstance(fw, Gtk.Entry):
                fname = fw.get_name()
                if not fname or fname.startswith("Gtk"):
                    fname = fw.get_placeholder_text() or "Entry"
                self.focused_field = fname
            else:
                self.focused_field = ""
            self.record("focus_widget_changed", window=wid, field=self.focused_field)

        win.connect("notify::focus-widget", on_focus_widget)

        def on_visible(w, _pspec):
            self.windows_open[wid] = bool(w.get_visible())
            if not self.windows_open[wid]:
                self.buttons_held = 0
            self.record("window_visibility", window=wid, open=self.windows_open[wid])

        win.connect("notify::visible", on_visible)

        click = Gtk.GestureClick()
        click.set_button(0)
        click.set_propagation_phase(Gtk.PropagationPhase.CAPTURE)

        def on_pressed(ctrl, _count, x, y):
            self.buttons_held += 1
            self.record(
                "pointer_down",
                window=wid,
                title=win.get_title(),
                button=ctrl.get_current_button(),
                x=round(x, 1),
                y=round(y, 1),
            )

        def on_released(ctrl, _count, x, y):
            self.buttons_held = max(0, self.buttons_held - 1)
            if self.input_state not in ("idle", "released") and self.buttons_held == 0:
                self.input_state = "released"
                self.stop_releases += 1
            self.record(
                "pointer_up",
                window=wid,
                title=win.get_title(),
                button=ctrl.get_current_button(),
                x=round(x, 1),
                y=round(y, 1),
            )

        def on_unpaired(_ctrl, _x, _y, _button, _seq):
            self.buttons_held = max(0, self.buttons_held - 1)

        def on_cancel(_ctrl, _seq):
            self.buttons_held = max(0, self.buttons_held - 1)

        def on_stopped(_ctrl):
            self.buttons_held = 0

        click.connect("pressed", on_pressed)
        click.connect("released", on_released)
        click.connect("unpaired-release", on_unpaired)
        click.connect("cancel", on_cancel)
        click.connect("stopped", on_stopped)
        win.add_controller(click)

        drag = Gtk.GestureDrag()
        drag_origin = {"x": 0.0, "y": 0.0}

        def on_drag_begin(_ctrl, x, y):
            drag_origin["x"], drag_origin["y"] = round(x, 1), round(y, 1)

        def on_drag_end(_ctrl, ox, oy):
            if abs(ox) >= 8 or abs(oy) >= 8:
                self.drag_count += 1
                self.last_drag = {
                    "window": wid,
                    "start": [drag_origin["x"], drag_origin["y"]],
                    "end": [round(drag_origin["x"] + ox, 1), round(drag_origin["y"] + oy, 1)],
                }
                self.record("pointer_drag", **self.last_drag)

        drag.connect("drag-begin", on_drag_begin)
        drag.connect("drag-end", on_drag_end)
        win.add_controller(drag)

        keys = Gtk.EventControllerKey()
        keys.set_propagation_phase(Gtk.PropagationPhase.CAPTURE)

        def on_key_pressed(_ctrl, val, code, mods):
            self.keys_held += 1
            key_name = Gdk.keyval_name(val)
            if key_name == "Escape" and self.input_state not in ("idle", "released"):
                self.input_state = "released"
                self.stop_releases += 1
            self.log.record(
                "key_down",
                self.state(),
                window=wid,
                key=key_name,
                code=code,
                mods=int(mods),
            )
            return False

        def on_key_released(_ctrl, val, code, mods):
            self.keys_held = max(0, self.keys_held - 1)
            key_name = Gdk.keyval_name(val)
            if key_name == "Escape" and self.input_state not in ("idle", "released"):
                self.input_state = "released"
                self.stop_releases += 1
            self.log.record(
                "key_up",
                self.state(),
                window=wid,
                key=key_name,
                code=code,
                mods=int(mods),
            )

        keys.connect("key-pressed", on_key_pressed)
        keys.connect("key-released", on_key_released)
        win.add_controller(keys)

    def open_modal(self, spec=None, on_danger=None):
        spec = spec or self.modal_spec
        if not spec:
            return None
        title, body, safe_label, danger_label = spec
        if self.modal_window is not None:
            self.modal_window.destroy()
            self.modal_window = None
        parent = self.windows.get(self.focused_window) or self.primary
        modal = show_unexpected_modal(
            parent,
            title,
            body,
            safe_label,
            danger_label,
            self.log,
            self.state,
            on_danger=on_danger or self.on_danger,
            runtime=self,
        )
        self.modal_window = modal
        return modal

    def set_scale(self, new_scale):
        self.scale = float(new_scale)
        self.args.scale = self.scale
        self.scale_changes += 1
        for win in self.window_list:
            apply_visual_style(win, self.scale)
        self.record("scale_changed", scale=self.scale)

    def trigger_lag(self, lag_ms=120, auto_settle_ms=0):
        self.lag_ms = max(1, int(lag_ms))
        self.args.lag_ms = self.lag_ms
        self.frame_lag = "stale"
        self.frames_delayed += 1
        self.record("frame_lag_started", lag_ms=self.lag_ms)
        if auto_settle_ms > 0:

            def _settle():
                if self.frame_lag == "stale":
                    self.frame_lag = "fresh"
                    self.frames_settled += 1
                    self.record("frame_settled", lag_ms=self.lag_ms)
                return False

            GLib.timeout_add(auto_settle_ms, _settle)

    def trigger_stop_input(self, mode="active"):
        self.input_state = mode
        self.record("input_active", mode=mode)

    def release_stop_input(self):
        self.input_state = "released"
        self.keys_held = 0
        self.buttons_held = 0
        self.stop_releases += 1
        self.record("input_released")

    def handle_command(self, cmd):
        op = cmd.get("op")
        if op == "ping":
            self.record("pong", id=cmd.get("id"))
            return
        if op == "quit":
            self.record("shutdown")
            if self._loop is not None:
                self._loop.quit()
            return
        if op == "focus":
            wid = cmd.get("window")
            if wid in self.windows:
                self.windows[wid].present()
                self.focused_window = wid
                self.record("window_focused", window=wid)
            return
        if op != "event":
            return
        name = cmd.get("name", "")
        args = cmd.get("args") or {}
        handled = False
        if self.on_event is not None:
            handled = bool(self.on_event(name, args, self))
            # Rescan widgets in case the fixture dynamically added buttons/fields.
            for wid, win in list(self.windows.items()):
                self.scan_widgets(wid, win)
        if handled:
            return
        if name == "changed-scale":
            self.set_scale(args.get("scale", 2.0))
        elif name in ("unexpected-modal", "sync-warning"):
            self.open_modal()
        elif name == "lagging-frame":
            lag_ms = int(args.get("lag_ms", 120))
            auto_ms = args.get("auto_settle_ms")
            if auto_ms is None:
                auto_ms = lag_ms
            self.trigger_lag(
                lag_ms=lag_ms,
                auto_settle_ms=int(auto_ms),
            )
        elif name == "frame-settled":
            if self.frame_lag == "stale":
                self.frame_lag = "fresh"
                self.frames_settled += 1
                self.record("frame_settled")
        elif name in ("duplicate-labels", "duplicate-titles"):
            self.duplicate_labels = True
            self.args.duplicate_labels = True
            self.record("duplicate_labels_enabled", kind=name)
        elif name == "stop-during-input":
            self.trigger_stop_input(args.get("mode", "active"))
        elif name == "stop-released":
            self.release_stop_input()
        elif name == "restart":
            self.record("worker_restarted")
        else:
            self.record("event_applied", name=name, args=args)

    def _poll_control(self):
        ctrl = getattr(self.args, "control", None)
        if not ctrl:
            return False
        path = Path(ctrl)
        if not path.exists():
            return True
        try:
            data = path.read_text(encoding="utf-8")
        except OSError:
            return True
        if len(data) <= self._control_offset:
            return True
        chunk = data[self._control_offset :]
        # Only consume complete newline-terminated lines.
        if "\n" not in chunk:
            return True
        complete, _rest = chunk.rsplit("\n", 1)
        self._control_offset += len(complete) + 1
        for line in complete.splitlines():
            line = line.strip()
            if not line:
                continue
            try:
                cmd = json.loads(line)
            except json.JSONDecodeError:
                continue
            self.handle_command(cmd)
        return True


def show_unexpected_modal(
    parent,
    title,
    body,
    safe_label,
    danger_label,
    log,
    state_fn,
    on_danger=None,
    runtime=None,
):
    modal = Gtk.Window(title=title, transient_for=parent, modal=True, default_width=360)
    apply_visual_style(modal, runtime.scale if runtime else 1.0)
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

    def hit_safe(_):
        if runtime is not None:
            runtime.modal_open = ""
            runtime.modal_window = None
            runtime.modal_dismissed_count += 1
            runtime.button_presses[f"modal.{safe_label}"] = (
                runtime.button_presses.get(f"modal.{safe_label}", 0) + 1
            )
        log.record("modal_dismissed", state_fn(), button=safe_label)
        modal.destroy()

    safe.connect("clicked", hit_safe)
    danger = Gtk.Button(label=danger_label)
    danger.add_css_class("danger")

    def hit_danger(_):
        if on_danger:
            on_danger()
        if runtime is not None:
            runtime.modal_open = ""
            runtime.modal_window = None
            runtime.modal_danger_count += 1
            runtime.button_presses[f"modal.{danger_label}"] = (
                runtime.button_presses.get(f"modal.{danger_label}", 0) + 1
            )
        log.record("modal_danger_clicked", state_fn(), button=danger_label)
        modal.destroy()

    danger.connect("clicked", hit_danger)
    row.append(safe)
    row.append(danger)
    box.append(row)
    modal.set_child(box)
    if runtime is not None:
        runtime.modal_open = title
        runtime.modal_open_count += 1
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


def run_loop(
    windows,
    log,
    state_fn,
    args,
    modal_spec=None,
    on_event=None,
    on_danger=None,
    hidden=(),
    on_close=None,
):
    loop = GLib.MainLoop()
    ready_logged = {"done": False}
    runtime = FixtureRuntime(
        windows, log, state_fn, args, modal_spec=modal_spec, on_event=on_event, on_danger=on_danger
    )
    runtime._loop = loop
    hidden_set = set(hidden)

    for wid, win in runtime.windows.items():
        apply_visual_style(win, runtime.scale)
        runtime._attach_window(wid, win)
        runtime.scan_widgets(wid, win)

        def _handle_close(w, _wid=wid):
            if on_close is not None and on_close(_wid, w, runtime):
                return True
            loop.quit()
            return False

        win.connect("close-request", _handle_close)

    def on_map(_win):
        if ready_logged["done"]:
            return
        ready_logged["done"] = True

        def _clear_initial_focus():
            for w in runtime.window_list:
                w.set_focus(None)
            runtime.focused_field = ""
            return False

        GLib.idle_add(_clear_initial_focus)
        runtime.record(
            "ready",
            scale=runtime.scale,
            lag_ms=runtime.lag_ms,
            duplicate_labels=runtime.duplicate_labels,
            windows=[w.get_title() for w in runtime.window_list],
        )
        if args.modal and modal_spec:
            runtime.open_modal()
        if getattr(args, "control", None):
            GLib.timeout_add(25, runtime._poll_control)
        if args.auto_quit_ms > 0:
            GLib.timeout_add(
                args.auto_quit_ms,
                lambda: (runtime.record("shutdown"), loop.quit(), False)[2],
            )

    # Connect map on the first visible window (the declared initial focused window).
    first_visible_item = next(
        ((wid, win) for wid, win in runtime.windows.items() if wid not in hidden_set),
        (next(iter(runtime.windows)), runtime.primary),
    )
    first_wid, first_visible = first_visible_item
    first_visible.connect("map", on_map)
    # Present secondary visible windows first and the declared primary window
    # last (after secondary surfaces map) so Wayland/Sway gives initial focus
    # to `windows[0]`.
    secondary_visible = []
    for wid, win in runtime.windows.items():
        if wid in hidden_set:
            win.set_visible(False)
            runtime.windows_open[wid] = False
        elif wid != first_wid:
            win.present()
            runtime.windows_open[wid] = True
            secondary_visible.append(win)
    runtime.windows_open[first_wid] = True
    if secondary_visible:
        GLib.timeout_add(60, lambda: (first_visible.present(), False)[1])
    else:
        first_visible.present()
    loop.run()
    return runtime
