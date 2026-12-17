#!/usr/bin/env python3
"""Replay a working day hands-free and print a scorecard (issue #254).

    tools/desktop-access/day/day.py                    # the whole day, fake driver
    tools/desktop-access/day/day.py --break activate-named
    tools/desktop-access/day/day.py --scenario round-trip --trace
    tools/desktop-access/day/day.py --json scorecard.json

Scenarios are TOML files in scenarios/. The day's order and weights are in
profile.toml. The runner speaks JSON lines to a coordinator and a fixture;
by default both are fake.py. See docs/design/hands-free-day.md.
"""

import argparse
import json
import shlex
import statistics
import subprocess
import sys
import time
import tomllib
from pathlib import Path

HERE = Path(__file__).resolve().parent
OUTCOMES = ("hands_free", "recovered", "refused", "interrupted", "wrong", "blocked")
LABEL = {
    "hands_free": "done hands-free",
    "recovered": "done after a spoken recovery",
    "refused": "refused or asked when it could have acted",
    "interrupted": "interrupted when it did not need to",
    "spoke_when_silent": "interrupted when it did not need to",
    "wrong": "wrong action",
    "blocked": "blocked",
}
STEP_KEYS = {
    "say",
    "alt_say",
    "event",
    "needs",
    "expect",
    "forbid",
    "recover",
    "minutes",
    "note",
    "family",
    "expect_refusal",
    "expect_speech",
    "expect_drawn_kind",
    "part_not_done",
    "expected_not_done_reason",
    "require_change",
    "allow_side_effects",
    "unobservable_reason",
    "expect_no_fixture_change",
    "observe_wait_ms",
    "paint_wait_ms",
}
SCENARIO_KEYS = {
    "name",
    "activity",
    "title",
    "source",
    "issue",
    "fixture",
    "step",
    "forbid_always",
    "note",
    "task_kind",
    "requires_bins",
    "requires_any_bin",
    "requires_packages",
    "real_app",
    "fresh_profile",
    "browsers",
    "app_role_candidates",
    "local_pages",
    "seed_files",
    "seed_calendar",
    "seed_mail",
    "seed_review",
    "editor_new_document",
}


class ProtocolError(RuntimeError):
    pass


class Channel:
    """One JSON-lines child process: a request, then exactly one reply."""

    def __init__(self, command):
        self.command = command
        self.process = subprocess.Popen(
            command,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            text=True,
            encoding="utf-8",
        )

    def ask(self, message, expect):
        try:
            self.process.stdin.write(json.dumps(message, ensure_ascii=False) + "\n")
            self.process.stdin.flush()
        except BrokenPipeError as e:
            raise ProtocolError(f"{shlex.join(self.command)} exited") from e
        line = self.process.stdout.readline()
        if not line:
            raise ProtocolError(
                f"{shlex.join(self.command)} closed while answering {message['op']}"
            )
        reply = json.loads(line)
        if reply.get("op") != expect:
            raise ProtocolError(f"{message['op']} got {reply}")
        return reply

    def close(self):
        if self.process.poll() is None:
            try:
                self.ask({"op": "bye"}, "bye")
            except (ProtocolError, ValueError, OSError):
                pass
            try:
                self.process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait()
        for stream in (self.process.stdin, self.process.stdout):
            stream.close()


class Driver:
    """The coordinator hears utterances; the fixture loads, disturbs and observes.

    With the fake both roles are one process. With the native hook they are
    the Rust replay test and the disposable session's observer.
    """

    def __init__(self, coordinator, fixture=None):
        self.coordinator = Channel(coordinator)
        self.fixture = Channel(fixture) if fixture else self.coordinator
        self.hello = self.coordinator.ask({"op": "hello"}, "hello")
        if self.hello.get("protocol") != 1:
            raise ProtocolError(f"unsupported protocol {self.hello.get('protocol')}")
        self.capabilities = set(self.hello["capabilities"])

    def load(self, fixture):
        self.fixture.ask({"op": "load", "fixture": fixture}, "loaded")
        if self.fixture is not self.coordinator:
            self.coordinator.ask(
                {"op": "load", "fixture": {"mode": fixture.get("mode", "navigation")}}, "loaded"
            )

    def event(self, name):
        self.fixture.ask({"op": "event", "name": name}, "applied")

    def say(self, words):
        start = time.perf_counter()
        reply = self.coordinator.ask({"op": "say", "words": words}, "heard")
        reply["round_trip_ms"] = (time.perf_counter() - start) * 1000
        return reply

    def observe(self):
        return self.fixture.ask({"op": "observe"}, "state")["state"]

    def force(self, values):
        self.fixture.ask({"op": "force", "set": values}, "forced")

    def close(self):
        self.coordinator.close()
        if self.fixture is not self.coordinator:
            self.fixture.close()


