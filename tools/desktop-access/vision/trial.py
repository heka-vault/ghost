"""Synthetic-only CPU experiment. One isolated child per method, no audio device."""

import hashlib
import json
import math
import resource
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "engines"))
from cases import BUTTONS, CASES, CROP, render  # noqa: E402
from fast import prepare, resolve  # noqa: E402

MODELS = {
    "ch_PP-OCRv4_det_infer": "d2a7720d45a54257208b1e13e36a8479894cb74155a5efe29462512d42f49da9",
    "ch_PP-OCRv4_rec_infer": "48fc40f24f6d2a207a2b1091d3437eb3cc3eb6b676dc3ef9c37384005483683b",
    "ch_ppocr_mobile_v2.0_cls_infer": (
        "e47acedf663230f8863ff1ab0e64dd2d82b838fceb5957146dab185a89d6215c"
    ),
}
RUNS = 5


def neural(side):
    import rapidocr_onnxruntime as rapid

    for name, digest in MODELS.items():
        path = Path(rapid.__file__).parent / "models" / f"{name}.onnx"
        if hashlib.sha256(path.read_bytes()).hexdigest() != digest:
            raise ValueError("unexpected model")
    engine = rapid.RapidOCR(
        intra_op_num_threads=2, inter_op_num_threads=1, use_cls=False, det_limit_side_len=side
    )

    def read(image):
        lines, _ = engine(image)
        for points, text, _ in lines or []:
            xs, ys = zip(*points, strict=True)
            yield (min(xs), min(ys), max(xs), max(ys)), text

    return read


def tesseract(image):
    import csv
    import io

    buf = io.BytesIO()
    image.convert("L").save(buf, "PPM")
    data = subprocess.run(
        ["/usr/bin/tesseract", "stdin", "stdout", "-l", "eng", "--psm", "11", "tsv"],
        input=buf.getvalue(),
        capture_output=True,
        timeout=3,
        check=True,
        env={"OMP_THREAD_LIMIT": "1"},
    )
    for row in csv.DictReader(
        io.StringIO(data.stdout.decode()), delimiter="\t", quoting=csv.QUOTE_NONE
    ):
        if row["level"] == "5" and float(row["conf"]) >= 60:
            x, y, w, h = (int(row[k]) for k in ("left", "top", "width", "height"))
            yield (x, y, x + w, y + h), row["text"]


def components(image):
    import cv2
    import numpy as np

    gray = np.array(image.convert("L"))
    outlines, _ = cv2.findContours(
        (gray < 128).astype("uint8"), cv2.RETR_EXTERNAL, cv2.CHAIN_APPROX_SIMPLE
    )
    for contour in outlines:
        x, y, w, h = cv2.boundingRect(contour)
        if w < 64 or h < 40 or cv2.contourArea(contour) < 0.9 * w * h:
            continue
        mask = (gray[y + 4 : y + h - 4, x + 4 : x + w - 4] < 128).astype("uint8")
        shapes, hierarchy = cv2.findContours(mask, cv2.RETR_CCOMP, cv2.CHAIN_APPROX_SIMPLE)
        hint = ""
        if len(shapes) == 2 and hierarchy[0, 0, 2] == 1 and cv2.contourArea(shapes[1]) > 250:
            hint = "Search"
        elif len(shapes) == 1 and len(cv2.approxPolyDP(shapes[0], 3, True)) == 3:
            hint = "Triangle"
        elif len(shapes) == 3:
            bars = sorted(cv2.boundingRect(s) for s in shapes)
            if (
                len({(a + b, c) for _, a, c, b in bars}) == 1
                and bars[0][3] < bars[1][3] < bars[2][3]
            ):
                hint = "Rising chart"
        yield (x, y, x + w, y + h), hint


def distribution(samples):
    return [round(sorted(samples)[math.ceil(len(samples) * q) - 1], 4) for q in (0.5, 0.95)]


def worker(method):
    import cv2

    cv2.setNumThreads(1)
    read = {"tesseract": tesseract, "components": components}.get(method) or neural(
        320 if method == "small" else 736
    )
    images = [render(c) for c in CASES]
    boxes = {
        k: (x - CROP[0], y - CROP[1], r - CROP[0], b - CROP[1])
        for k, (x, y, r, b) in BUTTONS.items()
    }
    samples, lookup, rows = [], [], {}
    for run in range((500 if method == "components" else RUNS) + 1):
        for case, image in zip(CASES, images, strict=True):
            start = time.perf_counter_ns()
            labels = {k: [] for k in boxes}
            found = []
            for rect, name in read(image):
                x, y, r, b = rect
                found.append(rect)
                for k, (lft, top, right, bottom) in boxes.items():
                    if lft <= x < r <= right and top <= y < b <= bottom:
                        labels[k].append(name)
            hints = {k: " ".join(v) for k, v in labels.items()}
            index = prepare(case, hints)
            ready = time.perf_counter_ns()
            answer = resolve(index, case.reference)
            end = time.perf_counter_ns()
            if not rows:
                print("ready", flush=True)
            if run:
                samples.append((ready - start) / 1e6)
                lookup.append((end - ready) / 1e6)
            rows[case.name] = dict(
                labels=hints,
                boxes=sum(v in found for v in boxes.values()),
                extra=len(found) - sum(v in found for v in boxes.values()),
                answer="stale" if case.moved else answer,
            )
    print(
        json.dumps(
            dict(
                ms=distribution(samples),
                lookup_ms=distribution(lookup),
                rss_kib=resource.getrusage(resource.RUSAGE_SELF).ru_maxrss,
                rows=rows,
            )
        )
    )


def probe(child):
    # Service a synthetic 10 ms, 16 kHz PCM block on absolute deadlines.
    start = time.monotonic()
    samples = []
    while child.poll() is None if child else len(samples) < 150:
        target = start + (len(samples) + 1) * 0.01
        time.sleep(max(0, target - time.monotonic()))
        sum(x * x for x in range(-80, 80))
        samples.append((time.monotonic() - target) * 1000)
        if target - start > 90:
            child.kill()
            raise TimeoutError
    return dict(n=len(samples), late_ms=distribution(samples), missed=sum(v >= 10 for v in samples))


def main():
    print(json.dumps({"idle": probe(None)}))
    for method in ("components", "tesseract", "ppocr", "small"):
        start = time.monotonic()
        with subprocess.Popen(
            [sys.executable, "-B", __file__, method],
            stdout=subprocess.PIPE,
            text=True,
            env={"OMP_NUM_THREADS": "1", "OPENBLAS_NUM_THREADS": "1", "MKL_NUM_THREADS": "1"},
        ) as child:
            import select

            if (
                not select.select([child.stdout], [], [], 30)[0]
                or child.stdout.readline() != "ready\n"
            ):
                child.kill()
                raise RuntimeError(method)
            cold = (time.monotonic() - start) * 1000
            audio = probe(child)
            result = json.loads(child.stdout.read())
            print(json.dumps(dict(method=method, cold_ms=cold, audio=audio, **result)))


if __name__ == "__main__":
    if len(sys.argv) == 1:
        main()
    else:
        worker(sys.argv[1])
