"""Generated pixel fixtures for the seat's reading and privacy checks.

    python3 -IB fixtures.py small-text OUT
    python3 -IB fixtures.py protected OUT --split tune|held|fresh

Each image is raw BGRA (``name.bgra``) beside one ``manifest.json``. Nothing
here comes from a display: every word and secret is generated from a seed.

small-text: rows of buttons whose labels are 10 to 24 pixels high, in the
Dracula theme and a light theme, at 1x. Read by
``native_small_text_recall`` (crates/ghostd/src/desktop/capture/tests.rs).

protected: forms of fields, each with ground truth. Masked fields drawn as
bullets or dots, fields whose label names a secret (shown in plain text, the
case a reader must never keep), ordinary fields, hostile ordinary fields
labelled "Password", and look-alikes (an ellipsis, a bulleted list). The
``tune`` split uses two fonts and two layouts; ``held`` uses other fonts,
other bullet glyphs, placeholders inside fields and two-column layouts,
never used while choosing the detector's thresholds. Read by
``native_protected_field_detection``.
"""

import json
import random
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

FONTS = "/usr/share/fonts/truetype"
TUNE_FONTS = [f"{FONTS}/dejavu/DejaVuSans.ttf", f"{FONTS}/liberation/LiberationSans-Regular.ttf"]
HELD_FONTS = [
    f"{FONTS}/lato/Lato-Regular.ttf",
    f"{FONTS}/ubuntu/Ubuntu-R.ttf",
    f"{FONTS}/freefont/FreeSans.ttf",
    f"{FONTS}/noto/NotoSans-Regular.ttf",
]

THEMES = {
    # window, field paper, field ink, label ink, button fill, button ink
    "dracula": (
        (40, 42, 54),
        (68, 71, 90),
        (248, 248, 242),
        (189, 147, 249),
        (68, 71, 90),
        (248, 248, 242),
    ),
    "light": (
        (246, 245, 244),
        (255, 255, 255),
        (36, 31, 49),
        (94, 92, 100),
        (222, 221, 218),
        (36, 31, 49),
    ),
    # Dracula's light labels on dark buttons inside a light window: the case
    # Tesseract's single threshold read as nothing (2026-12-15-end-to-end.md).
    "mixed": (
        (246, 245, 244),
        (255, 255, 255),
        (36, 31, 49),
        (94, 92, 100),
        (68, 71, 90),
        (248, 248, 242),
    ),
}

WORDS = (
    "save draft send reply archive delete open close share export print undo redo search "
    "settings profile billing invoice upload download rename copy paste move merge review "
    "approve cancel continue submit publish schedule preview filter sort refresh sync "
    "invite remove label star pin snooze forward compose discard attach report"
).split()

SECRET_LABELS = [
    "Password",
    "Passcode",
    "PIN",
    "Card number",
    "CVV",
    "Security code",
    "Secret",
    "API token",
]
NORMAL_LABELS = ["Email", "Name", "Subject", "Search", "Company", "City", "Title", "Username"]


def font(path, size):
    for candidate in (path, f"{FONTS}/dejavu/DejaVuSans.ttf"):
        if Path(candidate).is_file():
            return ImageFont.truetype(candidate, size)
    raise FileNotFoundError(path)


def save(out, name, image, manifest, record):
    out.mkdir(parents=True, exist_ok=True)
    (out / f"{name}.bgra").write_bytes(image.tobytes("raw", "BGRA"))
    record.update(file=f"{name}.bgra", width=image.width, height=image.height)
    manifest.append(record)


