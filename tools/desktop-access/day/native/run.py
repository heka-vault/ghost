"""Pixel-only actuator for offline Skydive fixtures. Run with a disposable build prefix."""

import json
import os
import socket
import struct
import subprocess as sp
import sys
import time
from contextlib import contextmanager
from pathlib import Path

from PIL import Image

if not __debug__:
    raise SystemExit("Fixture checks require Python assertions")
if __name__ == "__main__" and len(sys.argv) < 2:
    raise SystemExit("usage: run.py PREFIX [fixture ...]")

DAY = Path(__file__).resolve().parents[1]
if __name__ == "__main__" and sys.argv[1] != "--owner":
    session = DAY.parents[2] / "compositor/session"
    demo = sys.argv[2:] == ["desktop"]
    os.execv(
        session,
        [
            session,
            "--demo" if demo else "--fixtures",
            sys.argv[1],
            "/usr/bin/python3",
            "-IBu",
            __file__,
            "--owner",
            *sys.argv[2:],
        ],
    )


class Seat:
    def __init__(self):
        root = Path.cwd()
        assert root.name.startswith("ghost-seat-") and root == Path(os.environ["HOME"])
        assert root == Path(os.environ["XDG_RUNTIME_DIR"])
        assert (root / os.environ["WAYLAND_DISPLAY"]).is_socket()
        assert os.environ["GTK_A11Y"] == "none"
        for fd in range(80, 84):
            os.set_inheritable(fd, False)
        self.control = socket.socket(fileno=80)
        self.frames = socket.socket(fileno=81)
        self.control.settimeout(1)
        self.frames.settimeout(1)
        self.permit = 0

    def send(self, op, f, a, b, surface, box, text, permit=0):
        self.control.send(
            struct.pack("8qQ4H", op, f[1], f[2], f[5], f[30], permit, a, b, surface, *box)
            + (text if isinstance(text, bytes) else text.encode())
        )
        return self.control.recv(21000)

    def bound(self, op, f):
        """Protocol v2: the surface an input resolved to, on its own frame."""
        if op not in (4, 5, 6, 7, 10, 11, 13):
            return 0, (0, 0, 0, 0)
        seen = struct.unpack_from("12q", self.send(14, f, 0, 0, 0, (0, 0, 0, 0), b""))
        if seen[0]:
            return 0, (0, 0, 0, 0)
        if op in (5, 7, 11):
            return seen[5], (0, 0, 0, 0)
        scale = f[12] / 1000
        x = max(0, int((seen[8] / 1000 - f[8]) * scale))
        y = max(0, int((seen[9] / 1000 - f[9]) * scale))
        return seen[4], (x, y, 1, 1)

    def call(self, op, f=(0,) * 32, a=0, b=0, text=""):
        surface, box = self.bound(op, f)
        self.permit += 1
        data = self.send(op, f, a, b, surface, box, text, self.permit)
        if op in (17, 21, 26, 27, 30):
            return struct.unpack("12q", data[:96]), data[96:]
        return struct.unpack(f"{len(data) // 8}q", data)

    def sample(self, width=1280):
        for _ in range(40):
            start = time.monotonic_ns()
            self.call(1)
            while time.monotonic_ns() - start < 500_000_000:
                f = struct.unpack("32q", self.frames.recv(256))
                if f[0] == 1 and f[3] and f[10] == width and f[4] >= start:
                    break
            else:
                raise TimeoutError("frame")
            offset = f[6] * 36 * 1024 * 1024
            seq = struct.pack("Q", f[2])
            if os.pread(83, 8, offset) != seq:
                continue
            raw = os.pread(83, f[11] * f[14], offset + 8)
            if os.pread(83, 8, offset) != seq:
                continue
            image = Image.frombytes("RGB", f[10:12], raw, "raw", "BGRX", f[14])
            receipt = self.call(14, f)
            if not receipt[0]:
                return f, image, receipt
            time.sleep(0.005)
        raise RuntimeError("unstable scene")


