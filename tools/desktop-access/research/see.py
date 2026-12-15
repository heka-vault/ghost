"""Run only in a new headless compositor, private bus and policy-only PipeWire graph."""

import ctypes
import math
import os
import subprocess
import sys
import time
from pathlib import Path
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))


def launch():
    from smoke import lab_environment, stop_session

    with TemporaryDirectory(prefix="ghost-see-", dir="/tmp") as root:
        subprocess.run(
            [
                "cc",
                "-Wall",
                "-shared",
                "-fPIC",
                "-I/usr/include/libei-1.0",
                HERE / "eis.c",
                "-l:libei.so.1",
                "-o",
                "eis.so",
            ],
            cwd=root,
            check=True,
        )
        env = dict(
            lab_environment(root),
            GTK_A11Y="none",
            GDK_BACKEND="wayland",
            GTK_IM_MODULE="gtk-im-context-simple",
            GSK_RENDERER="cairo",
            GDK_DEBUG="no-portals",
            GIO_USE_VFS="local",
            DBUS_SYSTEM_BUS_ADDRESS="unix:path=/nonexistent",
        )
        cmd = [
            "dbus-run-session",
            "--",
            "sh",
            "-ec",
            "pipewire & wireplumber -p policy & exec mutter --wayland --headless "
            "--no-x11 --virtual-monitor 800x600 --wayland-display ghost-see -- "
            '/usr/bin/python3 -I "$1" "$PWD"',
            "lab",
            str(HERE / "see.py"),
        ]
        result = Path(root) / "result"
        with (Path(root) / "log").open("w+") as log:
            proc = subprocess.Popen(
                cmd, cwd=root, env=env, start_new_session=True, stdout=log, stderr=subprocess.STDOUT
            )
            try:
                proc.wait(timeout=25)
            finally:
                stop_session(proc)
                if not result.exists():
                    log.seek(0)
                    print(log.read()[-2400:])
            if not result.exists():
                raise RuntimeError(f"no fixture result, launcher status {proc.returncode}")
            print(result.read_text())