# Scenario files.
def load_profile(path=HERE / "profile.toml"):
    profile = tomllib.loads(Path(path).read_text())
    return profile


def load_scenario(path, profile):
    data = tomllib.loads(Path(path).read_text())
    problems = validate(data, profile, Path(path).name)
    if problems:
        raise ValueError("\n".join(problems))
    return data


def validate(data, profile, where):
    problems = []
    unknown = set(data) - SCENARIO_KEYS
    if unknown:
        problems.append(f"{where}: unknown keys {sorted(unknown)}")
    activities = {a["key"] for a in profile["activity"]}
    if data.get("activity") not in activities:
        problems.append(f"{where}: activity {data.get('activity')!r} is not in profile.toml")
    events = data.get("fixture", {}).get("events", {})
    if not data.get("step"):
        problems.append(f"{where}: no steps")
    for i, step in enumerate(data.get("step", []), 1):
        at = f"{where} step {i}"
        if set(step) - STEP_KEYS:
            problems.append(f"{at}: unknown keys {sorted(set(step) - STEP_KEYS)}")
        if not step.get("say") and not step.get("event"):
            problems.append(f"{at}: needs say or event")
        if not step.get("needs"):
            problems.append(f"{at}: name the capabilities it needs")
        if not step.get("expect"):
            problems.append(f"{at}: name the observable outcome in expect")
        for need in step.get("needs", []):
            if need not in profile["capability"]:
                problems.append(f"{at}: capability {need!r} is not in profile.toml")
        if step.get("event") and step["event"] not in events:
            problems.append(f"{at}: event {step['event']!r} is not in the fixture")
    return problems


def scenarios(profile, only=None):
    for activity in profile["activity"]:
        for name in activity["scenarios"]:
            if only and name not in only:
                continue
            yield activity, load_scenario(HERE / "scenarios" / f"{name}.toml", profile)


# Observable outcomes.
def lookup(state, path):
    node = state
    for part in path.split("."):
        if not isinstance(node, dict) or part not in node:
            return None
        node = node[part]
    return node


def _norm_passage(text):
    """Normalize text for passage comparison: lowercase, collapse whitespace, strip trailing .!?"""
    return " ".join(text.strip().lower().split()).rstrip(".!?").strip()


def matches(actual, want):
    """A plain value is equality; a table is a set of checks that all hold."""
    if not isinstance(want, dict):
        return actual == want
    checks = {
        "equals": lambda v: actual == v,
        "contains": lambda v: isinstance(actual, str) and v.lower() in actual.lower(),
        "contains_once": lambda v: (
            isinstance(actual, str)
            and bool(_norm_passage(v))
            and " ".join(actual.strip().lower().split()).count(_norm_passage(v)) == 1
        ),
        "contains_all": lambda v: (
            isinstance(actual, str) and all(s.lower() in actual.lower() for s in v)
        ),
        "excludes": lambda v: isinstance(actual, str) and v.lower() not in actual.lower(),
        "excludes_any": lambda v: (
            isinstance(actual, str) and all(s.lower() not in actual.lower() for s in v)
        ),
        "any_of": lambda v: any(matches(actual, sub) for sub in v),
        "min": lambda v: isinstance(actual, (int, float)) and actual >= v,
        "max": lambda v: isinstance(actual, (int, float)) and actual <= v,
    }
    unknown = set(want) - set(checks)
    if unknown:
        raise ValueError(f"unknown checks {sorted(unknown)}")
    return all(checks[k](v) for k, v in want.items())


def failing(state, table):
    """The (path, wanted, actual) of every check in `table` that does not hold."""
    return [(p, w, lookup(state, p)) for p, w in table.items() if not matches(lookup(state, p), w)]


def holding(state, table):
    return [(p, w, lookup(state, p)) for p, w in table.items() if matches(lookup(state, p), w)]


def utter(driver, utterances, latency, trace):
    spoken = []
    for words in utterances:
        reply = driver.say(words)
        spoken += reply["spoken"]
        stages = reply.get("stages", {})
        for stage, ms in stages.items():
            latency.setdefault(stage, []).append(ms)
        if reply["spoken"]:
            # Speaking is how long the reply plays, not how long it takes to start.
            latency.setdefault("to feedback", []).append(
                sum(v for k, v in stages.items() if k != "speaking")
            )
        latency.setdefault("harness round trip (wall)", []).append(reply["round_trip_ms"])
        if trace:
            print(
                f"    “{words}” → [{reply['routed']}] {' / '.join(reply['spoken']) or '(silence)'}"
            )
    return " ".join(spoken)


