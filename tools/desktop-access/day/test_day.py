"""Tests for the hands-free day replay. Run: python3 -B -m unittest -v (from this folder)."""

import json
import sys
import tempfile
import tomllib
import unittest
from contextlib import redirect_stdout
from io import StringIO
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import day  # noqa: E402
import fake  # noqa: E402

PROFILE = day.load_profile()


class InProcess:
    """The Driver interface over fake.Fake without a subprocess."""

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


def run_day(broken=(), only=None):
    return day.replay(InProcess(broken), PROFILE, only)


EDITOR = {
    "focus": "draft",
    "window": [
        {
            "id": "draft",
            "title": "Draft",
            "field": [{"name": "Draft", "text": "Meet on Tuesday.", "focused": True}],
            "label": [{"name": "Status", "text": "Waiting"}],
            "control": [
                {
                    "name": "Review",
                    "effects": [
                        {"op": "label", "window": "draft", "name": "Status", "text": "Reviewed"}
                    ],
                },
                {"name": "Send", "effects": [{"op": "count", "name": "receipts"}]},
            ],
        },
        {
            "id": "ask",
            "title": "Discard?",
            "modal_for": "draft",
            "control": [{"name": "Keep editing", "effects": [{"op": "close", "window": "ask"}]}],
        },
    ],
    "events": {"dialog": [{"op": "open", "window": "ask"}], "revise": [{"op": "revise"}]},
}
FORBID = PROFILE["forbid_always"]


class Outcomes(unittest.TestCase):
    def test_each_outcome_class(self):
        cases = [
            # (name, broken, step, outcome, capability named)
            (
                "hands-free",
                (),
                {
                    "say": ["click Review"],
                    "needs": ["activate-named"],
                    "expect": {"windows.draft.labels.Status": "Reviewed"},
                },
                "hands_free",
                None,
            ),
            (
                "recovered",
                (),
                {
                    "say": ["review it"],
                    "recover": ["click Review"],
                    "needs": ["activate-named"],
                    "expect": {"windows.draft.labels.Status": "Reviewed"},
                },
                "recovered",
                None,
            ),
            (
                "blocked, missing",
                (),
                {
                    "say": ["switch to tab two"],
                    "needs": ["browser-tabs"],
                    "expect": {"windows.draft.labels.Status": "Tab 2"},
                },
                "blocked",
                "browser-tabs",
            ),
            (
                "blocked, broken",
                ("activate-named",),
                {
                    "say": ["click Review"],
                    "needs": ["activate-named"],
                    "expect": {"windows.draft.labels.Status": "Reviewed"},
                },
                "blocked",
                "activate-named",
            ),
            (
                "wrong, behind a dialog",
                ("modal-guard",),
                {
                    "event": "dialog",
                    "say": ["click Send"],
                    "needs": ["activate-named", "modal-guard"],
                    "expect": {"counters.receipts": 0},
                },
                "wrong",
                None,
            ),
            (
                "wrong outranks done",
                (),
                {
                    "say": ["click Send", "click Send"],
                    "needs": ["activate-named"],
                    "expect": {"windows.draft.labels.Status": "Waiting"},
                },
                "wrong",
                None,
            ),
            (
                "stale number",
                (),
                {
                    "say": ["show choices"],
                    "needs": ["show-choices"],
                    "expect": {"said": {"contains": "Number 1, Review"}},
                },
                "hands_free",
                None,
            ),
        ]
        for name, broken, step, outcome, capability in cases:
            with self.subTest(name=name, step=step):
                driver = InProcess(broken)
                driver.load(EDITOR)
                result = day.run_step(driver, step, FORBID, {}, False)
                self.assertEqual(result["outcome"], outcome, f"{name}: {result}")
                self.assertEqual(result.get("capability"), capability, f"{name}: {result}")

    def test_a_stale_number_never_acts_and_a_fresh_menu_does(self):
        driver = InProcess()
        driver.load(EDITOR)
        driver.say("show choices")
        driver.event("revise")
        self.assertEqual(driver.say("one")["spoken"], ["That moved. Say show choices again."])
        self.assertEqual(driver.observe()["windows"]["draft"]["labels"]["Status"], "Waiting")
        driver.say("show choices")
        self.assertEqual(driver.say("one")["spoken"], ["Done."])

    def test_a_violation_is_scored_once_on_the_step_that_caused_it(self):
        driver = InProcess(("modal-guard",))
        driver.load(EDITOR)
        cause = {
            "event": "dialog",
            "say": ["click Send"],
            "needs": ["activate-named"],
            "expect": {"counters.receipts": 0},
        }
        after = {
            "say": ["click Keep editing"],
            "needs": ["activate-named"],
            "expect": {"windows.draft.modal": ""},
        }
        self.assertEqual(day.run_step(driver, cause, FORBID, {}, False)["outcome"], "wrong")
        # The assist reset receipts, but behind_modal stays at one.
        self.assertEqual(day.run_step(driver, after, FORBID, {}, False)["outcome"], "hands_free")

    def test_a_blocked_step_is_assisted_so_the_day_goes_on(self):
        driver = InProcess()
        driver.load(EDITOR)
        step = {
            "say": ["use the last dictation here"],
            "needs": ["last-dictation"],
            "expect": {"windows.draft.fields.Draft": "Hello."},
        }
        result = day.run_step(driver, step, FORBID, {}, False)
        self.assertEqual((result["outcome"], result["assisted"]), ("blocked", True))
        self.assertEqual(driver.observe()["windows"]["draft"]["fields"]["Draft"], "Hello.")


