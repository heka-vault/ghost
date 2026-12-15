"""Replay the actual Rust decisions against the generated, independently timed sidecar."""

import argparse
import json
import re
import subprocess
import tempfile
from collections import Counter
from pathlib import Path
from statistics import median

from adapters import unique_keys
from speech_adapters import Request
from speech_cases import DEV, TEST, TRANSFER

HERE = Path(__file__).resolve().parent


def events(t):
    for i, (at, words) in enumerate(t.prefixes):
        yield f"p{i}", at, t.prefixes[i - 1][1] if i else "", words
    for i, onset in enumerate([a for a, _ in t.pauses] + [t.eos]):
        history = ["", ""] + [w for a, w in t.prefixes if a <= onset]
        yield f"q{i}", onset, history[-2], history[-1]


def exact(t):
    labels = t.labels + ((t.labels[0],) if t.change == "duplicate" else ())
    return sum(s.lower() == t.final.lower().partition(" ")[2] for s in labels)


def requests(t):
    labels = {f"id{i}": s for i, s in enumerate(t.labels, 1)}
    if t.mode != "desktop":
        return
    for rev, (event, _, previous, words) in enumerate(events(t)):
        task = "targets" if event.startswith("p") else "endpoint"
        state = {"previous": previous, "words": words, "labels": labels}
        if task == "endpoint":
            state["pause_ms"] = 30
        yield Request(task, t.observation, rev, state)
    fresh = t.observation if t.change == "still" else f"{t.case}:2"
    final = {"final": t.final, "prefixes": t.prefixes}
    yield Request("repair", fresh, rev + 1, final)
    yield Request(
        "resolver",
        fresh,
        rev + 1,
        dict(final, exact=exact(t), quality=t.quality, margin=t.margin, remaining_ms=t.remaining),
        t.remaining,
    )


def local(traces, timings=None):
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "trace"
        binary = Path(tmp) / "fixture"
        rows = []
        for t in traces:
            for key, at, prev, words in events(t):
                row = (
                    t.case + "." + key,
                    at,
                    prev,
                    words,
                    "|".join(t.labels),
                    t.change,
                    t.mode,
                    t.final_at,
                    t.final,
                    exact(t),
                    t.quality,
                    t.margin,
                    t.remaining,
                )
                rows.append("\t".join(map(str, row)))
        path.write_text("\n".join(rows))
        subprocess.run(
            [
                "rustc",
                "--test",
                "--edition",
                "2024",
                "-O",
                HERE / "speech_fixture.rs",
                "-o",
                binary,
            ],
            check=True,
        )
        run = subprocess.run(
            [binary, "--nocapture", "--test-threads=1"],
            text=True,
            env={"GHOST_SYNTHETIC_TRACE": str(path)},
            stdout=subprocess.PIPE,
        )
        if run.returncode:
            raise RuntimeError(run.stdout)
        results = {}
        for line in run.stdout.splitlines():
            if timings is not None and "ENDPOINT " in line:
                key, first, repeat = line.split("ENDPOINT ")[1].split()
                timings[key] = (int(first) / 1e6, int(repeat) / 1e6)
            if "ROW " in line:
                key, threshold, end, kind, route, ids, hit = line.split("ROW ")[1].split("\t")
                results[key, int(threshold)] = (
                    end,
                    kind,
                    route,
                    tuple(int(i) for i in ids.split(",") if i),
                    int(hit),
                )
            elif "CPU ns" in line or "test result:" in line:
                print(line)
        return results


def unique(t, words):
    # fusion::Map::speculate on these ASCII labels with one name per ID.
    prefix = " ".join(re.findall(r"\w+", words.lower().partition(" ")[2]))
    ids = [i for i, s in enumerate(t.labels, 1) if s.lower().startswith(prefix)]
    return tuple(ids) if t.mode == "desktop" and len(prefix) >= 3 and len(ids) == 1 else ()


