"""External proofs for the private Ghost desktop protocol. Only run inside --demo."""

import io
import json
import os
import shutil
import struct
import subprocess
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from PIL import Image

clock = time.monotonic


def proved(name, start):
    print(name, round((clock() - start) * 1000, 1), "ms")


def events(kind):
    path = Path(kind + ".jsonl")
    return [json.loads(row) for row in path.read_text().splitlines()] if path.exists() else []


def catalog(day):
    apps = Path("catalog/applications")
    assert apps.parent.resolve() == Path(os.environ["XDG_DATA_HOME"])
    apps.mkdir()
    for name in ("ghost-demo", "firefox"):
        shutil.copyfile(day / "fixtures/desktop.py", name)
        Path(name).chmod(0o700)
    for kind in ("board", "folders", "debate", "cover", "chat", "mirror", "browser", "reader"):
        cmd = "firefox %u" if kind == "browser" else "ghost-demo " + kind
        if kind == "reader":
            cmd += " %f"
        (apps / (kind + ".desktop")).write_text(
            f"[Desktop Entry]\nName={kind}\nType=Application\nExec={Path.cwd()}/{cmd}\n"
        )
    Path(".config/mimeapps.list").write_text(
        "[Default Applications]\nx-scheme-handler/https=browser.desktop;\n"
        "text/plain=reader.desktop;\n"
    )


def scene():
    for _ in range(10):
        f, im, view = seat.sample(800)
        header, data = seat.call(17, f)
        if not header[0]:
            records = {}
            for wid, out, focus, hidden, x, y, w, h, output, app, title in struct.iter_unpack(
                "8q64s64s128s", data
            ):
                name = (title if wid else output).rstrip(b"\0").decode().lower()
                records[name] = (wid, out, focus, hidden, x, y, w, h, app.rstrip(b"\0"))
            return f, im, view, records
    raise TimeoutError("scene")


def wait(test):
    end = clock() + 3
    while clock() < end:
        state = scene()
        if test(state[3]):
            return state
    raise AssertionError(state[3])


def action(op, a, b=0, data=b"", frame=None):
    f = frame or scene()[0]
    result = seat.call(op, f, a, b, data)
    assert result[0] == 0, (op, a, b, result[:12])


def launch(kind, mode=1, value=None):
    Path(kind + ".jsonl").unlink(missing_ok=True)
    start = clock()
    f, _, _, before = scene()
    action(19, mode, 0, value or kind + ".desktop", f)
    state = wait(
        lambda rows: (
            kind in rows
            and rows[kind][0] not in {w[0] for w in before.values()}
            and any(e[0] == "paint" for e in events(kind))
        )
    )
    assert state[3][kind][8] == ("org.ghost." + kind).encode(), state[3]
    proved("open " + kind, start)
    return state[3][kind][0]


def window(name, op, check, other=None, focused=False):
    start = clock()
    f, _, _, rows = scene()
    assert not focused or rows[name][2]
    target = 0 if focused else rows[name][0]
    arg = 0 if other is None else rows[other][0] or rows[other][1]
    action(18, op, target, struct.pack("Q", arg), f)
    result = wait(check)
    proved(f"{name} window {op}", start)
    return result


def close(name):
    window(name, 13, lambda rows: name not in rows and ["close"] in events(name))


def run(owner, day):
    global seat
    seat = owner
    catalog(day)
    windows()
    launches()
    drawing()
    assert len(search()) == 7
    for name in ("board", "folders"):
        drag(name)


def windows():
    launch("board")
    launch("folders")
    a, b = "board", "folders"
    _, clean, _, rows = scene()
    assert clean.getpixel((30, 15)) != shot().getpixel((30, 15))
    assert rows[a][4:8] == rows[b][4:8] and rows[b][2] and list(rows).index(b) > list(rows).index(a)
    original = rows[a][4:8]
    # Rejected requests must leave both the scene and client logs untouched.
    for op, target, other in [(9, rows[a][0], rows[a][0]), (8, rows[b][0], 9999), (13, 9999, 0)]:
        assert seat.call(18, scene()[0], op, target, struct.pack("Q", other))[0] == 1
    assert scene()[3] == rows
    for op, box in enumerate(
        [
            (0, 28, 400, 572),
            (400, 28, 400, 572),
            (0, 28, 400, 286),
            (400, 28, 400, 286),
            (0, 314, 400, 286),
            (400, 314, 400, 286),
            (0, 28, 800, 572),
        ],
        1,
    ):
        window(
            b,
            op,
            lambda rows, box=box: (
                rows[b][4:8] == box
                and rows[a][4:8] == original
                and any(e[:3] == ["paint", *box[2:]] for e in events(b))
            ),
            focused=op == 1,
        )
    window(
        a,
        10,
        lambda rows: (
            rows[a][2]
            and list(rows).index(a) > list(rows).index(b)
            and events(a)[-1] == ["focus", True]
        ),
    )
    window(a, 11, lambda rows: rows[a][3] and rows[b][2])
    window(a, 12, lambda rows: not rows[a][3] and rows[a][2])
    window(a, 8, lambda rows: rows[a][1] == rows["headless-2"][1] and rows[a][4] >= 800)
    window(
        a, 8, lambda rows: rows[a][1] == rows["headless-1"][1] and rows[a][4] < 800, "headless-1"
    )
    window(
        a,
        14,
        lambda rows: rows[a][4:8] == (0, 28, 400, 572) and rows[b][4:8] == (400, 28, 400, 572),
        b,
    )
    window(
        a,
        9,
        lambda rows: rows[b][4:8] == (0, 28, 400, 572) and rows[a][4:8] == (400, 28, 400, 572),
        b,
    )
    close(a)
    close(b)


