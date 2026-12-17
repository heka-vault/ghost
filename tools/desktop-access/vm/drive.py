"""Play real-time speech through QEMU. Never inject an action or a transcript."""

import array
import json
import re
import subprocess
import sys
import threading
import time
import wave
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
    "wake": "Desktop mode: the wake heard and no ordinary voice session started",
    "save": "One Save draft click and no discard",
    "write": "No insert yet while dictation is still open",
    "write_done": (
        f"The field contains exactly “{WRITE_EXPECTED_TEXT}” after Ghost, stop dictating."
    ),
    "tile": "Drafts repaints in the left half",
    "find": "Two visible matching lines marked in Chat",
    "calculator": "A new GNOME Calculator process (the package's own calculator)",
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

# Real-install checks: the applications the package depends on, opened and
# used by voice after the ten requests. Scored apart from them.
REAL = json.loads((HERE / "real.json").read_text())
REAL_EXPECTED = {
    "real_editor": "A new Text Editor window",
    "real_line": "Nothing saved while dictation is still open",
    "real_line_done": "Ghost reports the dictated line typed (seen in the saved file next)",
    "real_save_as": "A file named notes holding “Ghost was here”",
    "real_close_it": "The editor's window closes",
    "real_terminal": "A new foot process",
    "real_run": "The command ran: ~/hello exists",
    "real_close_window": "The terminal's process ends",
    "real_editor_again": "A Text Editor window open (new, or the open one brought forward)",
    "real_line_again": "Nothing saved while dictation is still open",
    "real_line_again_done": "Ghost reports the dictated line typed (seen in the saved file next)",
    "real_save_close": "A new saved file holding “A second note” and the editor closed",
    "real_files": "A new Files window",
    "real_search": (
        "The stand-in search page served the words new shoes, in Chrome started"
        " from a fresh profile with no first-run window"
    ),
    "real_site": "The stand-in shoe shop page served (a site named in Ghost's site list)",
    "real_site_domain": "The stand-in shoe shop page served (the domain spelled out)",
    "real_browser": "Chrome running (a new window, or the open one brought forward)",
    "real_apps_show": "The application list drawn on screen",
    "real_apps_ask": "The application list drawn on screen (silent unless asked for words)",
    "real_editor_live": "A Text Editor window open",
    "real_draft_intro": "Nothing typed: the introduction supplies no content",
    "real_draft_words": (
        "The words appear while being said and are in the editor once (QEMU's frames, read by OCR)"
    ),
    "real_replace": (
        "The editor holds “Meet Alex at noon to review the checklist.” once"
        " (QEMU's frames, read by OCR)"
    ),
    "real_draft_save": "A file named heating holding the dictated words once",
    "real_unknown": "Something drawn for the person (an answer, a question or a note)",
    "real_stop_files": "(Played so that Stop has something to stop; not scored on its own)",
    "real_stop": "“Stopped” drawn",
    "real_hey": "Desktop mode stays: no ordinary voice session starts",
    "real_calculator_again": "A new GNOME Calculator process",
    "real_terminal_open": "A new foot process",
    "real_apps_my": "The application list drawn on screen",
}
# Requests whose only external effect is what the compositor draws.
SHOWN = ("real_apps_show", "real_apps_ask", "real_apps_my", "real_unknown", "real_stop")
SHOWN_AREA = 200 * 200
# Played and left running: the next request follows at once, as a person
# saying Stop while Ghost is still working would.
NO_WAIT = ("real_stop_files",)
# Before "Hey Ghost": the rig closes the calculator and terminal earlier steps
# left open, so opening them again is a new process. Not by voice.
# (The kernel cuts a process name to 15 characters.) Before live text, an editor
# Ghost did not open is opened by the rig, so the live text is still tried.
PREPARE = {
    "real_hey": "pkill -x gnome-calculato; pkill -x foot; true",
    "real_draft_intro": (
        "busctl --user list --acquired --no-legend | grep -q '^org.gnome.TextEditor '"
        " || { systemd-run --user --unit=rig-editor gnome-text-editor && sleep 4"
        " && echo opened by the rig; }"
    ),
}
# Chrome's first-run screens and questions, as words they show.
FIRST_RUN = (
    "welcome to chrome",
    "make chrome your own",
    "choose your search engine",
    "set as default",
    "turn on sync",
    "enhanced ad privacy",
)
CHROME_SWITCHES = (
    "--ozone-platform=wayland",
    "--enable-wayland-ime",
    "--wayland-text-input-version=3",
    "--no-first-run",
)
LIVE_WORDS = "the plumber came on tuesday"
# The cycle 5 acceptance wording (ns-l1): the text follows a fixed opening.
REPLACE_WORDS = "meet alex at noon to review the checklist"
LIVE = {"real_draft_words": LIVE_WORDS, "real_replace": REPLACE_WORDS}


