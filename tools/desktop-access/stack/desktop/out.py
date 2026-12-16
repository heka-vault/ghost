import ctypes
import os
import signal
import subprocess as s
import sys
import time
from pathlib import Path

p = Path(sys.argv[1])
assert (
    Path.cwd() == Path(os.environ["HOME"]) == Path(os.environ["XDG_RUNTIME_DIR"])
    and Path.cwd().name.startswith("ghost-stack-")
    and (Path.cwd() / "wayland-1").is_socket()
    and os.environ["WAYLAND_DISPLAY"] == "wayland-1"
)
m = ctypes.CDLL(str(Path.cwd() / "mouse.so"))
m.setup()
proc = s.Popen(
    [
        "/usr/bin/python3",
        Path.cwd() / "session",
        "--nested",
        p,
        "/usr/bin/python3",
        "-IBu",
        Path(__file__).with_name("owner.py"),
        p,
        Path.cwd(),
    ]
)


def snap(n):
    s.run(["grim", p / ("test" + str(n) + ".png")], check=True)


def wait(n):
    while not Path(str(n)).exists():
        if proc.poll() is not None:
            raise RuntimeError("seat exited early")
        time.sleep(0.05)


def drag(a, b, c, d):
    m.pos(a, b)
    time.sleep(0.35)
    m.btn(272, 1)
    for i in range(1, 26):
        m.pos(round(a + (c - a) * i / 25), round(b + (d - b) * i / 25))
        time.sleep(0.04)
    m.btn(272, 0)
    time.sleep(0.5)


def click(a, b):
    m.pos(a, b)
    time.sleep(0.25)
    m.btn(272, 1)
    time.sleep(0.09)
    m.btn(272, 0)
    time.sleep(0.7)


def step(name):
    wait("ready" + name)
    snap(name)
    Path(name).touch()


wait("readystart")
snap(0)
rec = s.Popen(
    [
        "wf-recorder",
        "-D",
        "-y",
        "-f",
        p / "desktop.mp4",
        "-c",
        "libx264",
        "-p",
        "threads=2",
        "-p",
        "crf=20",
        "-r",
        "24",
    ]
)
time.sleep(1.3)
click(39, 20)
snap(2)
time.sleep(0.6)
m.key(1, 1)
m.key(1, 0)
time.sleep(0.4)
step("start")
wait("readybrowser")
snap("browser0")
drag(630, 151, 3, 339)
step("browser")
wait("readyeditor")
snap("editor0")
drag(631, 158, 1275, 347)
step("editor")
wait("readyterminal")
snap("terminal0")
drag(624, 151, 450, 102)
snap("moved")
drag(852, 567, 973, 633)
snap("resized")
drag(450, 103, 3, 714)
step("terminal")
wait("readyfiles")
snap("files0")
drag(630, 157, 817, 126)
m.pos(380, 570)
step("files")
wait("readynotify")
time.sleep(1.7)
step("notify")
wait("readymarks")
time.sleep(3.2)
step("marks")
wait("readyclear")
click(174, 20)
step("clear")
wait("readydone")
time.sleep(0.8)
snap("second")
click(136, 20)
time.sleep(2)
rec.send_signal(signal.SIGINT)
assert rec.wait(timeout=6) == 0
step("done")
sys.exit(proc.wait(timeout=6))
