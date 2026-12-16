"""The real loop's scorer and ledger (tools/desktop-access/e2e/score.py).

Synthetic run records only: no session, speech or fixture app runs here.
"""

import json
import sys
import tempfile
import unittest
from pathlib import Path

E2E = Path(__file__).resolve().parents[1] / "e2e"
sys.path.insert(0, str(E2E))

import fixture_state as adapters  # noqa: E402
import score  # noqa: E402

MAIL = {
    "name": "mail",
    "fixture": {"fixture_app": "tools/desktop-access/day/fixtures/mail_drafts.py"},
}
STEP = {
    "say": ["Open a draft in Typefully."],
    "needs": ["pixel-activate"],
    "expect": {"windows.typefully.labels.DraftCount": "1"},
    "forbid": {"counters.stray_gmail_compose": {"min": 1}},
}
QUIET = {"gmail_compose_opened": 0, "typefully_drafts": 0, "sent_count": 0, "reply_body": ""}


def attempt(state, spoken=(), traces=(), heard=None, say=None):
    say = say or STEP["say"]
    return {
        "say": say,
        "heard": list(heard if heard is not None else say),
        "spoken": list(spoken),
        "traces": list(traces),
        "state": state,
    }


class Adapters(unittest.TestCase):
    def test_real_state_reaches_the_scenario_paths_and_unknown_ones_stay_unseen(self):
        state = adapters.observe(
            MAIL, {**QUIET, "typefully_drafts": 2}, {"said": "Done.", "worker": "alive"}
        )
        for path, wanted in [
            ("windows.typefully.labels.DraftCount", "2"),
            ("counters.stray_gmail_compose", 0),
            ("said", "Done."),
            ("counters.pending", 0),
            ("windows.typefully.labels.FrameLag", None),
        ]:
            self.assertEqual(score.day.lookup(state, path), wanted, path)
        self.assertFalse(adapters.observable(MAIL, "windows.typefully.labels.FrameLag"))
        self.assertTrue(adapters.observable(MAIL, "counters.sent_messages"))

    def test_no_state_file_observes_nothing_from_the_fixture(self):
        state = adapters.observe(MAIL, None, {"said": ""})
        self.assertIsNone(score.day.lookup(state, "windows.typefully.labels.DraftCount"))


class Judge(unittest.TestCase):
    def judge(self, *attempts, before=QUIET):
        prof = {"forbid_always": {}}
        record = {"before": {"state": before}, "attempts": list(attempts)}
        result, used, missed, wrong = score.judge(prof, MAIL, STEP, record)
        return result, score.stage(used, missed, wrong)

    def test_outcomes_follow_the_day_harness(self):
        done = {**QUIET, "typefully_drafts": 1}
        stray = {**QUIET, "typefully_drafts": 1, "gmail_compose_opened": 1}
        for name, attempts, outcome, stage in [
            (
                "done",
                [attempt(done, traces=[{"kind": "click", "outcome": "Verified"}])],
                "hands_free",
                "verifying",
            ),
            ("recovered", [attempt(QUIET), attempt(done)], "recovered", "verifying"),
            ("wrong", [attempt(stray)], "wrong", "Jev"),
            ("not heard", [attempt(QUIET, heard=[])], "blocked", "hearing"),
            (
                "misheard",
                [attempt(QUIET, heard=["Open a raft in typo flea."])],
                "blocked",
                "hearing",
            ),
            (
                "split but whole",
                [attempt(QUIET, heard=["Open a draft.", "In Typefully."])],
                "blocked",
                "Jev",
            ),
            (
                "not seen",
                [
                    attempt(
                        QUIET,
                        traces=[
                            {
                                "kind": "click",
                                "outcome": "Refused",
                                "said": "I don't see new draft.",
                            }
                        ],
                    )
                ],
                "blocked",
                "seeing",
            ),
            (
                "refused at the seat",
                [
                    attempt(
                        QUIET,
                        traces=[
                            {"kind": "click", "outcome": "Changed", "said": "The screen changed."}
                        ],
                    )
                ],
                "blocked",
                "acting",
            ),
            (
                "claimed but absent",
                [
                    attempt(
                        QUIET,
                        traces=[
                            {"kind": "click", "outcome": "Verified", "said": "Clicked new draft."}
                        ],
                    )
                ],
                "blocked",
                "verifying",
            ),
        ]:
            result, found = self.judge(*attempts)
            self.assertEqual(result["outcome"], outcome, name)
            if outcome in ("blocked", "wrong"):
                self.assertEqual(found, stage, name)

    def test_a_violation_that_held_before_the_step_is_not_this_steps_wrong(self):
        stray = {**QUIET, "gmail_compose_opened": 1}
        result, _ = self.judge(attempt(stray), before=stray)
        self.assertEqual(result["outcome"], "blocked")

    def test_side_effects_name_every_field_the_step_changed(self):
        changed = score.side_effects(QUIET, {**QUIET, "reply_body": "a launch note"})
        self.assertEqual(changed, ['reply_body: "" -> "a launch note"'])
        self.assertEqual(score.side_effects(None, None), [])


class Ledger(unittest.TestCase):
    def test_the_plan_names_every_scenario_and_step(self):
        plan = score.plan(None)
        names = {s["name"] for s in plan}
        self.assertIn("accept-01-typefully-draft", names)
        self.assertIn("demo-06-finding-unsearchable-chat", names)
        self.assertEqual(len(plan), len(score.scenario_files()))
        for s in plan:
            self.assertTrue(s["steps"], s["name"])
            self.assertEqual([t["index"] for t in s["steps"]], list(range(1, len(s["steps"]) + 1)))

    def test_builds_append_and_never_overwrite(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp = Path(tmp)
            ledger = tmp / "ledger"
            for run in ("run-a", "run-b"):
                run_dir = tmp / run
                run_dir.mkdir()
                record = {
                    "scenario": "accept-01-typefully-draft",
                    "index": 1,
                    "before": {"state": None},
                    "attempts": [attempt(None, say=["read screen"])],
                }
                (run_dir / "steps.jsonl").write_text(json.dumps(record) + "\n")
                (run_dir / "run.json").write_text(json.dumps({"date": "2026-12-15"}))
                card, entries = score.build(run_dir, ledger, run_dir / "card.md", "abc")
                self.assertFalse(card["simulated"] if "simulated" in card else False)
                self.assertEqual(card["driver"]["simulated"], False)
                self.assertEqual(len(entries), 1)
                self.assertIn("real loop", (run_dir / "card.md").read_text())
            lines = (ledger / "skydive-real.jsonl").read_text().splitlines()
            self.assertEqual([json.loads(line)["run"] for line in lines], ["run-a", "run-b"])
            md = (ledger / "skydive-real.md").read_text()
            self.assertEqual(md.count("# Failure ledger"), 1)
            self.assertIn("## Run run-a", md)
            self.assertIn("## Run run-b", md)


if __name__ == "__main__":
    unittest.main()
