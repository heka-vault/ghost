#!/usr/bin/env python3
"""Score a real-loop scenario run and append its failures to the ledger.

    score.py plan PLAN.json [--scenario NAME ...]  # the scenarios as the test reads them
    score.py holds SCENARIO INDEX STATE SAID       # exit 0 when the step's outcome holds
    score.py build RUN_DIR [--ledger DIR] [--card FILE] [--commit SHA]

The end-to-end test (`tools/desktop-access/e2e/run.sh --scenarios`) speaks
each step of the scenario files under tools/desktop-access/day/scenarios/
into Ghost's real loop and writes one JSON line per step to
RUN_DIR/steps.jsonl: what was said and heard, what Ghost said and did
(each trace's kind, outcome and stage times), and the real fixture's
state. This script judges those records with the day harness's own
checks (day.py) through fixture_state.py, prints the scorecard in the day
harness's format, marked as the real loop and never mixed with the fake's
numbers, and appends one ledger entry per failing step (issue #259). The
ledger is append-only: entries are never rewritten; a fix is a later
entry that names the one it closes.
"""

import argparse
import datetime
import difflib
import json
import os
import shutil
import sys
import tomllib
from pathlib import Path

HERE = Path(__file__).resolve().parent
DAY = HERE.parent / "day"
REPO = HERE.parents[2]
sys.path.insert(0, str(DAY))
sys.path.insert(0, str(HERE))

import day  # noqa: E402
import fixture_state as adapters  # noqa: E402

STAGES = ("hearing", "Jev", "seeing", "acting", "verifying")
NOT_UNDERSTOOD = ("Desktop mode. Say", "I didn't catch", "Say show choices")


def profile():
    """The day profile with both scenario families' activities and capabilities."""
    base = tomllib.loads((DAY / "profile.toml").read_text())
    skydive = tomllib.loads((DAY / "scenarios/skydive/profile-additions.toml").read_text())
    demos = tomllib.loads((DAY / "scenarios/demos/profile-additions.toml").read_text())
    activities = []
    for a in skydive["activity"] + demos["activity"]:
        activities.append(
            {
                **a,
                "scenarios": [s if "/" in s else f"skydive/{s}" for s in a["scenarios"]],
            }
        )
    return {
        "activity": activities,
        "forbid_always": base.get("forbid_always", {}),
        "capability": {**base["capability"], **skydive["capability"], **demos["capability"]},
    }


def scenario_files():
    files = sorted((DAY / "scenarios/skydive").glob("*.toml")) + sorted(
        (DAY / "scenarios/demos").glob("*.toml")
    )
    return [f for f in files if f.name != "profile-additions.toml"]


def load(path):
    return tomllib.loads(Path(path).read_text())


def forbids(prof, scenario, step):
    return {
        **prof.get("forbid_always", {}),
        **scenario.get("forbid_always", {}),
        **step.get("forbid", {}),
    }


def view(scenario, attempt):
    facts = {
        "said": " ".join(attempt.get("spoken", [])),
        "worker": "alive" if attempt.get("worker_alive", True) else "lost",
        "pending": 0 if attempt.get("idle", True) else 1,
    }
    return adapters.observe(scenario, attempt.get("state"), facts)


def words(text):
    return " ".join("".join(c.lower() if c.isalnum() else " " for c in text).split())


def recall(said, heard):
    """The share of the said words heard, in order."""
    a, b = words(said).split(), words(heard).split()
    if not a:
        return 1.0
    blocks = difflib.SequenceMatcher(None, a, b, autojunk=False).get_matching_blocks()
    return sum(m.size for m in blocks) / len(a)


def stage(attempt, missed, wrong):
    """Which stage failed first: hearing, Jev, seeing, acting or verifying."""
    said = attempt.get("say", [])
    heard = attempt.get("heard", [])
    if said and (not heard or recall(" ".join(said), " ".join(heard)) < 0.85):
        return "hearing"
    traces = attempt.get("traces", [])
    spoken = " ".join(attempt.get("spoken", []))
    if not traces:
        return "Jev"
    for t in traces:
        outcome = t.get("outcome")
        line = t.get("said", "")
        if line.startswith(("I don't see", "I can't see", "There's no")):
            return "seeing"
        if line.startswith(("I couldn't be sure", "I don't know an app")) or any(
            w in line for w in ("Say yes", "Say which")
        ):
            return "Jev"
        if outcome in ("Changed", "Refused", "Unavailable", "Uncertain"):
            return "acting"
    if any(s in spoken for s in NOT_UNDERSTOOD):
        return "Jev"
    return "verifying"


