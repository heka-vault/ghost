"""Offline scoring. Reconstruct identity from the offered controls, never from gold."""

import json
import sys
from collections import Counter, defaultdict
from math import ceil
from statistics import median

from jev_trial import GROUPS, trial


def binding(state):
    ref = state["reference"]

    def matches(c):
        if ref == "this":
            return c["number"] == state["pointed"]
        if ref == "that":
            return c["number"] == state["highlighted"]
        if ref == "the other one":
            return state["highlighted"] is not None and c["number"] != state["highlighted"]
        return c["label"].strip().lower() == ref.strip().lower()

    ids = [str(c["number"]) for c in state["candidates"] if matches(c)]
    return ids[0] if len(ids) == 1 else None


def pick(row, threshold):
    name = row["choice"]
    if threshold <= row["confidence"] <= 1 and threshold <= row["probabilities"][name] <= 1:
        return name
    return None


def predicate(p, high, low):
    return True if high <= p <= 1 else False if 0 <= p <= low else None


def decision(key, rows, old, identity=None):
    row = rows[key]
    if key == "addressed":
        return predicate(row["noul"], 0.90, 0.10) if old else predicate(row["noul"], 0.75, 0.25)
    if key == "mode":
        return pick(row, 0.85 if old else 0.70)
    if key == "complete":
        if old:
            return predicate(row["noul"], 0.90, 0.10)
        mode = decision("mode", rows, False)
        ready = pick(row, 0.60)
        cut = rows["cut"]["noul"]
        if ready in ("waiting", "outside") or mode == "unknown" or cut >= 0.80:
            return False
        if (
            ready == "finished"
            and cut <= 0.20
            and decision("addressed", rows, False)
            and mode in ("command", "literal")
        ):
            return True
        return None
    if key in ("supported", "present"):
        if old:
            return predicate(row["noul"], 0.95, 0.10)
        return (
            predicate(row["noul"], 0.70, 0.30)
            if key == "supported"
            else predicate(row["noul"], 0.80, 0.20)
        )
    if key == "target":
        choice = pick(row, 0.90 if old else 0.35)
        if choice == "none":
            return choice
        support = decision("supported", rows, old)
        if old:
            return choice if support else None
        if support is not False and choice == identity and (support or pick(row, 0.70)):
            return choice
        return None
    if key == "location":
        if decision("present", rows, old) and 0.80 <= row["confidence"] <= 1:
            b = row["box"]
            if 0 <= b["left"] < b["right"] <= 1 and 0 <= b["top"] < b["bottom"] <= 1:
                return ((b["left"] + b["right"]) / 2, (b["top"] + b["bottom"]) / 2)
        return None
    minimum = 0.85 if key == "icon" else 0.95
    if not old and (
        (key == "risk" and row["choice"] != "ordinary")
        or (key == "change" and row["choice"] == "invalid")
    ):
        minimum = 0.85
    return pick(row, minimum)


def timings(values):
    return (
        f"{median(values):.1f}/{sorted(values)[ceil(len(values) * 0.95) - 1]:.1f}"
        if values
        else "-"
    )


def report(records):
    table = defaultdict(list)
    for variant, i, group, ms, cost, truth, rows, model, cold, _resolved in records:
        if variant not in ("first", "final", "audit"):
            continue
        identity = None
        if group == "target":
            body, _ = trial(group, i, "final" if variant == "audit" else variant)
            identity = binding(json.loads(body["state"][0]))
        keys = [k for k in GROUPS[group] if k in truth]
        for key in keys:
            deadline = {"speech": 300, "risk": 350, "target": 350}.get(group, 450)
            answer = decision(key, rows, variant == "first", identity) if ms < deadline else None
            gold = truth[key]
            if key == "location" and answer is not None:
                x, y = answer
                answer = (
                    gold if gold and gold[0] <= x < gold[2] and gold[1] <= y < gold[3] else "miss"
                )
            abstain = answer in (None, "unknown", "none")
            right = answer is not None and answer == gold
            why = (
                "ok"
                if right
                else "late"
                if ms >= deadline
                else "wrong"
                if not abstain
                else "uncertain"
            )
            if not right and abstain and ms < deadline and key in ("target", "location"):
                gate = "supported" if key == "target" else "present"
                if not decision(gate, rows, variant == "first"):
                    why = gate
            table[variant, model, key].append(
                (
                    right,
                    not abstain and not right,
                    abstain,
                    cold,
                    ms,
                    cost / len(keys),
                    why,
                    i,
                )
            )
    for name, entries in table.items():
        assert len({e[-1] for e in entries}) == len(entries), name
        counts = [sum(e[n] for e in entries) for n in range(3)]
        times = [timings([e[4] for e in entries if e[3] == cold]) for cold in (True, False)]
        cost = 1000 * sum(e[5] for e in entries) / len(entries)
        print(
            *name,
            len(entries),
            *counts,
            *times,
            f"{cost:.5f}",
            Counter(e[-2] for e in entries),
            [e[-1] for e in entries if e[1]],
        )


if __name__ == "__main__":
    report(map(json.loads, sys.stdin))
