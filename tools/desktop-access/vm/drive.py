"""Play real-time speech through QEMU. Never inject an action or a transcript."""

import array
import json
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = Path.home() / "vm/ghost"
# Single place for the #258 dictation punctuation rule (decided with FLOW):
# the recogniser's sentence punctuation is kept (consistent with local voice notes).
DICTATION_PUNCTUATION_RULE = "keep_recogniser_punctuation"
WRITE_EXPECTED_TEXT = "I'm trying this by voice."
DICTATION_EXPECTED_TEXT = "Ghost types every word I say. Then I send it."

PLAN = json.loads((HERE / "requests.json").read_text())
EXPECTED = {
    "wake": "A seat worker shares the daemon's two compositor sockets",
    "save": "One Save draft click and no discard",
    "write": "No insert yet while dictation is still open",
    "write_done": (
        f"The field contains exactly “{WRITE_EXPECTED_TEXT}” after Ghost, stop dictating."
    ),
    "tile": "Drafts repaints in the left half",
    "find": "Two visible matching lines marked in Chat",
    "calculator": "The Calculator fixture opens and paints",
    "dictate": "No input yet while dictation is still open",
    "dictate_more": "Still no input; the second sentence is dictated text, never a command",
    "dictate_done": (
        f"Exactly one insert in the login thread holding “{DICTATION_EXPECTED_TEXT}”,"
        " without sending"
    ),
    "send": "Exactly one send and matching receipt in the login thread",
    "sidebar": "Sidebar becomes visible",
    "switch": "The selected thread changes to Release notes",
}


# The recorder's format (`parec`'s default): 44.1 kHz, 16-bit, stereo.
SPEAKER_BYTES_PER_SECOND = 44100 * 2 * 2
QUIET_PEAK = 330  # about -40 dBFS
QUIET_SECONDS = 2.0