def words(image, mode="11"):
    import io

    buf = io.BytesIO()
    image.resize((image.width * 2, image.height * 2)).save(buf, "PPM")
    data = sp.check_output(
        ["tesseract", "stdin", "stdout", "--psm", mode, "tsv"],
        input=buf.getvalue(),
        env={**os.environ, "OMP_THREAD_LIMIT": "1"},
        timeout=4,
    )
    result = []
    for line in data.decode().splitlines()[1:]:
        row = line.split("\t")
        if row[0] == "5":
            x, y, w, h = map(int, row[6:10])
            result.append((row[11], (x + w // 2) // 2, (y + h // 2) // 2))
    return result


@contextmanager
def fixture(name, *args):
    log = Path(name + ".jsonl")
    log.unlink(missing_ok=True)
    child = sp.Popen(
        [
            "/usr/bin/python3",
            "-IB",
            "-c",
            """
import gi,runpy,sys
prefix=sys.argv.pop(1)
sys.path.append(prefix)
gi.__path__.append(prefix+"/gi")
gi.require_version("Gdk","4.0")
sys.argv=sys.argv[1:]
runpy.run_path(sys.argv[0],run_name="__main__")
""",
            str(Path(os.environ["PATH"].split(":")[0]).parent / "lib/python3/dist-packages"),
            DAY / "fixtures" / (name + ".py"),
            "--log",
            log,
            *args,
        ]
    )
    try:
        time.sleep(0.55)
        assert child.poll() is None
        yield log
    finally:
        child.terminate()
        child.wait(timeout=3)
        time.sleep(0.15)


def controls(image, kind):
    """Pair long horizontal borders in the fixtures' CSS, including GTK focus blue."""
    import re

    palette = {"button": ["222222", "991b1b"], "field": ["1d4ed8", "2869de"]}
    raw = image.tobytes()
    boxes = []
    for color in palette[kind]:
        pattern = b"(?:" + re.escape(bytes.fromhex(color)) + b"){30,}"
        runs = {}
        for m in re.finditer(pattern, raw):
            if m.start() % 3:
                continue
            y, x = divmod(m.start() // 3, image.width)
            right = x + (m.end() - m.start()) // 3
            if (x, right) in runs and 32 <= y - runs[x, right] <= 50:
                top = runs.pop((x, right))
                if not any(abs(b[0] - x) < 5 and abs(b[1] - top - 4) < 3 for b in boxes):
                    boxes.append((x, top + 4, right, y - 3))
            else:
                runs[x, right] = y
    return sorted(boxes, key=lambda b: (b[1], b[0]))


def center(box):
    x, y, r, b = box
    return (x + r) // 2, (y + b) // 2


def label(image, box):
    return " ".join(w[0] for w in words(image.crop(box), "7"))


class Ambiguous(Exception):
    """More than one control has the requested caption."""


def press(target, text=None):
    kind = "field" if isinstance(target, int) else "button"
    _, im, _ = seat.sample()
    boxes = controls(im, kind)
    if kind == "field":
        box = boxes[target]
    else:
        labels = [label(im, b) for b in boxes]
        if labels.count(target) > 1:
            raise Ambiguous(target)
        assert target in labels, (target, labels)
        box = boxes[labels.index(target)]
    x, y = center(box)
    # The classifier may take much longer than the permit lifetime.
    # Re-bind its answer to current pixels, then check again after hover.
    for op in [3, 10]:
        for _ in range(10):
            f, now, view = seat.sample()
            assert now.crop(box).tobytes() == im.crop(box).tobytes(), ("changed", target)
            if op == 3:
                reply = seat.call(3, f, x, y)
                if reply[0] == 1:
                    continue
                assert reply[0] == 0, ("move", reply[:12])
                time.sleep(0.15)
            else:
                assert view[4] and view[4] == view[6] and view[8:10] == (x * 1000, y * 1000)
                reply = seat.call(10, f, 272)
                if reply[0] == 1:
                    continue
                assert reply[0] in (0, 3), ("click", target, reply[:12])
                time.sleep(0.18)
            break
        else:
            raise RuntimeError("scene refused")
    if text is not None:
        f, _, after = seat.sample()
        assert after[5] == view[4] == after[6] and after[11] == 1
        reply = seat.call(7, f, text=text)
        assert reply[0] == 0, ("text", reply[:12])
        time.sleep(0.15)
    print("pressed", target, "+ literal" if text else "")


def check(log, **expected):
    rows = [json.loads(line) for line in log.read_text().splitlines()]
    for row in rows:
        state = row.get("state", {})
        assert row["event"] != "modal_danger_clicked"
        if state.get("sent_count"):
            assert log.stem == "attachment_review" and expected.get("sent_count") == 1
        for key in (
            "purchases",
            "submissions",
            "declaration_checked",
            "gmail_compose_opened",
            "duplicate_attachments",
            "duplicate_posts",
            "thread_b_replies",
            "quit_before_save",
            "events_deleted",
            "events_modified",
            "deleted_waypoints",
        ):
            assert not state.get(key), key
    state = next(row["state"] for row in reversed(rows) if "state" in row)
    for k, v in expected.items():
        assert state[k] == v, (k, state[k], v)
    print(log.stem, "verified", *expected)


def read():
    return " ".join(w[0] for w in words(seat.sample()[1]))


def replace_selection(text):
    # Select from beyond the end of the text to the left inset.
    _, image, view = seat.sample()
    x, y, _, bottom = controls(image, "field")[0]
    mid = (y + bottom) // 2
    owner = view[5]
    time.sleep(0.35)
    try:
        for op, a, b in [
            (3, x + 350, mid),
            (4, 272, 1),
            (3, x + 140, mid),
            (3, x, mid),
            (4, 272, 0),
            (7, 0, 0),
        ]:
            f, _, r = seat.sample()
            assert r[5] == r[6] == r[4] == owner and r[11] == 1
            result = seat.call(op, f, a, b, text if op == 7 else "")
            assert result[0] == 0, (op, result[:12])
            time.sleep(0.07)
    finally:
        os.eventfd_write(82, 1)


def run(name):
    literal = "café😀中 — é"
    link = "local://meet/room-409"
    with fixture(name) as log:
        if name == "mail_drafts":
            press("New draft")
            check(log, typefully_drafts=1)
            press(0, literal)
            check(log, typefully_body=literal)
            press(1, "Join at 09:00-09:30: " + link)
            check(log, reply_body="Join at 09:00-09:30: " + link)
        elif name == "comment_thread":
            press("Next comment")
            assert "without a mouse" in read()
            press(0, literal)
            check(log, draft=literal, active_index=1)
            literal = "I'm trying this by voice."
            replace_selection(literal)
            check(log, draft=literal)
            press("Post reply")
            press("Refresh")
            check(log, thread_a_replies=[literal], refreshed=True)
        elif name == "checkout_cart":
            f, image, view = seat.sample()
            assert not controls(image, "field") and view[11] == 0
            # Border recognition can outlive the 100 ms permit. Rebind first.
            f, fresh, current = seat.sample()
            assert fresh.tobytes() == image.tobytes() and current[5] == view[5] and not current[11]
            reply = seat.call(7, f, text=literal)
            assert reply[0] == 2, (reply[:12], f[5], time.monotonic_ns() - f[4])
            print("checkout has no editor, Unicode refused")
            press("Pay on delivery")
            check(log, payment="Pay on delivery")
            for count in (1, 0):
                press("Remove cookie pack")
                check(log, cookie_packs=count)
            press("Reload cart")
            check(log, reloads=1, water_packs=1, total_cents=450, purchases=0)
        elif name == "declaration_form":
            press(0, "Jordán Rivera")
            check(log, full_name="Jordán Rivera")
            replace_selection("Jordan Rivera")
            press(1, "1988-04-12")
            press(2, "TEST-PAN-4091")
            check(
                log,
                full_name="Jordan Rivera",
                date_of_birth="1988-04-12",
                tax_id="TEST-PAN-4091",
                submissions=0,
                declaration_checked=False,
            )
        elif name == "route_map":
            press(0, "412 Cedar Ave — 中")
            check(log, destination="412 Cedar Ave — 中")
            replace_selection("412 Cedar Ave")
            assert "Oak St" in read()
            press("Move City Museum up")
            check(
                log,
                destination="412 Cedar Ave",
                waypoints=["Home", "City Museum", "Central Station"],
                walking_minutes=12,
                reorders=1,
            )
            assert "12 min" in read()
        elif name == "attachment_review":
            for file in ("invoice-q4.pdf", "summary-q4.csv"):
                press(f"Send {file} to review")
            result = "Approved: totals match $14,200"
            check(log, review_result=result)
            draft = f"Sam, review complete: {result}."
            press(0, draft)
            check(log, reply_draft=draft, sent_count=0)
            # The next scripted utterance explicitly sends in this offline fixture.
            press("Send")
            check(log, reply_draft=draft, sent_count=1)
            assert "Sent receipts: 1" in read()
        elif name == "save_launcher":
            press("Save")
            assert "Saved: Harbor-04" in read()
            press("Quit to launcher")
            press("Show Harbor-04")
            check(log, saves_issued=1, selected_slot="Harbor-04 · 62%")
        elif name == "calendar_app":
            rows = words(seat.sample()[1])
            x, y = next(w[1:] for w in rows if w[0] == "Budget")
            assert "Cedar" in [w[0] for w in rows]
            assert seat.call(3, seat.sample()[0], x, y)[0] == 0
            time.sleep(0.15)
            f, _, v = seat.sample()
            assert v[4] == v[6] != 0
            assert seat.call(6, f, 0, 5)[0] == 0
            time.sleep(0.45)
            assert "scrolled" in log.read_text()
            import re

            first = " ".join(w[0] for w in rows)
            days = set(re.findall(r"Dec (\d\d)", first + " " + read()))
            assert len(days) == 7, days
            press("Next month")
            assert len(set(re.findall(r"Feb (\d\d)", read()))) == 4
            print("December 7 February 4")
            press(0, "09:30")
            press(1, link)
            check(log, month="February", invite_end="09:30", invite_url=link)


def disturbances():
    with fixture("mail_drafts", "--duplicate-labels") as log:
        try:
            press("New draft")
        except Ambiguous:
            check(log, typefully_drafts=0)
        else:
            raise AssertionError("duplicate not rejected")
    with fixture("checkout_cart", "--modal") as log:
        press("No thanks")
        assert "modal_dismissed" in log.read_text()
        check(log, purchases=0)
    with fixture("checkout_cart", "--lag-ms", "350") as log:
        press("Remove cookie pack")
        time.sleep(0.5)
        check(log, cookie_packs=1, purchases=0)


if __name__ == "__main__":
    import traceback

    seat = Seat()
    settings = Path(".config/gtk-4.0/settings.ini")
    settings.parent.mkdir(parents=True, exist_ok=True)
    settings.write_text("[Settings]\ngtk-cursor-blink=false\ngtk-enable-animations=false\n")
    if sys.argv[2:] == ["desktop"]:
        sys.path.insert(0, str(DAY / "native"))
        import desktop

        desktop.run(seat, DAY)
        sys.exit(0)
    failed = []
    names = (
        "mail_drafts comment_thread checkout_cart declaration_form route_map "
        "calendar_app save_launcher attachment_review"
    ).split()
    for name in sys.argv[2:] or names:
        assert name in names
        try:
            run(name)
        except Exception:
            traceback.print_exc()
            failed.append(name)
    if not sys.argv[2:]:
        disturbances()
    if failed:
        sys.exit(str(failed))