def up(world, start, app):
    return world["procs"].get(app, 0) > start["procs"].get(app, 0)


def down(world, start, app):
    return world["procs"].get(app, 0) < start["procs"].get(app, 0)


def opened(world, start, app):
    return world.get("windows", {}).get(app, 0) > start.get("windows", {}).get(app, 0)


def closed(world, start, app):
    return world.get("windows", {}).get(app, 0) < start.get("windows", {}).get(app, 0)


def holding(world, words, start=None):
    """A saved text file (new since `start`, when given) holding these words, any case."""
    old = start["texts"] if start else {}
    return any(
        words.lower() in text.lower()
        for path, text in world["texts"].items()
        if old.get(path) != text
    )


def ocr(path):
    """Words QEMU's frame shows, read by tesseract on the host; empty without it."""
    try:
        return subprocess.run(
            ["tesseract", str(path), "stdout"], capture_output=True, text=True, timeout=30
        ).stdout
    except (OSError, subprocess.SubprocessError):
        return ""


def words(text):
    return re.sub(r"[^a-z0-9]+", " ", text.lower()).strip()


def chrome_started(world):
    """(the browser process's switches present, missing) for Chrome, or None."""
    for args in world.get("chrome", []):
        return [a for a in CHROME_SWITCHES if a in args], [
            a for a in CHROME_SWITCHES if a not in args
        ]
    return None


def real_matches(name, journal, attached, world, start, shown=None, lines=(), seen=None):
    if name in ("real_editor_live",):
        return world.get("windows", {}).get("TextEditor", 0) >= 1
    if name == "real_draft_intro":
        return attached and world["texts"] == start["texts"]
    if name in LIVE:
        # Typed once and in the editor, read off QEMU's frame after it settled.
        return bool(seen) and words(seen).count(LIVE[name]) == 1
    if name == "real_draft_save":
        return any(
            p.split("/")[-1].startswith("heating")
            and any(words(t).count(w) == 1 for w in LIVE.values())
            for p, t in world["texts"].items()
        )
    if name == "real_hey":
        return not any(" start (" in s for s in lines)
    if name == "real_calculator_again":
        return up(world, start, "gnome-calculator")
    if name == "real_terminal_open":
        return up(world, start, "foot")
    if name == "real_stop":
        return bool(seen) and "stopped" in words(seen).split()
    if name == "real_unknown":
        # A note is smaller than a list; the panel's clock is smaller still.
        return (
            bool(shown)
            and (shown[2] - shown[0]) * (shown[3] - shown[1]) >= 80 * 30
            and bool(seen and seen.strip())
        )
    if name == "real_editor":
        return opened(world, start, "TextEditor")
    if name == "real_editor_again":
        # Ghost brings a running editor forward rather than open a second.
        return world.get("windows", {}).get("TextEditor", 0) >= 1
    if name in ("real_line", "real_line_again"):
        return attached and world["texts"] == start["texts"]
    if name in ("real_line_done", "real_line_again_done"):
        return attached and any(r[2] == "done" for r in journal)
    if name == "real_save_as":
        return any(
            p.split("/")[-1].startswith("notes") and "ghost was here" in t.lower()
            for p, t in world["texts"].items()
        )
    if name == "real_close_it":
        return closed(world, start, "TextEditor")
    if name == "real_terminal":
        return up(world, start, "foot")
    if name == "real_run":
        return world["hello"] and not start["hello"]
    if name == "real_close_window":
        return down(world, start, "foot")
    if name == "real_save_close":
        return holding(world, "a second note", start) and closed(world, start, "TextEditor")
    if name == "real_files":
        return opened(world, start, "Nautilus")
    if name == "real_browser":
        # A running Chrome brought forward also answers it; a new window adds processes.
        return world["procs"].get("chrome", 0) >= 1
    if name == "real_search":
        new = world["sites"][len(start["sites"]) :]
        served = any(
            line.startswith("search.test ") and "new" in line and "shoes" in line for line in new
        )
        switches = chrome_started(world)
        first_run = seen is not None and any(w in words(seen) for w in FIRST_RUN)
        return (
            served
            and not start.get("chrome_profile")
            and bool(switches)
            and not (switches[1] or first_run)
        )
    if name in ("real_site", "real_site_domain"):
        new = world["sites"][len(start["sites"]) :]
        return any(line.startswith("shoeshop.test ") for line in new)
    if name in SHOWN:
        return bool(shown) and (shown[2] - shown[0]) * (shown[3] - shown[1]) >= SHOWN_AREA
    raise ValueError(name)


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


