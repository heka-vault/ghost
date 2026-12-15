#!/usr/bin/python3 -IB
"""Synthetic fields only. Launch one private bus, display and HOME per case."""

import os
import subprocess
import sys
import time
from pathlib import Path
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from smoke import lab_environment, stop_session  # noqa: E402


def launch(case):
    with TemporaryDirectory(prefix="ghost-entry-", dir="/tmp") as home:
        env = lab_environment(home)
        services = Path(home) / ".local/share/dbus-1/services"
        services.mkdir(parents=True)
        (services / "org.freedesktop.portal.Desktop.service").write_text(
            "[D-BUS Service]\nName=org.freedesktop.portal.Desktop\nExec=/bin/false\n"
        )
        env.update(
            ACCESSIBILITY_ENABLED="1",
            GTK_A11Y="atspi",
            LAB_A11Y="env",
            LAB_CHROME=os.getenv("CHROME", "/opt/google/chrome/chrome"),
            LAB_ELECTRON=os.getenv("ELECTRON", ""),
            GDK_BACKEND="wayland",
            GDK_DEBUG="no-portals",
            GSK_RENDERER="cairo",
        )
        if case.endswith("-screen"):
            env.pop("ACCESSIBILITY_ENABLED")
            env.update(GTK_A11Y="none", LAB_A11Y="none")
        if case.endswith("-ibus"):
            env["GTK_IM_MODULE"] = "ibus"
        if case.startswith("electron-x"):
            exe = Path(env["LAB_ELECTRON"]).resolve(strict=True)
            wrapper = Path(home) / "x"
            wrapper.write_text('#!/bin/sh\nexec "$BINARY" "$@" --ozone-platform=x11\n')
            wrapper.chmod(0o700)
            env.update(BINARY=str(exe), LAB_ELECTRON=str(wrapper))
        args = [
            "dbus-run-session",
            "--",
            "sh",
            "-c",
            "pipewire 2>pw.log & while [ ! -S pipewire-0 ]; do sleep .02; done; "
            'wireplumber -p policy 2>wp.log & exec "$@"',
            "lab",
            "mutter",
            "--wayland",
            "--headless",
            "--virtual-monitor",
            "1280x720",
            "--wayland-display",
            "ghost-lab",
            "--",
            "/usr/bin/python3",
            "-IB",
            str(HERE / "probe.py"),
            "child",
            case,
        ]
        with (Path(home) / "log").open("w") as log:
            p = subprocess.Popen(args, cwd=home, env=env, start_new_session=True, stderr=log)
        try:
            if p.wait(timeout=45) or not (Path(home) / "done").exists():
                raise RuntimeError((Path(home) / "log").read_text()[-2200:])
        finally:
            stop_session(p)


def pump(seconds=0.22):
    from gi.repository import GLib

    end = time.monotonic() + seconds
    while time.monotonic() < end:
        while GLib.MainContext.default().iteration(False):
            pass
        time.sleep(0.005)


