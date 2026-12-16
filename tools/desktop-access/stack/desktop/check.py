"""Regression checks on the parent recorder's lossless frames, before H.264 compression."""

import json
import subprocess
import sys
from pathlib import Path

from PIL import Image

prefix = Path(sys.argv[1])
video = prefix / "desktop.mp4"
metadata = json.loads(
    subprocess.check_output(
        ["ffprobe", "-v", "error", "-show_streams", "-of", "json", video], timeout=5
    )
)
(stream,) = metadata["streams"]
assert (stream["width"], stream["height"]) == (1280, 720)
assert 30 <= float(stream["duration"]) <= 60 and video.stat().st_size < 15_000_000
# Sample areas away from text. Theme colours and coordinates are deliberate fixtures.
for frame, x, y, expected in [
    ("browser", 639, 60, "74ceca"),  # right border of left half
    ("editor", 1100, 100, "1d1d20"),
    ("moved", 71, 95, "234451"),
    ("moved", 900, 500, "1d1d20"),
    ("resized", 900, 500, "131e2a"),
    ("terminal", 10, 389, "234451"),  # lower left quarter
    ("notify", 1000, 77, "152334"),
    ("marks", 665, 183, "141e51"),
    ("marks", 859, 183, "141e51"),
    ("marks", 1052, 183, "141e51"),
    ("marks", 958, 465, "fa3861"),
    ("second", 128, 15, "131e2a"),
    ("done", 169, 15, "131e2a"),
    ("done", 958, 465, "1d1d20"),
]:
    with Image.open(prefix / f"test{frame}.png") as image:
        actual = bytes(image.getpixel((x, y))[:3]).hex()
    assert actual == expected, (frame, x, y, actual, expected)
print("Desktop frame checks passed")