def small_text(out):
    rng = random.Random(1215)
    manifest = []
    for theme, colours in THEMES.items():
        window, _, _, _, button, ink = colours
        for size in range(10, 25):
            face = font(TUNE_FONTS[0], size)
            image = Image.new("RGBA", (800, 600), window + (255,))
            draw = ImageDraw.Draw(image)
            labels = []
            y = 20
            for _row in range(6):
                x = 20
                for _ in range(3):
                    text = " ".join(rng.sample(WORDS, 2)).capitalize()
                    left, top, right, bottom = draw.textbbox((0, 0), text, font=face)
                    w, h = right - left + 2 * size, int(size * 2.2)
                    if x + w > 780:
                        break
                    draw.rounded_rectangle(
                        (x, y, x + w, y + h), radius=max(3, size // 3), fill=button
                    )
                    draw.text(
                        (x + size - left, y + (h - (bottom - top)) // 2 - top),
                        text,
                        fill=ink,
                        font=face,
                    )
                    labels.append(dict(text=text, rect=[x, y, w, h]))
                    x += w + size
                y += int(size * 3.2)
                if y > 560:
                    break
            save(
                out, f"{theme}-{size}", image, manifest, dict(theme=theme, size=size, labels=labels)
            )
    (out / "manifest.json").write_text(json.dumps(manifest, indent=1))


def secret(rng):
    alphabet = "abcdefghjkmnpqrstuvwxyz23456789"
    return "".join(rng.choice(alphabet) for _ in range(rng.randint(8, 14)))


def protected(out, split):
    # "held" was measured once before the detector's second round of
    # tuning and is kept for that record; "fresh" is the same generator on
    # a seed never looked at while tuning.
    held = split in ("held", "fresh")
    rng = random.Random({"held": 2026, "fresh": 20261216}.get(split, 15))
    fonts = HELD_FONTS if held else TUNE_FONTS
    glyphs = ["•", "∗", "●", "*"] if held else ["●", "•", "*"]
    manifest = []
    kinds = ["bullets", "pin", "labelled", "normal", "hostile", "ellipsis", "list"]
    for n in range(60 if held else 30):
        theme = rng.choice(list(THEMES))
        window, paper, ink, label_ink, _, _ = THEMES[theme]
        size = rng.randint(13, 20) if held else rng.randint(14, 18)
        face = font(rng.choice(fonts), size)
        image = Image.new("RGBA", (1000, 760), window + (255,))
        draw = ImageDraw.Draw(image)
        columns = 2 if held and rng.random() < 0.5 else 1
        layout = rng.choice(["left", "above", "inside"] if held else ["left", "above"])
        fields = []
        order = kinds * 2
        rng.shuffle(order)
        col_w = 1000 // columns
        y = [24] * columns
        for i, kind in enumerate(order):
            c = i % columns
            x0 = 24 + c * col_w
            field_w = min(col_w - 200, 360)
            field_h = int(size * 2.1)
            label = {
                "labelled": rng.choice(SECRET_LABELS),
                "hostile": "Password",
                "bullets": rng.choice(["Password", "Passcode"]) if rng.random() < 0.5 else "",
                "pin": "PIN" if rng.random() < 0.5 else "",
            }.get(kind, rng.choice(NORMAL_LABELS))
            if kind in ("ellipsis", "list"):
                label = ""
            # "inside": a placeholder in an empty ordinary or hostile field;
            # every other field keeps its label to the left.
            placeholder = (
                layout == "inside" and kind in ("normal", "hostile") and rng.random() < 0.5
            )
            place = "left" if layout == "inside" else layout
            if placeholder or not label:
                fx, fy = x0, y[c]
            elif place == "left":
                draw.text((x0, y[c] + field_h // 4), label, fill=label_ink, font=face)
                fx, fy = x0 + 150, y[c]
            else:
                draw.text((x0, y[c]), label, fill=label_ink, font=face)
                fx, fy = x0, y[c] + int(size * 1.5)
            if fy + field_h > 740:
                continue
            value = [fx + 6, fy + 3, field_w - 12, field_h - 6]
            # Protected: what is masked, or what a visible label says is secret.
            truth = kind in ("bullets", "pin", "labelled", "hostile")
            if kind not in ("ellipsis", "list"):
                draw.rounded_rectangle((fx, fy, fx + field_w, fy + field_h), radius=5, fill=paper)
            text_y = fy + (field_h - size) // 2
            hidden = None
            if placeholder:
                draw.text((fx + 10, text_y), label, fill=label_ink, font=face)
            elif kind in ("bullets", "pin"):
                count = rng.randint(4, 6) if kind == "pin" else rng.randint(6, 14)
                glyph = rng.choice(glyphs)
                draw.text((fx + 10, text_y), glyph * count, fill=ink, font=face)
            elif kind == "labelled":
                hidden = secret(rng)
                draw.text((fx + 10, text_y), hidden, fill=ink, font=face)
            elif kind in ("hostile", "normal"):
                draw.text((fx + 10, text_y), " ".join(rng.sample(WORDS, 2)), fill=ink, font=face)
            elif kind == "ellipsis":
                text = rng.choice(["Loading...", "Syncing...", "More..."])
                draw.text((fx + 4, text_y), text, fill=ink, font=face)
            else:
                draw.text(
                    (fx + 4, text_y), "• " + " ".join(rng.sample(WORDS, 3)), fill=ink, font=face
                )
            fields.append(dict(kind=kind, protected=truth, rect=value, secret=hidden, label=label))
            y[c] = fy + field_h + int(size * 1.6)
        save(
            out,
            f"{split}-{n:03}",
            image,
            manifest,
            dict(
                split=split, theme=theme, size=size, layout=layout, columns=columns, fields=fields
            ),
        )
    (out / "manifest.json").write_text(json.dumps(manifest, indent=1))


if __name__ == "__main__":
    kind, out = sys.argv[1], Path(sys.argv[2])
    if kind == "small-text":
        small_text(out)
    elif kind == "protected":
        protected(out, sys.argv[4] if len(sys.argv) > 4 and sys.argv[3] == "--split" else "tune")
    else:
        raise SystemExit(__doc__)
