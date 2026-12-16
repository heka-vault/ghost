"""Disposable two-output fixtures. Run with /usr/bin/python3 -IB lab.py PREFIX STACK."""

import ctypes
import json
import math
import os
import subprocess as sp
import sys
import time
from pathlib import Path
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from smoke import lab_environment, stop_session  # noqa: E402


def launch(prefix, kind):
    with TemporaryDirectory(prefix="ghost-stack-", dir="/tmp") as root:
        home = Path(root)
        env = dict(
            lab_environment(root),
            TMPDIR=root,
            NO_AT_BRIDGE="1",
            GTK_A11Y="none",
            GSK_RENDERER="cairo",
            GDK_DEBUG="no-portals",
            DBUS_SYSTEM_BUS_ADDRESS="unix:path=/nonexistent",
            GIO_USE_VFS="local",
            PREFIX=str(prefix),
            STACK=kind,
            LD_LIBRARY_PATH=str(prefix / "usr/lib/x86_64-linux-gnu"),
            XDG_DATA_DIRS=f"{prefix}/usr/share:/usr/share",
            LAB=str(HERE / "lab.py"),
        )
        env["PATH"] = f"{prefix}/usr/bin:" + env["PATH"]
        run = '/usr/bin/python3 -IB "$LAB" child'
        if kind == "x":
            env.update(GDK_BACKEND="x11")
            cmd = [
                "xvfb-run",
                "-a",
                "-s",
                "-screen 0 800x600x24 -nolisten tcp",
                "sh",
                "-ec",
                "openbox & sleep .4; exec " + run,
            ]
        elif kind in ("sway", "hook"):
            env.update(
                WLR_BACKENDS="headless",
                WLR_HEADLESS_OUTPUTS="2",
                WLR_RENDERER="pixman",
                GDK_BACKEND="wayland",
            )
            (home / "config").write_text(
                "xwayland disable\noutput HEADLESS-1 mode 800x600 pos 0 0\n"
                "output HEADLESS-2 mode 1600x1200 scale 2 pos 800 0\n"
                "workspace 1 output HEADLESS-1\nworkspace 2 output HEADLESS-2\n"
                "focus output HEADLESS-1\nexec env -u LD_PRELOAD " + run + "\n"
            )
            cmd = ["sway", "-c", root + "/config"]
            if kind == "hook":
                cmd = ["env", "LD_PRELOAD=" + str(prefix / "hook.so"), *cmd]
        else:
            assert kind in ("shell", "mutter", "spa")
            env.update(
                GDK_BACKEND="wayland", WAYLAND_DISPLAY="stack-test", XDG_CURRENT_DESKTOP="GNOME"
            )
            server = "mutter"
            if kind == "shell":
                sp.run(
                    [
                        "gsettings",
                        "set",
                        "org.gnome.shell",
                        "welcome-dialog-last-shown-version",
                        "99",
                    ],
                    env=dict(env, GSETTINGS_BACKEND="keyfile"),
                    check=True,
                )
                server = "env DBUS_SYSTEM_BUS_ADDRESS=$DBUS_SESSION_BUS_ADDRESS gnome-shell"
                env["GSETTINGS_BACKEND"] = "keyfile"
                ext = home / ".local/share/gnome-shell/extensions/stack@fixture"
                ext.mkdir(parents=True)
                (ext / "extension.js").write_bytes((HERE / "extension.js").read_bytes())
                (ext / "metadata.json").write_text(
                    '{"uuid":"stack@fixture","name":"Stack","description":"Probe","shell-version":["50"]}'
                )
                sp.run(
                    [
                        "gsettings",
                        "set",
                        "org.gnome.shell",
                        "enabled-extensions",
                        "['stack@fixture']",
                    ],
                    env=env,
                    check=True,
                )
            cmd = [
                "sh",
                "-ec",
                "pipewire & sleep .3; wireplumber -p policy & "
                + server
                + " --headless --wayland --no-x11 --wayland-display stack-test"
                " --virtual-monitor 800x600"
                " --virtual-monitor 1600x1200 & sleep 2; exec " + run,
            ]
        with (home / "log").open("w+") as log:
            proc = sp.Popen(
                ["dbus-run-session", "--", *cmd],
                env=env,
                cwd=root,
                start_new_session=True,
                stdout=log,
                stderr=sp.STDOUT,
            )
            try:
                for _ in range(900):
                    if proc.poll() is not None or (home / "finished").exists():
                        break
                    time.sleep(0.05)
            finally:
                stop_session(proc)
                log.seek(0)
                lines = log.read().splitlines()
                print(
                    "\n".join(
                        line
                        for line in lines
                        if line.startswith(("LAB", "root="))
                        or "EXT " in line
                        or "JS ERROR" in line
                        or "FATAL" in line
                        or "signal" in line
                        or "portal-CRITICAL" in line
                    )
                )
                if not (home / "done").exists():
                    print("\n".join(lines[-60:]))
                    raise RuntimeError(kind)