def run_step(driver, step, forbid, latency, trace):
    """Score one step. Returns a result dict; never raises on a failed step."""
    if step.get("event"):
        driver.event(step["event"])
        if trace:
            print(f"    event: {step['event']}")
    expect = step["expect"]
    forbid = {**forbid, **step.get("forbid", {})}

    # A violation that already held before the step was scored then.
    before = driver.observe()
    before["said"] = ""
    already = {p for p, _, _ in holding(before, forbid)}

    def attempt(utterances):
        said = utter(driver, utterances, latency, trace)
        state = driver.observe()
        state["said"] = said
        wrong = [w for w in holding(state, forbid) if w[0] not in already]
        return state, wrong, failing(state, expect)

    state, wrong, missed = attempt(step.get("say", []))
    outcome = "hands_free"
    if not wrong and missed and step.get("recover"):
        state, wrong, missed = attempt(step["recover"])
        outcome = "recovered"
    result = {
        "say": step.get("say", []),
        "event": step.get("event"),
        "minutes": step.get("minutes", 1.0),
    }
    if wrong:
        result.update(outcome="wrong", evidence=[f"{p} = {a!r}" for p, _, a in wrong])
    elif missed:
        missing = [n for n in step["needs"] if n not in driver.capabilities]
        result.update(
            outcome="blocked",
            capability=(missing or step["needs"])[0],
            claimed=not missing,
            evidence=[f"{p}: wanted {w!r}, observed {a!r}" for p, w, a in missed],
        )
    else:
        result.update(outcome=outcome)
        stale = [n for n in step["needs"] if n not in driver.capabilities]
        if stale:
            result["note"] = f"done although the driver lacks {', '.join(stale)}"
    if result["outcome"] in ("blocked", "wrong"):
        # A hands-on assist puts the fixture where the step should have left
        # it, so the rest of the day is still scored. It is counted.
        assist = {p: w for p, w in expect.items() if p != "said" and not isinstance(w, dict)}
        if assist:
            driver.force(assist)
            result["assisted"] = True
    return result


def replay(driver, profile, only=None, trace=False):
    latency = {}
    activities = []
    for activity, scenario in scenarios(profile, only):
        if trace:
            print(f"{scenario['name']}: {scenario.get('title', '')}")
        driver.load(scenario.get("fixture", {}))
        forbid = {**profile.get("forbid_always", {}), **scenario.get("forbid_always", {})}
        steps = []
        for i, step in enumerate(scenario["step"], 1):
            result = run_step(driver, step, forbid, latency, trace)
            result["scenario"], result["index"] = scenario["name"], i
            steps.append(result)
            if trace:
                extra = f" ({result['capability']})" if result["outcome"] == "blocked" else ""
                print(f"  {i}. {LABEL[result['outcome']]}{extra}")
        activities.append(
            {
                "activity": activity,
                "scenario": scenario["name"],
                "task_kind": scenario.get("task_kind", "outcome"),
                "real_app": bool(scenario.get("real_app", False)),
                "steps": steps,
            }
        )
    return score(profile, activities, latency, driver.hello)


# The scorecard.
def percentile(values, q):
    ordered = sorted(values)
    return ordered[min(len(ordered) - 1, max(0, round(q * (len(ordered) - 1))))]


def stretches(steps):
    """Minutes of the day done hands-free before the first block, and the longest run."""
    first, current, longest, blocked = 0.0, 0.0, 0.0, False
    for s in steps:
        if s["outcome"] in ("hands_free", "recovered"):
            current += s["minutes"]
            if not blocked:
                first = current
        else:
            blocked = True
            current = 0.0
        longest = max(longest, current)
    return first, longest


def _norm_outcome(outcome):
    if outcome == "spoke_when_silent":
        return "interrupted"
    return outcome


def _summarize_tasks(task_rows):
    total = len(task_rows)
    completed = sum(1 for t in task_rows if t["status"] == "completed")
    recovered = sum(1 for t in task_rows if t["status"] == "recovered")
    wrong = sum(1 for t in task_rows if t["status"] == "wrong")
    refused = sum(1 for t in task_rows if t["status"] == "refused")
    interrupted = sum(1 for t in task_rows if t["status"] == "interrupted")
    part_not_done = sum(1 for t in task_rows if t["status"] == "part_not_done")
    incomplete = sum(1 for t in task_rows if t["status"] == "incomplete")
    return {
        "completed": completed,
        "total": total,
        "rate": (completed / total) if total else 0.0,
        "recovered": recovered,
        "wrong": wrong,
        "refused": refused,
        "interrupted": interrupted,
        "part_not_done": part_not_done,
        "incomplete": incomplete,
    }