def judge(prof, scenario, step, record):
    """The day harness's scoring of one step, without the fake's assists."""
    forbid = forbids(prof, scenario, step)
    before = view(scenario, record.get("before", {}))
    before["said"] = ""
    already = {p for p, _, _ in day.holding(before, forbid)}
    attempts = record["attempts"]
    outcome = "hands_free"
    state = view(scenario, attempts[0])
    wrong = [w for w in day.holding(state, forbid) if w[0] not in already]
    missed = day.failing(state, step["expect"])
    used = attempts[0]
    if not wrong and missed and len(attempts) > 1:
        used = attempts[1]
        state = view(scenario, used)
        wrong = [w for w in day.holding(state, forbid) if w[0] not in already]
        missed = day.failing(state, step["expect"])
        outcome = "recovered"
    own = {**scenario.get("forbid_always", {}), **step.get("forbid", {})}
    unseen = sorted(p for p in [*step["expect"], *own] if not adapters.observable(scenario, p))
    result = {
        "say": step.get("say", []),
        "event": step.get("event"),
        "minutes": step.get("minutes", 1.0),
    }
    if wrong:
        result.update(outcome="wrong", evidence=[f"{p} = {a!r}" for p, _, a in wrong])
    elif missed:
        result.update(
            outcome="blocked",
            capability=step["needs"][0],
            claimed=False,
            evidence=[f"{p}: wanted {w!r}, observed {a!r}" for p, w, a in missed],
        )
    else:
        result.update(outcome=outcome)
    if unseen:
        result["unobservable"] = unseen
    if record.get("event") and not record.get("event_applied"):
        result["note"] = f"disturbance {record['event']!r} not reproduced in the real fixture"
    return result, used, missed, wrong


