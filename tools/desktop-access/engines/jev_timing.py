"""Replay response times against synthetic speech leads and recorder frames."""

import json
import sys
from collections import defaultdict
from math import ceil

from jev_results import timings


def renewed(ms, hz, unchanged):
    """Wait for the next frame, e.g. when the recorder is quiet at reply time."""
    return unchanged and hz > 0 and ceil(ms * hz / 1000) * 1000 / hz < 450


def report(records):
    samples = defaultdict(list)
    for variant, i, group, ms, cost, _gold, _rows, model, cold, _resolved in records:
        if variant in ("final", "batch"):
            samples[model, variant, group].append((i, ms, cold, cost))
    for key, values in samples.items():
        print(
            *key,
            len(values),
            "cold",
            timings([ms for _, ms, cold, _ in values if cold]),
            "warm",
            timings([ms for _, ms, cold, _ in values if not cold]),
            "under 100",
            sum(ms < 100 for _, ms, _, _ in values),
            "next 60Hz",
            sum(renewed(ms, 60, True) for _, ms, _, _ in values),
            "cost/1k",
            round(sum(v[3] for v in values) * 1000 / len(values), 5),
        )
        if key[-1] == "speech":
            partial = [ms for i, ms, _, _ in values if i % 6 == 1]
            print("cut words", len(partial), "within 150", sum(ms < 150 for ms in partial))


if __name__ == "__main__":
    report(map(json.loads, sys.stdin))