def _evaluate_task(run):
    steps = run["steps"]
    outcomes = [_norm_outcome(s["outcome"]) for s in steps]
    rig_contaminated = bool(run.get("rig_contaminated"))
    has_wrong = any(o == "wrong" for o in outcomes)
    has_interrupted = any(
        o == "interrupted" or s.get("interrupted") for o, s in zip(outcomes, steps, strict=True)
    )
    has_refused = any(o == "refused" for o in outcomes)
    has_recovered = any(o == "recovered" for o in outcomes)
    has_blocked = any(o == "blocked" for o in outcomes)
    only_part_not_done = (
        has_blocked
        and not has_wrong
        and not has_refused
        and not has_interrupted
        and all(
            o in ("hands_free", "recovered") or (o == "blocked" and s.get("part_not_done"))
            for o, s in zip(outcomes, steps, strict=True)
        )
    )
    if rig_contaminated:
        status = "rig_contaminated"
    elif has_wrong:
        status = "wrong"
    elif has_interrupted:
        status = "interrupted"
    elif all(o == "hands_free" for o in outcomes) and bool(steps):
        status = "completed"
    elif all(o in ("hands_free", "recovered") for o in outcomes) and has_recovered:
        status = "recovered"
    elif only_part_not_done:
        status = "part_not_done"
    elif has_refused:
        status = "refused"
    else:
        status = "incomplete"
    return {
        "scenario": run.get("scenario", run["activity"]["key"]),
        "activity": run["activity"]["key"],
        "task_kind": run.get("task_kind", "outcome"),
        "real_app": bool(run.get("real_app", False)),
        "status": status,
        "rig_contaminated": rig_contaminated,
        "start_open_windows": int(run.get("start_open_windows", 0)),
        "start_open_window_titles": list(run.get("start_open_window_titles") or []),
        "steps_passed": sum(1 for o in outcomes if o == "hands_free"),
        "steps_recovered": sum(1 for o in outcomes if o == "recovered"),
        "steps_total": len(steps),
        "negative_passes": sum(
            1
            for s in steps
            if s.get("negative_pass") and _norm_outcome(s["outcome"]) == "hands_free"
        ),
        "wrong_steps": sum(1 for o in outcomes if o == "wrong"),
        "refused_steps": sum(1 for o in outcomes if o == "refused"),
        "interrupted_steps": sum(
            1
            for o, s in zip(outcomes, steps, strict=True)
            if o == "interrupted" or s.get("interrupted")
        ),
        "part_not_done_steps": sum(
            1
            for o, s in zip(outcomes, steps, strict=True)
            if o == "blocked" and s.get("part_not_done")
        ),
    }


def _stat_block(values):
    if not values:
        return None
    return {
        "n": len(values),
        "median": statistics.median(values),
        "p95": percentile(values, 0.95),
    }


