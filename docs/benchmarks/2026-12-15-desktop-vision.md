# Desktop vision and decision replay on generated controls

15 December 2026 · [#236](https://github.com/heka-vault/ghost/issues/236) · [#252](https://github.com/heka-vault/ghost/issues/252)

**Keep English Tesseract with contrast correction.** Try PP-OCRv4 at native crop
size in a background process when text is still missing. Keep the small shape
rules experimental and descriptive. There was no live hosted run. Neither
`TYPESAFE_API_KEY` nor `OPENAI_API_KEY` was available. No vault access, provider
failures, charges, real frames, audio devices or desktop actions were involved.

## Same twelve observations

[Cases and answers](../../tools/desktop-access/engines/cases.py) include two
600 × 320 crop-local options per image, marked a and b. Labels repeat
across examples. Count each occurrence independently. Eleven observations
remain current, including three that require abstention. In the twelfth
the buttons exchange places before validation. Every local method rejected
that observation separately. Exact includes correct abstentions. Wrong means
a proposed wrong ID. Timeouts start at 300 ms. Dashes mean unmeasured.

| Method | Exact / 11 | Wrong | Abstain | Timeout | Lookup p50 / p95 µs |
|---|---:|---:|---:|---:|---:|
| Python exact labels | 6 | 0 | 8 | 0 | 1.33 / 6.79 |
| Prepared labels with left and right | 7 | 0 | 7 | 0 | 0.30 / 0.89 |
| Prepared plus contour hints | 10 | 0 | 4 | 0 | 0.4 / 0.5 |
| Prepared plus Tesseract | 7 | 0 | 7 | 0 | 0.7 / 1.2 |
| Prepared plus PP-OCR 736 | 7 | 0 | 7 | 0 | 0.8 / 1.3 |
| Prepared plus PP-OCR 320 | 7 | 0 | 7 | 0 | 0.7 / 1.3 |
| Jev 1.14 typed Choice, unconfigured | — | — | — | — | — |
| Jev 1.14 image Choice, unconfigured | — | — | — | — | — |
| Jev 1.14 image Noul + Box, unconfigured | — | — | — | — | — |
| GPT-6.1 Terra, effort none, unconfigured | — | — | — | — | — |

First two rows time one lookup per case with preparation excluded. First calls
took 6.79 and 0.89 µs, remaining p95 2.87 and 0.68 µs. The next four time
the lookup after each warm preparation below. Nearest-rank percentiles.
All these lookups use the supplied candidate labels where present. Only
otherwise unnamed options get visual hints in this offline experiment.
The chart, canvas and lens rules were designed for these fixtures. They
leave “Discard my changes” unresolved. No evidence here establishes a gain
on unseen controls or measures recognition through feedback.

## Cost before recognition

Shared i5-11600K, Linux x86-64, Python 3.12.3, Pillow 12.1.1, OpenCV 5.1.0.95,
Tesseract 5.5.0 English, RapidOCR ONNX 1.4.4, ONNX Runtime CPU 1.24.4.
Cold includes process launch, imports, model load, rendering all fixtures and
the first answer. Warm includes extraction, attribution and alias preparation
on an already rendered crop. Each method warms up on one full pass. There
are 6,000 warm contour samples and 60 per OCR setting. Peak RSS is the
Python child including libraries and fixtures, excluding its Tesseract child.

| Method | Cold ms | Warm p50 / p95 ms | Peak MiB | Printed labels / 19 | Drawings read as text / 5 |
|---|---:|---:|---:|---:|---:|
| OpenCV contours | 216 | 0.25 / 0.30 | 99 | — | — |
| Tesseract raw sparse TSV, one thread | 314 | 70.80 / 80.31 | 96 | 17 | 2 |
| PP-OCRv4 minimum side 736 | 763 | 239.98 / 322.64 | 360 | 19 | 4 |
| PP-OCRv4 minimum side 320 | 547 | 69.77 / 167.53 | 210 | 19 | 0 |

Contours found all 24 button outlines exactly with zero extra boxes before
using candidate geometry. Only three drawings got meanings. The chart direction,
triangle and magnifier matched. The falling chart and square stayed unknown.
Separated rectangular borders and high contrast make this an easy case.
Tesseract lost both faint labels and read the triangle as “A” and the rising
bars as “aul”. This raw crop experiment omits the daemon's contrast stretch.
The larger PP detector enlarged these small crops and misread the magnifier,
both charts and the square. The smaller setting avoided those errors here.
Do not extrapolate a minimum side to a maximum input size on full monitors.

A parent process serviced 160 synthetic samples every 10 ms on absolute
deadlines. Completion lateness p95 was 0.113 ms idle (150 blocks), 0.117 ms
with contours (159), 0.114 ms with Tesseract (516), 0.150 ms with PP 736
(1,813) and 0.136 ms with PP 320 (547). No full period missed in this run.
An earlier PP 736 pilot missed one of 1,987. This tests scheduling after
startup. Real capture, playback underruns, speech inference, frame age,
Stop latency and causal audio impact remain unmeasured.

## Repeat

Use the repository root on Linux with English Tesseract installed.

```sh
(cd tools/desktop-access/engines && python3 -B replay.py)
uv run --no-project --python 3.12 --with rapidocr-onnxruntime==1.4.4 \
  --with onnxruntime==1.24.4 --with pillow==12.1.1 --with numpy==2.5.5 \
  --with opencv-python==5.1.0.95 python -B tools/desktop-access/vision/trial.py
```

The [trial](../../tools/desktop-access/vision/trial.py) checks SHA-256 for all
three [RapidOCR wheel](https://pypi.org/project/rapidocr-onnxruntime/1.4.4/)
models, including the recognizer's embedded vocabulary. Angle classification
is disabled. Each session uses sequential execution with two intra-op and one
inter-op threads. OpenCV and BLAS are limited to one. See the
[threading guide](https://onnxruntime.ai/docs/performance/tune-performance/threading.html)
and [provider protocol and sources](../../tools/desktop-access/engines/README.md).
Offline fake responses never contribute to the measurements.

## Terra through OpenRouter, live

Measured by the coordinator on 15 December 2026 after the offline trial. The
direct OpenAI key on hand was refused (HTTP 401), so the same twelve generated
requests from [the engine replay](../../tools/desktop-access/engines/README.md)
were sent to `openai/gpt-6.1-terra` on OpenRouter's Responses endpoint, with
reasoning effort none and the strict two-button schema. Three rounds on one
connection, workstation to OpenRouter, one sample per case per round.

| Round | Exact of 11 | Wrong IDs | Fastest | Median | Slowest |
|---|---:|---:|---:|---:|---:|
| 1 (cold) | 11 | 0 | 1,278 ms | 1,890 ms | 2,948 ms |
| 2 | 11 | 0 | 1,162 ms | 1,253 ms | 1,564 ms |
| 3 | 11 | 0 | 1,277 ms | 1,505 ms | 1,955 ms |

Terra chose the right button or abstained correctly in every case, including
the icon, chart, canvas, paraphrase and on-screen instruction cases the local
lookup misses. No reply arrived inside the 300 ms deadline, so the replay
scores every one as a timeout. On the moving case it answered from the image
it was given; only the observation check rejects that answer.

What this supports: Terra is accurate enough to name a control the local map
cannot, and four to five times too slow to sit between a command and its
action. Use it off the action path, to prepare aliases and icon meanings for
the current screen ahead of a command, or as the explicit slow answer to
"what does that icon do". The route adds OpenRouter's hop; a direct key may
be faster and was not measured. Jev was not measured: its key is only in
Ghost's own vault, which never returns a value, and OpenRouter lists only
`typesafe/jev-router`, which is not the System One API the adapters call.