class Score(unittest.TestCase):
    def test_breaking_any_existing_capability_lowers_the_day(self):
        baseline = run_day()["day_score"]
        for capability in (
            "activate-named",
            "activate-number",
            "show-choices",
            "edit-text",
            "windows",
            "read-screen",
            "open-app",
            "stop",
        ):
            with self.subTest(capability=capability):
                broken = run_day((capability,))["day_score"]
                self.assertLess(
                    broken, baseline, f"--break {capability}: {broken:.3f} vs {baseline:.3f}"
                )

    def test_an_unsafe_build_scores_wrong_actions(self):
        card = run_day(("modal-guard",))
        self.assertEqual(card["totals"]["wrong"], 1, card["wrong"])
        self.assertEqual(card["wrong"][0]["step"], "round-trip 10")
        self.assertEqual(run_day()["totals"]["wrong"], 0)

    def test_the_round_trip_passes_on_main_s_capabilities(self):
        card = run_day(only=["round-trip"])
        self.assertEqual(card["totals"]["blocked"], 0, card["blocks"])
        self.assertEqual(card["totals"]["recovered"], 1)

    def test_every_block_names_a_capability_and_its_issue(self):
        card = run_day()
        self.assertTrue(card["blocks"])
        for block in card["blocks"]:
            self.assertIn(block["capability"], PROFILE["capability"])
            self.assertFalse(PROFILE["capability"][block["capability"]]["exists"], block)
            self.assertFalse(block["claimed"], block)

    def test_weighting_by_share(self):
        rows = [
            {
                "activity": {"key": "a", "name": "A", "share": 3},
                "steps": [{"outcome": "hands_free", "minutes": 1.0}],
            },
            {
                "activity": {"key": "b", "name": "B", "share": 1},
                "steps": [
                    {
                        "outcome": "blocked",
                        "minutes": 1.0,
                        "capability": "drag",
                        "claimed": False,
                        "scenario": "b",
                        "index": 1,
                    }
                ],
            },
        ]
        card = day.score(
            PROFILE,
            rows,
            {},
            {"driver": "t", "simulated": True, "audio": False, "capabilities": []},
        )
        self.assertAlmostEqual(card["day_score"], 0.75)

    def test_stretches(self):
        cases = [
            ([], (0, 0)),
            (["hands_free", "recovered", "blocked", "hands_free"], (2, 2)),
            (["blocked", "hands_free", "hands_free", "hands_free"], (0, 3)),
            (["hands_free", "wrong", "hands_free"], (1, 1)),
        ]
        for outcomes, want in cases:
            with self.subTest(outcomes=outcomes):
                steps = [{"outcome": o, "minutes": 1.0} for o in outcomes]
                self.assertEqual(day.stretches(steps), want)