def silent(chunk):
    """True when no sample in this stretch of the recording is louder than QUIET_PEAK."""
    samples = array.array("h", chunk[: len(chunk) // 2 * 2])
    return not samples or max(map(abs, samples)) < QUIET_PEAK


def wait_quiet(speaker, limit=40):
    """Wait, as a person would, until Ghost has stopped speaking. Returns ms waited."""
    start = time.monotonic()
    need = int(QUIET_SECONDS * SPEAKER_BYTES_PER_SECOND) // 4 * 4
    while time.monotonic() - start < limit:
        size = speaker.stat().st_size
        if size > need + 44:
            with speaker.open("rb") as f:
                f.seek(size - size % 4 - need)
                if silent(f.read(need)):
                    break
        time.sleep(0.5)
    return round((time.monotonic() - start) * 1000)


def vm(*args):
    return subprocess.check_output([HERE / "vm", *args], text=True, timeout=25)


def observe():
    return json.loads(vm("ssh", "python3 observe.py"))


def matches(name, events, journal, lines, attached, width):
    drafts = events.get("drafts", [])
    lab = events.get("threads", [])
    if name == "wake":
        return attached and any("seat: look:" in s for s in lines)
    if name == "save":
        return [e for e in drafts if e[0] in ("save", "discard")] == [["save", 1, ""]]
    if name == "write":
        return attached and not any(e[0] == "text" for e in drafts)
    if name == "write_done":
        return attached and [e[1] for e in drafts if e[0] == "text"][-1:] == [WRITE_EXPECTED_TEXT]
    if name == "tile":
        return any(e[0] == "paint" and abs(e[1] - width / 2) <= 6 for e in drafts) and any(
            r[0] == "place" and r[2] == "done" for r in journal
        )
    if name == "find":
        return any(" 2 hits on output" in s for s in lines) and any(
            r[0] == "find" and r[2] == "done" for r in journal
        )
    if name == "calculator":
        return {"open", "paint"} <= {e[0] for e in events.get("calculator", [])}
    if name in ("dictate", "dictate_more"):
        return attached and not any(e["kind"] in ("text", "send", "sidebar", "switch") for e in lab)
    if name == "dictate_done":
        texts = [e["text"] for e in lab if e["kind"] == "text" and e["thread"] == "login"]
        return (
            attached
            and len(texts) == 1
            and texts[0] == DICTATION_EXPECTED_TEXT
            and "\n" not in texts[0]
            and not any(e["kind"] == "send" for e in lab)
        )
    if name == "send":
        sends = [e for e in lab if e["kind"] == "send"]
        receipts = [e for e in lab if e["kind"] == "receipt"]
        return (
            len(sends) == len(receipts) == 1
            and sends[0]["thread"] == receipts[0]["thread"] == "login"
            and sends[0]["key"] == receipts[0]["key"]
            and not sends[0]["duplicate"]
            and sends[0]["text"] == DICTATION_EXPECTED_TEXT
        )
    if name == "sidebar":
        return [e["open"] for e in lab if e["kind"] == "sidebar"] == [True]
    if name == "switch":
        return [e["thread"] for e in lab if e["kind"] == "switch"] == ["notes"]
    raise ValueError(name)


def delta(before, now):
    return dict(
        events={k: v[len(before["events"].get(k, [])) :] for k, v in now["events"].items()},
        journal=now["journal"][len(before["journal"]) :],
        lines=now["lines"][len(before["lines"]) :],
        attached=now["attached"],
    )


def step(out, name, text, width, began):
    app = {"wake": "drafts", "find": "chat", "dictate": "threads"}.get(name)
    if app:
        vm("ssh", f'systemd-run --user --unit={app} "$HOME/launch-fixture" {app}')
        for _ in range(15):
            time.sleep(1)
            events = observe()["events"].get(app, [])
            if any(
                (e.get("kind") if isinstance(e, dict) else e[0]) in ("ready", "paint")
                for e in events
            ):
                break
        else:
            raise RuntimeError(f"{app} did not paint or report ready")
        vm("shot", out / f"{app}.png")
    before = observe()
    # Seconds into speaker.wav at which this request was played; listen.py
    # transcribes Ghost's speech between one request and the next.
    played = round(time.monotonic() - began, 2)
    vm("play", ROOT / "speech" / f"{name}.wav")
    start = time.monotonic()
    elapsed = first_event = None
    while time.monotonic() - start < 11:
        time.sleep(0.65)
        change = delta(before, observe())
        if first_event is None and any(change["events"].values()):
            first_event = round((time.monotonic() - start) * 1000)
        if matches(name, width=width, **change):
            elapsed = round((time.monotonic() - start) * 1000)
            break
    # Include late events and duplicate actions, and let Ghost finish speaking:
    # the next request is not played over Ghost's reply.
    time.sleep(3)
    quiet = wait_quiet(out / "speaker.wav")
    change = delta(before, observe())
    passed = matches(name, width=width, **change)
    if name == "wake":
        change["events"] = before["events"]
    if name == "find":
        change["chat_at_start"] = before["events"].get("chat", [])
    return dict(
        name=name,
        text=text,
        expected=EXPECTED[name],
        passed=passed,
        ms=elapsed,
        first_event_ms=first_event,
        played=played,
        quiet_wait_ms=quiet,
        **change,
    )


def changed(boxes):
    """The union of the regions that changed between consecutive frames, or None."""
    boxes = [b for b in boxes if b]
    if not boxes:
        return None
    return [min(b[0] for b in boxes), min(b[1] for b in boxes)] + [
        max(b[2] for b in boxes),
        max(b[3] for b in boxes),
    ]


def stillness(out, label, frames=6, gap=0.5):
    """What changes on screen while nobody is asking for anything.

    Ghost refuses input when its target changed between its look and the
    press (seat protocol v2), so a region that changes on its own is a
    cause to know about. QEMU's frames, never Ghost's.
    """
    from PIL import Image, ImageChops

    shots = []
    for i in range(frames):
        path = out / f".still-{label}-{i}.png"
        vm("shot", path)
        shots.append(Image.open(path).convert("RGB"))
        path.unlink()
        time.sleep(gap)
    boxes = [ImageChops.difference(a, b).getbbox() for a, b in zip(shots, shots[1:], strict=False)]
    row = dict(label=label, gap=gap, changes=boxes, region=changed(boxes))
    with (out / "stillness.jsonl").open("a") as file:
        print(json.dumps(row), file=file)
    return row


def main(out):
    # Only the run needs Pillow; the scoring is tested without it.
    from PIL import Image

    width = Image.open(out / "login.png").width
    recorder = subprocess.Popen([HERE / "vm", "record", out / "speaker.wav"])
    began = time.monotonic()
    try:
        for name, text in PLAN.items():
            try:
                row = step(out, name, text, width, began)
            except (subprocess.SubprocessError, RuntimeError, ValueError) as error:
                row = dict(
                    name=name, text=text, expected=EXPECTED[name], passed=False, error=str(error)
                )
            vm("shot", out / f"{name}.png")
            if name in ("wake", "find"):
                try:
                    stillness(out, f"after-{name}")
                except (subprocess.SubprocessError, OSError) as error:
                    print("stillness", error, flush=True)
            with (out / "results.jsonl").open("a") as file:
                print(json.dumps(row), file=file)
            print(name, row["passed"], row.get("ms"), flush=True)
        if recorder.poll() is not None:
            raise RuntimeError("Speaker recorder exited early")
    finally:
        recorder.terminate()
        recorder.wait(timeout=10)


if __name__ == "__main__":
    main(Path(sys.argv[1]))
