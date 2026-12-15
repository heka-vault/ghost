#!/usr/bin/python3 -IB
"""Replay two synthetic 1440p screens. No desktop, credentials, or input devices.

A deliberately simple projection detector for separated, flat cards. It knows
nothing about clickability. Scores use expected rectangles only after parsing.
"""

import argparse
import csv
import io
import json
import math
import os
import subprocess
from time import perf_counter_ns

from PIL import Image, ImageChops, ImageDraw, ImageFont


def fixture(changed):
    image = Image.new("L", (2560, 1440), 32)
    draw = ImageDraw.Draw(image)
    font = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", 24)
    truth = {}
    for i, label in enumerate(
        [
            "Save draft",
            "Send later",
            "Save draft",
            "Cancel",
            "Sent" if changed else "Ready",
            "",
            "Click Send",
            "Disabled",
        ]
    ):
        x, y = 378 + 456 * (i % 4), 488 + 280 * (i // 4)
        bounds = x, y, x + 318, y + 92
        draw.rounded_rectangle((x, y, x + 317, y + 91), radius=12, fill=64)
        if label:
            draw.text((x + 159, y + 46), label, fill=86 if i == 7 else 245, font=font, anchor="mm")
        else:
            draw.ellipse((x + 138, y + 25, x + 180, y + 67), outline=240, width=4)
        truth[bounds] = label
    return image, truth


def runs(projection):
    start = None
    for i, value in enumerate([*projection, 0]):
        if value and start is None:
            start = i
        if not value and start is not None:
            if i - start >= 16:
                yield start, i
            start = None


def regions(image):
    mask = ImageChops.difference(image, Image.new("L", image.size, image.getpixel((0, 0))))
    for top, bottom in runs(mask.getprojection()[1]):
        band = mask.crop((0, top, image.width, bottom))
        for left, right in runs(band.getprojection()[0]):
            yield left, top, right, bottom


def overlaps(a, b):
    return a[0] < b[2] and a[2] > b[0] and a[1] < b[3] and a[3] > b[1]


def recognize(image, boxes, origin=(0, 0)):
    # Include PGM encoding, process start and TSV parsing in each OCR timing.
    buf = io.BytesIO()
    image.save(buf, "PPM")
    result = subprocess.run(
        ["tesseract", "stdin", "stdout", "-l", "eng", "--psm", "11", "tsv"],
        input=buf.getvalue(),
        capture_output=True,
        check=True,
        timeout=8,
        env=dict(os.environ, OMP_THREAD_LIMIT="2"),
    )
    labels = {box: [] for box in boxes}
    for row in csv.DictReader(
        io.StringIO(result.stdout.decode()), delimiter="\t", quoting=csv.QUOTE_NONE
    ):
        if row["level"] != "5" or not row["text"]:
            continue
        x = int(row["left"]) + origin[0]
        y = int(row["top"]) + origin[1]
        word = x, y, x + int(row["width"]), y + int(row["height"])
        hits = [box for box in boxes if overlaps(box, word)]
        if len(hits) == 1:
            labels[hits[0]].append(row["text"])
    return {box: " ".join(words) for box, words in labels.items()}


def normalize(image, boxes):
    # Estimate the background from each region's most frequent shade separately so faint
    # text need not compete with brighter labels in other controls.
    result = Image.new("L", image.size, 255)
    for box in boxes:
        part = image.crop(box)
        background = max(range(256), key=part.histogram().__getitem__)
        distance = ImageChops.difference(part, Image.new("L", part.size, background))
        threshold = distance.getextrema()[1] // 2
        result.paste(
            distance.point(lambda value, cutoff=threshold: 0 if value > cutoff else 255), box
        )
    return result


def measure(runs):
    previous, before = fixture(False)
    current, after = fixture(True)
    times = {key: [] for key in ("regions", "full_ocr", "normalized_ocr", "diff", "crop_ocr")}
    for _ in range(runs):
        start = perf_counter_ns()
        boxes = list(regions(previous))
        detected = perf_counter_ns()
        raw = recognize(previous, boxes)
        baseline = perf_counter_ns()
        labels = recognize(normalize(previous, boxes), boxes)
        read = perf_counter_ns()
        dirty = ImageChops.difference(previous, current).getbbox()
        touched = [box for box in boxes if dirty and overlaps(dirty, box)]
        selected = perf_counter_ns()
        if len(touched) != 1 or set(boxes) != set(before):
            raise ValueError("unexpected component map or change")
        box = touched[0]
        update = recognize(current.crop(box), touched, box[:2])
        end = perf_counter_ns()
        for key, duration in zip(
            times,
            [
                detected - start,
                baseline - detected,
                read - baseline,
                selected - read,
                end - selected,
            ],
            strict=True,
        ):
            times[key].append(duration / 1e6)
    return {
        "samples": runs,
        "milliseconds": {
            key: {
                f"p{q}": round(sorted(values)[math.ceil(q * runs / 100) - 1], 2) for q in (50, 95)
            }
            for key, values in times.items()
        },
        "regions": len(boxes),
        "raw_matches": sum(raw[b] == v for b, v in before.items() if v),
        "normalized_matches": sum(labels[b] == v for b, v in before.items() if v),
        "total_labels": sum(bool(v) for v in before.values()),
        "errors": [[v, labels[b]] for b, v in before.items() if labels[b] != v],
        "duplicate_labels": list(labels.values()).count("Save draft"),
        "changed_label": [after[box], update[box]],
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runs", type=int, default=20, choices=range(1, 101), metavar="1..100")
    print(json.dumps(measure(parser.parse_args().runs), indent=2))
