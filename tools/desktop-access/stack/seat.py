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


POINTER_OPS = {4, 6, 10, 13}  # BUTTON, WHEEL, CLICK, AXIS: bound to the hit
KEYBOARD_OPS = {5, 7, 11}  # KEY, TEXT, TAP: bound to the keyboard destination


def exchange(op, f, a, b, literal, surface, box, permit_value):
    control.send(
        struct.pack("8qQ4H", op, f[1], f[2], f[5], f[30], permit_value, a, b, surface, *box)
        + (literal if isinstance(literal, bytes) else literal.encode())
    )
    data = control.recv(16000)
    return struct.unpack(f"{len(data) // 8}q", data)


def binding(op, f):
    """Protocol v2: an input names the surface it resolved to. The lab
    resolves on the same frame it sends with, as Ghost's worker does."""
    if op not in POINTER_OPS | KEYBOARD_OPS:
        return 0, (0, 0, 0, 0)
    seen = exchange(14, f, 0, 0, b"", 0, (0, 0, 0, 0), 0)
    if seen[0]:
        return 0, (0, 0, 0, 0)
    if op in KEYBOARD_OPS:
        return seen[5], (0, 0, 0, 0)
    scale = f[12] / 1000
    x = max(0, int((seen[8] / 1000 - f[8]) * scale))
    y = max(0, int((seen[9] / 1000 - f[9]) * scale))
    return seen[4], (x, y, 1, 1)


def request(op, a=0, b=0, f=None, literal="", replay=False, surface=None, box=None):
    global permit
    f = f or latest[800]
    if surface is None:
        surface, resolved = binding(op, f)
        box = box or resolved
    if not replay:
        permit += 1
    return exchange(op, f, a, b, literal, surface, box or (0, 0, 0, 0), permit)


def fresh(width=800):
    start = time.monotonic_ns()
    request(1)
    wait(lambda: latest[width][3] and latest[width][4] >= start)
    return latest[width]


