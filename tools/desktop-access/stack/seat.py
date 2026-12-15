"""Run only as the owner command of compositor/session, with an unpacked lab prefix."""

import json
import os
import socket
import struct
import subprocess as sp
import sys
import time
from pathlib import Path

import gi

ROOT = Path.cwd()
assert ROOT.name.startswith("ghost-seat-") and str(ROOT) == os.environ["HOME"]
assert (
    str(ROOT) == os.environ["XDG_RUNTIME_DIR"]
    and (ROOT / os.environ["WAYLAND_DISPLAY"]).is_socket()
)
for fd in range(80, 84):
    os.set_inheritable(fd, False)
gi.require_version("Gtk", "4.0")
from gi.repository import GLib, Gtk  # noqa: E402

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from chromium import Browser  # noqa: E402

control = socket.socket(fileno=80)
frames = socket.socket(fileno=81)
control.settimeout(1)
frames.setblocking(False)
permit = 0
latest = {}
presented = set()


def poll():
    while True:
        try:
            f = struct.unpack("32q", frames.recv(256))
        except BlockingIOError:
            return
        if f[0] == 1:
            latest[f[10]] = f
        elif f[0] == 2 and f[26]:
            presented.add((f[1], f[3]))


def wait(test, timeout=3):
    end = time.monotonic() + timeout
    while not test():
        GLib.MainContext.default().iteration(False)
        poll()
        if time.monotonic() > end:
            raise TimeoutError(test, latest)
        time.sleep(0.00003 if "--speed" in sys.argv else 0.0003)


def settle(delay=0.2):
    until = time.monotonic() + delay
    wait(lambda: time.monotonic() > until, delay + 2)


def request(op, a=0, b=0, f=None, literal="", replay=False):
    global permit
    if not replay:
        permit += 1
    f = f or latest[800]
    control.send(
        struct.pack("8q", op, f[1], f[2], f[5], f[30], permit, a, b)
        + (literal if isinstance(literal, bytes) else literal.encode())
    )
    data = control.recv(12000)
    return struct.unpack(f"{len(data) // 8}q", data)


def fresh(width=800):
    start = time.monotonic_ns()
    request(1)
    wait(lambda: latest[width][3] and latest[width][4] >= start)
    return latest[width]


def act(op, a=0, b=0, width=800):
    # Only setup may reacquire after an explicit zero-delivery refusal.
    for _ in range(4):
        f = fresh(width)
        result = request(op, a, b, f)
        if result[0] != 1:
            assert result[0] == 0, (op, result, f)
            return result
    raise AssertionError((op, result, f))


def pixel(f, x, y):
    base = f[6] * 36 * 1024 * 1024
    data = os.pread(83, 4, base + 8 + y * f[14] + x * 4)
    return data[:3] if os.pread(83, 8, base) == struct.pack("Q", f[2]) else None


