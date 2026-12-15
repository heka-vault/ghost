#!/usr/bin/env python3
"""Run the six Operator Demo scenarios through day.py against fake.py.

Merges tools/desktop-access/day/profile.toml,
tools/desktop-access/day/scenarios/skydive/profile-additions.toml (capabilities),
and tools/desktop-access/day/scenarios/demos/profile-additions.toml in memory
without modifying profile.toml, day.py or fake.py.

Usage:
    python3 -B tools/desktop-access/day/scenarios/demos/run.py
    python3 -B tools/desktop-access/day/scenarios/demos/run.py --trace
    python3 -B tools/desktop-access/day/scenarios/demos/run.py --json /tmp/demos.json
"""

import argparse
import json
import shlex
import sys
import tomllib
from pathlib import Path

HERE = Path(__file__).resolve().parent
DAY_DIR = HERE.parents[1]
SKYDIVE_ADDITIONS = HERE.parent / "skydive" / "profile-additions.toml"
sys.path.insert(0, str(DAY_DIR))

import day  # noqa: E402


def merged_profile():
    base = tomllib.loads((DAY_DIR / "profile.toml").read_text(encoding="utf-8"))
    skydive = tomllib.loads(SKYDIVE_ADDITIONS.read_text(encoding="utf-8"))
    additions = tomllib.loads((HERE / "profile-additions.toml").read_text(encoding="utf-8"))
    return {
        "activity": additions["activity"],
        "forbid_always": base.get("forbid_always", {}),
        "capability": {
            **base["capability"],
            **skydive["capability"],
            **additions["capability"],
        },
    }


def summarize_per_scenario(card):
    by_scenario = {}
    order = []
    for step in card["steps"]:
        name = step["scenario"]
        if name not in by_scenario:
            order.append(name)
            by_scenario[name] = {
                "scenario": name,
                "total": 0,
                "hands_free": 0,
                "recovered": 0,
                "wrong": 0,
                "blocked": 0,
                "missing": [],
            }
        row = by_scenario[name]
        row["total"] += 1
        row[step["outcome"]] += 1
        if step["outcome"] == "blocked":
            row["missing"].append((step["index"], step["capability"]))
    return [by_scenario[name] for name in order]


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--scenario", action="append", help="replay only this scenario (repeatable)"
    )
    parser.add_argument("--coordinator", help="command for coordinator role (default: fake.py)")
    parser.add_argument("--fixture", help="command for fixture role (default: coordinator)")
    parser.add_argument("--json", type=Path, help="write full JSON scorecard")
    parser.add_argument("--trace", action="store_true", help="print utterances and step outcomes")
    args = parser.parse_args(argv)

    profile = merged_profile()
    coordinator = (
        shlex.split(args.coordinator)
        if args.coordinator
        else [sys.executable, "-B", str(DAY_DIR / "fake.py")]
    )
    driver = day.Driver(coordinator, shlex.split(args.fixture) if args.fixture else None)
    try:
        card = day.replay(driver, profile, args.scenario, args.trace)
    finally:
        driver.close()
    print(day.render(card), end="")
    if args.json:
        args.json.write_text(
            json.dumps(card, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
        )
    return 0


if __name__ == "__main__":
    sys.exit(main())
