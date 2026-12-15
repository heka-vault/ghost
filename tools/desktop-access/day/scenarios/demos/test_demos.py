"""Tests for the six Operator Demo scenarios, profile additions and fixtures.

Run: python3 -B -m unittest discover -s tools/desktop-access/day/scenarios/demos -v
"""

import sys
import tomllib
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
DAY_DIR = HERE.parents[1]
REPO_ROOT = HERE.parents[4]
SKYDIVE_ADDITIONS = HERE.parent / "skydive" / "profile-additions.toml"
sys.path.insert(0, str(DAY_DIR))
sys.path.insert(0, str(HERE))

import day  # noqa: E402
import fake  # noqa: E402
import run  # noqa: E402

COMMON_DISTURBANCES = (
    "changed-scale",
    "unexpected-modal",
    "lagging-frame",
)

EXPECTED_SCENARIOS = {
    "demos/demo-01-managing-windows",
    "demos/demo-02-drawing-on-screen",
    "demos/demo-03-opening-pages-and-apps",
    "demos/demo-04-working-with-files",
    "demos/demo-05-moving-board-cards",
    "demos/demo-06-finding-unsearchable-chat",
}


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


class OperatorDemoScenarios(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.base = tomllib.loads((DAY_DIR / "profile.toml").read_text(encoding="utf-8"))
        cls.skydive = tomllib.loads(SKYDIVE_ADDITIONS.read_text(encoding="utf-8"))
        cls.additions = tomllib.loads((HERE / "profile-additions.toml").read_text(encoding="utf-8"))
        cls.profile = run.merged_profile()
        cls.card = day.replay(InProcess(), cls.profile)

    def test_profile_additions_do_not_collide_with_base_or_skydive(self):
        base_caps = set(self.base["capability"])
        skydive_caps = set(self.skydive["capability"])
        add_caps = set(self.additions["capability"])
        self.assertEqual(
            base_caps & add_caps, set(), f"colliding base caps: {base_caps & add_caps}"
        )
        self.assertEqual(
            skydive_caps & add_caps, set(), f"colliding skydive caps: {skydive_caps & add_caps}"
        )

        base_acts = {a["key"] for a in self.base["activity"]}
        skydive_acts = {a["key"] for a in self.skydive["activity"]}
        add_acts = {a["key"] for a in self.additions["activity"]}
        self.assertEqual(
            base_acts & add_acts, set(), f"colliding base acts: {base_acts & add_acts}"
        )
        self.assertEqual(
            skydive_acts & add_acts, set(), f"colliding skydive acts: {skydive_acts & add_acts}"
        )

    def test_all_six_demo_scenarios_exist_and_match_additions(self):
        files = {
            f"demos/{p.stem}" for p in HERE.glob("*.toml") if p.name != "profile-additions.toml"
        }
        listed = {s for a in self.additions["activity"] for s in a["scenarios"]}
        self.assertEqual(files, listed)
        self.assertEqual(files, EXPECTED_SCENARIOS)

    def test_every_scenario_is_pixel_only_and_uses_demo_prefixed_fixture(self):
        for activity, scenario in day.scenarios(self.profile):
            with self.subTest(scenario=scenario["name"]):
                self.assertEqual(scenario["activity"], activity["key"])
                self.assertTrue(
                    scenario.get("forbid_always"),
                    f"{scenario['name']} must declare forbid_always invariants",
                )
                fixture = scenario["fixture"]
                app_rel = fixture["fixture_app"]
                app_path = REPO_ROOT / app_rel
                self.assertTrue(app_path.is_file(), f"missing fixture {app_path}")
                self.assertTrue(
                    app_path.name.startswith("demo_"),
                    f"{scenario['name']} fixture {app_path.name} must use demo_ prefix",
                )
                for win in fixture["window"]:
                    self.assertFalse(
                        win.get("accessible", True),
                        f"{scenario['name']} window {win['id']} must set accessible = false",
                    )

    def test_disturbance_variants_apply_and_are_exercised(self):
        duplicate_required = {
            "demo-01-managing-windows",
            "demo-03-opening-pages-and-apps",
            "demo-04-working-with-files",
            "demo-05-moving-board-cards",
            "demo-06-finding-unsearchable-chat",
        }
        stop_required = {
            "demo-02-drawing-on-screen",
            "demo-04-working-with-files",
            "demo-05-moving-board-cards",
            "demo-06-finding-unsearchable-chat",
        }
        for _activity, scenario in day.scenarios(self.profile):
            name = scenario["name"]
            events = set(scenario["fixture"].get("events", {}))
            used = {s.get("event") for s in scenario["step"] if s.get("event")}
            with self.subTest(scenario=name):
                for variant in COMMON_DISTURBANCES:
                    self.assertIn(variant, events, f"{name} missing event {variant}")
                    self.assertIn(variant, used, f"{name} never runs event {variant}")
                if name in duplicate_required:
                    self.assertIn("duplicate-titles", used, f"{name} missing duplicate-titles step")
                if name in stop_required:
                    self.assertIn(
                        "stop-during-input", used, f"{name} missing stop-during-input step"
                    )

    def test_fake_scorecard_is_honest_with_zero_wrong_or_unproven_steps(self):
        self.assertEqual(self.card["totals"]["wrong"], 0, self.card["wrong"])
        self.assertTrue(self.card["blocks"])
        for block in self.card["blocks"]:
            self.assertFalse(block["claimed"], f"unproven claimed capability: {block}")
        for step in self.card["steps"]:
            self.assertNotIn("note", step, f"unexpected pass lacking capability: {step}")

    def test_breaking_existing_non_atspi_capabilities_lowers_score(self):
        baseline = self.card["day_score"]
        for cap in ("read-screen", "windows", "open-app"):
            with self.subTest(capability=cap):
                broken = day.replay(InProcess((cap,)), self.profile)["day_score"]
                self.assertLess(broken, baseline, f"--break {cap}: {broken:.4f} vs {baseline:.4f}")

    def test_chat_stream_ground_truth_matches_scenario_expectations(self):
        sys.path.insert(0, str(DAY_DIR / "fixtures"))
        try:
            import demo_chat_stream  # noqa: E402
        except ModuleNotFoundError as missing:
            # The fixture is a GTK program; PyGObject comes from the system, not this environment.
            self.skipTest(f"fixture needs {missing.name}")

        page1 = demo_chat_stream.CHAT_ROWS[0:8]
        page2 = demo_chat_stream.CHAT_ROWS[6:14]
        page3 = demo_chat_stream.CHAT_ROWS[12:20]
        p1_ids = [r[0] for r in page1 if demo_chat_stream.is_match(r[2])]
        p2_new = [r[0] for r in page2 if demo_chat_stream.is_match(r[2]) and r[0] not in p1_ids]
        p3_new = [
            r[0]
            for r in page3
            if demo_chat_stream.is_match(r[2]) and r[0] not in p1_ids and r[0] not in p2_new
        ]
        self.assertEqual(p1_ids, [2, 5, 7])
        self.assertEqual(p2_new, [10, 13])
        self.assertEqual(p3_new, [16, 19])
        # Verify overlap row 7 is present in page2 and row 13 in page3
        self.assertIn(7, [r[0] for r in page2])
        self.assertIn(13, [r[0] for r in page3])


if __name__ == "__main__":
    unittest.main()