def overlays():
    for width, name in [(800, "HEADLESS-1"), (1600, "HEADLESS-2")]:
        for x in [100, 200, 300]:
            request(2, x, 100, latest[width])
            settle(0.08)
            shot = sp.check_output(["grim", "-s", str(width // 800), "-o", name, "-t", "ppm", "-"])
            data = shot.split(b"\n", 3)[-1]
            i = 3 * (100 * width + x)
            assert data[i : i + 3] == b"\xff\0\0"
            f = fresh(width)
            wait(lambda f=f: (f[1], f[3]) in presented)
            for old in [100, 200, 300]:
                assert pixel(f, old, 100) == bytes(3)
    print("overlay clean 6/6")
    request(9)


def drawings():
    import io

    from PIL import Image

    def sample():
        settle(0.08)
        data = sp.check_output(["grim", "-s", "1", "-o", "HEADLESS-1", "-t", "ppm", "-"])
        f = fresh()
        wait(lambda: (f[1], f[3]) in presented)
        base = f[6] * 36 * 1024 * 1024
        seq = struct.pack("Q", f[2])
        assert os.pread(83, 8, base) == seq
        clean = os.pread(83, f[14] * f[11], base + 8)
        assert os.pread(83, 8, base) == seq
        return Image.open(io.BytesIO(data)).crop((50, 50, 300, 220)).tobytes(), clean

    plain, clean = sample()
    batch = b""
    for kind, points in enumerate(
        [
            [(100, 100)],
            [(90, 90), (150, 150)],
            [(100, 100), (130, 100)],
            [(100, 100), (160, 150)],
            [(100, 100), (115, 130), (140, 90)],
            [(100, 100)],
            [(90, 90), (102, 98), (113, 106), (124, 114)],
        ],
        1,
    ):
        label = "Ghost é".encode() if kind == 6 else b""
        payload = bytes([kind, len(points), 23 if kind == 1 else 0, len(label)])
        payload += b"".join(struct.pack("HH", *xy) for xy in points) + label
        assert request(15, f=fresh(), literal=payload)[0] == 0
        shown, raw = sample()
        assert shown != plain and raw == clean, kind
        batch += payload
    assert request(15, f=fresh(), literal=batch)[0] == 0
    for bad in (batch[:-1], bytes(4), b"\x06\x01\0\x01" + bytes(4) + b"\xff"):
        assert request(15, f=fresh(), literal=bad)[0] == 1
    shown, raw = sample()
    assert shown != plain and raw == clean
    request(9)
    assert sample() == (plain, clean)
    print("overlay primitives 7/7, batch, refusal and clear")


def stats(label, samples):
    assert len(samples) == 30
    print(label, *(round(sorted(samples)[i] / 1e6, 3) for i in (14, 28)), flush=True)


def literals(name, read):
    expected = ""
    for text in ["café😀中", " — e\u0301 Ελληνικά 你好 👩🏽‍💻 日本語 👍🏾"]:
        for _ in range(6):
            f = fresh()
            reply = request(7, f=f, literal=text)
            if reply[0] != 1:
                break
        settle(0.25)
        expected += text
        assert read() == expected, (name, reply[:12])
        print(name, reply[0], "exact", len(expected), flush=True)


def gtk_x11():
    code = """
import gi, pathlib
gi.require_version('Gtk','4.0')
from gi.repository import Gtk, GLib
window = Gtk.Window()
entry = Gtk.Entry()
window.set_child(entry)
window.present()
entry.grab_focus()
entry.connect('changed', lambda *_: pathlib.Path('field').write_text(entry.get_text()))
pathlib.Path('field').touch()
GLib.MainLoop().run()
"""
    child = sp.Popen(["/usr/bin/python3", "-I", "-c", code])
    try:
        wait(Path("field").exists)
        settle(0.6)
        literals("gtk-x11", Path("field").read_text)
    finally:
        child.terminate()
        child.wait(timeout=3)
        settle()


def terminal(app):
    # A fixed raw-mode PTY reader. No shell, key sequence or implicit newline.
    code = """
import os, pathlib, tty
tty.setraw(0)
p = pathlib.Path('pty')
p.write_bytes(b'')
while True:
    with p.open('ab') as dest:
        dest.write(os.read(0, 4096))
"""
    Path("pty").unlink(missing_ok=True)
    options = (
        ["-u8", "-xrm", "*inputMethod: ibus", "-xrm", "*preeditType: Root"]
        if app == "xterm"
        else []
    )
    if app == "xterm":
        assert b"@server=ibus" in sp.check_output(["xprop", "-root", "XIM_SERVERS"])
    proc = sp.Popen([app, *options, "-e", "/usr/bin/python3", "-I", "-c", code])
    try:
        wait(Path("pty").exists)
        settle(0.5)
        literals(app, Path("pty").read_text)
    finally:
        proc.terminate()
        proc.wait(timeout=3)
        settle()


wait(lambda: len(latest) == 2)
if "--lab" in sys.argv:
    overlays()
    drawings()
    if "--drawing" in sys.argv:
        sys.exit(0)
if "--x-only" in sys.argv:
    os.environ.update(GTK_IM_MODULE="ibus", GDK_BACKEND="x11", XMODIFIERS="@im=ibus")
    gtk_x11()
    terminal("xterm")
    sys.exit(0)
window = Gtk.Window(title="Ghost fixture")
entry = Gtk.Entry()
box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
box.append(entry)
marker = Gtk.Box(vexpand=True)
box.append(marker)
css = Gtk.CssProvider()
css.load_from_data(b".lit {background:white;} .dark {background:black;}")
display = window.get_display()
Gtk.StyleContext.add_provider_for_display(display, css, 800)
outputs = {m.get_connector(): m for m in display.get_monitors()}
marker.set_css_classes(["dark"])
window.set_child(box)
window.fullscreen_on_monitor(outputs["HEADLESS-1"])
positions = []
motion = Gtk.EventControllerMotion()
for signal in ["motion", "enter"]:
    motion.connect(signal, lambda _, x, y: positions.append((x, y, time.monotonic_ns())))
window.add_controller(motion)
window.present()
entry.grab_focus()
settle(0.6)
act(3, 400, 301)
settle()
times = []
captures = []
motions = []
parts = {
    key: []
    for key in ("damage", "queue", "compose", "export", "read", "decision", "permit", "delivery")
}


def matched(start, white):
    global read, decision, target
    f = latest[800]
    if f[4] < start:
        return False
    color = pixel(f, 400, 300)
    read = time.monotonic_ns()
    if color != bytes([255 * white]) * 3:
        return False
    target = 600 if color[0] else 200
    decision = time.monotonic_ns()
    return True


refusals = 0
previews = 0
for i in range(35):
    white = (i + 1) % 2
    positions.clear()
    start = time.monotonic_ns()
    marker.set_css_classes(["lit" if white else "dark"])
    for _ in range(5):
        wait(lambda start=start, white=white: matched(start, white))
        match = time.monotonic_ns()
        f = latest[800]
        result = request(3, target, 300, f)
        ack = time.monotonic_ns()
        if result[0] != 1:
            break
        # A pending display commit may supersede the early image. Re-read
        # the marker only on a guaranteed zero-delivery refusal.
        refusals += 1
        poll()
    assert result[0] == 0, (f, result)
    previews += f[3] == 0
    wait(lambda target=target: positions and positions[-1][:2] == (target, 300))
    if i >= 5:
        stamps = [start, f[26], f[27], f[4], f[28], read, decision, ack, positions[-1][2]]
        assert stamps == sorted(stamps), stamps
        for values, a, b in zip(parts.values(), stamps, stamps[1:], strict=False):
            values.append(b - a)
        times.append(positions[-1][2] - start)
        captures.append(match - start)
        motions.append(positions[-1][2] - match)
print("early frames", previews, "refusals", refusals)
for label, values in parts.items():
    stats(label, values)
stats("capture", captures)
stats("motion", motions)
stats("whole", times)
if "--speed" in sys.argv:
    sys.exit(0)
assert request(3, 100, 100, f, replay=True)[0] == 1
assert request(4, 272, 1, f)[0] == 1
settle()
# The popup owns a new surface and covers the old point. The earlier frame
# cannot authorize a click, even if the deadline has not yet elapsed.
popup = Gtk.Popover()
popup.set_parent(marker)
popup.set_child(Gtk.Label(label="Menu"))
before = fresh()
popup.popup()
wait(lambda: latest[800][5] != before[5])
assert request(10, 272, f=before)[0] == 1
popup.popdown()
settle()
popup.unparent()
print("popup invalidated hover")
second = Gtk.Window(title="Other")
second.fullscreen_on_monitor(outputs["HEADLESS-2"])
coords = []
track = Gtk.EventControllerMotion()
for signal in ["motion", "enter"]:
    track.connect(signal, lambda _, x, y: coords.append((x, y)))
second.add_controller(track)
second.present()
settle(0.5)
for x, y in [(200, 100), (400, 300), (600, 500)]:
    act(3, x * 2, y * 2, 1600)
    wait(lambda x=x, y=y: coords and coords[-1] == (x, y))
    settle(0.12)
print("2x", coords)
second.destroy()
settle()
act(3, 400, 300)
settle()
receipt = request(14, f=fresh())
assert receipt[0] == 0 and receipt[4] == receipt[5] == receipt[6] != 0
assert receipt[7] > 0
print("hit, keyboard and pointer agree")
scrolls = []
scroll = Gtk.EventControllerScroll.new(Gtk.EventControllerScrollFlags.BOTH_AXES)
scroll.connect("scroll", lambda _, dx, dy: scrolls.append((dx, dy)) or True)
window.add_controller(scroll)
act(6, 0, 1)
wait(lambda: scrolls)
print("wheel", scrolls)
act(12, -5, 0)
wait(lambda: positions[-1][:2] == (395, 300))
settle()
cursor = fresh()
assert cursor[20:22] == (395000, 300000) and cursor[24] and cursor[25]
print("relative motion, cursor metadata", cursor[20:26])
events = []
click = Gtk.GestureClick()
click.set_propagation_phase(Gtk.PropagationPhase.CAPTURE)
for event in ["pressed", "released"]:
    click.connect(event, lambda *_, event=event: events.append((event, time.monotonic_ns())))
window.add_controller(click)
keys = []
keyboard = Gtk.EventControllerKey()
keyboard.set_propagation_phase(Gtk.PropagationPhase.CAPTURE)
keyboard.connect("key-pressed", lambda _, key, *_args: keys.append(("down", key)))
keyboard.connect("key-released", lambda _, key, *_args: keys.append(("up", key)))
window.add_controller(keyboard)
act(5, 42, 1)
wait(lambda: keys)
os.eventfd_write(82, 1)
wait(lambda: len(keys) == 2)
assert keys[1] == ("up", keys[0][1])
assert request(8)[0] == 3
releases = []
for _ in range(30):
    events.clear()
    reply = act(4, 272, 1)
    wait(lambda: events and events[-1][0] == "pressed")
    stop = time.monotonic_ns()
    os.eventfd_write(82, 1)
    wait(lambda: events[-1][0] == "released")
    releases.append(events[-1][1] - stop)
    ack = request(8)
    assert ack[0] == 3 and ack[2] > reply[2] and ack[3] == reply[3] + 1, ack
stats("stop", releases)
events.clear()
act(4, 272, 1)
wait(lambda: events and events[-1][0] == "pressed")
wait(lambda: events[-1][0] == "released")
assert request(8)[0] == 3
print("heartbeat release", (events[-1][1] - events[0][1]) / 1e6)


# Destroying the focused surface must retire its held modifier.
victim = Gtk.Window(title="Transient")
victim.fullscreen_on_monitor(outputs["HEADLESS-2"])
sequence = []
pair = Gtk.GestureClick()
pair.set_propagation_phase(Gtk.PropagationPhase.CAPTURE)
pair.connect("pressed", lambda *_: sequence.append("down"))
pair.connect("released", lambda *_: sequence.append("up"))
victim.add_controller(pair)
victim.present()
settle()
act(3, 700, 600, 1600)
settle(0.12)
# A focus-changing click may be revoked during delivery. Never repeat it.
focus_click = request(10, 272, f=fresh(1600))
assert focus_click[0] in (0, 3)
wait(victim.is_active)
wait(lambda: sequence == ["down", "up"])
print("focus-changing click", sequence)
request(8)
settle(0.12)
old = act(5, 42, 1, 1600)
assert old[5] != receipt[5]
victim.destroy()
settle()
ack = request(8)
assert ack[0] == 3 and ack[2] > old[2] and ack[3] > old[3], ack
print("focus loss revoked Shift")
act(3, 350, 15)
settle(0.12)
assert request(10, 272, f=fresh())[0] in (0, 3)
wait(window.is_active)
request(8)
entry.grab_focus()
settle()


literals("gtk", entry.get_text)
window.destroy()
settle()


def browser_test(app, platform):
    flags = [
        "--ozone-platform=" + platform,
        "--enable-wayland-ime",
        "--wayland-text-input-version=3",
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
                "--user-data-dir=" + str(ROOT / ("profile" + platform)),
                "about:blank",
            ],
            stdin=sp.PIPE,
            stdout=sp.PIPE,
        )
    else:
        Path("oracle").unlink(missing_ok=True)
        proc = sp.Popen(
            [sys.argv[1] + "/electron/electron", "--no-sandbox", *flags, str(HERE / "field.js")]
        )
    try:
        if app == "chrome":
            browser = Browser(proc)
            page = next(
                t["targetId"]
                for t in browser.call("Target.getTargets")["targetInfos"]
                if t["type"] == "page"
            )
            browser.session = browser.call("Target.attachToTarget", targetId=page, flatten=True)[
                "sessionId"
            ]
            browser.call("Page.bringToFront")
            settle(0.5)
            browser.evaluate(
                'document.body.innerHTML="<textarea style=width:100vw;height:100vh '
                'autofocus></textarea>";document.querySelector("textarea").focus()'
            )

            def read():
                return browser.evaluate('document.querySelector("textarea").value')
        else:
            wait(Path("oracle").exists, 5)

            def read():
                return json.loads(Path("oracle").read_text())[1]

        settle(0.7)
        if app == "chrome":
            act(3, 300, 300)
            settle()
            act(10, 272)
            settle()
        literals(app + "-" + platform, read)
    finally:
        proc.terminate()
        proc.wait(timeout=4)
        settle()


terminal("foot")

for platform in ["wayland", "x11"]:
    if platform == "x11":
        os.environ.update(GTK_IM_MODULE="ibus", GDK_BACKEND="x11", XMODIFIERS="@im=ibus")
        gtk_x11()
    for app in ["electron", "chrome"]:
        browser_test(app, platform)
terminal("xterm")

# The GTK observer keeps its own Wayland connection. Hand sole ownership of
# the seat socket to a disposable process and kill it while dragging.
os.environ["GDK_BACKEND"] = "wayland"
window = Gtk.Window(title="Crash witness")
window.fullscreen_on_monitor(outputs["HEADLESS-1"])
window.present()
settle(0.5)
events.clear()
click = Gtk.GestureClick()
click.set_propagation_phase(Gtk.PropagationPhase.CAPTURE)
click.connect("pressed", lambda *_: events.append("down"))
click.connect("released", lambda *_: events.append("up"))
window.add_controller(click)
act(3, 300, 301)
settle()
act(4, 272, 1)
wait(lambda: "down" in events)
act(3, 320, 320)
settle(0.05)
# Have the new sole owner confirm the compositor serial, then stall.
code = """
import socket,struct,time
s=socket.socket(fileno=80)
s.settimeout(1)
s.send(struct.pack("8Q",8,0,0,0,0,0,0,0))
reply=s.recv(12000)
assert len(reply)>=96
print("ready",flush=True)
time.sleep(5)
"""
owner = sp.Popen(["/usr/bin/python3", "-I", "-c", code], pass_fds=(80, 81, 82, 83), stdout=sp.PIPE)
control.close()
frames.close()
os.close(82)
os.close(83)
assert owner.stdout.readline().strip() == b"ready"
start = time.monotonic_ns()
owner.kill()
owner.wait()
while "up" not in events and time.monotonic_ns() - start < 2000000000:
    GLib.MainContext.default().iteration(False)
assert events == ["down", "up"], events
print("kill release", (time.monotonic_ns() - start) / 1e6)
display.sync()
assert not display.is_closed()
print("survived")
