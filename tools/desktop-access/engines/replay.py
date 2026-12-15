"""Replay synthetic desktop decisions offline, or print unsigned requests to stdout."""

import argparse
import json
import math
from collections import Counter
from pathlib import Path
from time import perf_counter_ns

from adapters import ENGINES, decode, request, require, unique_keys
from cases import BUTTONS, CASES, OPTIONS
from fast import prepare, resolve

BUDGET_MS = 300
MAX_BYTES = 1 << 20


def lookup(case):
    matches = [
        k for k, label in case.candidates().items() if label.casefold() == case.reference.casefold()
    ]
    return matches[0] if len(matches) == 1 else "none"


def evaluate(engine, case, replies):
    if engine in ("local", "indexed"):
        index = prepare(case) if engine == "indexed" else None
        start = perf_counter_ns()
        answer = lookup(case) if index is None else resolve(index, case.reference)
        elapsed = (perf_counter_ns() - start) / 1_000_000
    else:
        if case.name not in replies:
            return "missing", None
        row = replies[case.name]
        if not isinstance(row, dict) or not isinstance(row.get("observation"), str):
            return "invalid", None
        if row["observation"] != case.observation:
            return "stale", None
        elapsed = row.get("elapsed_ms")
        if type(elapsed) not in (int, float) or not 0 <= elapsed < math.inf:
            return "invalid", None

    if elapsed >= BUDGET_MS:
        return "timeout", elapsed
    if engine in ENGINES:
        if "error" in row:
            return "error", elapsed
        try:
            answer = decode(engine, row["response"])
        except (ValueError, KeyError, TypeError, AttributeError, RecursionError):
            return "invalid", elapsed
    if case.observation != case.current:
        return "stale", elapsed
    return answer, elapsed


def report(engine, replies):
    times = []
    results = {}
    counts = Counter()
    for case in CASES:
        outcome, ms = evaluate(engine, case, replies)
        if ms is not None:
            times.append(ms)
        results[case.name] = {"outcome": outcome, "ms": ms}
        counts[outcome] += 1
        if outcome in OPTIONS and outcome == case.expected:
            counts["exact"] += 1
        elif outcome in BUTTONS:
            counts["wrong_actions"] += 1
    cold = results[CASES[0].name]["ms"]
    warm = sorted(r["ms"] for r in list(results.values())[1:] if r["ms"] is not None)
    times.sort()
    return {
        "scope": {"local": "local label lookup", "indexed": "prepared alias lookup"}.get(
            engine, "saved elapsed_ms"
        ),
        "first_ms": cold,
        "remaining_p95_ms": warm[math.ceil(len(warm) * 0.95) - 1] if warm else None,
        "attempted": len(CASES) - counts["missing"],
        "timing_ms": {
            "n": len(times),
            "p50": times[math.ceil(len(times) * 0.5) - 1] if times else None,
            "p95": times[math.ceil(len(times) * 0.95) - 1] if times else None,
        },
        "exact": counts["exact"],
        "wrong_actions": counts["wrong_actions"],
        "abstentions": counts["none"],
        "timeouts": counts["timeout"],
        **{k: counts[k] for k in ("missing", "invalid", "error", "stale", "miss")},
        "cases": results,
    }


def load_replies(path):
    require(path.is_file())
    with path.open("rb") as src:
        raw = src.read(MAX_BYTES + 1)
    require(len(raw) <= MAX_BYTES)
    replies = json.loads(raw, object_pairs_hook=unique_keys)
    require(isinstance(replies, dict) and replies.keys() <= set(ENGINES))
    for rows in replies.values():
        require(isinstance(rows, dict) and rows.keys() <= {case.name for case in CASES})
    return replies


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--requests", choices=ENGINES, help="generate JSON only (needs Pillow)")
    mode.add_argument("--replies", type=Path, help="saved JSON, up to 1 MiB")
    args = parser.parse_args()
    if args.requests:
        try:
            output = {case.name: request(args.requests, case) for case in CASES}
        except ImportError:
            parser.error("request generation needs system Pillow")
    else:
        try:
            saved = load_replies(args.replies) if args.replies else {}
        except (OSError, ValueError, RecursionError):
            parser.error("expected a bounded JSON file keyed by engine and case")
        output = {
            "budget_ms": BUDGET_MS,
            "buttons_xyxy": BUTTONS,
            "expected": {case.name: case.expected for case in CASES},
            "engines": {e: report(e, saved.get(e, {})) for e in ("local", "indexed", *ENGINES)},
        }
    print(json.dumps(output, indent=2))


if __name__ == "__main__":
    main()
