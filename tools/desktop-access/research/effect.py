"""Counterexamples for visual proof of a committed edit. Synthetic pixels only."""

import io
import subprocess

from PIL import Image, ImageDraw, ImageFont


def field(text, caret=False):
    image = Image.new("L", (320, 48), 255)
    draw = ImageDraw.Draw(image)
    font = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", 24)
    draw.text((8, 6), text, fill=0, font=font)
    if caret:
        x = 9 + int(draw.textlength(text, font=font))
        draw.line((x, 8, x, 36), fill=0)
    return image


def read(image):
    data = io.BytesIO()
    image.save(data, format="PPM")
    return (
        subprocess.run(
            ["/usr/bin/tesseract", "stdin", "stdout", "--psm", "7", "-l", "eng"],
            env={"OMP_THREAD_LIMIT": "1", "LANG": "C.UTF-8"},
            input=data.getvalue(),
            capture_output=True,
            check=True,
            timeout=4,
        )
        .stdout.decode()
        .strip()
    )


def main():
    expected = "Review draft"
    blank = field("")
    shown = field(expected)
    cases = [
        # Fixture truth is whether the requested edit committed to the intended field.
        ("edit", blank, shown, True),
        ("wrong field with identical crop", blank, shown, False),
        ("preview only", blank, shown, False),
        ("blink", blank, field("", True), False),
        ("wrong suffix", blank, field(expected + "s"), False),
        ("already there", shown, shown, False),
        ("clipped edit", blank, field("Review dr"), True),
        ("caret after edit", blank, field(expected, True), True),
    ]
    answers = []
    for name, before, after, truth in cases:
        changed = before.tobytes() != after.tobytes()
        recognized = read(after)
        exact = changed and recognized == expected
        answers.append((changed, exact))
        print(name, truth, changed, exact, repr(recognized))
    assert answers[0] == answers[1] == answers[2], answers
    assert not any(answers[5]), answers
    for index, method in enumerate(("changed", "changed + exact OCR")):
        errors = [
            row[0] for row, answer in zip(cases, answers, strict=True) if row[-1] != answer[index]
        ]
        print(method, "errors", errors)


if __name__ == "__main__":
    main()
