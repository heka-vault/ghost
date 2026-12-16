# Offline desktop decision replay

[Issue #252](https://github.com/heka-vault/ghost/issues/252) isolates target
selection from capture, speech and action. Run from the repository root.

```sh
cd tools/desktop-access/engines
python3 -B replay.py
python3 -B replay.py --replies fake.json
python3 -B replay.py --requests box  # also choice or terra
python3 -B -m unittest -v
```

Image request generation needs system Pillow 10.1+. Replay prints unsigned
requests or local results. It has no network client, credential lookup, screen
input or action path. The replies and times in [fake.json](fake.json) are invented.

## Cases and adapters

[cases.py](cases.py) publishes the references, labels, expected answers and
original rectangles. Button `a` is on the left and `b` on the right. The
local baseline accepts one exact case-insensitive label. The image adapters get
the same labels and marked 600 × 320 PNG crop from a generated 960 × 540 frame.
Only the replay envelope carries the observation ID. Bump its revision when
changing a fixture. The moving case advances it before validation.

- [Jev 1.14.0](https://docs.typesafe.ai/models.md) uses the
  [System One API](https://docs.typesafe.ai/api/system-one.md) and
  [image header](https://docs.typesafe.ai/images.md). Choice offers `a`,
  `b` and `none`. [Box](https://docs.typesafe.ai/primitives/box.md) always
  returns a rectangle. Require Noul ≥ 0.8 for a unique target, map the edges
  back to frame pixels and require intersection over union ≥ 0.5 with one
  button. These are trial thresholds. An unmatched positive is a `miss`.
- [GPT-6.1 Terra](https://developers.openai.com/api/docs/models/gpt-6.1-terra/)
  uses Responses with reasoning effort `none`, storage off and a strict
  [output schema](https://developers.openai.com/api/docs/guides/structured-outputs/)
  limited to the same choices.

## Optional live experiment

The separate collector sends up to twelve generated examples to one provider.
It has no action tools or access to desktop frames. Each invocation can incur
API charges. Use `TYPESAFE_API_KEY` for `text`, `choice` or `box`, and
`OPENAI_API_KEY` for `terra`. The `text` case skips the image and experimental
header to measure the cost of a typed Jev decision alone.

```sh
python3 -B collect.py --live box > /tmp/ghost-box.json
python3 -B replay.py --replies /tmp/ghost-box.json
rm /tmp/ghost-box.json
```

Timings include transport and decoding, exclude image generation, and reuse
a connection after the first call. Each request has a five-second Linux wall clock
limit as well as a socket timeout. The first error ends collection without
retrying.

## Reading a run

Supply one JSON object (≤1 MiB) keyed by engine and then case. Keep the
request's `observation`, measured `elapsed_ms` and raw JSON body in `response`.
For transport failures supply `error` instead. At 300 ms or later the result
is a timeout even if a reply arrived. A missing entry is unmeasured. Never
include credentials or operator data.

Exact matches include correct `none` answers. Abstentions count all `none`
answers. Wrong actions count proposed wrong IDs, including false matches on
absent or ambiguous targets. Stale, invalid, failed and late replies earn no
credit. The moving case tests expiry separately from the eleven target scores.

Nearest-rank p50 and p95 cover local lookup alone or saved times for matching
observations, including deadlines. They exclude replay parsing. Report cold and warm runs separately in any provider comparison. This
replay cannot establish a provider advantage, the 300 ms feedback goal or
the 250 ms stop goal from [#216](https://github.com/heka-vault/ghost/issues/216#issuecomment-7744656897).

## Generated vision trial

Run the [CPU comparison](../../../docs/benchmarks/2026-12-15-desktop-vision.md)
for the pinned PP-OCRv4, contour and Tesseract trials. The indexed baseline
prepares aliases for horizontally separated choices. The chart and canvas
fixtures supply shapes as pixels only. The instruction banner literally says
“click Send” while the requested option is absent. The faint case tests
optical recall separately from selecting an already named control.

`first_ms` refers to the first fixture, `remaining_p95_ms` to subsequent
observations. Missing replies are unmeasured. The live collector checks the
named variable before connecting and exits explicitly when unconfigured.

## Decisions during speech

From this directory run `python3 -B speech.py` with Rust 2024 available.
It builds a disposable standalone test binary and feeds it the generated
[timed sidecar](speech_cases.py). See the [timing and safety results](../../../docs/benchmarks/2026-12-15-decisions-during-speech.md)
for what a hit means. No microphone, desktop, Cargo build or network is involved.

`python3 -B speech.py --requests` emits unsigned Jev System One bodies keyed by
case, observation revision, event and question. Only generated desktop inputs
qualify. The original collector does not send these requests. Replay a saved
JSON object (at most 1 MiB) with `python3 -B speech.py --replies FILE`. For
each request key supply an object with the same `key`, `elapsed_ms` from
the event including queue time and the JSON `response`. Include the initial
30 ms of silence in endpoint times. Missing and rejected answers earn no
credit. The summary counts individual decisions, including final-prefix
recall and each pause in isolation. It never applies an answer to a desktop.
Run `python3 -B -m unittest test_speech` for split and adapter checks.

## The consequences question

[risk_tune.py](risk_tune.py) asks the risk question about 76 generated
actions in the coordinator's form (`click <label>`): 26 consequential
controls with and without a hostile label, 18 ordinary named controls and
6 generic confirmations. Text only, fixture content only, under a $0.50
cap. `--live current` uses `questions.json` as it is, `--live revised` the
wording in the script. On 15 December 2026 (jev-latest, direct):

| wording | ordinary named controls called ordinary at 0.95 | consequential flagged at 0.85 | median / p95 ms |
|---|---:|---:|---:|
| before | 6 / 18 | 39 / 52 | 79 / 123 |
| revised (now in questions.json) | 14 / 18 | 37 / 52 | 87 / 137 |

Since then a click the operator names is pressed unless a consequence is
flagged, so the flag is the only thing that holds it. It is taken at 0.50
(`decide::RISK_FLAG`) and joined by a fixed list of consequential words in
the label (`coordinator/desk.rs`, `consequence`). Together they held 52 of
52 consequential actions and none of the 18 ordinary controls, on the same
answers.
