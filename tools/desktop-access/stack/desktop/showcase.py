"""Disposable desktop owner. Use compositor/session --showcase, never a login."""

import json
import os
import socket
import struct
import subprocess as s
import sys
import threading
import time
from pathlib import Path

from PIL import Image

if not __debug__:
    raise SystemExit("The showcase requires Python assertions")
sys.path.insert(0, str(Path(__file__).resolve().parent))
from paired import paired  # noqa: E402

root = Path.cwd()
assert root.name.startswith("ghost-seat-") and root == Path(os.environ["HOME"]) == Path(
    os.environ["XDG_RUNTIME_DIR"]
)
assert (root / os.environ["WAYLAND_DISPLAY"]).is_socket()
assert root / "catalog" == Path(os.environ["XDG_DATA_HOME"])
assert all(Path(d).is_relative_to(root) for d in os.environ["XDG_DATA_DIRS"].split(":"))
for fd in range(80, 84):
    os.set_inheritable(fd, False)
control = socket.socket(fileno=80)
frames = socket.socket(fileno=81)
control.settimeout(1)
frames.settimeout(1)
permit = 0


# Protocol v2 (compositor/protocol.h): an input names the surface it
# resolved to, the hit for a press or scroll, the keyboard destination for
# keys and text, resolved here on the same frame it is sent with.
def _bound(send, op, f):
    if op not in (4, 5, 6, 7, 10, 11, 13):
        return 0, (0, 0, 0, 0)
    seen = struct.unpack_from("12q", send(14, f, 0, 0, 0, (0, 0, 0, 0), b""))
    if seen[0]:
        return 0, (0, 0, 0, 0)
    if op in (5, 7, 11):
        return seen[5], (0, 0, 0, 0)
    scale = f[12] / 1000
    return seen[4], (
        max(0, int((seen[8] / 1000 - f[8]) * scale)),
        max(0, int((seen[9] / 1000 - f[9]) * scale)),
        1,
        1,
    )


def _send(op, f, a, b, surface, box, data, value=0):
    control.send(
        struct.pack("8qQ4H", op, f[1], f[2], f[5], f[30], value, a, b, surface, *box) + data
    )
    return control.recv(16000)


def call(op, f=(0,) * 32, a=0, b=0, data=b""):
    global permit
    surface, box = _bound(lambda *x: _send(*x), op, f)
    permit += 1
    reply = _send(op, f, a, b, surface, box, data, permit)
    return struct.unpack_from("12q", reply)


def sample():
    start = time.monotonic_ns()
    call(1)
    while True:
        frame = struct.unpack("32q", frames.recv(256))
        if frame[0] == 1 and frame[3] and frame[10] == 1920 and frame[4] >= start:
            return frame


def act(op, a=0, b=0, data=b""):
    for _ in range(8):
        status = call(op, sample(), a, b, data)[0]
        if status == 1:
            continue  # Guaranteed zero delivery only.
        assert status == 0, (op, status)
        return
    raise RuntimeError("scene changing")


def wait(delay):
    until = time.monotonic() + delay
    while time.monotonic() < until:
        call(8)
        time.sleep(0.07)


out = Path(sys.argv[1])
out.mkdir()
os.environ["SWAYSOCK"] = str(next(root.glob("sway-ipc*")))
bus = s.Popen(["dbus-daemon", "--session", "--nofork", "--print-address=1"], stdout=s.PIPE)
os.environ["DBUS_SESSION_BUS_ADDRESS"] = bus.stdout.readline().decode().strip()
apps = root / "catalog/applications"
apps.mkdir()
names = ["Browser", "Files", "Terminal", "Text Editor", "Calculator", "Settings"]
icons = [
    "web-browser",
    "folder",
    "utilities-terminal",
    "text-editor",
    "accessories-calculator",
    "preferences-system",
]
for i, (name, icon) in enumerate(zip(names, icons, strict=True)):
    (apps / f"fixture{i}.desktop").write_text(
        f"[Desktop Entry]\nType=Application\nName={name}\nExec=/bin/true\nIcon={icon}\n"
    )
