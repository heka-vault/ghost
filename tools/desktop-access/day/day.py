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
OUTCOMES = ("hands_free", "recovered", "refused", "spoke_when_silent", "wrong", "blocked")
LABEL = {
    "hands_free": "done hands-free",
    "recovered": "done after a spoken recovery",
    "refused": "refused or asked when it could have acted",
    "spoke_when_silent": "spoke when silent",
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
    "require_change",
    "allow_side_effects",
    "unobservable_reason",
    "expect_no_fixture_change",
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
    "requires_bins",
    "requires_any_bin",
    "requires_packages",
    "real_app",
    "local_pages",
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


def matches(actual, want):
    """A plain value is equality; a table is a set of checks that all hold."""
    if not isinstance(want, dict):
        return actual == want
    checks = {
        "equals": lambda v: actual == v,
        "contains": lambda v: isinstance(actual, str) and v.lower() in actual.lower(),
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
        activities.append({"activity": activity, "scenario": scenario["name"], "steps": steps})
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


def score(profile, activities, latency, hello, latency_by_family=None):
    capabilities = profile["capability"]
    rows = {}
    for run in activities:
        key = run["activity"]["key"]
        row = rows.setdefault(
            key,
            {
                "key": key,
                "name": run["activity"]["name"],
                "share": run["activity"]["share"],
                "minutes": 0.0,
                "done_minutes": 0.0,
                **{o: 0 for o in OUTCOMES},
            },
        )
        for s in run["steps"]:
            row[s["outcome"]] += 1
            row["minutes"] += s["minutes"]
            if s["outcome"] in ("hands_free", "recovered"):
                row["done_minutes"] += s["minutes"]
    for row in rows.values():
        row["coverage"] = row["done_minutes"] / row["minutes"] if row["minutes"] else 0.0
    shares = sum(r["share"] for r in rows.values())
    day = sum(r["share"] * r["coverage"] for r in rows.values()) / shares if shares else 0.0
    steps = [s for run in activities for s in run["steps"]]
    first, longest = stretches(steps)
    blocks = {}
    for s in steps:
        if s["outcome"] == "blocked":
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
    totals = {o: sum(1 for s in steps if s["outcome"] == o) for o in OUTCOMES}
    spoke_count = sum(
        1 for s in steps if s["outcome"] == "spoke_when_silent" or s.get("spoke_when_silent")
    )
    totals["spoke_when_silent"] = spoke_count
    blocked_breakdown = {
        "refused_or_asked": sum(
            1
            for s in steps
            if s["outcome"] == "refused"
            or (s["outcome"] == "blocked" and s.get("blocked_kind") == "refused_or_asked")
        ),
        "could_not_find_or_do": sum(
            1
            for s in steps
            if s["outcome"] == "blocked" and s.get("blocked_kind") == "could_not_find_or_do"
        ),
        "did_but_unverified": sum(
            1
            for s in steps
            if s["outcome"] == "blocked" and s.get("blocked_kind") == "did_but_unverified"
        ),
    }
    fam_lat = latency_by_family or {}
    if not fam_lat:
        for s in steps:
            fam = s.get("family")
            ms_val = s.get("last_word_to_input_ms")
            if fam and ms_val is not None:
                fam_lat.setdefault(fam, []).append(ms_val)
    return {
        "version": 1,
        "driver": {k: hello[k] for k in ("driver", "simulated", "audio")},
        "capabilities": sorted(hello["capabilities"]),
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
            if s["outcome"] == "refused"
        ],
        "spoke_when_silent_failures": [
            {
                "step": f"{s['scenario']} {s['index']}",
                "evidence": s.get("evidence", []),
            }
            for s in steps
            if s["outcome"] == "spoke_when_silent"
        ],
        "blocks": sorted(blocks.values(), key=lambda b: (-len(b["steps"]), b["capability"])),
        "wrong": [
            {"step": f"{s['scenario']} {s['index']}", "evidence": s["evidence"]}
            for s in steps
            if s["outcome"] == "wrong"
        ],
        "steps": steps,
    }


def render(card):
    d = card["driver"]
    t, m = card["totals"], card["minutes"]
    show_extended = bool(
        t.get("refused") or t.get("spoke_when_silent") or not d.get("simulated", True)
    )
    lines = [
        f"# Hands-free day: {card['day_score'] * 100:.1f}%",
        "",
        f"Driver: {d['driver']}"
        + (" (simulated coordinator and fixtures; latency is simulated)" if d["simulated"] else "")
        + ("" if d["audio"] else ". Utterances injected as text after recognition."),
        "",
    ]
    if show_extended:
        lines += [
            "| Activity | Share | Coverage | Hands-free | Recovered | Refused/Asked"
            " | Spoke | Wrong | Blocked |",
            "|---|---:|---:|---:|---:|---:|---:|---:|---:|",
        ]
        cols = OUTCOMES
    else:
        lines += [
            "| Activity | Share | Coverage | Hands-free | Recovered | Wrong | Blocked |",
            "|---|---:|---:|---:|---:|---:|---:|",
        ]
        cols = ("hands_free", "recovered", "wrong", "blocked")
    for r in card["activities"]:
        counts = " | ".join(str(r.get(o, 0)) for o in cols)
        lines.append(f"| {r['name']} | {r['share']} | {r['coverage'] * 100:.0f}% | {counts} |")
    refused_note = (
        f", {t['refused']} refused or asked when it could have acted" if t.get("refused") else ""
    )
    silent_note = (
        f", {t['spoke_when_silent']} spoke when silent" if t.get("spoke_when_silent") else ""
    )
    lines += [
        "",
        f"Steps: {t['hands_free']} hands-free, {t['recovered']} after a spoken recovery"
        f"{refused_note}{silent_note}, "
        f"{t['wrong']} wrong actions, {t['blocked']} blocked; {card['assists']} hands-on assists.",
    ]
    bb = card.get("blocked_breakdown") or {}
    if (t.get("refused") or t.get("blocked")) and sum(bb.values()):
        lines.append(
            "Failure breakdown: "
            f"{bb.get('refused_or_asked', 0)} refused or asked when it could have acted, "
            f"{t.get('spoke_when_silent', 0)} spoke when silent, "
            f"{t.get('wrong', 0)} wrong actions, "
            f"{bb.get('could_not_find_or_do', 0)} could not find or do it, "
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
    if card.get("spoke_when_silent_failures"):
        lines += ["", "Spoke when silent on visible success (failure):"]
        lines += [
            f"- {s['step']}: {'; '.join(s['evidence'])}" for s in card["spoke_when_silent_failures"]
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
        lines += [f"- {w['step']}: {'; '.join(w['evidence'])}" for w in card["wrong"]]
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
