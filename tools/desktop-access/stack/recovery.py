"""Destructive cases inside a disposable compositor/session --lab build only."""

import os
import signal
import struct
import subprocess
import sys
import time
from pathlib import Path

here = Path(__file__).resolve().parent
sys.path.insert(0, str(here.parent / "day/native"))
from run import Seat  # noqa: E402


def witness():
    import gi

    gi.require_version("Gtk", "4.0")
    from gi.repository import GLib, Gtk

    win = Gtk.Window(title="Recovery witness")
    win.fullscreen()
    menu = Gtk.MenuButton(label="Grab")
    pop = Gtk.Popover()
    pop.set_child(Gtk.Label(label="Pointer grab"))
    menu.set_popover(pop)
    box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
    box.append(menu)
    box.append(Gtk.Label(label="Witness", vexpand=True))
    win.set_child(box)
    click = Gtk.GestureClick()
    click.set_propagation_phase(Gtk.PropagationPhase.CAPTURE)

    def event(name):
        with Path("events").open("a") as out:
            print(name, time.monotonic_ns(), file=out)

    for name in ("pressed", "released"):
        click.connect(name, lambda *_, name=name: event(name))
    win.add_controller(click)
    win.present()
    GLib.MainLoop().run()


def wait(test):
    deadline = time.monotonic() + 3
    while not test():
        if time.monotonic() > deadline:
            raise TimeoutError(test)
        time.sleep(0.005)


def count(name):
    return Path("events").read_text().count(name) if Path("events").exists() else 0


def sample():
    return seat.sample(800)[0]


def move(x, y):
    assert seat.call(3, sample(), x, y)[0] == 0
    time.sleep(0.12)


def hold():
    move(210, 180)
    n = count("pressed")
    f = sample()
    assert seat.call(4, f, 272, 1)[0] == 0
    wait(lambda: count("pressed") == n + 1)
    return sample()


def exercise():
    if os.environ["GHOST_REPLACEMENT"] == "0":
        subprocess.Popen(["/usr/bin/python3", "-IB", __file__, "--witness"])
        time.sleep(0.8)
        f = hold()
        move(250, 200)
        Path("before").write_text(f"{f[30]} {time.monotonic_ns()}")
        os.kill(os.getpid(), signal.SIGKILL)
    old, start = map(int, Path("before").read_text().split())
    wait(lambda: count("released") == 1)
    release = int(Path("events").read_text().splitlines()[1].split()[1])
    ack = seat.call(8)
    assert ack[0] == 3 and ack[2] > old, ack[:12]
    f = sample()
    assert seat.call(3, f, 310, 210)[0] == 2
    assert seat.call(16, sample())[0] == 0
    assert seat.call(3, f, 310, 210)[0] == 1
    print(
        "owner kill to release ms",
        (release - start) / 1e6,
        "restart ms",
        (time.monotonic_ns() - start) / 1e6,
    )
    for transition in (0, 1, 2, 3):
        f = hold()
        n = count("released")
        result = seat.call(100, f, transition)
        print("transition", transition, result[:4], f[30])
        assert result[0] == 0
        wait(lambda n=n: count("released") == n + 1)
        time.sleep(0.35)
        ack = seat.call(8)
        assert ack[0] == 3 and ack[2] > f[30], ack[:4]
        assert seat.call(10, f, 272)[0] == 1
        after = sample()
        assert after[12] == (2000 if transition == 0 else 1000)
        if transition == 3:
            assert seat.sample(1920)[0][1] != after[1]
    print("fullscreen, scale and hotplug releases", count("released"))
    move(300, 15)
    assert seat.call(10, sample(), 272)[0] in (0, 3)
    time.sleep(0.2)
    seat.call(1)
    deadline = time.monotonic() + 3
    while time.monotonic() < deadline:
        f = struct.unpack("32q", seat.frames.recv(256))
        if f[0] != 1 or f[10] != 800:
            continue
        r = seat.call(14, f)
        if r[0] == 1:
            continue
        assert r[0] == 2, r[:12]
        assert seat.call(3, f, 250, 210)[0] == 1
        print("grab blocked", r[:12])
        return
    raise TimeoutError("grab not observed")


if __name__ == "__main__":
    if "--witness" in sys.argv:
        assert Path.cwd().name.startswith("ghost-seat-")
        witness()
    else:
        seat = Seat()
        exercise()