def launches():
    url = "https://example.invalid/offline"
    for mode, flag in [(2, "--new-window"), (3, "--new-tab")]:
        launch("browser", mode, url)
        assert ["open", flag, url] in events("browser")
        close("browser")
    path = Path("sample file.txt").resolve()
    path.write_text("offline fixture")
    launch("reader", 4, str(path))
    assert ["open", "reader", str(path)] in events("reader")
    close("reader")


def shot(width=800):
    data = subprocess.check_output(
        ["grim", "-s", str(width // 800), "-o", "HEADLESS-" + str(width // 800), "-t", "ppm", "-"],
        timeout=2,
    )
    return Image.open(io.BytesIO(data)).convert("RGB")


def stroke(kind, points, label=""):
    text = label.encode()
    return (
        bytes([kind, len(points), 0, len(text)])
        + b"".join(struct.pack("HH", *p) for p in points)
        + text
    )


def drawing():
    wid = launch("debate")

    def marks(dx):
        return b"".join(
            [
                stroke(10, [(35, 35), (160, 230)], "Share: 42%\nPrior year: 36%\nChange: 6 points"),
                stroke(3, [(250 + dx, 268), (289 + dx, 268)]),
                stroke(4, [(170, 285), (202, 272)]),
                stroke(8, [(25, 260), (130, 260)]),
                stroke(9, [(218, 286), (340, 308)]),
                stroke(5, [(20, 300), (40, 312), (60, 290)]),
                stroke(6, [(80, 290)], "Check"),
            ]
        )

    def verify(dx, style):
        f, clean, _, rows = scene()
        x, y = rows["debate"][4:6]
        header, data = seat.call(21, f, wid)
        assert not header[0] and header[11] == style and data == marks(dx)
        image = shot()
        point = (x + 289 + dx, y + 268)
        r, g, b = image.getpixel(point)
        assert b > 200 and r < 50 if style else r > 200 and g < 100, (point, (r, g, b), rows)
        assert clean.getpixel(point) == (255, 255, 255)
        assert image.getpixel((x + 173, y + 45))[0] < 70
        assert image.getpixel((x + 95, y + 81)) == clean.getpixel((x + 95, y + 81))

    for invalid in [marks(0)[:-1], stroke(10, [(180, 100), (30, 45)], "invalid")]:
        assert seat.call(20, scene()[0], wid, 0, invalid)[0] == 1
    for dx, style in [(0, 0), (9, 1)]:
        start = clock()
        action(20, wid, style, marks(dx))
        verify(dx, style)
        proved("draw" if not dx else "move/restyle", start)
    start = clock()
    window("debate", 1, lambda rows: rows["debate"][4:6] == (0, 28))
    verify(9, 1)
    proved("follow", start)
    launch("cover")
    window("cover", 7, lambda rows: rows["cover"][4:8] == (0, 28, 800, 572))
    assert shot().getpixel((298, 296)) == (255, 255, 255)
    close("cover")
    verify(9, 1)
    start = clock()
    action(9, 0)
    f = scene()[0]
    assert seat.call(21, f, wid)[1] == b"" and shot().getpixel((298, 296)) == (255, 255, 255)
    assert len({e[3] for e in events("debate") if e[0] == "paint"}) > 1
    proved("clear", start)
    close("debate")


def drag(kind):
    wid = launch(kind)
    for stop in (True, False):
        start = clock()
        f, im, _, rows = scene()
        x, y = rows[kind][4:6]
        assert im.getpixel((x + 42, y + 100))[2] == 255 and im.getpixel((x + 42, y + 100))[0] < 210
        action(3, x + 100, y + 125, frame=f)
        generation = f[30]
        try:
            for phase, dx in [(1, 0), *((2, i) for i in (50, 100, 165, 225, 280, 310)), (3, 310)]:
                f, im, view, rows = scene()
                assert f[30] == generation and view[4] == view[5] == view[6] == wid
                assert rows[kind][4:6] == (x, y)
                if phase == 3:
                    assert view[8:10] == ((x + 410) * 1000, (y + 125) * 1000)
                    assert im.getpixel((x + 410, y + 125)) == (255, 255, 255)
                    if stop:
                        os.eventfd_write(82, 1)
                        assert seat.call(8)[0] == 3
                        assert seat.call(23, f, 3, wid)[0] == 1
                        break
                data = struct.pack("HH", x + 100 + dx, y + 125) if phase == 2 else b""
                action(23, phase, wid, data, f)
        except BaseException:
            os.eventfd_write(82, 1)
            raise
        _, im, _, _ = wait(
            lambda _, stop=stop: (
                len([e for e in events(kind) if e[0] == "release"]) == 1 + int(not stop)
            )
        )
        log = events(kind)
        assert [e[1] for e in log if e[0] == "release"] == ([False] if stop else [False, True]), log
        assert sum(e[0] == "motion" for e in log) >= 3
        wait(lambda _: sum(e[0] == "paint" for e in events(kind)) >= 2)
        assert scene()[1].getpixel((x + (42 if stop else 352), y + 100))[0] < 210
        if kind == "folders":
            source = Path("Inbox/report.txt")
            destination = Path("Archive/report.txt")
            assert source.exists() == stop and destination.exists() != stop
            assert (source if stop else destination).read_text() == "one synthetic report"
        proved(kind + (" stop" if stop else " drop"), start)
    close(kind)


def lines(image):
    # OCR can outlive the lease on a busy host. Only this owner thread
    # talks to the seat, and a changed generation invalidates the work.
    generation = seat.call(8)[2]
    with ThreadPoolExecutor(max_workers=1) as worker:
        task = worker.submit(recognize, image)
        while True:
            try:
                return task.result(timeout=0.12)
            except TimeoutError:
                receipt = seat.call(8)
                assert not receipt[0] and receipt[2] == generation


def recognize(image):
    from PIL import ImageOps

    gray = ImageOps.autocontrast(image.convert("L"))
    buf = io.BytesIO()
    gray.save(buf, "PPM")
    data = subprocess.check_output(
        ["tesseract", "stdin", "stdout", "-l", "eng", "--psm", "11", "tsv"],
        input=buf.getvalue(),
        timeout=3,
        env={"OMP_THREAD_LIMIT": "1"},
        stderr=subprocess.DEVNULL,
    )
    grouped = {}
    for line in data.decode().splitlines()[1:]:
        row = line.split("\t")
        if row[0] == "5" and float(row[10]) >= 60:
            grouped.setdefault(tuple(row[1:5]), []).append(
                (row[11].lower(), tuple(map(int, row[6:10])))
            )
    return list(grouped.values())


def match(page, previous, query, output):
    def keys(rows):
        return [tuple(word for word, _ in row) for row in rows]

    old, new = keys(previous), keys(page)
    overlap = next((n for n in range(min(len(old), len(new)), 0, -1) if old[-n:] == new[:n]), 0)
    if previous:
        assert overlap, (old, new)
    return [(text, rect, output) for row in page[overlap:] for text, rect in row if text == query]


def search():
    wid = launch("chat")
    launch("mirror")
    window("mirror", 8, lambda rows: rows["mirror"][4] >= 800)
    window("chat", 10, lambda rows: rows["chat"][2])
    f, _, _, rows = scene()
    x, y = rows["chat"][4:6]
    action(3, x + 130, y + 90, frame=f)
    start = clock()
    generation = f[30]
    previous = []
    results = []
    frames = []
    first_match = None
    query = "ghost"

    def checked(width=800):
        f, im, v = seat.sample(width)
        assert f[30] == generation and v[4] == v[6] == wid
        return f, im

    def show(width, im, hits, first):
        f, now = checked(width)
        assert now.tobytes() == im.tobytes()
        data = b"".join(struct.pack("4H", *rect) for _, rect, out in hits if out == f[1])
        action(22, first, 0, data, f)
        if hits:
            shown = shot(width)
            for _, (x, y, _w, h), _ in hits:
                assert shown.getpixel((x, y)) != im.getpixel((x, y))
                assert (
                    shown.getpixel((x - 35, y + h // 2))[2]
                    > shown.getpixel((x - 35, y + h // 2))[0]
                )

    # Count a separate occurrence on the scaled second monitor.
    other, im = checked(1600)
    second = match(lines(im), [], query, other[1])
    show(1600, im, second, 1)
    assert len(second) == 1, second
    for n in range(8):
        f, im = checked()
        if frames and frames[-1].tobytes() == im.tobytes():
            break
        frames.append(im)
        page = lines(im)
        hits = match(page, previous, query, f[1])
        if hits and first_match is None:
            first_match = (n, hits)
        results.extend(hits)
        if not n:
            show(800, im, hits, 1 + len(second))
            assert len(hits) == 2, hits
            proved("visible search", start)
        else:
            show(800, im, hits, 1 + len(second) + len(results) - len(hits))
        previous = page
        action(24, wid, 5, frame=checked()[0])
        time.sleep(0.06)
    else:
        raise AssertionError("scroll budget")
    assert len(results) == 6, results
    first_page, first_hits = first_match
    for expected in reversed(frames[first_page:-1]):
        action(24, wid, -5, frame=checked()[0])
        time.sleep(0.06)
        _, now = checked()
        assert now.tobytes() == expected.tobytes()
    show(800, frames[first_page], first_hits, 1 + len(second))
    assert [e[1] for e in events("chat") if e[0] == "scroll"] == [5, 10, 15, 20, 20, 15, 10, 5, 0]
    proved("search and return", start)
    action(9, 0)
    close("chat")
    close("mirror")
    return second + results