def probe(root):
    if not (
        root.startswith("/tmp/ghost-see-")
        and root == os.getcwd() == os.environ.get("XDG_RUNTIME_DIR") == os.environ.get("HOME")
        and os.environ.get("WAYLAND_DISPLAY") == "ghost-see"
        and b"--headless" in Path(f"/proc/{os.getppid()}/cmdline").read_bytes().split(b"\0")
    ):
        raise RuntimeError("requires private launcher")
    import gi

    gi.require_version("Gtk", "4.0")
    gi.require_version("Gst", "1.0")
    from gi.repository import Gio, GLib, Gst, Gtk

    Gst.init(None)
    bus = Gio.bus_get_sync(Gio.BusType.SESSION)
    variant = GLib.Variant

    def proxy(api, path=None, kind=""):
        name = "org.gnome.Mutter." + api
        owner = bus.call_sync(
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "GetConnectionUnixProcessID",
            variant("(s)", (name,)),
            None,
            0,
            1000,
            None,
        ).unpack()[0]
        if owner != os.getppid():
            raise RuntimeError("foreign compositor")
        return Gio.DBusProxy.new_sync(
            bus, 0, None, name, path or "/" + name.replace(".", "/"), name + kind, None
        )

    def wait(until, seconds=2):
        end = time.monotonic() + seconds
        while not until():
            GLib.MainContext.default().iteration(False)
            if time.monotonic() > end:
                raise TimeoutError(until)
            time.sleep(0.0005)

    def settle():
        end = time.monotonic() + 0.2
        wait(lambda: time.monotonic() >= end)

    window = Gtk.Window()
    entry = Gtk.Entry()
    box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
    box.append(entry)
    marker = Gtk.Box(vexpand=True)
    box.append(marker)
    window.set_child(box)
    css = Gtk.CssProvider()
    css.load_from_data(b".lit {background: white;} .dark {background: black;}")
    Gtk.StyleContext.add_provider_for_display(window.get_display(), css, 800)
    marker.set_css_classes(["dark"])
    window.fullscreen()
    window.present()
    entry.grab_focus()
    wait(window.get_mapped)
    settle()

    rd = proxy("RemoteDesktop")
    session = proxy("RemoteDesktop", rd.CreateSession("()"), ".Session")
    sc = proxy("ScreenCast")
    linked = sc.CreateSession(
        "(a{sv})", {"remote-desktop-session-id": session.get_cached_property("SessionId")}
    )
    monitor = proxy("ScreenCast", linked, ".Session").RecordMonitor("(sa{sv})", "", {})
    stream = proxy("ScreenCast", monitor, ".Stream")
    nodes = []
    stream.connect(
        "g-signal",
        lambda _, sender, name, args: (
            nodes.append(args.unpack()[0]) if name == "PipeWireStreamAdded" else None
        ),
    )
    session.Start("()")
    wait(lambda: nodes)
    # Let the client bind the newly advertised keyboard before the first letter.
    for down in [True, False]:
        session.NotifyKeyboardKeycode("(ub)", 42, down)
    settle()
    session.NotifyPointerMotionAbsolute("(sdd)", monitor, 120.0, 16.0)
    settle()
    for down in [True, False]:
        session.NotifyPointerButton("(ib)", 272, down)
    settle()

    for sym in [ord("a"), 0x01004E2D, 0x0101F600]:
        for down in [True, False]:
            session.NotifyKeyboardKeysym("(ub)", sym, down)
    settle()
    direct = entry.get_text()
    report = [f"keysym ASCII/CJK/emoji: {entry.get_text()!r}"]
    primed = session
    entry.set_text("")
    session = proxy("RemoteDesktop", rd.CreateSession("()"), ".Session")
    session.Start("()")
    handle, fds = session.call_with_unix_fd_list_sync(
        "ConnectToEIS", variant("(a{sv})", ({},)), 0, 1500, None, None
    )
    status = ctypes.CDLL("./eis.so").type_fixture(fds.get(handle.unpack()[0]))
    settle()
    report.append(f"EIS status={status}, ASCII + GTK hex: {entry.get_text()!r}")
    session.Stop("()")

    if direct != "a" or status or entry.get_text() != "a中😀":
        raise RuntimeError(report)

    positions = []
    motion = Gtk.EventControllerMotion()
    motion.connect("motion", lambda _, x, y: positions.append((x, y)))
    window.add_controller(motion)
    pipeline = Gst.parse_launch(
        f"pipewiresrc path={nodes[0]} ! videoconvert ! video/x-raw,format=RGBx ! "
        "appsink name=sink sync=false max-buffers=1 drop=true"
    )
    sink = pipeline.get_by_name("sink")
    pipeline.set_state(Gst.State.PLAYING)
    samples = []
    moves = []
    whole = []
    dark = []
    target = None
    try:
        for i in range(65):
            start = time.monotonic_ns()
            marker.set_css_classes(["lit" if i % 2 else "dark"])

            def matches(i=i):
                nonlocal target
                sample = sink.emit("try-pull-sample", 0)
                if not sample:
                    return False
                buf = sample.get_buffer()
                pixel = buf.extract_dup((300 * 800 + 400) * 4, 3)
                if pixel != bytes([255 * (i % 2)]) * 3:
                    return False
                target = (600 if pixel[0] else 200, 300)
                if i in (2, 4):
                    dark.append(buf.extract_dup(250 * 800 * 4, 100 * 800 * 4))
                return True

            wait(matches)
            decision = time.monotonic_ns()
            positions.clear()
            # Swap one white-frame destination for a hidden-cursor control pair.
            if i == 3:
                target = (400, 300)
            primed.NotifyPointerMotionAbsolute("(sdd)", monitor, *target)
            wait(lambda target=target: positions and positions[-1] == target)
            end = time.monotonic_ns()
            samples.append((decision - start) / 1e6)
            moves.append((end - decision) / 1e6)
            whole.append((end - start) / 1e6)
    finally:
        pipeline.set_state(Gst.State.NULL)
        primed.Stop("()")
    if dark[0] != dark[1] or len(dark[0]) != 320000:
        raise RuntimeError("cursor control strips differ")
    report.append("hidden cursor at x=600 and x=400: equal strips")
    for label, values in [
        ("marker to match", samples),
        ("match to GTK motion", moves),
        ("marker to GTK motion", whole),
    ]:
        times = sorted(values[5:])
        report.append(
            f"{label} n={len(times)} ms p50/p95/max "
            + str([round(times[math.ceil(p * len(times)) - 1], 2) for p in (0.5, 0.95, 1)])
        )
    Path("result").write_text("\n".join(report))


if __name__ == "__main__":
    launch() if len(sys.argv) == 1 else probe(sys.argv[1])