def child():
    root = Path.cwd()
    env = os.environ
    kind = env["STACK"]
    assert (
        str(root).startswith("/tmp/ghost-stack-")
        and str(root) == env["HOME"] == env["XDG_RUNTIME_DIR"]
    )
    if kind != "x":
        assert (root / env["WAYLAND_DISPLAY"]).is_socket() and "/" not in env["WAYLAND_DISPLAY"]
    else:
        assert env["DISPLAY"].startswith(":") and env["XAUTHORITY"].startswith(str(root))
    if kind == "nested":
        assert env["DISPLAY"].startswith(":") and env["XAUTHORITY"].startswith(str(root))
    import gi

    gi.require_version("Gtk", "4.0")
    gi.require_version("Gdk", "4.0")
    gi.require_version("Gst", "1.0")
    from gi.repository import Gdk, Gio, GLib, Gst, Gtk

    def report(*args):
        print("LAB", *args, flush=True)

    def wait(test, limit=3):
        deadline = time.monotonic() + limit
        while not test():
            GLib.MainContext.default().iteration(False)
            if time.monotonic() > deadline:
                raise TimeoutError(test)
            time.sleep(0.0005)

    def settle(delay=0.25):
        end = time.monotonic() + delay
        wait(lambda: time.monotonic() > end)

    def call(*args):
        return sp.check_output(args, timeout=3)

    ime = None
    if env.get("CHOICE_IM"):
        ime = ctypes.CDLL(env["PREFIX"] + "/im.so")
        assert ime.setup()

    def literals(name, read):
        expected = ""
        for chunk in ["café😀中", " — e\u0301 Ελληνικά 你好 👩🏽‍💻 日本語 👍🏾"]:
            submitted = ime.literal(chunk.encode())
            settle()
            expected += chunk
            exact = read() == expected
            report(name, "IM", len(expected), submitted, exact)
            if submitted != 1 or not exact:
                break

    window = Gtk.Window(title="Ghost fixture")
    entry = Gtk.Entry()
    box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
    box.append(entry)
    marker = Gtk.Box(vexpand=True)
    box.append(marker)
    css = Gtk.CssProvider()
    css.load_from_data(b".lit {background:white;} .dark {background:black;}")
    display = window.get_display()
    if kind in ("mutter", "shell", "spa"):
        config = Gio.DBusProxy.new_for_bus_sync(
            Gio.BusType.SESSION,
            0,
            None,
            "org.gnome.Mutter.DisplayConfig",
            "/org/gnome/Mutter/DisplayConfig",
            "org.gnome.Mutter.DisplayConfig",
            None,
        )
        serial, monitors, logical, props = config.GetCurrentState("()")
        layout = []
        for spec, modes, _ in monitors:
            mode = next(m for m in modes if m[-1].get("is-current"))
            big = mode[1] == 1600
            report("scales", spec[0], mode[5])
            layout.append(
                (800 if big else 0, 0, 2.0 if big else 1.0, 0, not big, [(spec[0], mode[0], {})])
            )
        try:
            config.ApplyMonitorsConfig("(uua(iiduba(ssa{sv}))a{sv})", serial, 1, layout, {})
            settle(0.6)
        except GLib.Error as e:
            report("scale", e)
    Gtk.StyleContext.add_provider_for_display(display, css, 800)
    outputs = list(display.get_monitors())
    report(
        [
            (m.get_connector(), m.get_geometry().x, m.get_geometry().width, m.get_scale_factor())
            for m in outputs
        ]
    )
    if kind == "nested":
        (first,) = outputs
    else:
        first = next(m for m in outputs if m.get_geometry().x == 0 and m.get_scale_factor() == 1)
    marker.set_css_classes(["dark"])
    window.set_child(box)
    window.fullscreen_on_monitor(first)
    positions = []
    motion = Gtk.EventControllerMotion()
    motion.connect("motion", lambda _, x, y: positions.append((x, y, time.monotonic_ns())))
    window.add_controller(motion)
    window.present()
    entry.grab_focus()
    settle(0.6)
    report("window", window.get_width(), window.get_height(), window.is_active())
    pipeline = None
    if kind in ("x", "nested"):
        xlib = ctypes.CDLL(env["PREFIX"] + "/x.so")
        if kind == "nested":
            xlib.nested_setup()
            matches = xlib.nested_matches
            xlib.move(360, 300)
            settle()
        else:
            xlib.setup(window.get_surface().get_xid())
            matches = xlib.matches
        move = xlib.move

        def chord(key):
            call("xdotool", "key", "ctrl+" + key)
    elif kind in ("sway", "hook"):
        pointer = ctypes.CDLL(env["PREFIX"] + "/pointer.so")
        pointer.setup()
        move = pointer.move
        settle()

        def matches(white):
            frame = call("grim", "-o", first.get_connector(), "-t", "ppm", "-").split(b"\n", 3)[3]
            return frame[(300 * 800 + 400) * 3] == 255 * white

        def chord(key):
            pointer.paste()

        move(350, 300)
        call("wlrctl", "pointer", "move", "1", "0")
        settle()
        report("virtual", positions[-1:], call("wlrctl", "toplevel", "list"))
    else:
        Gst.init(None)
        bus = Gio.bus_get_sync(Gio.BusType.SESSION)

        def proxy(api, path=None, suffix=""):
            name = "org.gnome.Mutter." + api
            return Gio.DBusProxy.new_sync(
                bus, 0, None, name, path or "/" + name.replace(".", "/"), name + suffix, None
            )

        rd = proxy("RemoteDesktop")
        session = proxy("RemoteDesktop", rd.CreateSession("()"), ".Session")
        sc = proxy("ScreenCast")
        linked = sc.CreateSession(
            "(a{sv})", {"remote-desktop-session-id": session.get_cached_property("SessionId")}
        )
        monitor = proxy("ScreenCast", linked, ".Session").RecordMonitor(
            "(sa{sv})", first.get_connector(), {}
        )
        monitor2 = proxy("ScreenCast", linked, ".Session").RecordMonitor("(sa{sv})", "Meta-1", {})
        stream = proxy("ScreenCast", monitor, ".Stream")
        nodes = []
        stream.connect(
            "g-signal",
            lambda _, sender, name, args: (
                nodes.append(args.unpack()[0]) if name == "PipeWireStreamAdded" else None
            ),
        )
        if kind == "spa":
            cursor_path = proxy("ScreenCast", linked, ".Session").RecordMonitor(
                "(sa{sv})", first.get_connector(), {"cursor-mode": GLib.Variant("u", 2)}
            )
            cursor_stream = proxy("ScreenCast", cursor_path, ".Stream")
            cursor_nodes = []
            cursor_stream.connect(
                "g-signal",
                lambda _, sender, name, args: (
                    cursor_nodes.append(args.unpack()[0]) if name == "PipeWireStreamAdded" else None
                ),
            )
        session.Start("()")
        wait(lambda: nodes)

        def move(x, y):
            session.NotifyPointerMotionAbsolute("(sdd)", monitor, float(x), float(y))

        def chord(key):
            code = {"v": 47, "c": 46, "a": 30}[key]
            for k, b in [(29, True), (code, True), (code, False), (29, False)]:
                session.NotifyKeyboardKeycode("(ub)", k, b)

        for down in [True, False]:
            session.NotifyKeyboardKeycode("(ub)", 42, down)
        move(400, 300)
        settle()
        if kind == "spa":
            spa = ctypes.CDLL(env["PREFIX"] + "/spa.so")
            wait(lambda: cursor_nodes)
            spa.start(cursor_nodes[0])
        pipeline = Gst.parse_launch(
            f"pipewiresrc path={nodes[0]} ! videoconvert ! video/x-raw,format=RGBx ! "
            "appsink name=sink sync=false max-buffers=1 drop=true"
        )
        sink = pipeline.get_by_name("sink")
        pipeline.set_state(Gst.State.PLAYING)

        def matches(white):
            if kind == "spa":
                spa.poll_frame(white)
            sample = sink.emit("try-pull-sample", 0)
            return sample and sample.get_buffer().extract_dup((300 * 800 + 400) * 4, 1) == bytes(
                [255 * white]
            )

    if kind == "hook":
        Path("armed").touch()
        marker.set_css_classes(["lit"])
        settle()
        marker.set_css_classes(["dark"])
        settle()
    times = []
    readbacks = []
    captures = []
    for i in range(35):
        white = (i + 1) % 2
        target = 600 if white else 200
        positions.clear()
        start = time.monotonic_ns()
        marker.set_css_classes(["lit" if white else "dark"])
        if kind not in ("hook", "shell"):
            wait(lambda white=white: matches(white))
            match = time.monotonic_ns()
            move(target, 300)
        wait(lambda target=target: positions and positions[-1][:2] == (target, 300))
        if kind == "shell":
            match = (
                int(
                    [line for line in Path("log").read_text().splitlines() if "EXT match " in line][
                        -1
                    ]
                    .split("EXT match ")[1]
                    .split()[0]
                )
                * 1000
            )
            assert match >= start
        if kind == "hook":
            match = int(
                [
                    line
                    for line in Path("log").read_text().splitlines()
                    if line.startswith("match ")
                ][-1].split()[1]
            )
            assert match >= start
        if kind == "x":
            assert xlib.cursor_x() == target
        if kind == "spa":
            try:
                wait(lambda target=target: spa.at(target), 0.5)
                if i >= 5:
                    readbacks.append((time.monotonic_ns() - match) / 1e6)
            except TimeoutError:
                spa.finish()
                raise
        if i >= 5:
            captures.append((match - start) / 1e6)
            times.append(((positions[-1][2] - match) / 1e6, (positions[-1][2] - start) / 1e6))
    report("capture", sorted(captures)[14], sorted(captures)[28])
    if kind == "spa":
        spa.finish()
        report("cursor confirmed", sorted(readbacks)[14], sorted(readbacks)[28])
    report(
        "motion / whole",
        [
            [round(sorted(col)[math.ceil(len(col) * p) - 1], 3) for p in (0.5, 0.95)]
            for col in zip(*times, strict=True)
        ],
    )
    if kind == "hook":
        Path("paint").touch()
        marker.set_css_classes(["dark"])
        settle()
        marker.set_css_classes(["lit"])
        settle()
        frame = call("grim", "-o", first.get_connector(), "-t", "ppm", "-").split(b"\n", 3)[3]
        offset = (300 * 800 + 400) * 3
        report(
            "overlay",
            frame[offset : offset + 3].hex(),
            [line for line in Path("log").read_text().splitlines() if line.startswith("clean ")][
                -6:
            ],
        )
        assert frame[offset : offset + 3] == bytes.fromhex("ff0000")
        assert "clean 255" in Path("log").read_text()
        Path("armed").unlink()
        Path("paint").unlink()
    if kind == "sway":
        layer = sp.Popen(
            ["/usr/bin/python3", "-IB", HERE / "layer.py"],
            env=dict(env, GI_TYPELIB_PATH=env["LD_LIBRARY_PATH"] + "/girepository-1.0"),
        )
        settle(0.6)
        frame = call("grim", "-o", first.get_connector(), "-t", "ppm", "-").split(b"\n", 3)[3]
        offset = (300 * 800 + 400) * 3
        report(
            "layer",
            sum(frame[i : i + 3] == bytes.fromhex("ff0000") for i in range(0, len(frame), 3)),
            layer.poll(),
            frame[offset : offset + 3].hex(),
            window.is_active(),
        )
        assert frame[offset : offset + 3] == bytes.fromhex("ff0000")
        layer.terminate()
        layer.wait()
    if kind == "shell":
        Path("paint").touch()
        settle(0.5)
        sample = sink.emit("try-pull-sample", 100000000)
        if sample:
            report("overlay", sample.get_buffer().extract_dup((300 * 800 + 400) * 4, 3).hex())
        Path("paint").unlink()
        settle()
    if pipeline:
        pipeline.set_state(Gst.State.NULL)
    if kind in ("x", "nested"):
        button = xlib.button
    elif kind in ("sway", "hook"):
        button = pointer.button
    else:

        def button(down):
            session.NotifyPointerButton("(ib)", 272, bool(down))

    events = []
    controller = Gtk.GestureClick()
    controller.set_propagation_phase(Gtk.PropagationPhase.CAPTURE)
    controller.connect(
        "pressed", lambda *_: events.append((Gdk.EventType.BUTTON_PRESS, time.monotonic_ns()))
    )
    controller.connect(
        "released", lambda *_: events.append((Gdk.EventType.BUTTON_RELEASE, time.monotonic_ns()))
    )
    window.add_controller(controller)
    releases = []
    for _ in range(30):
        events.clear()
        button(1)
        try:
            wait(lambda: events and events[-1][0] == Gdk.EventType.BUTTON_PRESS)
        finally:
            stop = time.monotonic_ns()
            button(0)
        wait(lambda: events and events[-1][0] == Gdk.EventType.BUTTON_RELEASE)
        releases.append((events[-1][1] - stop) / 1e6)
    report("release", sorted(releases)[14], sorted(releases)[28])
    if len(outputs) > 1:
        other = next(m for m in outputs if m != first)
        second = Gtk.Window(title="Other")
        second.fullscreen_on_monitor(other)
        coords = []
        track = Gtk.EventControllerMotion()
        track.connect("motion", lambda _, x, y: coords.append((x, y)))
        track.connect("enter", lambda _, x, y: coords.append((x, y)))
        second.add_controller(track)
        second.present()
        settle(0.5)
        for x, y in [(200, 100), (400, 300), (600, 500)]:
            if kind in ("hook", "sway"):
                move(800 + x, y)
            else:
                session.NotifyPointerMotionAbsolute(
                    "(sdd)",
                    monitor2,
                    float(x * other.get_scale_factor()),
                    float(y * other.get_scale_factor()),
                )
            settle(0.12)
            assert coords and coords[-1] == (x, y), (kind, x, y, coords)
        report("other", second.get_width(), coords[-4:])
        second.destroy()
        move(400, 300)
        settle()
    text = "café😀中"
    clipboard = display.get_clipboard()
    if kind in ("sway", "hook"):
        settle()
        move(120, 16)
        settle()
        call("wlrctl", "pointer", "click", "left")
        settle()
        report("focus", window.is_active())
    if kind in ("x", "nested"):
        call("xdotool", "mousemove", "120", "16", "click", "1")
    if kind in ("mutter", "shell", "spa"):
        move(120, 16)
        settle()
        for down in [True, False]:
            session.NotifyPointerButton("(ib)", 272, down)
        settle()
    if ime:
        settle()
        literals("GTK", entry.get_text)
    else:
        clipboard.set(text)
        settle()
        chord("v")
        settle()
        report("GTK", entry.get_text())
        assert entry.get_text() == text, (kind, entry.get_text())
        if kind in ("sway", "hook"):
            call("wtype", "-s", "200", text, "-s", "100")
            settle()
            report("wtype", entry.get_text())
            pointer.restore()
            settle()
    window.set_visible(False)
    settle()
    flags = [
        "--ozone-platform=" + env["GDK_BACKEND"],
        "--disable-gpu",
        "--no-first-run",
        "--no-default-browser-check",
        "--disable-background-networking",
        "--disable-sync",
        "--disable-component-update",
        "--disable-breakpad",
        "--password-store=basic",
        "--host-resolver-rules=MAP * ~NOTFOUND",
        "--proxy-server=http://unreachable.invalid",
    ]
    if ime:
        flags.extend(["--enable-wayland-ime", "--wayland-text-input-version=3"])
    from chromium import Browser

    if kind == "x":
        # A fixed reader owns the PTY. Never send a command or newline to a shell.
        reader = (
            "import os,tty,pathlib,time; tty.setraw(0); "
            f"p=pathlib.Path({str(root)!r}); (p/'ready').touch(); "
            "(p/'received').write_bytes(os.read(0,256)); time.sleep(1)"
        )
        terminal = sp.Popen(
            [
                "xterm",
                "-u8",
                "-xrm",
                "XTerm*VT100.Translations: #override Ctrl Shift <Key>V: "
                "insert-selection(CLIPBOARD)",
                "-e",
                "/usr/bin/python3",
                "-I",
                "-c",
                reader,
            ]
        )
        try:
            wait(Path("ready").exists, 4)
            settle()
            call("xdotool", "key", "ctrl+shift+v")
            wait(Path("received").exists)
            report("xterm", Path("received").read_bytes())
            assert Path("received").read_text() == text
        finally:
            terminal.terminate()
            terminal.wait(timeout=2)
            settle()

    for app in (
        ["electron", "electron41", "chrome"] if kind in ("hook", "sway") else ["electron", "chrome"]
    ):
        if app == "chrome":
            proc = sp.Popen(
                [
                    "sh",
                    "-c",
                    'exec "$@" 3<&0 4>&1 </dev/null >&2',
                    "lab",
                    "/opt/google/chrome/chrome",
                    *flags,
                    "--start-fullscreen",
                    "--remote-debugging-pipe",
                    "--user-data-dir=" + str(root / "profile"),
                    "about:blank",
                ],
                stdin=sp.PIPE,
                stdout=sp.PIPE,
            )
        else:
            Path("oracle").unlink(missing_ok=True)
            proc = sp.Popen(
                [
                    env["PREFIX"] + "/" + app + "/electron",
                    "--no-sandbox",
                    *flags,
                    str(HERE / "field.js"),
                ]
            )
        try:
            if app == "chrome":
                browser = Browser(proc)
                page = next(
                    t["targetId"]
                    for t in browser.call("Target.getTargets")["targetInfos"]
                    if t["type"] == "page"
                )
                browser.session = browser.call(
                    "Target.attachToTarget", targetId=page, flatten=True
                )["sessionId"]
                browser.call("Page.bringToFront")
                settle(0.5)
                browser.evaluate(
                    'document.body.innerHTML="<input autofocus>";'
                    'document.querySelector("input").focus()'
                )

                def state(browser=browser):
                    return browser.evaluate(
                        '[document.hasFocus(),document.querySelector("textarea").value]'
                    )
            else:
                wait(Path("oracle").exists, 4)

                def state():
                    return json.loads(Path("oracle").read_text())

            settle(0.5)
            if app == "chrome":
                browser.evaluate(
                    'document.body.innerHTML="<textarea style=width:100vw;height:100vh '
                    'autofocus></textarea>";'
                    'document.querySelector("textarea").focus()'
                )
                if kind in ("sway", "hook"):
                    move(300, 300)
                    settle()
                    pointer.button(1)
                    pointer.button(0)
                if kind in ("shell", "mutter", "spa"):
                    move(300, 300)
                    settle()
                    for down in [True, False]:
                        session.NotifyPointerButton("(ib)", 272, down)
                settle()
            if ime:
                if kind == "nested":
                    call("xdotool", "mousemove", "120", "16", "click", "1")
                    settle()
                literals(app, lambda read=state: read()[1])
                continue
            report(app, "before", state())
            chord("v")
            settle(0.6)
            observed = state()
            report(app, "after", observed)
            assert observed == [True, text], (app, kind, observed)
            if kind in ("hook", "sway") and app.startswith("electron"):
                call("wtype", "-s", "100", text, "-s", "100")
                settle()
                report(app, "direct append", state())
                pointer.restore()
                settle()
            if kind in ("hook", "sway") and app == "chrome":
                browser.evaluate('document.querySelector("textarea").value=""')
                call("wtype", "-s", "100", text, "-s", "100")
                settle()
                report(app, "direct", state())
        except (TimeoutError, RuntimeError, OSError) as error:
            report(app, error, proc.poll())
            raise
        finally:
            proc.terminate()
            proc.wait(timeout=3)
            settle()
    if kind == "shell":
        # A real Start, never answer the prompt. Destroy the private session afterwards.
        name = "org.freedesktop.portal.Desktop"
        iface = "org.freedesktop.portal.RemoteDesktop"
        portal = Gio.DBusProxy.new_sync(
            bus, 0, None, name, "/org/freedesktop/portal/desktop", iface, None
        )
        portal.set_default_timeout(2000)
        responses = {}
        bus.signal_subscribe(
            name,
            "org.freedesktop.portal.Request",
            "Response",
            None,
            None,
            0,
            lambda _, sender, path, interface, signal, args: responses.update(
                {path: args.unpack()}
            ),
        )

        def answer(request):
            wait(lambda: request in responses, 2)
            code, values = responses[request]
            report("portal response", code)
            if code:
                raise RuntimeError(f"portal response {code}")
            return values

        try:
            handle = answer(
                portal.CreateSession(
                    "(a{sv})", {"session_handle_token": GLib.Variant("s", "fixture")}
                )
            )["session_handle"]
            answer(
                portal.SelectDevices(
                    "(oa{sv})",
                    handle,
                    {"types": GLib.Variant("u", 3), "persist_mode": GLib.Variant("u", 2)},
                )
            )
            report("portal Start")
            answer(portal.Start("(osa{sv})", handle, "", {}))
        except (GLib.Error, TimeoutError, KeyError, RuntimeError) as e:
            report("portal", type(e).__name__, str(e))

    Path("done").touch()


if __name__ == "__main__":
    if sys.argv[1] == "child":
        try:
            child()
        except Exception:
            import traceback

            traceback.print_exc()
            raise
        finally:
            Path("finished").touch()
    else:
        launch(Path(sys.argv[1]).resolve(), sys.argv[2])