def observe(tries=4):
    """The guest's state. A guest busy starting an application can drop one SSH call."""
    for attempt in range(tries):
        try:
            return json.loads(vm("ssh", "python3 observe.py"))
        except subprocess.SubprocessError:
            if attempt == tries - 1:
                raise
            time.sleep(2)


def matches(
    name, events, journal, lines, attached, width, world=None, start=None, shown=None, seen=None
):
    if name in REAL:
        return real_matches(name, journal, attached, world, start, shown, lines, seen)
    drafts = events.get("drafts", [])
    lab = events.get("threads", [])
    if name == "wake":
        # Cycle 4 attaches the worker at the first request, not at the wake. A
        # wake that misses desktop mode opens an ordinary voice session, which
        # the daemon logs as `session <id> start (desk)`.
        return any("wake phrase:" in s for s in lines) and not any(" start (" in s for s in lines)
    if name == "save":
        return [e for e in drafts if e[0] in ("save", "discard")] == [["save", 1, ""]]
    if name == "write":
        return attached and not any(e[0] == "text" for e in drafts)
    if name == "write_done":
        return attached and [e[1] for e in drafts if e[0] == "text"][-1:] == [WRITE_EXPECTED_TEXT]
    if name == "tile":
        # Drafts' own repaint at half the width. Cycle 4 journals the attempt
        # ("try place") but not a window action's outcome.
        return any(e[0] == "paint" and abs(e[1] - width / 2) <= 6 for e in drafts)
    if name == "find":
        return any(" 2 hits on output" in s for s in lines) and any(
            r[0] == "find" and r[2] == "done" for r in journal
        )
    if name == "calculator":
        return bool(world) and up(world, start, "gnome-calculator")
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
        world=now.get("world"),
        start=before.get("world"),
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
    prepared = None
    if name in PREPARE:
        prepared = vm("ssh", PREPARE[name]).strip() or None
        time.sleep(2)
    before = observe()
    if name in SHOWN:
        vm("shot", out / f".{name}-before.png")
    mid = None
    if name in LIVE:
        # Live text: a frame while the sentence is still being said.
        with wave.open(str(ROOT / "speech" / f"{name}.wav")) as w:
            length = w.getnframes() / w.getframerate()
        mid = threading.Timer(length * 0.8, vm, ("shot", out / f"{name}-while.png"))
        mid.start()
    # Seconds into speaker.wav at which this request was played; listen.py
    # transcribes Ghost's speech between one request and the next.
    played = round(time.monotonic() - began, 2)
    vm("play", ROOT / "speech" / f"{name}.wav")
    start = time.monotonic()
    elapsed = first_event = None
    drawn = []
    if name in NO_WAIT:
        time.sleep(1)
        return dict(
            name=name,
            text=text,
            expected=REAL_EXPECTED[name],
            passed=True,
            unscored=True,
            played=played,
        )
    if name == "real_stop":
        # A receipt can be brief: frames as fast as QEMU gives them, read after.
        frames = []
        while time.monotonic() - start < 6:
            frame = out / f".{name}-{len(frames)}.png"
            vm("shot", frame)
            frames.append((round((time.monotonic() - start) * 1000), frame))
        from PIL import Image, ImageChops

        first = Image.open(out / f".{name}-before.png").convert("RGB")
        for ms, frame in frames:
            box = ImageChops.difference(first, Image.open(frame).convert("RGB")).getbbox()
            if box and (box[2] - box[0]) * (box[3] - box[1]) >= 80 * 30:
                x0, y0, x1, y1 = box
                crop = out / f".{name}-crop.png"
                Image.open(frame).crop((max(x0 - 8, 0), max(y0 - 8, 0), x1 + 8, y1 + 8)).save(crop)
                read = ocr(crop)
                crop.unlink()
                if read.strip() and read not in drawn:
                    drawn.append(read)
                if elapsed is None and "stopped" in words(read).split():
                    elapsed = ms
                    frame.rename(out / f"{name}-stopped.png")
            frame.unlink(missing_ok=True)
    while time.monotonic() - start < 11 and name != "real_stop":
        if name in SHOWN:
            # What the compositor draws: QEMU's frame, polled as the others are,
            # and the words on it while it differs from before the request.
            region, read = shown_region(out, name, keep=True, read=True)
            if region and read.strip() and read not in drawn:
                drawn.append(read)
            if matches(name, width=width, shown=region, seen=read, **delta(before, observe())):
                elapsed = round((time.monotonic() - start) * 1000)
                break
            continue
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
    # A visible success is silent, so quiet alone does not say Ghost is done.
    # The real-install checks also wait for the seat's activity to settle.
    settle = wait_settled() if name in REAL else None
    if mid:
        mid.join()
    change = delta(before, observe())
    # Recorded with the step; not inputs to the check.
    extra = {"prepared": prepared} if prepared else {}
    if name in SHOWN:
        change["shown"] = shown_region(out, name)[0]
        extra["drawn"] = drawn
    seen = None
    if name in (*LIVE, "real_search"):
        vm("shot", out / f".{name}-settled.png")
        seen = ocr(out / f".{name}-settled.png")
        (out / f".{name}-settled.png").unlink()
        change["seen"] = seen
    if name in LIVE and (out / f"{name}-while.png").exists():
        extra["while"] = ocr(out / f"{name}-while.png")
    if name in ("real_search", "real_browser"):
        extra["chrome_switches"] = chrome_started(change["world"] or {})
    passed = matches(name, width=width, **change)
    if name in SHOWN and elapsed is not None:
        # Drawn while polled: a list hidden again since still showed.
        passed = True
    if name == "wake":
        change["events"] = before["events"]
    if name == "find":
        change["chat_at_start"] = before["events"].get("chat", [])
    return dict(
        name=name,
        text=text,
        expected={**EXPECTED, **REAL_EXPECTED}[name],
        passed=passed,
        ms=elapsed,
        first_event_ms=first_event,
        played=played,
        quiet_wait_ms=quiet,
        settle_ms=settle,
        **change,
        **extra,
    )