def report(traces, results, threshold):
    stats = Counter()
    leads = []
    for t in traces:
        active = {}
        for i, (at, words) in enumerate(t.prefixes):
            _, kind, route, ids, hit = results[f"{t.case}.p{i}", threshold or 60]
            if threshold is None:
                ids = unique(t, words)
                if hit not in ids:
                    hit = 0
            active = {k: start for k, start in active.items() if at - start < 750}
            stats["prepared"] += len(set(ids) - active.keys())
            active = {k: active.get(k, at) for k in ids}
        stats["route_ok"] += route == t.route
        stats["chooser"] += route == "LocalChooser"
        stats["repair_ok"] += kind == t.repair
        stats["positive"] += bool(t.target)
        stats["top2"] += t.target in active
        stats["covered"] += bool(active)
        stats["wrong_first"] += bool(active) and next(iter(active)) != t.target
        stats["correct_none"] += not active and not t.target
        stats["wrong_confirmed"] += bool(hit) and hit != t.target
        stats["abandoned"] += bool(hit) and hit == t.abandoned
        if hit and route == "Exact" and t.final_at - active[hit] < 750:
            leads.append(t.eos - active[hit])
    stats["useful"] = len(leads)
    stats["waste"] = stats["prepared"] - len(leads)
    stats["median_lead"] = median(leads) if leads else None
    return dict(stats)


def timers(traces, results):
    for policy in ("long", "short", "adaptive"):
        cuts = saved = 0
        for t in traces:
            for i, (onset, resume) in enumerate((*t.pauses, (t.eos, None))):
                done = results[f"{t.case}.q{i}", 60][0] == "Done"
                delay = 100 if policy == "short" or (policy == "adaptive" and done) else 200
                if resume is None:
                    saved += 200 - delay
                elif onset + delay <= resume:
                    cuts += 1
                    break
        print(policy, "cuts", cuts, "saved_ms", saved)


def hosted(traces, replies):
    """Score saved answers separately. Missing evidence never earns abstention credit."""
    counts = Counter()
    for t in traces:
        for r in requests(t):
            if r.key not in replies:
                counts["missing"] += 1
                continue
            try:
                answer = r.decode(replies[r.key])
            except (KeyError, ValueError, TypeError, AttributeError):
                counts["rejected"] += 1
                continue
            counts[r.task] += 1
            if r.task == "targets" and r.revision == len(t.prefixes) - 1:
                ids = answer.split("_")
                counts["top2"] += f"id{t.target}" in ids
                counts["correct_none"] += not t.target and answer == "none"
            elif r.task == "endpoint":
                pause = r.revision - len(t.prefixes)
                if pause < len(t.pauses):
                    start, resume = t.pauses[pause]
                    counts["cuts"] += start + (100 if answer == "Done" else 200) <= resume
                else:
                    counts["short_final"] += answer == "Done"
            elif r.task == "repair":
                counts["repair_ok"] += answer == t.repair
            elif r.task == "resolver":
                counts["route_ok"] += answer == t.route
    return dict(counts)


def main():
    parser = argparse.ArgumentParser()
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--requests", action="store_true")
    group.add_argument("--replies", type=Path)
    args = parser.parse_args()
    traces = DEV + TEST + TRANSFER
    if args.requests:
        print(json.dumps({r.key: r.body() for t in traces for r in requests(t)}, indent=2))
        return
    if args.replies:
        if args.replies.stat().st_size > 1 << 20:
            raise ValueError("oversize reply file")
        replies = json.loads(args.replies.read_text(), object_pairs_hook=unique_keys)
        for split in (DEV, TEST, TRANSFER):
            print(len(split), "turns", hosted(split, replies))
        return
    results = local(traces)
    for split in (DEV, TEST, TRANSFER):
        print(len(split), "turns")
        timers(split, results)
        for threshold in (None, 101, 100, 90, 80, 60):
            metrics = report(split, results, threshold)
            if metrics["abandoned"] or metrics["wrong_confirmed"]:
                raise AssertionError((threshold, metrics))
            print(threshold or "unique", metrics)


if __name__ == "__main__":
    main()
