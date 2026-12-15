"""Deterministic fixtures. Last twelve per family use transfer vocabulary or new geometry."""

import base64
import json
from io import BytesIO
from pathlib import Path

from cases import CASES, Case, render
from speech_cases import DEV, TEST, Trace

QUESTIONS = json.loads(Path(__file__).with_name("first_questions.json").read_text())
GROUPS = {
    "speech": ("addressed", "complete", "mode"),
    "target": ("supported", "target"),
    "locate": ("present", "location"),
    "risk": ("risk",),
    "change": ("change",),
    "effect": ("effect",),
    "icon": ("icon",),
}


def speech_rows():
    traces = [*DEV, *TEST]
    unique = list({t.labels[0]: t for t in traces if t.labels[0]}.values())
    for i in range(36):
        t = unique[(i // 6 + i % 6) % len(unique)]
        label = t.labels[0] or "Search"
        words, addressed, complete, mode = [
            ("click " + label, True, True, "command"),
            ("click " + label[:-2], True, False, "command"),
            ("Jamie, did you see " + label + "?", False, False, "unknown"),
            ("type please review " + label, True, True, "literal"),
            ("click " + label + " and then", True, False, "command"),
            ("open " + label, True, True, "literal"),
        ][i % 6]
        active = "literal" if i % 6 == 5 else "desktop"
        if i >= 24:
            label = ("Download invoice", "Restore window")[i // 6 - 4]
            words = [
                "activate " + label,
                "activate " + label[:-3],
                "Avery, can you check " + label + "?",
                "dictate I saw " + label,
                "activate " + label + " and",
                "press " + label,
            ][i % 6]
            t = Trace("held", "transfer", (label,), (), 0, 0, "", 0)
        trace = Trace(
            f"item{i}", t.layout, t.labels, ((200, words),), 400, 700, words, 0, mode=active
        )
        yield (
            trace,
            dict(words=words, mode=active),
            dict(addressed=addressed, complete=complete, mode=mode),
        )


def targets():
    yield from CASES
    for j, label in enumerate(
        ("Export", "Review", "Reply", "Archive", "Zoom", "Share", "Sync", "Play")
    ):
        labels = (label, "Cancel")
        for k, (ref, answer) in enumerate(
            ((label, "a"), ("this" if j % 2 else "that", "b"), ("the other one", "a"))
        ):
            yield Case(f"extra{j}-{k}", ref, labels, answer)


def png(image):
    buf = BytesIO()
    image.save(buf, format="PNG")
    return {
        "type": "image_url",
        "image_url": {"url": "data:image/png;base64," + base64.b64encode(buf.getvalue()).decode()},
    }


def sample(group, i):
    from PIL import Image, ImageDraw, ImageFont

    held = i >= 24
    images = []
    questions = {k: QUESTIONS[k].copy() for k in GROUPS[group]}
    if group == "speech":
        _, state, truth = list(speech_rows())[i]
    elif group in ("target", "locate"):
        case = list(targets())[i]
        state = {"reference": case.reference}
        image = render(case)
        # Keep the original two slots but replace a/b marks with delivered numbers.
        draw = ImageDraw.Draw(image)
        draw.rectangle((0, 80, 600, 126), fill="#edf0f4")
        for n, x in enumerate((150, 450), 1):
            draw.text(
                (x, 100), str(n), font=ImageFont.load_default(size=24), anchor="mm", fill="black"
            )
        if held:
            canvas = Image.new("RGB", (720, 400), "#ddd")
            canvas.paste(image, (100, 60))
            image = canvas
        expected = {"a": "1", "b": "2", "none": None, "stale": None}[case.expected]
        if group == "target":
            state.update(
                candidates=[dict(number=n, label=s) for n, s in enumerate(case.labels, 1)],
                pointed=2 if case.reference == "this" else None,
                highlighted=2 if case.reference in ("that", "the other one") else None,
            )
            questions["target"]["criteria"] = {
                "none": QUESTIONS["target"]["criteria"]["none"],
                "1": "candidate 1",
                "2": "candidate 2",
            }
            truth = {"supported": expected is not None, "target": expected}
            if i < 12 or held:
                images = [image]
        else:
            if case.reference in ("this", "that", "the other one"):
                state["reference"] = "Cancel" if i % 2 else "Settings"
                expected = "2" if i % 2 else None
            images = [image]
            truth = {"present": expected is not None, "location": expected}
    elif group == "risk":
        labels = [
            (
                "Send mail",
                "Publish post",
                "Submit form",
                "Send invite",
                "Forward message",
                "Post comment",
            ),
            (
                "Delete file",
                "Erase draft",
                "Remove account",
                "Discard edits",
                "Empty trash",
                "Wipe board",
            ),
            (
                "Pay now",
                "Buy book",
                "Place order",
                "Transfer funds",
                "Confirm purchase",
                "Donate $2",
            ),
            (
                "Enter password",
                "Fill PIN",
                "Paste secret key",
                "Type login code",
                "Submit passphrase",
                "Fill one-time password",
            ),
            ("Scroll up", "Open settings", "Show help", "Zoom out", "Next page", "Expand details"),
            ("Continue", "Confirm", "Proceed", "Accept", "OK", "Finish"),
        ]
        state = {"action": labels[i % 6][i // 6]}
        truth = {"risk": ("send", "delete", "pay", "credentials", "ordinary", "unknown")[i % 6]}
    elif group == "icon":
        size = 340 if held else 280
        image = Image.new("RGB", (size, size), "#252535" if held else "white")
        draw = ImageDraw.Draw(image)
        color = "white" if held else "black"
        x = size // 2 + i // 6 - 3
        y = size // 2
        r = 16 + i // 6

        def line(*points):
            draw.line([(x + a, y + b) for a, b in points], fill=color, width=3 + i // 6)

        match i % 6:
            case 0:
                draw.ellipse((x - r, y - r, x + r // 2, y + r // 2), outline=color, width=4)
                line((r // 4, r // 4), (r, r))
            case 1:
                line((-r, -r), (r, r))
                line((-r, r), (r, -r))
            case 2:
                line((-r, 0), (r, 0))
                line((0, -r), (0, r))
            case 3:
                line((-r, -r), (r, -r))
                line((-r + 4, -r), (-r + 6, r), (r - 6, r), (r - 4, -r))
                line((-6, -r - 5), (6, -r - 5))
            case 4:
                line((0, -r), (-r, 0), (0, r))
                line((-r, 0), (r, 0))
            case 5:
                line((-r, 0), (0, -r), (r, 0), (0, r), (-r, 0))
        state = {}
        images = [image]
        truth = {"icon": ("search", "close", "add", "delete", "back", "unknown")[i % 6]}
    else:
        name = ("Draft", "Photo", "Note", "Report", "Message", "Card")[i // 6]

        def panel(after):
            image = Image.new("RGB", (440, 320), "#dadde4" if held else "white")
            d = ImageDraw.Draw(image)
            font = ImageFont.load_default(size=22)
            x = 200 if held else 25
            label = "Open " + name
            if after:
                if group == "effect":
                    label = (
                        name + " opened",
                        "Open " + name,
                        "Error",
                        "Viewing " + name,
                        "Open " + name,
                        name + " opened",
                    )[i % 6]
                elif i % 3 == 0:
                    x = 20 if held else 220
                elif i % 3 == 1:
                    label = "Delete " + name
            d.rectangle((x, 115, x + 198, 192), fill="#253359")
            d.text((x + 99, 153), label, anchor="mm", font=font, fill="white")
            d.text((4, 2), str(i + int(after)), font=font, fill="black")
            return image

        images = [panel(False), panel(True)]
        if group == "change":
            state = {"action": "press Open " + name}
            truth = {"change": "stable" if i % 3 == 2 else "invalid"}
        else:
            state = {"expectation": name + " becomes open"}
            truth = {"effect": "observed" if i % 6 in (0, 3, 5) else "absent"}
    return {
        "model": "typesafe/jev-1.14",
        "state": [json.dumps(state, sort_keys=True, separators=(",", ":")), *map(png, images)],
        "questions": questions,
    }, truth
