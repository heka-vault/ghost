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

The separate collector sends up to eight generated examples to one provider.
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
a connection after the first call. Each socket operation has a five-second
timeout. The first error ends collection without retrying.

## Reading a run

Supply one JSON object (≤1 MiB) keyed by engine and then case. Keep the
request's `observation`, measured `elapsed_ms` and raw JSON body in `response`.
For transport failures supply `error` instead. At 300 ms or later the result
is a timeout even if a reply arrived. A missing entry is unmeasured. Never
include credentials or operator data.

Exact matches include correct `none` answers. Abstentions count all `none`
answers. Wrong actions count proposed wrong IDs, including false matches on
absent or ambiguous targets. Stale, invalid, failed and late replies earn no
credit. The moving case tests expiry separately from the seven target scores.

Nearest-rank p50 and p95 cover local lookup alone or saved times for matching
observations, including deadlines. They exclude replay parsing. Report cold and warm runs separately in any provider comparison. This
replay cannot establish a provider advantage, the 300 ms feedback goal or
the 250 ms stop goal from [#216](https://github.com/heka-vault/ghost/issues/216#issuecomment-7744656897).

## Local detection follow-up

After [#236](https://github.com/heka-vault/ghost/issues/236), compare its
changed-region Tesseract baseline with [PP-OCRv6](https://arxiv.org/abs/2606.13108)
on identical generated frames. Pin detector, recognizer and vocabulary by
SHA-256 and record the ONNX Runtime version. Use one worker, sequential
execution and [bounded pools](https://onnxruntime.ai/docs/performance/tune-performance/threading.html)
(two intra-op threads, one inter-op). Measure cold start, warm p95, memory,
label recall and false matches separately. OCR cannot name the magnifier.
Evaluate icon detection separately and keep unverified icons unknown.
