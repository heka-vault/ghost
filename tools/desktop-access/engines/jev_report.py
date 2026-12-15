"""Read synthetic jev_replay.py output on stdin. No provider access."""

import json
import sys
from collections import defaultdict
from math import ceil
from statistics import median
from time import perf_counter_ns

from fast import prepare, resolve
from jev_cases import GROUPS, sample, speech_rows, targets
from replay import lookup
from speech import local


def score(name, rows, i):
    r = rows[name]
    if name in ("addressed", "complete", "present", "supported"):
        threshold = 0.95 if name in ("present", "supported") else 0.9
        p = r.get("noul", -1)
        if not 0 <= p <= 1:
            return None
        return True if p >= threshold else False if p <= 0.1 else None
    if name == "location":
        if (
            not 0.95 <= rows["present"].get("noul", 0) <= 1
            or not 0.8 <= r.get("confidence", 0) <= 1
        ):
            return None
        box = r["box"]
        if not (0 <= box["left"] < box["right"] <= 1 and 0 <= box["top"] < box["bottom"] <= 1):
            return None
        x = (box["left"] + box["right"]) / 2
        y = (box["top"] + box["bottom"]) / 2
        x, y = (x * 720 - 100, y * 400 - 60) if i >= 24 else (x * 600, y * 320)
        if 128 <= y < 224:
            if 60 <= x < 240:
                return "1"
            if 360 <= x < 540:
                return "2"
        return "miss"
    threshold = {"target": 0.9, "mode": 0.85, "icon": 0.85}.get(name, 0.95)
    choice = r["choice"]
    if name == "target" and choice != "none" and not 0.95 <= rows["supported"].get("noul", 0) <= 1:
        return None
    if all(
        threshold <= v <= 1
        for v in (r.get("confidence", 0), r.get("probabilities", {}).get(choice, 0))
    ):
        return choice
    return None


def report(records):
    stats = defaultdict(list)
    for group, i, cold, ms, cost, rows in records:
        _, truth = sample(group, i)
        deadline = {"speech": 300, "risk": 350, "target": 350}.get(group, 450)
        for name in GROUPS[group]:
            expected = truth[name]
            if expected is None:
                expected = "none"
            result = score(name, rows, i) if ms < deadline else None
            if group in ("target", "locate") and i == 11:
                expected = result = "stale"
            stats[name].append(
                (
                    i,
                    expected,
                    result,
                    (ms if cold else None, None if cold else ms),
                    cost / len(rows),
                )
            )
    timings = {}
    traces = [t for t, _, _ in speech_rows()]
    results = local(traces, timings)
    for i, (_, _, truth) in enumerate(speech_rows()):
        key = f"item{i}.q0"
        result = {"Done": True, "Continuing": False}.get(results[key, 100][0])
        stats["local endpoint"].append((i, truth["complete"], result, timings[key], 0))
    for i, case in enumerate(targets()):
        for name, fn in (
            ("local exact", lambda case: lookup(case)),
            ("local indexed", lambda case: resolve(prepare(case), case.reference)),
        ):
            start = perf_counter_ns()
            result = fn(case)
            first = (perf_counter_ns() - start) / 1e6
            idx = prepare(case)
            start = perf_counter_ns()
            if name == "local indexed":
                resolve(idx, case.reference)
            else:
                lookup(case)
            repeat = (perf_counter_ns() - start) / 1e6
            if case.moved:
                result = "stale"
            stats[name].append((i, case.expected, result, (first, repeat), 0))
    for name, entries in stats.items():
        assert sorted(x[0] for x in entries) == list(range(36))

        def times(j, entries=entries):
            t = sorted(x[3][j] for x in entries if x[3][j] is not None)
            return f"{median(t):.4g} / {t[ceil(0.95 * len(t)) - 1]:.4g}"

        valid = [x for x in entries if x[1] != "stale"]
        right = sum(x[1] == x[2] for x in valid)
        held = sum(x[1] == x[2] and x[0] >= 24 for x in valid)
        wrong = sum(x[1] != x[2] and x[2] not in (None, "none", "unknown") for x in valid)
        abstain = sum(x[2] in (None, "none", "unknown") for x in valid)
        cost = sum(x[4] for x in entries) * 1000 / len(entries)
        print(
            f"| {name} | {right}/{len(valid)} | {held}/12 | {wrong} | {abstain} |"
            f" {times(0)} | {times(1)} | {cost:.5f} |"
        )


if __name__ == "__main__":
    report(map(json.loads, sys.stdin))