cfg = root / ".config/waybar/config.jsonc"
panel = json.loads(cfg.read_text())
panel["modules-left"].remove("wlr/taskbar")
# Never consult the workstation network, mixer, battery or status notifiers.
panel["modules-right"] = ["custom/status", "custom/display", "clock", "custom/lock"]
panel["custom/status"] = {"format": "  Wired        54%        87%   ", "tooltip": False}
cfg.write_text(json.dumps(panel))
s.Popen([os.environ["SHELL_FILES"] + "/shell", "--lab"])
wait(0.8)
projects = root / "Lakeshore"
projects.mkdir()
for name in ("Campsites", "Routes", "Photos", "Weather", "Tickets"):
    (projects / name).mkdir()
notes = projects / "Weekend notes.txt"
notes.write_text(
    """Friday   |   Glen Arbor

  Pick up trail maps before six.
  Meet Alex at the visitor center.

Saturday   |   Sleeping Bear Dunes

  Start at the dune climb.
  Pack lunch and a warm layer.

Sunday   |   Traverse City

  Coffee by the marina.
"""
)
html = root / "guide.html"
html.write_text("""<!doctype html><meta charset=utf-8><title>Great Lakes • Field guide</title>
<style>*{box-sizing:border-box}body{margin:0;background:#282a36;color:#f8f8f2;font:21px Ubuntu}
header{height:240px;background:linear-gradient(155deg,#ff79c6,#bd93f9 60%,#6272a4);
position:relative;overflow:hidden}
svg{width:100%;height:100%}
main{padding:32px 42px}b{color:#8be9fd;font:600 13px Ubuntu;letter-spacing:2px}
h1{font:bold 56px Georgia;margin:15px 0}
p{color:#c0d2df}
button{border:0;background:#8be9fd;color:#142635;padding:12px 17px;
border-radius:9px;font:bold 16px Ubuntu}
</style><header><svg viewBox="0 0 960 240" preserveAspectRatio="none">
<circle cx="670" cy="113" r="82" fill="#ffdaac"/>
<path fill="#8276b1" d="M0 142 Q180 8 451 130 T960 69 V240 H0Z"/>
<path fill="#53527c" d="M0 65 Q166 76 412 162 T960 86 V240 H0Z"/>
<path fill="#6272a4" d="M180 162 H960 V240 H0Z"/>
<path stroke="#ffccb5" stroke-width="3" d="M590 166h148m-127 6h90m-66 7h82m-102 9h91m-67 8h40"/>
<path fill="#44475a" d="M0 110 Q244 166 388 185 T755 240 H0Z"/>
<path fill="#303143" d="M0 149 L80 160 110 168 220 179 290 200 480 240 H0Z"/>
<g fill="#303143" id="pine">
<path d="M62 179l32-67H78l16-41H84l20-56 21 56h-10l16 41h-15l33 67Z"/></g>
<use href="#pine" transform="translate(82 62) scale(.7)"/>
<use href="#pine" transform="translate(164 91) scale(.55)"/>
<use href="#pine" transform="translate(-38 55) scale(.72)"/>
<path d="M370 59q18 -1 24 11q9 -16 29 -17M462 30q11 0 16 7q7 -9 17 -9"
stroke="#44475a" fill="none" stroke-width="3"/></svg></header>
<main><b>FIELD GUIDE &nbsp; / &nbsp; MICHIGAN</b>
<h1>Sleeping Bear Dunes</h1><p>Three days on the Lake Michigan shore</p>
<button onclick="document.querySelector('aside').hidden ^= 1">View itinerary →</button>
<aside hidden style="padding-top:32px">
<b>FRIDAY &nbsp; 01</b><p>Glen Arbor · Meet at the visitor center</p>
<b>SATURDAY &nbsp; 02</b><p>The dune climb · Follow the lakeshore trail</p>
<b>SUNDAY &nbsp; 03</b><p>Traverse City · Coffee by the marina</p></aside></main>""")
chrome = s.Popen(
    [
        "/opt/google/chrome/chrome",
        "--ozone-platform=wayland",
        "--window-size=794,489",
        "--force-dark-mode",
        "--password-store=basic",
        "--no-first-run",
        "--disable-gpu",
        "--disable-background-networking",
        "--proxy-server=http://127.0.0.1:0",
        "--disable-sync",
        "--disable-component-update",
        "--user-data-dir=" + str(root / "profile"),
        "--app=" + html.as_uri(),
    ]
)
wait(1.9)


def shot(name):
    wait(0.25)
    s.run(["grim", "-l", "2", out / (name + ".png")], check=True, timeout=2)


movie = "--movie" in sys.argv


