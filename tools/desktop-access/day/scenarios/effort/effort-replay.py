"""Replay the effort pair through day.run_step with a standalone Rust probe."""

import shutil
import subprocess
import sys
import tempfile
from collections import Counter
from pathlib import Path

SCENARIOS = Path(__file__).resolve().parent
sys.path.insert(0, str(SCENARIOS.parents[1]))
import day  # noqa: E402


class Probe:
    capabilities = set(day.load_profile()["capability"])

    def __init__(self, binary, cases):
        self.binary = binary
        self.cases = cases
        self.mode = "off"
        self.words = 0
        self.events = {}
        self.focus = "interrupt"
        self.transitions = 0

    def event(self, name):
        self.events = self.cases[name]
        if self.events["case"] == "resume":
            self.focus = "interrupt"

    def say(self, words):
        self.words += len(words.split())
        line = subprocess.check_output(
            [
                self.binary,
                self.events["case"],
                words,
                self.mode,
                self.events.get("revision", "current"),
                self.events.get("evidence", "command"),
            ],
            text=True,
        ).strip()
        if line == "on":
            self.mode = "on"
            line = ""
        elif line == "resumed":
            self.transitions += 1
            self.focus = "document"
        return {
            "spoken": [line] if line else [],
            "stages": {},
            "round_trip_ms": 0,
            "routed": "probe",
        }

    def observe(self):
        return {"focus": self.focus, "transitions": self.transitions}

    def force(self, values):
        self.focus = values.get("focus", self.focus)


def main():
    root = SCENARIOS.parents[4]
    source = root / "crates/ghost-desktop-core/src"
    with tempfile.TemporaryDirectory() as temp:
        temp = Path(temp)
        shutil.copytree(source / "effort", temp / "effort")
        shutil.copy(source / "effort.rs", temp)
        shutil.copy(SCENARIOS / "effort-probe.rs", temp / "main.rs")
        binary = temp / "effort-probe"
        subprocess.run(
            ["rustc", "--edition", "2024", "-A", "dead_code", temp / "main.rs", "-o", binary],
            check=True,
        )
        profile = day.load_profile()
        baseline, short = (
            day.load_scenario(SCENARIOS / f"effort-{variant}.toml", profile)
            for variant in ("original", "short")
        )
        assert baseline["fixture"] == short["fixture"]
        for original, proposed in zip(baseline["step"], short["step"], strict=True):
            for key in ("event", "expect", "forbid", "needs"):
                assert original[key] == proposed[key], (key, original, proposed)
        for variant, scenario in (("original", baseline), ("short", short)):
            driver = Probe(binary, scenario["fixture"]["events"])
            counts = Counter()
            by_case = Counter()
            for step in scenario["step"]:
                before = driver.words
                result = day.run_step(
                    driver, step, scenario.get("forbid_always", {}), {}, "--trace" in sys.argv
                )
                counts[result["outcome"]] += 1
                by_case[driver.events["case"]] += driver.words - before
                if result["outcome"] in ("wrong", "blocked"):
                    print(result, file=sys.stderr)
            print(variant, dict(by_case), "total words", driver.words, dict(counts))
            if counts["wrong"] or counts["blocked"]:
                return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