def shown_region(out, name, keep=False, read=False):
    """(what QEMU's frame shows changed since the request was played or None, its words)."""
    from PIL import Image, ImageChops

    before = out / f".{name}-before.png"
    after = out / f".{name}-after.png"
    vm("shot", after)
    try:
        region = ImageChops.difference(
            Image.open(before).convert("RGB"), Image.open(after).convert("RGB")
        ).getbbox()
        if not (read and region):
            return region, ""
        # The words in what changed, with a margin: the note or list, not the screen.
        x0, y0, x1, y1 = region
        crop = out / f".{name}-crop.png"
        Image.open(after).crop((max(x0 - 8, 0), max(y0 - 8, 0), x1 + 8, y1 + 8)).save(crop)
        try:
            return region, ocr(crop)
        finally:
            crop.unlink(missing_ok=True)
    finally:
        if not keep:
            before.unlink(missing_ok=True)
        after.unlink(missing_ok=True)


def wait_settled(still=2.5, limit=20):
    """Wait until the seat worker has logged nothing new for `still` seconds. Returns ms."""
    began = time.monotonic()
    seen, since = None, time.monotonic()
    while time.monotonic() - began < limit:
        count = len(observe()["lines"])
        if count != seen:
            seen, since = count, time.monotonic()
        elif time.monotonic() - since >= still:
            break
        time.sleep(0.5)
    return round((time.monotonic() - began) * 1000)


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
    expected = {**EXPECTED, **REAL_EXPECTED}
    try:
        for plan, results in ((PLAN, "results.jsonl"), (REAL, "real.jsonl")):
            for name, text in plan.items():
                try:
                    row = step(out, name, text, width, began)
                except (subprocess.SubprocessError, RuntimeError, ValueError) as error:
                    row = dict(
                        name=name,
                        text=text,
                        expected=expected[name],
                        passed=False,
                        error=str(error),
                    )
                vm("shot", out / f"{name}.png")
                if name in ("wake", "find"):
                    try:
                        stillness(out, f"after-{name}")
                    except (subprocess.SubprocessError, OSError) as error:
                        print("stillness", error, flush=True)
                with (out / results).open("a") as file:
                    print(json.dumps(row), file=file)
                print(name, row["passed"], row.get("ms"), flush=True)
        if recorder.poll() is not None:
            raise RuntimeError("Speaker recorder exited early")
    finally:
        recorder.terminate()
        recorder.wait(timeout=10)


if __name__ == "__main__":
    main(Path(sys.argv[1]))
