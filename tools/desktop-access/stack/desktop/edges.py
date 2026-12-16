"""Run as compositor/session --showcase PREFIX /usr/bin/python3 -IBu .../edges.py OUT."""

import os
import struct
import subprocess
import sys
import time
from pathlib import Path

import gi
from PIL import Image, ImageChops

here = Path(__file__).resolve().parent
sys.path[:0] = [str(here), str(here.parents[1] / "day/native")]
from paired import paired  # noqa: E402
from run import Seat, words  # noqa: E402

gi.require_version("Gtk", "4.0")
from gi.repository import GLib, Gtk  # noqa: E402

assert __debug__ and Path.cwd() == Path(os.environ["HOME"]) == Path(os.environ["XDG_RUNTIME_DIR"])


def fixture(name):
    win = Gtk.Window(title=name + " fixture", decorated=False)
    css = Gtk.CssProvider()
    css.load_from_data(b"""
        window {background:#282a36; border-radius:0; box-shadow:none;}
        window.glass {background:rgba(40,42,54,0.23);}
        button {background:#8be9fd; color:#282a36; border:0; border-radius:0;
                box-shadow:none; font: bold 24px Sans;}
        label {font: bold 24px Sans;}
    """)
    Gtk.StyleContext.add_provider_for_display(win.get_display(), css, 900)
    if name == "Glass":
        win.add_css_class("glass")
    else:
        layout = Gtk.Fixed()
        win.set_child(layout)
        for label, x, y in [("Corner", 0, 0), ("Edge", 0, 200), ("Beacon", 300, 210)]:
            button = Gtk.Button(label=label)
            button.set_size_request(150, 64)
            button.connect("clicked", lambda _, name=label: Path(name).touch())
            layout.put(button, x, y)
    win.present()
    GLib.MainLoop().run()


if sys.argv[1] in ("Edge", "Glass"):
    fixture(sys.argv[1])
    sys.exit()

seat = Seat()
out = Path(sys.argv[1])
out.mkdir()


def frame():
    return seat.sample(1920)[0]


def catalog():
    for _ in range(10):
        header, data = seat.call(17, frame())
        if not header[0]:
            return {
                r[-1].rstrip(b"\0").decode(): r[:8]
                for r in struct.iter_unpack("8q64s64s128s", data)
            }
    raise TimeoutError("catalog")


def launch(name):
    child = subprocess.Popen([sys.executable, "-IB", __file__, name])
    for _ in range(60):
        if name + " fixture" in catalog():
            time.sleep(0.3)
            return child
    raise TimeoutError(name)


def pair():
    return paired(seat.call, frame, seat.frames)


def click(name, x, y):
    assert seat.call(3, frame(), x, y)[0] == 0
    f = frame()
    seen = seat.call(14, f)
    assert seen[4] == seen[5] == seen[6] == target, seen[:12]
    assert seat.call(10, f, 272)[0] in (0, 3)
    time.sleep(0.15)
    assert Path(name).exists(), name
    print("verified", name, x, y)


# Use the real exclusive zone, with no network, tray or audio services.
bus = subprocess.Popen(
    ["dbus-daemon", "--session", "--nofork", "--print-address=1"], stdout=subprocess.PIPE
)
os.environ["DBUS_SESSION_BUS_ADDRESS"] = bus.stdout.readline().decode().strip()
bar = subprocess.Popen(
    ["waybar", "-c", "/dev/stdin", "-s", str(Path.home() / ".config/waybar/style.css")],
    stdin=subprocess.PIPE,
)
bar.stdin.write(
    b'{"layer":"top","height":42,"modules-left":["custom/apps"],"custom/apps":{"format":"Lab"}}'
)
bar.stdin.close()
time.sleep(0.4)
edge = launch("Edge")
target = catalog()["Edge fixture"][0]
(clean, plain), geometry = pair()
print("geometry", geometry)
_, x, y, w, h, radius, *shadow = next(row for row in geometry if row[0] == target)
assert radius == 14 and shadow == [26, 19, 26, 33]
assert clean.getpixel((x, y)) != plain.getpixel((x, y))
assert plain.getpixel((x, y)) == (139, 233, 253)


# Find candidate rectangles by their interior fill, then read each one.
def locate(image):
    mask = image.getchannel("G").point(lambda v: 255 if v > 210 else 0)
    targets = {}
    for top in range(image.height):
        row = mask.crop((0, top, image.width, top + 1)).getbbox()
        if not row:
            continue
        left, _, right, _ = row
        bottom = top
        while bottom < image.height and mask.getpixel((left, bottom)):
            bottom += 1
        if bottom <= top:
            continue
        bounds = (left, top, right, bottom)
        mask.paste(0, bounds)
        for word, a, b in words(image.crop(bounds), "7"):
            targets[word] = (left + a, top + b)
    return targets


targets = locate(plain.crop((x, y, x + w, y + h)))
print("targets", targets)
for label in ("Corner", "Edge"):
    a, b = targets[label]
    px, py = x + a, y + b
    stroke = struct.pack("4B4H", 3, 2, 0, 0, px, py, px + 65, py)
    assert seat.call(15, frame(), text=stroke)[0] == 0
    time.sleep(0.15)
    subprocess.run(["grim", out / (label + ".png")], check=True)
    (clean_marked, plain_marked), _ = pair()
    ring = (px + 60, py - 4, px + 70, py + 4)
    with Image.open(out / (label + ".png")) as shot:
        assert ImageChops.difference(
            shot.convert("RGB").crop(ring), clean_marked.crop(ring)
        ).getbbox()
    assert clean_marked.crop(ring) == plain_marked.crop(ring)
    assert (255, 121, 198) not in clean_marked.crop(ring).get_flattened_data()
    seat.call(9)
    click(label, px, py)
glass = launch("Glass")
cover = subprocess.Popen(["foot", "-T", "Cover fixture", "-o", "colors.alpha=1", "sleep", "90"])
time.sleep(0.7)
(clean, plain), geometry = pair()
clean.save(out / "blur.png")
plain.save(out / "flat.png")
box = (x + 300, y + 210, x + 450, y + 274)
print("blur OCR", words(clean.crop(box), "7"), "plain OCR", words(plain.crop(box), "7"))
assert ImageChops.difference(clean.crop(box), plain.crop(box)).getbbox()
assert "Beacon" in [row[0] for row in words(plain.crop(box), "7")]
if "--blur-only" in sys.argv:
    sys.exit()


def control(index):
    wid, _, _, _, left, top, width, height = catalog()["Cover fixture"]
    assert seat.call(101, frame(), left + width - 84 + 32 * index, top + 14)[0] == 3
    time.sleep(0.4)
    print("title", index, catalog().get("Cover fixture"))
    return wid


original = catalog()["Cover fixture"][4:]
control(1)
assert catalog()["Cover fixture"][4:] == (0, 42, 1920, 1038)
control(1)
assert catalog()["Cover fixture"][4:] == original
wid = control(0)
assert catalog()["Cover fixture"][3]
assert seat.call(18, frame(), 12, wid, struct.pack("Q", 0))[0] == 0
time.sleep(0.3)
control(2)
cover.wait(timeout=3)
glass.terminate()
glass.wait(timeout=3)
time.sleep(0.4)
(revealed, _), _ = pair()
label, a, b = words(revealed.crop(box), "7")[0]
assert label == "Beacon"
click(label, box[0] + a, box[1] + b)