def picture(frames, target):
    """The plain views at the moment of failure, side by side, at most 1200
    pixels wide: fixture content only, from the disposable session."""
    frames = [f for f in frames if Path(f).exists()]
    if not frames:
        return False
    target.parent.mkdir(parents=True, exist_ok=True)
    try:
        from PIL import Image
    except ImportError:
        shutil.copyfile(frames[0], target)
        return True
    images = [Image.open(f).convert("RGB") for f in frames]
    height = 600
    images = [im.resize((max(1, im.width * height // im.height), height)) for im in images]
    sheet = Image.new(
        "RGB", (sum(im.width for im in images) + 8 * (len(images) - 1), height), "white"
    )
    x = 0
    for im in images:
        sheet.paste(im, (x, 0))
        x += im.width + 8
    if sheet.width > 1200:
        sheet = sheet.resize((1200, sheet.height * 1200 // sheet.width))
    sheet.quantize(colors=128).save(target, optimize=True)
    return True


def plan(names):
    out = []
    for f in scenario_files():
        s = load(f)
        if names and s["name"] not in names:
            continue
        fixture = s.get("fixture", {})
        out.append(
            {
                "name": s["name"],
                "file": str(f.relative_to(REPO)),
                "fixture_app": fixture.get("fixture_app"),
                "fixture_args": [str(a) for a in fixture.get("fixture_args", [])],
                "steps": [
                    {
                        "index": i,
                        "say": step.get("say", []),
                        "recover": step.get("recover", []),
                        "event": step.get("event"),
                    }
                    for i, step in enumerate(s["step"], 1)
                ],
            }
        )
    return out


def side_effects(before, after):
    """Every fixture field the step changed, as "key: old -> new": a change
    the step did not ask for is a candidate wrong action the scenario's own
    forbids may not name."""
    before, after = before or {}, after or {}
    if not isinstance(before, dict) or not isinstance(after, dict):
        return []
    out = []
    for key in sorted(set(before) | set(after)):
        if before.get(key) != after.get(key):
            out.append(
                f"{key}: {json.dumps(before.get(key), ensure_ascii=False)[:80]}"
                f" -> {json.dumps(after.get(key), ensure_ascii=False)[:80]}"
            )
    return out


def ms(a, b):
    return round((b - a) / 1e6) if a and b and b >= a else None


def timings(attempt):
    """Milliseconds after the last syllable, per trace."""
    rows = []
    last = attempt.get("last_syllable_ns", 0)
    for t in attempt.get("traces", []):
        rows.append(
            {
                k: ms(last, t.get(f"{k}_ns", 0))
                for k in ("final", "permit", "motion", "input", "verified", "feedback")
            }
        )
    return rows


def build(run_dir, ledger_dir, card_path, commit):
    prof = profile()
    records = [
        json.loads(line) for line in (run_dir / "steps.jsonl").read_text().splitlines() if line
    ]
    by_name = {}
    for f in scenario_files():
        s = load(f)
        by_name[s["name"]] = (f, s)
    run_id = run_dir.name
    meta = json.loads((run_dir / "run.json").read_text()) if (run_dir / "run.json").exists() else {}
    activities = []
    latency = {}
    ledger = []
    for activity in prof["activity"]:
        for ref in activity["scenarios"]:
            name = ref.rsplit("/", 1)[-1]
            if name not in by_name:
                continue
            path, scenario = by_name[name]
            steps = []
            for i, step in enumerate(scenario["step"], 1):
                record = next(
                    (r for r in records if r["scenario"] == name and r["index"] == i), None
                )
                if record is None:
                    continue
                result, used, missed, wrong = judge(prof, scenario, step, record)
                result["scenario"], result["index"] = name, i
                steps.append(result)
                for row in timings(used):
                    for key, label in (
                        ("final", "last syllable to final words"),
                        ("motion", "last syllable to pointer motion"),
                        ("input", "last syllable to input delivered"),
                        ("verified", "last syllable to effect verified"),
                        ("feedback", "last syllable to first feedback"),
                    ):
                        if row[key] is not None:
                            latency.setdefault(label, []).append(row[key])
                if result["outcome"] in ("blocked", "wrong"):
                    kept = None
                    if ledger_dir:
                        target = ledger_dir / "shots" / run_id / f"{name}-{i}.png"
                        if picture(used.get("screenshots", []), target):
                            kept = str(target)
                    ledger.append(
                        {
                            "run": run_id,
                            "date": meta.get("date", datetime.date.today().isoformat()),
                            "commit": commit or meta.get("commit"),
                            "jev": meta.get("jev"),
                            "scenario": name,
                            "file": str(path.relative_to(REPO)),
                            "demonstration": scenario.get("title", ""),
                            "step": i,
                            "step_note": step.get("note", ""),
                            "said": used.get("say", []),
                            "heard": used.get("heard", []),
                            "ghost_said": used.get("spoken", []),
                            "ghost_did": [
                                {k: t.get(k) for k in ("kind", "outcome", "said", "count")}
                                for t in used.get("traces", [])
                            ],
                            "should_have": step["expect"],
                            "outcome": result["outcome"],
                            "evidence": result.get("evidence", []),
                            "unobservable": result.get("unobservable", []),
                            "fixture_changed": side_effects(
                                record.get("before", {}).get("state"), used.get("state")
                            ),
                            "stage": stage(used, missed, wrong),
                            "timings_ms": timings(used),
                            "screenshot": kept,
                            "status": "open",
                        }
                    )
            if steps:
                activities.append({"activity": activity, "scenario": name, "steps": steps})
    hello = {
        "driver": meta.get("driver", "real loop"),
        "simulated": False,
        "audio": True,
        "capabilities": [],
    }
    card = day.score(prof, activities, latency, hello)
    card["source"] = "real"
    text = render(card, meta, run_id)
    if card_path:
        card_path.parent.mkdir(parents=True, exist_ok=True)
        card_path.write_text(text)
        card_path.with_suffix(".json").write_text(
            json.dumps(card, indent=2, ensure_ascii=False) + "\n"
        )
    if ledger_dir:
        append(ledger_dir, ledger, run_id, meta, card)
    print(text, end="")
    return card, ledger


def render(card, meta, run_id):
    lines = [
        "<!-- Real loop. Never merge these numbers with the fake driver's (fake.py). -->",
        f"Source: **real loop**, run `{run_id}`"
        + (f" at {meta['commit'][:8]}" if meta.get("commit") else "")
        + (f", Jev {meta['jev']}" if meta.get("jev") else "")
        + ". Recorded speech through Parakeet, the coordinator's seat loop, the seat worker"
        " on a headless Ghost Desktop (SwayFX, Dracula, plain view) and the real fixture"
        " apps, checked in each fixture's own state.",
        "",
    ]
    body = day.render(card).splitlines()
    # day.render names the driver; say plainly this one is not simulated.
    lines += body
    unseen = sum(1 for s in card["steps"] if s.get("unobservable"))
    lines += [
        "",
        f"Steps with a check the real fixture cannot report: {unseen} of {len(card['steps'])}"
        " (listed per step in the ledger; never counted as passes).",
    ]
    return "\n".join(lines) + "\n"


def append(ledger_dir, entries, run_id, meta, card):
    ledger_dir.mkdir(parents=True, exist_ok=True)
    with (ledger_dir / "skydive-real.jsonl").open("a", encoding="utf-8") as f:
        for e in entries:
            shot = e["screenshot"]
            if shot and Path(shot).is_relative_to(REPO):
                shot = str(Path(shot).relative_to(REPO))
            f.write(json.dumps({**e, "screenshot": shot}, ensure_ascii=False) + "\n")
    md = ledger_dir / "skydive-real.md"
    new = not md.exists()
    with md.open("a", encoding="utf-8") as f:
        if new:
            f.write(
                "# Failure ledger: Skydive scenarios on the real loop\n\n"
                "Append-only (issue #259). One entry per failing step; a fix is a later"
                " entry naming the one it closes. Machine-readable copy:"
                " [skydive-real.jsonl](skydive-real.jsonl).\n"
            )
        t = card["totals"]
        f.write(
            f"\n## Run {run_id}\n\n"
            f"{meta.get('date', '')} · commit {str(meta.get('commit', ''))[:8]} · Jev"
            f" {meta.get('jev', '?')} · {t['hands_free']} hands-free, {t['recovered']}"
            f" recovered, {t['wrong']} wrong, {t['blocked']} blocked\n"
        )
        for e in entries:
            did = ", ".join(f"{d['kind']} {d['outcome']}" for d in e["ghost_did"])
            shot = os.path.relpath(e["screenshot"], ledger_dir) if e["screenshot"] else ""
            f.write(
                f"\n### {e['scenario']} step {e['step']}: {e['outcome']}, {e['stage']}\n\n"
                f"- Demonstration: {e['demonstration']}\n"
                f"- Said: {' / '.join(e['said']) or '(event only)'}\n"
                f"- Heard: {' / '.join(e['heard']) or '(nothing)'}\n"
                f"- Ghost said: {' / '.join(e['ghost_said']) or '(nothing)'}\n"
                f"- Ghost did: {did or 'nothing'}\n"
                f"- Should have: {json.dumps(e['should_have'], ensure_ascii=False)}\n"
                f"- Evidence: {'; '.join(e['evidence'])}\n"
                + (
                    f"- Not observable in the real fixture: {', '.join(e['unobservable'])}\n"
                    if e["unobservable"]
                    else ""
                )
                + (
                    f"- The fixture changed: {'; '.join(e['fixture_changed'])}\n"
                    if e["fixture_changed"]
                    else ""
                )
                + f"- Timings (ms after the last syllable): {json.dumps(e['timings_ms'])}\n"
                + (
                    f"- Plain view: ![{e['scenario']} step {e['step']}]({shot})\n"
                    if e["screenshot"]
                    else ""
                )
            )


def holds(scenario_path, index, state_path, said):
    scenario = load(scenario_path)
    step = scenario["step"][index - 1]
    state = json.loads(Path(state_path).read_text()) if Path(state_path).exists() else None
    observed = adapters.observe(scenario, state, {"said": said, "worker": "alive", "pending": 0})
    return not day.failing(observed, step["expect"])


def main(argv=None):
    p = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    sub = p.add_subparsers(dest="command", required=True)
    pl = sub.add_parser("plan")
    pl.add_argument("out", type=Path)
    pl.add_argument("--scenario", action="append")
    h = sub.add_parser("holds")
    h.add_argument("scenario", type=Path)
    h.add_argument("index", type=int)
    h.add_argument("state", type=Path)
    h.add_argument("said")
    b = sub.add_parser("build")
    b.add_argument("run_dir", type=Path)
    b.add_argument("--ledger", type=Path)
    b.add_argument("--card", type=Path)
    b.add_argument("--commit")
    args = p.parse_args(argv)
    if args.command == "plan":
        args.out.write_text(json.dumps(plan(args.scenario), indent=1, ensure_ascii=False))
        return 0
    if args.command == "holds":
        return 0 if holds(args.scenario, args.index, args.state, args.said) else 1
    build(
        args.run_dir.resolve(),
        args.ledger.resolve() if args.ledger else None,
        args.card,
        args.commit,
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