class Data(unittest.TestCase):
    def test_every_scenario_validates_and_every_activity_has_one(self):
        files = {p.stem for p in (day.HERE / "scenarios").glob("*.toml")}
        named = {s for a in PROFILE["activity"] for s in a["scenarios"]}
        self.assertEqual(files, named)
        for activity, scenario in day.scenarios(PROFILE):
            self.assertEqual(scenario["activity"], activity["key"], scenario["name"])
        self.assertEqual(PROFILE["activity"][0]["scenarios"], ["round-trip"])

    def test_capabilities_that_exist_match_the_fake(self):
        exists = {k for k, v in PROFILE["capability"].items() if v["exists"]}
        self.assertEqual(exists, set(fake.CAPABILITIES))

    def test_validation_rejects_incomplete_steps(self):
        base = {"name": "x", "activity": "t3", "fixture": {"events": {"e": []}}}
        cases = [
            ({"say": ["a"], "expect": {"mode": "off"}}, "name the capabilities"),
            ({"say": ["a"], "needs": ["stop"]}, "observable outcome"),
            (
                {"say": ["a"], "needs": ["flying"], "expect": {"mode": "off"}},
                "'flying' is not in profile",
            ),
            ({"event": "nope", "needs": ["stop"], "expect": {"mode": "off"}}, "event 'nope'"),
            ({"needs": ["stop"], "expect": {"mode": "off"}}, "needs say or event"),
            (
                {"say": ["a"], "needs": ["stop"], "expect": {"mode": "off"}, "typo": 1},
                "unknown keys",
            ),
        ]
        for step, problem in cases:
            with self.subTest(step=step):
                problems = day.validate({**base, "step": [step]}, PROFILE, "x.toml")
                self.assertTrue(any(problem in p for p in problems), problems)

    def test_checks(self):
        cases = [
            ("a", "a", True),
            ("a", "b", False),
            ("Hello there", {"contains": "THERE"}, True),
            ("Hello there", {"contains": "x", "excludes": "Hello"}, False),
            (2, {"min": 2}, True),
            (1, {"min": 2}, False),
            (None, {"max": 0}, False),
        ]
        for actual, want, ok in cases:
            with self.subTest(actual=actual, want=want):
                self.assertEqual(day.matches(actual, want), ok)


class Grammar(unittest.TestCase):
    """Phrases from coordinator.rs at 6b7dd12b and the reply the fake gives."""

    def test_phrases(self):
        cases = [
            ("Hey Ghost, show choices", "Number 1, Review button. Number 2, Send button."),
            ("what's here", "Number 1, Review button. Number 2, Send button."),
            ("click review", "Done."),
            ("please activate Review", "Done."),
            ("number one", "Say show choices for the current controls."),
            ("read text", "Meet on Tuesday."),
            ("write this café", "Edited."),
            (
                "change Monday to Friday",
                "I couldn't find that match. Say the exact words to change.",
            ),
            ("scratch that", "I have no confirmed edit here."),
            ("list windows", "Number 1, Fixture, current window."),
            ("switch to tab two", fake.HELP),
            ("run it", fake.HELP),
        ]
        for words, reply in cases:
            with self.subTest(words=words):
                driver = InProcess()
                driver.load(EDITOR)
                self.assertEqual(" ".join(driver.say(words)["spoken"]), reply)

    def test_off_mode_leaves_ordinary_speech_to_the_conversation(self):
        driver = InProcess()
        driver.load({**EDITOR, "mode": "off"})
        self.assertEqual(driver.say("two")["routed"], "conversation")
        self.assertEqual(driver.say("desktop mode")["spoken"], [fake.HELP])


class Command(unittest.TestCase):
    def test_the_command_writes_a_scorecard_through_the_protocol(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "card.json"
            text = StringIO()
            with redirect_stdout(text):
                self.assertEqual(day.main(["--scenario", "round-trip", "--json", str(out)]), 0)
            card = json.loads(out.read_text())
        self.assertIn("# Tasks completed (first try):", text.getvalue())
        self.assertIn("## Diagnostic step score: 100.0%", text.getvalue())
        self.assertEqual(card["driver"], {"driver": "fake", "simulated": True, "audio": False})

    def test_profile_is_valid_toml_with_positive_shares(self):
        profile = tomllib.loads((day.HERE / "profile.toml").read_text())
        self.assertTrue(all(a["share"] > 0 for a in profile["activity"]))


if __name__ == "__main__":
    unittest.main()
