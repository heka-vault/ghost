"""Capture the disposable monitor. Identify the fixture by its cyan outline."""

import io
import subprocess
import time

import gi

gi.require_version("Gst", "1.0")
from gi.repository import GLib, Gst  # noqa: E402
from PIL import Image, ImageChops  # noqa: E402


def capture(bus, pump, origin):
    sc = "org.gnome.Mutter.ScreenCast"

    def call(path, interface, method, args=None):
        return bus.call_sync(sc, path, interface, method, args, None, 0, 2000, None).unpack()

    (session,) = call(
        "/org/gnome/Mutter/ScreenCast", sc, "CreateSession", GLib.Variant("(a{sv})", ({},))
    )
    (stream,) = call(session, sc + ".Session", "RecordMonitor", GLib.Variant("(sa{sv})", ("", {})))
    nodes = []
    bus.signal_subscribe(
        sc,
        sc + ".Stream",
        "PipeWireStreamAdded",
        stream,
        None,
        0,
        lambda *a: nodes.extend(a[5].unpack()),
    )
    call(session, sc + ".Session", "Start")
    pump(0.6)
    Gst.init(None)
    pipe = Gst.parse_launch(
        f"pipewiresrc path={nodes[0]} ! videoconvert ! video/x-raw,format=RGB !"
        " appsink name=frames max-buffers=1 drop=true sync=false"
    )
    pipe.set_state(Gst.State.PLAYING)
    sink = pipe.get_by_name("frames")

    def read():
        images = []
        deadline = time.monotonic() + 1.6
        while time.monotonic() < deadline:
            sample = sink.emit("try-pull-sample", 100000000)
            if not sample:
                continue
            buf = sample.get_buffer()
            frame = Image.frombytes("RGB", (1280, 720), buf.extract_dup(0, buf.get_size()))
            red, green, blue = frame.split()
            box = (
                ImageChops.subtract(ImageChops.darker(green, blue), red)
                .point(lambda x: 255 if x > 245 else 0)
                .getbbox()
            )
            if not box:
                continue
            x, y, r, b = box
            crop = frame.crop((x + 5, y + 5, r - 5, b - 5)).convert("L")
            if images and images[0].size == crop.size:
                diff = ImageChops.difference(images[0], crop).getbbox()
                if diff and diff[2] - diff[0] <= 3 and diff[3] - diff[1] > 8:
                    images.append(crop)
                    break
            images = [crop]
        if len(images) != 2:
            return None
        clean = ImageChops.lighter(*images)
        out = io.BytesIO()
        clean.save(out, "PPM")
        words = (
            subprocess.run(
                ["tesseract", "stdin", "stdout", "--psm", "7"],
                input=out.getvalue(),
                capture_output=True,
                timeout=3,
                check=True,
                env={"OMP_THREAD_LIMIT": "1"},
            )
            .stdout.decode()
            .rstrip("\n")
        )
        # Same mono grid and ink check as desktop::textinput::screen.
        advance = 15.64
        cell = (diff[0] - origin) / advance
        ink = {
            int((x - origin) // advance)
            for x in range(clean.width)
            if min(clean.crop((x, 0, x + 1, clean.height)).getdata()) < 128
        }
        layout = abs(cell - round(cell)) <= 0.15 and ink == {
            i for i, c in enumerate(words) if c != " "
        }
        return words, diff, round(cell), layout

    return read, lambda: pipe.set_state(Gst.State.NULL)