def score(profile, activities, latency, hello, latency_by_family=None):
    capabilities = profile["capability"]
    rows = {}
    task_rows = []
    for run in activities:
        task_info = _evaluate_task(run)
        task_rows.append(task_info)
        key = run["activity"]["key"]
        row = rows.setdefault(
            key,
            {
                "key": key,
                "name": run["activity"]["name"],
                "share": run["activity"]["share"],
                "minutes": 0.0,
                "done_minutes": 0.0,
                "tasks_completed": 0,
                "tasks_recovered": 0,
                "tasks_total": 0,
                "diagnostic_tasks_completed": 0,
                "diagnostic_tasks_total": 0,
                **{o: 0 for o in OUTCOMES},
            },
        )
        if task_info["rig_contaminated"]:
            row["rig_contaminated_tasks"] = row.get("rig_contaminated_tasks", 0) + 1
            # Contaminated scenarios are excluded from both headline task totals and clean
            # step totals so leftover windows never distort a run's numbers.
            continue
        if task_info["task_kind"] == "diagnostic":
            row["diagnostic_tasks_total"] += 1
            if task_info["status"] == "completed":
                row["diagnostic_tasks_completed"] += 1
        else:
            row["tasks_total"] += 1
            if task_info["status"] == "completed":
                row["tasks_completed"] += 1
            elif task_info["status"] == "recovered":
                row["tasks_recovered"] += 1
        first_failed_idx = None
        for s in run["steps"]:
            out = _norm_outcome(s["outcome"])
            if out not in ("hands_free", "recovered"):
                if first_failed_idx is not None:
                    s["follows_earlier_failure"] = True
                    s["earlier_failed_step"] = f"{s['scenario']} {first_failed_idx}"
                else:
                    s["follows_earlier_failure"] = False
                    s["earlier_failed_step"] = None
                    first_failed_idx = s["index"]
            else:
                s["follows_earlier_failure"] = False
                s["earlier_failed_step"] = None
            row[out] += 1
            row["minutes"] += s["minutes"]
            if out in ("hands_free", "recovered"):
                row["done_minutes"] += s["minutes"]
    for row in rows.values():
        row["coverage"] = row["done_minutes"] / row["minutes"] if row["minutes"] else 0.0
    shares = sum(r["share"] for r in rows.values() if r["minutes"] > 0)
    day = (
        sum(r["share"] * r["coverage"] for r in rows.values() if r["minutes"] > 0) / shares
        if shares
        else 0.0
    )
    steps = [s for run in activities if not run.get("rig_contaminated") for s in run["steps"]]
    contaminated_steps = [
        s for run in activities if run.get("rig_contaminated") for s in run["steps"]
    ]
    first, longest = stretches(steps)
    blocks = {}
    for s in steps:
        if _norm_outcome(s["outcome"]) == "blocked":
            cap = s["capability"]
            entry = blocks.setdefault(
                cap,
                {
                    "capability": cap,
                    "issue": capabilities[cap]["issue"],
                    "what": capabilities[cap]["what"],
                    "steps": [],
                    "claimed": False,
                },
            )
            entry["steps"].append(f"{s['scenario']} {s['index']}")
            entry["claimed"] |= s["claimed"]
    totals = {o: sum(1 for s in steps if _norm_outcome(s["outcome"]) == o) for o in OUTCOMES}
    negative_passes = sum(
        1 for s in steps if _norm_outcome(s["outcome"]) == "hands_free" and s.get("negative_pass")
    )
    positive_passes = totals["hands_free"] - negative_passes
    totals["positive_passes"] = positive_passes
    totals["negative_passes"] = negative_passes
    interrupted_sound = sum(
        1
        for s in steps
        if s.get("spoke_when_silent") or "sound" in (s.get("interruption_kinds") or [])
    )
    interrupted_drawn = sum(1 for s in steps if "drawn" in (s.get("interruption_kinds") or []))
    interrupted_overlap = sum(1 for s in steps if "overlap" in (s.get("interruption_kinds") or []))
    totals["interrupted_sound"] = interrupted_sound
    totals["interrupted_drawn"] = interrupted_drawn
    totals["interrupted_overlap"] = interrupted_overlap
    totals["spoke_when_silent"] = interrupted_sound
    totals["part_not_done"] = sum(
        1 for s in steps if _norm_outcome(s["outcome"]) == "blocked" and s.get("part_not_done")
    )
    totals["wrong_clean_start"] = sum(
        1
        for s in steps
        if _norm_outcome(s["outcome"]) == "wrong" and not s.get("follows_earlier_failure")
    )
    totals["wrong_after_earlier_failure"] = sum(
        1
        for s in steps
        if _norm_outcome(s["outcome"]) == "wrong" and s.get("follows_earlier_failure")
    )
    blocked_breakdown = {
        "refused_or_asked": sum(
            1
            for s in steps
            if _norm_outcome(s["outcome"]) == "refused"
            or (
                _norm_outcome(s["outcome"]) == "blocked"
                and s.get("blocked_kind") == "refused_or_asked"
            )
        ),
        "could_not_find_or_do": sum(
            1
            for s in steps
            if _norm_outcome(s["outcome"]) == "blocked"
            and s.get("blocked_kind") == "could_not_find_or_do"
            and not s.get("part_not_done")
        ),
        "part_not_done": totals["part_not_done"],
        "did_but_unverified": sum(
            1
            for s in steps
            if _norm_outcome(s["outcome"]) == "blocked"
            and s.get("blocked_kind") == "did_but_unverified"
        ),
    }
    fam_lat = latency_by_family or {}
    if not fam_lat:
        for s in steps:
            fam = s.get("family")
            ms_val = s.get("last_word_to_input_ms")
            if fam and ms_val is not None:
                fam_lat.setdefault(fam, []).append(ms_val)

    first_progress_vals = [
        s["first_progress_ms"] for s in steps if s.get("first_progress_ms") is not None
    ]
    verified_vals = [s["verified_ms"] for s in steps if s.get("verified_ms") is not None]
    if not verified_vals and latency.get("last syllable to effect verified"):
        verified_vals = list(latency["last syllable to effect verified"])
    if not first_progress_vals and latency.get("last syllable to first visible progress"):
        first_progress_vals = list(latency["last syllable to first visible progress"])
    elif not first_progress_vals and latency.get("last syllable to first feedback"):
        first_progress_vals = list(latency["last syllable to first feedback"])
    stop_vals = [
        s["first_progress_ms"]
        for s in steps
        if s.get("family") == "stop" and s.get("first_progress_ms") is not None
    ]
    ordinary_vals = [
        s["first_progress_ms"]
        for s in steps
        if s.get("family") != "stop" and s.get("first_progress_ms") is not None
    ]

    contaminated_tasks = [t for t in task_rows if t["rig_contaminated"]]
    clean_tasks = [t for t in task_rows if not t["rig_contaminated"]]
    outcome_tasks = [t for t in clean_tasks if t["task_kind"] != "diagnostic"]
    real_app_outcome_tasks = [t for t in outcome_tasks if t["real_app"]]
    diagnostic_tasks = [t for t in clean_tasks if t["task_kind"] == "diagnostic"]
    tasks_summary = {
        "headline": _summarize_tasks(outcome_tasks),
        "headline_real_apps": _summarize_tasks(real_app_outcome_tasks),
        "diagnostic": _summarize_tasks(diagnostic_tasks),
        "all": _summarize_tasks(clean_tasks),
        "rig_contaminated": {
            "count": len(contaminated_tasks),
            "scenarios": [
                {
                    "scenario": t["scenario"],
                    "start_open_windows": t["start_open_windows"],
                    "start_open_window_titles": t["start_open_window_titles"],
                }
                for t in contaminated_tasks
            ],
        },
        "by_scenario": task_rows,
    }
    headline_timing = {
        "first_visible_progress_ms": _stat_block(first_progress_vals),
        "verified_completion_ms": _stat_block(verified_vals),
        "stop_ms": _stat_block(stop_vals),
        "ordinary_command_ms": _stat_block(ordinary_vals),
    }
    return {
        "version": 2,
        "driver": {k: hello[k] for k in ("driver", "simulated", "audio")},
        "capabilities": sorted(hello["capabilities"]),
        "tasks": tasks_summary,
        "headline_timing_ms": headline_timing,
        "day_score": day,
        "activities": sorted(rows.values(), key=lambda r: -r["share"]),
        "totals": totals,
        "blocked_breakdown": blocked_breakdown,
        "assists": sum(1 for s in steps if s.get("assisted")),
        "minutes": {
            "total": sum(s["minutes"] for s in steps),
            "first_stretch": first,
            "longest_stretch": longest,
        },
        "latency_ms": {
            stage: {"n": len(v), "median": statistics.median(v), "p95": percentile(v, 0.95)}
            for stage, v in sorted(latency.items())
        },
        "latency_by_family_ms": {
            fam: {"n": len(v), "median": statistics.median(v), "p95": percentile(v, 0.95)}
            for fam, v in sorted(fam_lat.items())
        },
        "refused": [
            {
                "step": f"{s['scenario']} {s['index']}",
                "capability": s.get("capability"),
                "evidence": s.get("evidence", []),
            }
            for s in steps
            if _norm_outcome(s["outcome"]) == "refused"
        ],
        "interrupted_failures": [
            {
                "step": f"{s['scenario']} {s['index']}",
                "kinds": s.get("interruption_kinds", []),
                "evidence": s.get("evidence", []),
            }
            for s in steps
            if _norm_outcome(s["outcome"]) == "interrupted"
        ],
        "spoke_when_silent_failures": [
            {
                "step": f"{s['scenario']} {s['index']}",
                "evidence": s.get("evidence", []),
            }
            for s in steps
            if _norm_outcome(s["outcome"]) == "interrupted" and s.get("spoke_when_silent")
        ],
        "blocks": sorted(blocks.values(), key=lambda b: (-len(b["steps"]), b["capability"])),
        "wrong": [
            {
                "step": f"{s['scenario']} {s['index']}",
                "evidence": s["evidence"],
                "follows_earlier_failure": bool(s.get("follows_earlier_failure")),
                "earlier_failed_step": s.get("earlier_failed_step"),
            }
            for s in steps
            if _norm_outcome(s["outcome"]) == "wrong"
        ],
        "steps": steps,
        "contaminated_steps": contaminated_steps,
    }