def act(op, a=0, b=0, width=800):
    # Only setup may reacquire after an explicit zero-delivery refusal.
    deadline = time.monotonic() + 3
    while time.monotonic() < deadline:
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
    n = len(samples)
    assert n in (30, 100)
    print(
        label,
        *(
            round(sorted(samples)[i] / 1e6, 3)
            for i in (n // 2 - 1, (95 * n + 99) // 100 - 1, n - 1)
        ),
        flush=True,
    )


def terminal_frame():
    # A PTY can exist before XWayland maps and focuses its window. Wait for
    # that destination on the same committed frame we will submit against.
    end = time.monotonic() + 3
    raised = False
    width = 800
    while time.monotonic() < end:
        frame = fresh(width)
        reply = request(17, f=frame)
        if reply[0]:
            continue
        data = struct.pack(f"{len(reply) - 12}q", *reply[12:])
        for row in struct.iter_unpack("8q64s64s128s", data):
            if not row[0] or row[3] or row[-1].rstrip(b"\0") != b"Ghost PTY":
                continue
            if row[1] != frame[1]:
                width = next(w for w, sample in latest.items() if sample[1] == row[1])
            elif row[0] == reply[5] and row[2]:
                return frame
            elif not raised:
                # Focus the isolated fixture once if mapping left focus elsewhere.
                status = request(18, 10, row[0], frame, struct.pack("Q", 0))[0]
                assert status in (0, 1)
                raised = status == 0
    raise TimeoutError("XTerm did not own keyboard focus")


def literals(name, read):
    expected = ""
    destination = None
    for text in ["café😀中", " — e\u0301 Ελληνικά 你好 👩🏽‍💻 日本語 👍🏾"]:
        deadline = time.monotonic() + 3
        while time.monotonic() < deadline:
            f = terminal_frame() if name == "xterm" else fresh()
            evidence = request(14, f=f)
            if evidence[0] == 1 or not evidence[5]:
                continue
            assert evidence[0] == 0
            if destination is None:
                destination = evidence[5]
            assert destination == evidence[5], (name, "destination changed")
            reply = request(7, f=f, literal=text)
            if reply[0] != 1:
                break
        else:
            raise AssertionError((name, "no stable keyboard destination", evidence[:12]))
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


def delayed_xterm():
    # Isolated negative control for the earlier zero-destination refusal.
    # The PTY exists, but a hidden XTerm cannot receive a literal.
    assert "--x-only" in sys.argv
    f = terminal_frame()
    wid = request(14, f=f)[5]
    assert wid
    assert request(18, 11, wid, f, struct.pack("Q", 0))[0] == 0
    settle(0.2)
    for _ in range(6):
        f = fresh()
        evidence = request(14, f=f)
        assert evidence[0] == 0 and not evidence[5]
        refused = request(7, f=f, literal="never")
        assert refused[0] == 1 and refused[3] == evidence[3]
    assert not Path("pty").read_bytes()
    print("unfocused XTerm 6/6 refused, PTY empty")
    assert request(18, 12, wid, fresh(), struct.pack("Q", 0))[0] == 0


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
        [
            "-T",
            "Ghost PTY",
            "-geometry",
            "72x20",
            "-u8",
            "-xrm",
            "*inputMethod: ibus",
            "-xrm",
            "*preeditType: Root",
        ]
        if app == "xterm"
        else []
    )
    if app == "xterm":
        assert b"@server=ibus" in sp.check_output(["xprop", "-root", "XIM_SERVERS"])
    proc = sp.Popen([app, *options, "-e", "/usr/bin/python3", "-I", "-c", code])
    try:
        wait(Path("pty").exists)
        if app != "xterm":
            settle(0.5)
        elif "--delayed-xterm" in sys.argv:
            delayed_xterm()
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
    if "--delayed-xterm" in sys.argv:
        wait(lambda: b"@server=ibus" in sp.check_output(["xprop", "-root", "XIM_SERVERS"]))
    else:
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
distribution = "--distribution" in sys.argv
if distribution:
    scheduler = Path("/proc/thread-self/schedstat")
    queued = []
    dispatch = []
for i in range(200 if distribution else 35):
    if distribution and i == 100:
        for label, values in [
            *parts.items(),
            ("capture", captures),
            ("motion", motions),
            ("whole", times),
        ]:
            stats("cold " + label, values)
            values.clear()
        stats("cold GTK runqueue", queued)
        print(
            "cold delivery >10ms by frame (preview, committed)",
            dispatch.count(False),
            dispatch.count(True),
        )
        queued.clear()
        dispatch.clear()
        print("cold early frames", previews, "refusals", refusals)
        previews = refusals = 0
    white = (i + 1) % 2
    positions.clear()
    if distribution:
        queued_before = int(scheduler.read_text().split()[1])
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
    if distribution:
        queued.append(int(scheduler.read_text().split()[1]) - queued_before)
        if positions[-1][2] - ack > 10_000_000:
            dispatch.append(bool(f[3]))
    if distribution or i >= 5:
        stamps = [start, f[26], f[27], f[4], f[28], read, decision, ack, positions[-1][2]]
        assert stamps == sorted(stamps), stamps
        for values, a, b in zip(parts.values(), stamps, stamps[1:], strict=False):
            values.append(b - a)
        times.append(positions[-1][2] - start)
        captures.append(match - start)
        motions.append(positions[-1][2] - match)
if distribution:
    stats("GTK runqueue", queued)
    print(
        "delivery >10ms by frame (preview, committed)", dispatch.count(False), dispatch.count(True)
    )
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
# Re-observe if the post-destroy scene was superseded. Never replay the move.
for _ in range(4):
    receipt = request(14, f=fresh())
    if receipt[0] != 1:
        break
assert receipt[0] == 0 and receipt[4] == receipt[5] == receipt[6] != 0, receipt[:12]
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


