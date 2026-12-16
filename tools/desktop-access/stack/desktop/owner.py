import os
import socket
import struct
import subprocess as s
import sys
import time
from pathlib import Path

p = Path(sys.argv[1])
root = Path.cwd()
assert root.name.startswith("ghost-seat-") and root == Path(os.environ["HOME"]) == Path(
    os.environ["XDG_RUNTIME_DIR"]
)
assert (root / os.environ["WAYLAND_DISPLAY"]).is_socket()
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
    return struct.unpack_from("q", reply)[0]


def act(op, a=0, b=0, data=b""):
    for _ in range(8):
        start = time.monotonic_ns()
        call(1)
        while True:
            f = struct.unpack("32q", frames.recv(256))
            if f[0] == 1 and f[3] and f[10] == 1280 and f[4] >= start:
                break
        status = call(op, f, a, b, data)
        if status != 1:
            assert status == 0, (op, status)
            return
    raise RuntimeError("scene changing")


def wait(delay):
    until = time.monotonic() + delay
    while time.monotonic() < until:
        call(8)
        time.sleep(0.07)


out = Path(sys.argv[2])
os.environ["SWAYSOCK"] = str(next(root.glob("sway-ipc*")))
bus = s.Popen(["dbus-daemon", "--session", "--nofork", "--print-address=1"], stdout=s.PIPE)
os.environ["DBUS_SESSION_BUS_ADDRESS"] = bus.stdout.readline().decode().strip()
os.environ["ADW_DEBUG_COLOR_SCHEME"] = "prefer-dark"
s.run(["gsettings", "set", "org.gnome.desktop.interface", "color-scheme", "prefer-dark"])
s.Popen(["pipewire"])
wait(0.35)
s.Popen(["pipewire-pulse"])
wait(0.35)
s.run(["pactl", "load-module", "module-null-sink", "sink_name=demo"])
s.Popen(["wireplumber", "-p", "policy"])
wait(0.45)
s.run(["pactl", "set-sink-volume", "demo", "48%"])
s.Popen([p / "usr/libexec/xdg-desktop-portal-wlr"])
s.Popen([os.environ["SHELL_FILES"] + "/shell", "--lab"])
wait(1.2)
for service in ("org.freedesktop.portal.Desktop", "org.freedesktop.impl.portal.desktop.wlr"):
    info = s.check_output(
        [
            "gdbus",
            "introspect",
            "--session",
            "-d",
            service,
            "-o",
            "/org/freedesktop/portal/desktop",
        ],
        timeout=4,
    ).decode()
    assert "ScreenCast" in info and (service.endswith(".wlr") or "FileChooser" in info)
    print(
        service,
        [
            line.strip()
            for line in info.splitlines()
            if "interface " in line and ("ScreenCast" in line or "FileChooser" in line)
        ],
    )


def step(name):
    (out / ("ready" + name)).touch()
    while not (out / name).exists():
        wait(0.05)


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
<style>*{box-sizing:border-box}body{margin:0;background:#152636;color:#eff8fa;font:18px Ubuntu}
header{height:180px;background:linear-gradient(155deg,#78daba,#2e8391 60%,#174b60);
position:relative;overflow:hidden}
header:before,header:after{content:"";position:absolute;left:-10%;width:140%;
height:240px;border-radius:50%;transform:rotate(-9deg);background:#215668;top:110px}
header:after{transform:rotate(8deg);background:#173b50;top:138px}
main{padding:32px 42px}b{color:#85e2d0;font:600 13px Ubuntu;letter-spacing:2px}
h1{font:bold 46px Georgia;margin:15px 0}
p{color:#c0d2df}
button{border:0;background:#85e2d0;color:#142635;padding:12px 17px;
border-radius:9px;font:bold 16px Ubuntu}
</style><header></header><main><b>FIELD GUIDE &nbsp; / &nbsp; MICHIGAN</b>
<h1>Sleeping Bear Dunes</h1><p>Three days on the Lake Michigan shore</p>
<button>View itinerary →</button></main>""")
step("start")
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
step("browser")
s.Popen(["gnome-text-editor", "--new-window", notes])
wait(1.1)
step("editor")
s.Popen(
    [
        "foot",
        "-T",
        "Travel log",
        "sh",
        "-c",
        'printf "\\033[1;32mGREAT LAKES   /   WEEKEND TRIP\\033[0m\\n\\n'
        "Friday     Glen Arbor\\nSaturday   Sleeping Bear Dunes\\n"
        'Sunday     Traverse City\\n\\n";ls Lakeshore; sleep 55',
    ]
)
wait(0.85)
step("terminal")
s.Popen(["nautilus", "--new-window", projects])
wait(1.35)
step("files")
s.run(["notify-send", "-a", "Field guide", "Route saved", "Glen Arbor to Sleeping Bear Dunes"])
step("notify")
wait(0.45)
payload = b"".join(
    struct.pack("4B2H", 1, 1, i, 0, x, y)
    for i, (x, y) in enumerate([(663, 198), (857, 198), (1050, 198)], 1)
)
payload += struct.pack("4B4H", 4, 2, 0, 0, 945, 475, 1066, 381)
act(15, data=payload)
step("marks")
call(9)
step("clear")
s.Popen(
    [
        "foot",
        "-T",
        "Workspace 2",
        "sh",
        "-c",
        'printf "\\033[1;32mTRAIL NOTES\\033[0m\\n\\n'
        'A quiet workspace for the next trip.\\n";sleep 30',
    ]
)
wait(0.8)
step("done")
chrome.terminate()
chrome.wait(timeout=3)
wait(0.3)
