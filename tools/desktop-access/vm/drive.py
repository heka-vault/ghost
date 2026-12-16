"""Play real-time speech through QEMU. Never inject an action or a transcript."""

import json
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = Path.home() / "vm/ghost"
PLAN = json.loads((HERE / "requests.json").read_text())
EXPECTED = {
    "wake": "A seat worker shares the daemon's two compositor sockets",
    "save": "One Save draft click and no discard",
    "write": "The field contains exactly “I'm trying this by voice”",
    "tile": "Drafts repaints in the left half",
    "find": "Two visible matching lines marked in Chat",
    "calculator": "The Calculator fixture opens and paints",
    "dictate": "The login thread holds the dictated sentences without sending",
    "send": "Exactly one send and matching receipt in the login thread",
    "sidebar": "Sidebar becomes visible",
    "switch": "The selected thread changes to Release notes",
}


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
        return [e[1] for e in drafts if e[0] == "text"][-1:] == ["I'm trying this by voice"]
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
    if name == "dictate":
        texts = [e["text"] for e in lab if e["kind"] == "text" and e["thread"] == "login"]
        return texts[-1:] == ["Ghost types every word I say. Then I send it."] and not any(
            e["kind"] == "send" for e in lab
        )
    if name == "send":
        sends = [e for e in lab if e["kind"] == "send"]
        receipts = [e for e in lab if e["kind"] == "receipt"]
        return (
            len(sends) == len(receipts) == 1
            and sends[0]["thread"] == receipts[0]["thread"] == "login"
            and sends[0]["key"] == receipts[0]["key"]
            and not sends[0]["duplicate"]
            and sends[0]["text"] == "Ghost types every word I say. Then I send it."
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
    # Include late events and duplicate actions. Give spoken feedback time to finish.
    time.sleep(3)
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
        **change,
    )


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
