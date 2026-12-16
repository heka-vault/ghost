"""Check local, unpublished showcase output. Review all distinct OCR text locally."""

import getpass
import hashlib
import os
import socket
import subprocess
import sys
import tempfile
from pathlib import Path

from PIL import Image

root = Path(sys.argv[1])
blocked = (
    getpass.getuser(),
    socket.gethostname().split(".")[0],
    "/home/",
    "/tmp/",
    "ghost-seat-",
    "chrome",
    "chromium",
    "nautilus",
    "gnome",
    "foot",
    "waybar",
    "mako",
    "fuzzel",
    "sway",
)
seen = set()
words = set()
flagged = []
with tempfile.TemporaryDirectory() as tmp:
    subprocess.run(
        [
            "ffmpeg",
            "-v",
            "error",
            "-threads",
            "2",
            "-i",
            root / "desktop.mp4",
            "-threads",
            "2",
            Path(tmp) / "%03d.png",
        ],
        check=True,
    )
    frames = sorted(Path(tmp).glob("*.png"))
    if len(frames) != 288:
        raise ValueError("expected 36 seconds at 8 fps")
    images = frames + sorted(root.glob("*.png"))
    for path in images:
        with Image.open(path) as image:
            if image.size != (1920, 1080):
                raise ValueError(path.name)
            key = hashlib.sha256(image.convert("RGB").tobytes()).digest()
        if key in seen:
            continue
        seen.add(key)
        text = subprocess.check_output(
            ["tesseract", path, "stdout", "--psm", "11"],
            env=dict(os.environ, OMP_THREAD_LIMIT="1"),
            text=True,
            timeout=10,
        )
        words.update(text.splitlines())
        if any(name.casefold() in text.casefold() for name in blocked):
            flagged.append(path.name)
print(
    len(images), "images,", len(seen), "distinct. Review OCR and inspect the scenes before sharing."
)
print(*sorted(words), sep="\n")
if flagged:
    raise SystemExit(f"Review possible identifiers in {flagged}")