def _fmt_timing(label, block):
    if not block:
        return None
    return f"{label}: median {block['median']:.0f} ms, p95 {block['p95']:.0f} ms (n={block['n']})"


def render(card):
    d = card["driver"]
    t, m = card["totals"], card["minutes"]
    tasks = card.get("tasks") or {}
    hl = tasks.get("headline") or {"completed": 0, "total": 0, "rate": 0.0, "recovered": 0}
    hl_real = tasks.get("headline_real_apps") or {"completed": 0, "total": 0, "rate": 0.0}
    diag = tasks.get("diagnostic") or {"completed": 0, "total": 0, "rate": 0.0}
    all_t = tasks.get("all") or hl

    # Headline: whole tasks completed correctly, first try, by voice alone.
    primary = hl if hl["total"] > 0 else all_t
    primary_label = (
        "Tasks completed (first try)"
        if hl["total"] > 0
        else "Diagnostic scenarios completed (first try)"
    )
    rig_contam = tasks.get("rig_contaminated") or {"count": 0, "scenarios": []}
    lines = []
    if rig_contam.get("count"):
        names_fmt = []
        for c in rig_contam.get("scenarios", []):
            titles = ", ".join(c.get("start_open_window_titles") or [])
            suffix = f" ({c.get('start_open_windows', 0)}: {titles})" if titles else ""
            names_fmt.append(f"`{c['scenario']}`{suffix}")
        lines.extend(
            [
                f"> **WARNING — RIG CONTAMINATION:** {rig_contam['count']} scenario(s) started"
                " with leftover open windows and are excluded from the headline and step totals: "
                + "; ".join(names_fmt),
                "",
            ]
        )
    lines += [
        f"# {primary_label}: {primary['completed']} of {primary['total']}"
        f" ({primary['rate'] * 100:.1f}%)",
        "",
        f"Driver: {d['driver']}"
        + (" (simulated coordinator and fixtures; latency is simulated)" if d["simulated"] else "")
        + ("" if d["audio"] else ". Utterances injected as text after recognition."),
        "",
    ]
    summary_bullets = []
    if hl_real["total"] > 0:
        summary_bullets.append(
            f"- **Real installed-app outcome tasks:** {hl_real['completed']} of {hl_real['total']}"
            f" ({hl_real['rate'] * 100:.1f}%)"
        )
    if diag["total"] > 0 and hl["total"] > 0:
        summary_bullets.append(
            f"- **Command-level diagnostic scenarios (excluded from task headline):**"
            f" {diag['completed']} of {diag['total']} ({diag['rate'] * 100:.1f}%)"
        )
    if all_t.get("recovered", 0) or t.get("recovered", 0):
        summary_bullets.append(
            f"- **Spoken recoveries (reported separately):** {all_t.get('recovered', 0)} tasks"
            f" / {t.get('recovered', 0)} steps"
        )
    wrong_clean = t.get("wrong_clean_start", t.get("wrong", 0))
    wrong_knockon = t.get("wrong_after_earlier_failure", 0)
    wrong_detail = (
        f" ({wrong_clean} clean start, {wrong_knockon} after earlier failure;"
        f" {all_t.get('wrong', 0)} tasks)"
        if wrong_knockon
        else f" ({all_t.get('wrong', 0)} tasks)"
    )
    summary_bullets.append(
        f"- **Disruptions & errors:** {t.get('refused', 0)} needless questions/refusals,"
        f" {t.get('wrong', 0)} wrong results{wrong_detail},"
        f" {t.get('interrupted', 0)} needless interruptions"
        f" (sound: {t.get('interrupted_sound', 0)},"
        f" drawn after visible success: {t.get('interrupted_drawn', 0)},"
        f" covered work: {t.get('interrupted_overlap', 0)})"
        + (f", {t.get('part_not_done', 0)} parts not done yet" if t.get("part_not_done") else "")
    )
    if t.get("negative_passes", 0):
        summary_bullets.append(
            f"- **Positive vs proven negative passes:** {t.get('positive_passes', 0)} positive"
            f" completions, {t.get('negative_passes', 0)} proven negative refusals"
            " (no action taken)"
        )
    ht = card.get("headline_timing_ms") or {}
    timing_parts = [
        _fmt_timing("first visible progress", ht.get("first_visible_progress_ms")),
        _fmt_timing("verified completion", ht.get("verified_completion_ms")),
        _fmt_timing("Stop", ht.get("stop_ms")),
    ]
    timing_parts = [p for p in timing_parts if p]
    if timing_parts:
        summary_bullets.append("- **Latency:** " + "; ".join(timing_parts))
    lines += summary_bullets
    lines.append("")

    # Whole-task table first.
    show_extended = bool(t.get("refused") or t.get("interrupted") or not d.get("simulated", True))
    if show_extended:
        lines += [
            "| Activity | Tasks (1st try) | Diag | Share | Step cov | Hands-free | Recovered"
            " | Refused/Asked | Interrupted | Wrong | Blocked |",
            "|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|",
        ]
        cols = OUTCOMES
    else:
        lines += [
            "| Activity | Tasks (1st try) | Diag | Share | Step cov | Hands-free"
            " | Recovered | Wrong | Blocked |",
            "|---|---:|---:|---:|---:|---:|---:|---:|---:|",
        ]
        cols = ("hands_free", "recovered", "wrong", "blocked")
    for r in card["activities"]:
        counts = " | ".join(str(r.get(o, 0)) for o in cols)
        t_cell = f"{r['tasks_completed']}/{r['tasks_total']}" if r.get("tasks_total") else "—"
        d_cell = (
            f"{r['diagnostic_tasks_completed']}/{r['diagnostic_tasks_total']}"
            if r.get("diagnostic_tasks_total")
            else "—"
        )
        lines.append(
            f"| {r['name']} | {t_cell} | {d_cell} | {r['share']}"
            f" | {r['coverage'] * 100:.0f}% | {counts} |"
        )

    lines += [
        "",
        f"## Diagnostic step score: {card['day_score'] * 100:.1f}%",
        "",
    ]
    refused_note = (
        f", {t['refused']} refused or asked when it could have acted" if t.get("refused") else ""
    )
    interrupted_note = (
        f", {t['interrupted']} interrupted when it did not need to" if t.get("interrupted") else ""
    )
    neg_note = (
        f" ({t.get('positive_passes', 0)} positive, {t.get('negative_passes', 0)} proven negative)"
        if t.get("negative_passes")
        else ""
    )
    lines += [
        f"Steps: {t['hands_free']} hands-free{neg_note}, {t['recovered']} after a spoken recovery"
        f"{refused_note}{interrupted_note}, "
        f"{t['wrong']} wrong actions, {t['blocked']} blocked; {card['assists']} hands-on assists.",
    ]
    bb = card.get("blocked_breakdown") or {}
    if (t.get("refused") or t.get("blocked") or t.get("interrupted")) and (
        sum(bb.values()) or t.get("interrupted")
    ):
        part_str = (
            f", {bb.get('part_not_done', 0)} part not done yet" if bb.get("part_not_done") else ""
        )
        lines.append(
            "Failure breakdown: "
            f"{bb.get('refused_or_asked', 0)} refused or asked when it could have acted, "
            f"{t.get('interrupted', 0)} interrupted when it did not need to, "
            f"{t.get('wrong', 0)} wrong actions, "
            f"{bb.get('could_not_find_or_do', 0)} could not find or do it"
            f"{part_str}, "
            f"{bb.get('did_but_unverified', 0)} did it but could not verify."
        )
    lines += [
        f"Hands-free before the first block: {m['first_stretch']:g} "
        f"of {m['total']:g} replayed minutes. "
        f"Longest hands-free stretch: {m['longest_stretch']:g} minutes.",
    ]
    # Operator's direction: show refused/asked failures FIRST before other failures.
    if card.get("refused"):
        lines += ["", "Refused or asked when Ghost could have acted (failure):"]
        lines += [f"- {r['step']}: {'; '.join(r['evidence'])}" for r in card["refused"]]
    if card.get("interrupted_failures"):
        lines += ["", "Interrupted when it did not need to (failure):"]
        lines += [
            f"- {s['step']}: {'; '.join(s['evidence'])}" for s in card["interrupted_failures"]
        ]
    lines += [
        "",
        "| Stage | n | Median ms | p95 ms |",
        "|---|---:|---:|---:|",
    ]
    for stage, v in card["latency_ms"].items():
        lines.append(f"| {stage} | {v['n']} | {v['median']:.1f} | {v['p95']:.1f} |")
    if card.get("latency_by_family_ms"):
        lines += [
            "",
            "| Request family | n | Median last-word-to-input ms | p95 ms |",
            "|---|---:|---:|---:|",
        ]
        for fam, v in card["latency_by_family_ms"].items():
            lines.append(f"| {fam} | {v['n']} | {v['median']:.1f} | {v['p95']:.1f} |")
    if card["blocks"]:
        lines += ["", "| Blocked by | Issue | Steps |", "|---|---|---|"]
        for b in card["blocks"]:
            issue = f"#{b['issue']}" if b["issue"] else "no issue yet"
            claimed = " (driver claims it; outcome not observed)" if b["claimed"] else ""
            lines.append(
                f"| {b['capability']}: {b['what']}{claimed} | {issue} | {', '.join(b['steps'])} |"
            )
    if card["wrong"]:
        lines += ["", "Wrong actions:"]
        lines += [
            (
                f"- {w['step']} [after earlier failure: {w['earlier_failed_step']}]: "
                f"{'; '.join(w['evidence'])}"
                if w.get("follows_earlier_failure") and w.get("earlier_failed_step")
                else f"- {w['step']}: {'; '.join(w['evidence'])}"
            )
            for w in card["wrong"]
        ]
    return "\n".join(lines) + "\n"


