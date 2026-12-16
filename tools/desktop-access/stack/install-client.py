#!/usr/bin/python3 -I
"""Exercise the production protocol with synthetic pixels and no Ghost configuration."""

import os
import socket
import struct
import subprocess
import sys
import time


def window():
    import gi

    gi.require_version("Gtk", "4.0")
    from gi.repository import Gtk

    app = Gtk.Application(application_id="org.ghost.InstallFixture")

    def activate(application):
        win = Gtk.ApplicationWindow(application=application, title="Ghost install fixture")
        win.set_default_size(400, 240)
        win.set_child(Gtk.Label(label="Ghost install fixture"))
        win.present()

    app.connect("activate", activate)
    app.run([])


def attach():
    for fd in range(80, 84):
        os.set_inheritable(fd, False)
    assert os.get_blocking(82) is False
    with socket.socket(fileno=80) as control, socket.socket(fileno=81) as frames:
        control.settimeout(1)
        frames.settimeout(1)
        with subprocess.Popen([sys.executable, "-I", __file__, "--window"]) as child:
            try:
                deadline = time.monotonic() + 6
                while time.monotonic() < deadline:
                    control.send(struct.pack("=10Q", 1, 0, 0, 0, 0, 0, 0, 0, 0, 0))
                    control.recv(21000)
                    frame = struct.unpack("=32Q", frames.recv(256))
                    kind, output, sequence, commit, _, epoch, slot = frame[:7]
                    if kind != 1 or not commit:
                        continue
                    offset = slot * 36 * 1024 * 1024
                    stamp = struct.pack("=Q", sequence)
                    if os.pread(83, 8, offset) != stamp:
                        continue
                    control.send(
                        struct.pack("=10Q", 17, output, sequence, epoch, frame[30], 0, 0, 0, 0, 0)
                    )
                    catalog = control.recv(21000)[96:]
                    for record in struct.iter_unpack("=8q64s64s128s", catalog):
                        title = record[-1].split(b"\0", 1)[0]
                        if record[1] == output and title == b"Ghost install fixture":
                            return
                raise RuntimeError(
                    "No readable frame and matching fixture window arrived from Sway."
                )
            finally:
                child.terminate()
                try:
                    child.wait(timeout=2)
                except subprocess.TimeoutExpired:
                    child.kill()


if __name__ == "__main__":
    if sys.argv[1:] == ["--window"]:
        window()
    else:
        attach()
