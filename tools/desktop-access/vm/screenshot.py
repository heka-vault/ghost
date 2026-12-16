"""Read one raw framebuffer update from QEMU's local VNC socket (RFB 3.8)."""

import socket
import struct
import sys

from PIL import Image

with socket.socket(socket.AF_UNIX) as client:
    client.settimeout(12)
    client.connect("vnc")
    read = client.makefile("rb").read
    send = client.sendall
    if read(12) != b"RFB 003.008\n":
        raise RuntimeError("Expected QEMU RFB 3.8")
    send(b"RFB 003.008\n")
    if 1 not in read(read(1)[0]):
        raise RuntimeError("Unexpected VNC authentication")
    send(b"\x01")
    if read(4) != bytes(4):
        raise RuntimeError("VNC handshake failed")
    send(b"\x01")
    width, height, length = struct.unpack(">HH16xI", read(24))
    read(length)
    send(struct.pack(">4xBBBBHHHBBB3x", 32, 24, 0, 1, 255, 255, 255, 16, 8, 0))
    send(struct.pack(">BBHHHH", 3, 0, 0, 0, width, height))
    frame = Image.new("RGB", (width, height))
    kind, count = struct.unpack(">BxH", read(4))
    if kind or not count:
        raise RuntimeError("No framebuffer update")
    for _ in range(count):
        x, y, w, h, encoding = struct.unpack(">HHHHI", read(12))
        if encoding:
            raise RuntimeError("Expected raw VNC pixels")
        tile = Image.frombytes("RGB", (w, h), read(w * h * 4), "raw", "BGRX")
        frame.paste(tile, (x, y))
    frame.save(sys.argv[1])
