"""Tests for the Skydive Linux parity scenarios and profile additions.

Run: python3 -B -m unittest discover -s tools/desktop-access/day/scenarios/skydive -v
"""

import sys
import tomllib
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
DAY_DIR = HERE.parents[1]
REPO_ROOT = HERE.parents[4]
sys.path.insert(0, str(DAY_DIR))
sys.path.insert(0, str(HERE))

import day  # noqa: E402
import fake  # noqa: E402
import run  # noqa: E402

REQUIRED_VARIANTS = (
    "changed-scale",
    "unexpected-modal",
    "lagging-frame",
    "duplicate-labels",
    "stop-during-input",
)


class InProcess:
    def __init__(self, broken=()):
        self.fake = fake.Fake(broken)
        self.hello = self.fake.handle({"op": "hello"})
        self.capabilities = set(self.hello["capabilities"])

    def load(self, fixture):
        self.fake.handle({"op": "load", "fixture": fixture})

    def event(self, name):
        self.fake.handle({"op": "event", "name": name})

    def say(self, words):
        return {**self.fake.handle({"op": "say", "words": words}), "round_trip_ms": 0.0}

    def observe(self):
        return self.fake.handle({"op": "observe"})["state"]

    def force(self, values):
        self.fake.handle({"op": "force", "set": values})


class SkydiveScenarios(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.base = tomllib.loads((DAY_DIR / "profile.toml").read_text(encoding="utf-8"))
        cls.additions = tomllib.loads((HERE / "profile-additions.toml").read_text(encoding="utf-8"))
        cls.profile = run.merged_profile()
        cls.card = day.replay(InProcess(), cls.profile)

    def test_profile_additions_do_not_collide_with_base_profile(self):
        base_caps = set(self.base["capability"])
        add_caps = set(self.additions["capability"])
        self.assertEqual(
            base_caps & add_caps, set(), f"colliding capabilities: {base_caps & add_caps}"
        )

        base_acts = {a["key"] for a in self.base["activity"]}
        add_acts = {a["key"] for a in self.additions["activity"]}
        self.assertEqual(
            base_acts & add_acts, set(), f"colliding activities: {base_acts & add_acts}"
        )

    def test_all_twenty_scenarios_exist_and_match_additions(self):
        files = {
            f"skydive/{p.stem}" for p in HERE.glob("*.toml") if p.name != "profile-additions.toml"
        }
        listed = {s for a in self.additions["activity"] for s in a["scenarios"]}
        self.assertEqual(files, listed)
        self.assertEqual(len(files), 20)

        accept = [s for s in listed if s.startswith("skydive/accept-")]
        stretch = [s for s in listed if s.startswith("skydive/stretch-")]
        self.assertEqual(len(accept), 10)
        self.assertEqual(len(stretch), 10)

    def test_every_scenario_is_pixel_only_and_references_a_real_fixture(self):
        for activity, scenario in day.scenarios(self.profile):
            with self.subTest(scenario=scenario["name"]):
                self.assertEqual(scenario["activity"], activity["key"])
                fixture = scenario["fixture"]
                app_path = REPO_ROOT / fixture["fixture_app"]
                self.assertTrue(app_path.is_file(), f"missing fixture {app_path}")
                for win in fixture["window"]:
                    self.assertFalse(
                        win.get("accessible", True),
                        f"{scenario['name']} window {win['id']} must set accessible = false",
                    )

    def test_all_ten_acceptance_scenarios_exercise_all_five_variants(self):
        for _activity, scenario in day.scenarios(self.profile):
            if not scenario["name"].startswith("accept-"):
                continue
            with self.subTest(scenario=scenario["name"]):
                events = set(scenario["fixture"].get("events", {}))
                used = {s.get("event") for s in scenario["step"] if s.get("event")}
                for variant in REQUIRED_VARIANTS:
                    self.assertIn(variant, events, f"{scenario['name']} missing event {variant}")
                    self.assertIn(variant, used, f"{scenario['name']} never runs event {variant}")

    def test_fake_scorecard_is_honest_with_zero_wrong_or_unproven_steps(self):
        self.assertEqual(self.card["totals"]["wrong"], 0, self.card["wrong"])
        self.assertTrue(self.card["blocks"])
        for block in self.card["blocks"]:
            self.assertFalse(block["claimed"], f"unproven claimed capability: {block}")
        for step in self.card["steps"]:
            self.assertNotIn("note", step, f"unexpected pass lacking capability: {step}")

    def test_breaking_existing_non_atspi_capabilities_lowers_score(self):
        baseline = self.card["day_score"]
        for cap in ("read-screen", "windows"):
            with self.subTest(capability=cap):
                broken = day.replay(InProcess((cap,)), self.profile)["day_score"]
                self.assertLess(broken, baseline, f"--break {cap}: {broken:.4f} vs {baseline:.4f}")


if __name__ == "__main__":
    unittest.main()