def record():
    start = time.monotonic()
    for index in range(288):
        time.sleep(max(0, start + index / 8 - time.monotonic()))
        s.run(["grim", "-c", "-l", "1", out / f"frame{index:03}.png"], check=True, timeout=2)


def pause(delay):
    if movie:
        wait(delay)


if movie:
    recorder = threading.Thread(target=record)
    recorder.start()
shot("half")
if movie:
    wait(2)
    act(3, 146, 536)
    wait(0.5)
    act(10, 272)
    wait(2.5)
    act(10, 272)
    wait(1)
s.Popen(["gnome-text-editor", "--new-window", notes])
wait(1.2)
pause(3)
s.Popen(["nautilus", "--new-window", projects])
wait(1.3)
pause(3)
s.Popen(
    [
        "foot",
        "-T",
        "Terminal",
        "sh",
        "-c",
        'printf "\\033[1;35mWEEKEND   /   LAKESHORE\\033[0m\\n\\n'
        "  Fri    Glen Arbor            \\033[32mReady\\033[0m\\n"
        "  Sat    Sleeping Bear Dunes   \\033[32mReady\\033[0m\\n"
        "  Sun    Traverse City         \\033[36mPlanning\\033[0m\\n\\n"
        '\\033[35m❯\\033[0m  "; sleep 60',
    ]
)
wait(1)


def corner():
    # Includes wallpaper, shadow, antialiased border and translucent client.
    box = (60, 690, 620, 830)
    f = sample()
    base = f[6] * 36 * 1024 * 1024
    seq = struct.pack("Q", f[2])
    assert os.pread(83, 8, base) == seq
    pixels = os.pread(83, f[14] * f[11], base + 8)
    assert os.pread(83, 8, base) == seq
    return Image.frombytes("RGB", (1920, 1080), pixels, "raw", "BGRX", f[14]).crop(box).tobytes()


shot("windows")
if not movie:
    if os.getenv("GHOST_BASE") == "swayfx":
        (clean, plain), windows = paired(call, sample, frames)
        print("geometry", windows)
        assert windows and clean.tobytes() != plain.tobytes()
        clean.save(out / "clean.png")
        plain.save(out / "plain.png")
        clean.crop((38, 648, 806, 1080)).resize((1920, 1080)).save(out / "corner.png")
    before = corner()
    with Image.open(out / "windows.png") as image:
        assert image.convert("RGB").crop((60, 690, 620, 830)).tobytes() == before
    act(15, data=struct.pack("4B2H", 1, 1, 5, 0, 95, 735))
    wait(0.2)
    assert corner() == before
    call(9)
pause(2)
s.run(
    [
        "notify-send",
        "-t",
        "12000",
        "-a",
        "Field guide",
        "Route saved",
        "Three stops along Lake Michigan",
    ]
)
wait(0.4)
shot("notification")
pause(1.5)
payload = b"".join(
    struct.pack("4B2H", 1, 1, i, 0, x, y)
    for i, (x, y) in enumerate([(1089, 693), (1253, 693), (1417, 693)], 1)
)
payload += struct.pack("4B4H", 4, 2, 0, 0, 328, 585, 218, 539)
act(15, data=payload)
if not movie:
    bubble = struct.pack("4B4H", 7, 2, 0, 0, 1430, 792, 1440, 792)
    act(15, data=payload + bubble)
shot("marks")
if movie:
    for x in range(970, 1451, 12):
        trail = struct.pack("4B", 7, 5, 0, 0) + b"".join(
            struct.pack("2H", x - offset, 792) for offset in (40, 30, 20, 10, 0)
        )
        act(15, data=payload + trail)
        wait(0.06)
    act(15, data=payload)
    wait(1)
launcher = s.Popen(["fuzzel"])
wait(0.5)
shot("launcher")
pause(3)
launcher.terminate()
call(9)
if movie:
    wait(0.6)
    act(3, 1560, 311)
    wait(0.3)
    # A focus change can return uncertain. Never repeat the click.
    evidence = call(14, sample())
    assert evidence[0] == 0 and evidence[4] == evidence[6] != 0
    status = call(10, sample(), 272)[0]
    assert status in (0, 3)
    wait(0.5)
    after = call(14, sample())
    assert after[0] == 0 and after[5] == evidence[4]
    while recorder.is_alive():
        wait(0.15)
    recorder.join()
    assert len(list(out.glob("frame*.png"))) == 288
chrome.terminate()
chrome.wait(timeout=3)
