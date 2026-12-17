# Held-out paraphrase evaluation scenarios (coordinator only)

These scenarios form the held-out half of Cycle 4's phrasing variety benchmark
across all 11 request families (`click`, `type`, `window`, `launch`, `drag`,
`scroll`, `read`, `find`, `draw`, `send`, `compound`).

**Rule for product agents:** Do not read these files. They are excluded from
`score.py`'s default scenario list and run only by the coordinator via
`--include-heldout` so Ghost's intent layer is measured on unseen everyday
speech rather than memorized phrasings.