def child(case):
    if not (
        Path.cwd() == Path.home() == Path(os.environ["XDG_RUNTIME_DIR"])
        and Path.cwd().name.startswith("ghost-entry-")
        and os.environ["WAYLAND_DISPLAY"] == "ghost-lab"
    ):
        raise RuntimeError("private lab required")
    import gi
    from electron import App, Chrome
    from gi.repository import Gio, GLib

    print(case, flush=True)
    bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
    rd = "org.gnome.Mutter.RemoteDesktop"

    def call(path, interface, method, args=None):
        return bus.call_sync(rd, path, interface, method, args, None, 0, 2000, None).unpack()

    (session,) = call("/org/gnome/Mutter/RemoteDesktop", rd, "CreateSession")

    def action(method, args=None):
        return call(session, rd + ".Session", method, args)

    action("Start")
    if not case.endswith(("-ibus", "-screen")):
        action("EnableClipboard", GLib.Variant("(a{sv})", ({},)))

    def key(k, down):
        if case.endswith("-codes-screen"):
            # Linux evdev codes for the lab's fixed US layout.
            codes = {0xFFE1: 42, 0xFFE3: 29, 0xFF51: 105, 0xFF53: 106, 0xFF08: 14, 32: 57}
            for start, row in [
                (2, "1234567890"),
                (16, "qwertyuiop"),
                (30, "asdfghjkl"),
                (44, "zxcvbnm"),
            ]:
                codes.update({ord(c): start + i for i, c in enumerate(row)})
            action("NotifyKeyboardKeycode", GLib.Variant("(ub)", (codes[k], down)))
        else:
            action("NotifyKeyboardKeysym", GLib.Variant("(ub)", (k, down)))

    def type_keys(*keys, mods=()):
        for k in mods:
            key(k, True)
            time.sleep(0.015)
        for k in keys:
            key(k, True)
            time.sleep(0.015)
            key(k, False)
            time.sleep(0.015)
        for k in reversed(mods):
            key(k, False)
            time.sleep(0.015)
        pump()

    visual = case.endswith("-screen")
    mode = os.environ["LAB_A11Y"]
    ime = case.endswith("-ibus")
    sys.path.insert(0, str(HERE))
    if ime:
        os.environ["IBUS_ADDRESS"] = "unix:path=" + os.getcwd() + "/ibus-sock"
        subprocess.Popen(
            [
                "ibus-daemon",
                "--address=" + os.environ["IBUS_ADDRESS"],
                "--panel=disable",
                "--config=disable",
                "--emoji-extension=disable",
            ]
        )
        pump(1.3)
        import engine

        restore = engine.register(pump)
    if not visual:
        gi.require_version("Atspi", "2.0")
        from gi.repository import Atspi as A

        desktop = A.get_desktop(0)
    if case.startswith("gtk"):
        gi.require_version("Gtk", "4.0")
        gi.require_version("Gdk", "4.0")
        gi.require_version("GdkWayland", "4.0")
        from gi.repository import Gdk, GdkWayland, Gtk

        Gtk.init()
        for protocol in [
            "zwp_input_method_manager_v2",
            "zwp_text_input_manager_v3",
            "zwp_virtual_keyboard_manager_v1",
        ]:
            print(
                protocol,
                GdkWayland.WaylandDisplay.query_registry(Gdk.Display.get_default(), protocol),
            )
        gtk = subprocess.Popen(["/usr/bin/python3", "-IB", str(HERE / "gtk.py")])
        pid = gtk.pid
    else:
        app = (Chrome if case.startswith("chrome") else App)(mode)
        print(app.ready, flush=True)
        app.eval('plain.value="A🙂東old!"; plain.focus(); plain.setSelectionRange(3,3)')
        pid = app.child.pid
    type_keys(0xFFE1)  # warm virtual keyboard on this disposable display
    if visual:
        from screen import capture

        if not case.startswith("gtk"):
            app.eval(
                'plain.style.cssText="resize:none;position:fixed;z-index:100;top:30px;'
                "left:25px;border:5px solid cyan;font:26px monospace;background:white;"
                'color:black;width:540px;height:44px;padding:4px";'
                'plain.value="Meet on Tuesday";plain.focus();plain.setSelectionRange(15,15)'
            )
        read, stop = capture(bus, pump, 4 if case.startswith("gtk") else 2)

        def observe(expected, position=None):
            if position is None:
                position = len(expected)
            result = read()
            if case.startswith("gtk"):
                caret, value = Path("oracle").read_text().split("\n", 1)
                oracle = [value, int(caret)]
            else:
                oracle = app.eval("[plain.value,plain.selectionEnd]")
            print("frame", result, "oracle", oracle, flush=True)
            if not result or not result[3] or (result[0], result[2]) != (expected, position):
                print("uncertain")
                return False
            return True

        # Stop on the first uncertain observation, even in a lab.
        def correct():
            # Reproduce History's insertion before the destructive step.
            original = "Meet on Tuesday"
            if not observe(original):
                return
            type_keys(*map(ord, "friday"))
            if not observe(original + "friday"):
                return
            type_keys(*([0xFF51] * 6))
            if not observe(original + "friday", 15):
                return
            for i in range(14, 7, -1):
                type_keys(0xFF08)
                if not observe(original[:i] + "friday", i):
                    return
            type_keys(*([0xFF53] * 6))
            observe("Meet on friday")

        if "-guarded-" in case:
            correct()
        elif observe("Meet on Tuesday"):
            type_keys(*map(ord, " morning"))
            if observe("Meet on Tuesday morning"):
                type_keys(*([0xFF51] * 7), mods=(0xFFE1,))
                type_keys(*map(ord, "friday"))
                if observe("Meet on Tuesday friday"):
                    type_keys(ord("u"), mods=(0xFFE3, 0xFFE1))
                    type_keys(*map(ord, "1f642 "))
                    observe("Meet on Tuesday friday🙂")
        stop()
        (gtk if case.startswith("gtk") else app.child).terminate()
        action("Stop")
        Path("done").touch()
        return

    def walk(n):
        yield n
        for i in range(n.get_child_count()):
            if c := n.get_child_at_index(i):
                yield from walk(c)

    def find(password=False):
        for _ in range(15):
            pump(0.12)
            for i in range(desktop.get_child_count()):
                root = desktop.get_child_at_index(i)
                if not root or root.get_process_id() != pid:
                    continue
                for n in walk(root):
                    n.get_interfaces()
                    n.get_attributes()

                    if password:
                        if n.get_role() == A.Role.PASSWORD_TEXT:
                            return n
                    elif n.get_name() == "Plain note" or (
                        case.startswith("gtk") and n.get_role() == A.Role.TEXT
                    ):
                        return n
        raise RuntimeError("missing field")

    field = find()
    T = A.Text

    def state(label):
        pump()
        selected = [T.get_selection(field, i) for i in range(T.get_n_selections(field))]
        print(
            label,
            T.get_text(field, 0, -1),
            T.get_character_count(field),
            T.get_caret_offset(field),
            [(r.start_offset, r.end_offset) for r in selected],
            None
            if case.startswith("gtk")
            else app.eval(
                "[plain.value,plain.selectionStart,plain.selectionEnd,document.hasFocus()]"
            ),
            flush=True,
        )

    print(field.get_interfaces(), [s.value_nick for s in field.get_state_set().get_states()])
    state("start")
    print("caret", T.set_caret_offset(field, 3))
    state("at3")
    if ime:
        engine.test(state, lambda: type_keys(0xFF09))
        if not case.startswith("gtk"):
            app.eval("plain.focus()")
            type_keys(ord("z"), mods=(0xFFE3,))
            state("native undo")
        restore()
        action("Stop")
        Path("done").touch()
        return
    print("select", T.add_selection(field, 3, 6))
    state("selected")
    type_keys(*map(ord, "new"))
    state("ascii")
    type_keys(233, 0x10000E9, 0x1006771, 0x101F642)
    state("unicode")
    ctrl = 0xFFE3
    type_keys(ord("u"), mods=(ctrl, 0xFFE1))
    type_keys(*map(ord, "6771 "))
    state("hex")

    def transfer(*args):
        mime, serial = args[5].unpack()
        print("transfer", mime, serial)
        reply, fds = bus.call_with_unix_fd_list_sync(
            rd,
            session,
            rd + ".Session",
            "SelectionWrite",
            GLib.Variant("(u)", (serial,)),
            None,
            0,
            2000,
            None,
            None,
        )
        with os.fdopen(fds.get(reply.unpack()[0]), "wb") as pipe:
            pipe.write(payload.encode())
        action("SelectionWriteDone", GLib.Variant("(ub)", (serial, True)))

    bus.signal_subscribe(rd, rd + ".Session", "SelectionTransfer", session, None, 0, transfer)

    def offer():
        action(
            "SetSelection",
            GLib.Variant(
                "(a{sv})",
                ({"mime-types": GLib.Variant("as", ["text/plain;charset=utf-8", "text/plain"])},),
            ),
        )
        pump()

    payload = "old clipboard"
    offer()
    payload = "日本🙂"
    offer()
    type_keys(ord("v"), mods=(ctrl,))
    state("paste")
    payload = "old clipboard"
    offer()
    type_keys(ord("z"), mods=(ctrl,))
    state("undo")
    if not case.startswith("gtk"):
        app.eval('plain.select();document.execCommand("insertText",false,"字🙂")')
        state("extension primitive")
        import json
        import re

        form = (HERE.parent / "web/form.html").read_text()
        password = re.search(r'<input id="account-pin"[^>]*>', form).group()
        app.eval(
            'document.body.insertAdjacentHTML("beforeend",'
            + json.dumps(password)
            + ');document.getElementById("account-pin").focus()'
        )
        print("refuse", find(True).get_role_name())
        app.eval("lab.focusComposer(15)")
        type_keys(*map(ord, "friday"))
        print("rich intermediate", app.eval("lab.state().text"))
        type_keys(*([0xFF51] * 6))
        type_keys(*([0xFF08] * 7))
        print("rich final", app.eval("[lab.state().text,lab.state().requests.length]"))
        app.child.terminate()
    else:
        gtk.terminate()
    action("Stop")
    Path("done").touch()


if __name__ == "__main__":
    if sys.argv[1:2] == ["child"]:
        child(sys.argv[2])
    else:
        for case in sys.argv[1:] or ["chrome", "electron", "electron-x", "gtk"]:
            launch(case)