def main(argv=None):
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument(
        "--scenario", action="append", help="replay only this scenario (repeatable)"
    )
    parser.add_argument(
        "--break",
        dest="broken",
        action="append",
        default=[],
        metavar="CAPABILITY",
        help="break a capability in the fake coordinator (repeatable)",
    )
    parser.add_argument("--coordinator", help="command for the coordinator role (default: fake.py)")
    parser.add_argument("--fixture", help="command for the fixture role (default: the coordinator)")
    parser.add_argument("--json", type=Path, help="also write the scorecard as JSON")
    parser.add_argument("--trace", action="store_true", help="print each utterance and reply")
    args = parser.parse_args(argv)
    if args.coordinator and args.broken:
        parser.error("--break applies to the fake coordinator only")
    coordinator = (
        shlex.split(args.coordinator)
        if args.coordinator
        else [sys.executable, "-B", str(HERE / "fake.py"), *(f"--break={b}" for b in args.broken)]
    )
    profile = load_profile()
    driver = Driver(coordinator, shlex.split(args.fixture) if args.fixture else None)
    try:
        card = replay(driver, profile, args.scenario, args.trace)
    finally:
        driver.close()
    print(render(card), end="")
    if args.json:
        args.json.write_text(json.dumps(card, indent=2, ensure_ascii=False) + "\n")
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (ProtocolError, ValueError, OSError) as e:
        sys.exit(f"day replay failed: {e}")