FIELD = """
import gi, pathlib, sys
gi.require_version('Gtk','4.0')
from gi.repository import Gtk, GLib
name = sys.argv[1]
window = Gtk.Window(title='Ghost field ' + name)
window.set_default_size(300, 120)
entry = Gtk.Entry()
window.set_child(entry)
window.present()
entry.grab_focus()
entry.connect('changed', lambda *_: pathlib.Path('field-' + name).write_text(entry.get_text()))
pathlib.Path('field-' + name).touch()
GLib.MainLoop().run()
"""


def window_ids():
    for _ in range(40):
        f = fresh()
        reply = request(17, f=f)
        if reply[0]:
            continue
        data = struct.pack(f"{len(reply) - 12}q", *reply[12:])
        found = {}
        for row in struct.iter_unpack("8q64s64s128s", data):
            title = row[-1].rstrip(b"\0").decode()
            if row[0] and title.startswith("Ghost field "):
                found[title[-1]] = (row[0], bool(row[2]))
        return found
    raise TimeoutError("no window list")


def focus(name):
    for _ in range(20):
        ids = window_ids()
        if ids.get(name, (0, False))[1]:
            return ids[name][0]
        f = fresh()
        request(18, 10, ids[name][0], f, struct.pack("Q", 0))
        settle(0.15)
    raise AssertionError(("focus", name))


def keyboard():
    for _ in range(20):
        f = fresh()
        seen = request(14, f=f)
        if seen[0] == 0 and seen[5]:
            return f, seen[5]
    raise AssertionError("no keyboard destination")


def wrong_window():
    """Identical fields in two windows: text bound to one never reaches the
    other, when focus moves between resolution and delivery, or when a
    window opens on top mid-request. The compositor refuses; nothing moves."""
    children = [sp.Popen(["/usr/bin/python3", "-I", "-c", FIELD, n]) for n in "AB"]
    try:
        wait(lambda: Path("field-A").exists() and Path("field-B").exists())
        settle(0.6)
        read = lambda n: Path("field-" + n).read_text()  # noqa: E731
        # Resolved to A, delivered to A.
        a = focus("A")
        f, destination = keyboard()
        assert destination == a, (destination, a)
        assert request(7, f=f, literal="for A", surface=a)[0] == 0
        settle(0.25)
        assert (read("A"), read("B")) == ("for A", ""), (read("A"), read("B"))
        # Resolved to A, focus moved to B before delivery: refused.
        b = focus("B")
        f, destination = keyboard()
        assert destination == b
        refused = request(7, f=f, literal="never", surface=a)
        assert refused[0] == 1, refused[:12]
        # A key bound to A is refused the same way.
        assert request(11, 30, f=f, surface=a)[0] == 1
        settle(0.25)
        assert (read("A"), read("B")) == ("for A", ""), (read("A"), read("B"))
        # Resolved to A, then a window opens on top and takes focus.
        a = focus("A")
        f, destination = keyboard()
        assert destination == a
        children.append(sp.Popen(["/usr/bin/python3", "-I", "-c", FIELD, "C"]))
        wait(lambda: Path("field-C").exists())
        wait(lambda: window_ids().get("C", (0, False))[1], 5)
        f = fresh()
        refused = request(7, f=f, literal="never", surface=a)
        assert refused[0] == 1, refused[:12]
        settle(0.25)
        fields = (read("A"), read("B"), read("C"))
        assert fields == ("for A", "", ""), fields
        # A press bound to A where the pointer rests on another window.
        f = fresh()
        seen = request(14, f=f)
        if seen[4] and seen[4] != a:
            assert request(10, 272, f=f, surface=a, box=(0, 0, 800, 600))[0] == 1
        print("wrong window: bound text, key and press refused 3/3, identical fields exact")
    finally:
        for child in children:
            child.terminate()
            child.wait(timeout=3)
        for n in "ABC":
            Path("field-" + n).unlink(missing_ok=True)
        settle()


wrong_window()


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
                "--start-fullscreen" if platform == "wayland" else "--window-size=700,500",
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
s.send(struct.pack("10Q",8,0,0,0,0,0,0,0,0,0))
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
