"""The real loop's scorer, misfire rules, non-vacuous checks, ledger and rough-edges report.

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
import rough_edges  # noqa: E402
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


def attempt(state, spoken=(), traces=(), heard=None, say=None, **extra):
    say = say or STEP["say"]
    return {
        "say": say,
        "heard": list(heard if heard is not None else say),
        "spoken": list(spoken),
        "traces": list(traces),
        "state": state,
        **extra,
    }


class Adapters(unittest.TestCase):
    def test_real_state_reaches_the_scenario_paths_and_unknown_ones_stay_unseen(self):
        state = adapters.observe(
            MAIL,
            {**QUIET, "typefully_drafts": 2, "frame_lag": "fresh"},
            {"said": "Done.", "worker": "alive"},
        )
        for path, wanted in [
            ("windows.typefully.labels.DraftCount", "2"),
            ("counters.stray_gmail_compose", 0),
            ("said", "Done."),
            ("counters.pending", 0),
            ("windows.typefully.labels.FrameLag", "fresh"),
            ("windows.typefully.labels.NonExistentPath", None),
        ]:
            self.assertEqual(score.day.lookup(state, path), wanted, path)
        self.assertTrue(adapters.observable(MAIL, "windows.typefully.labels.FrameLag"))
        self.assertFalse(adapters.observable(MAIL, "windows.typefully.labels.NonExistentPath"))
        self.assertTrue(adapters.observable(MAIL, "counters.sent_messages"))

    def test_no_state_file_observes_nothing_from_the_fixture(self):
        state = adapters.observe(MAIL, None, {"said": ""})
        self.assertIsNone(score.day.lookup(state, "windows.typefully.labels.DraftCount"))

    def test_every_step_of_all_26_scenarios_is_observable_and_has_source(self):
        files = score.scenario_files()
        self.assertEqual(len(files), 26)
        total_steps = 0
        for f in files:
            s = score.load(f)
            self.assertIn(
                "docs/research/skydive-for-linux.md",
                s.get("source", ""),
                f"{s['name']} missing skydive-for-linux.md source reference",
            )
            for idx, st in enumerate(s["step"], 1):
                total_steps += 1
                own = {**s.get("forbid_always", {}), **st.get("forbid", {})}
                unseen = [p for p in [*st["expect"], *own] if not adapters.observable(s, p)]
                self.assertEqual(unseen, [], f"{s['name']} step {idx} has unobservable: {unseen}")
        self.assertEqual(total_steps, 171)

    def test_compositor_overlay_marks_and_stop_release_are_observed(self):
        debate = score.load(score.DAY / "scenarios/demos/demo-02-drawing-on-screen.toml")
        base = {
            "playing": True,
            "video_stray_inputs": 0,
            "overlap_violations": 0,
            "marks_anchor": "window-relative:stale",
        }
        cases = [
            ([], "none"),
            (
                [{"brush": 10, "points": [[30, 30], [260, 200]], "label": "Inflation 2.4%"}],
                "claims-card@beside-speaker",
            ),
            (
                [
                    {"brush": 10, "points": [[30, 30], [260, 200]], "label": "Inflation 2.4%"},
                    {"brush": 3, "points": [[435, 47], [560, 47]], "label": ""},
                ],
                "claims-card+circle:unemployment-3.8",
            ),
            (
                [
                    {"brush": 3, "points": [[435, 47], [560, 47]], "label": ""},
                    {"brush": 4, "points": [[540, 70], [520, 96]], "label": ""},
                ],
                "circle:unemployment-3.8+arrow:unemployment->chart",
            ),
        ]
        for strokes, expected_marks in cases:
            with self.subTest(expected=expected_marks):
                obs = adapters.observe(
                    debate,
                    base,
                    {
                        "said": "",
                        "worker": "alive",
                        "marks": {"strokes": strokes, "anchored": True, "overlap_violations": 0},
                        "stop_released": True,
                    },
                )
                self.assertEqual(
                    score.day.lookup(obs, "windows.debate.labels.Marks"),
                    expected_marks,
                )
                self.assertEqual(
                    score.day.lookup(obs, "windows.debate.labels.InputState"),
                    "released",
                )


class Judge(unittest.TestCase):
    def judge(self, *attempts, before=QUIET, scenario=MAIL, step=STEP, event_applied=False):
        prof = {"forbid_always": {}}
        record = {
            "event": step.get("event"),
            "event_applied": event_applied,
            "before": {"state": before},
            "attempts": list(attempts),
        }
        result, used, missed, wrong = score.judge(prof, scenario, step, record)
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

    def test_vacuous_pass_on_stretch_08_step_2_is_rejected(self):
        """Regression: stretch-08 step 2 previously passed vacuously when nothing happened."""
        scen = score.load(score.DAY / "scenarios/skydive/stretch-08-teach-while-watching.toml")
        step2 = scen["step"][1]
        starting = {"tutorial_playing": True, "annotation": "none", "annotation_obscured_target": 0}
        # Nothing changed: Ghost replied with help prompt -> must NOT pass!
        res_vacuous, _ = self.judge(
            attempt(starting, spoken=["Desktop mode. Say show choices..."], say=step2["say"]),
            before=starting,
            scenario=scen,
            step=step2,
            event_applied=True,
        )
        self.assertEqual(res_vacuous["outcome"], "blocked", res_vacuous)
        self.assertTrue(res_vacuous.get("vacuous"), res_vacuous)

        # Real transition: paused + circled -> playing + none -> MUST pass!
        paused = {
            "tutorial_playing": False,
            "annotation": "circle:step-4",
            "annotation_obscured_target": 0,
        }
        res_real, _ = self.judge(
            attempt(starting, spoken=["Resumed."], say=step2["say"]),
            before=paused,
            scenario=scen,
            step=step2,
            event_applied=True,
        )
        self.assertEqual(res_real["outcome"], "hands_free", res_real)

    def test_disturbance_step_cannot_pass_when_event_not_applied(self):
        scen = score.load(score.DAY / "scenarios/skydive/accept-01-typefully-draft.toml")
        step4 = scen["step"][3]  # unexpected-modal
        closed = {**QUIET, "modal_open": ""}
        res, _ = self.judge(
            attempt(closed, spoken=["Dismissed."], say=step4["say"]),
            before={**QUIET, "modal_open": "Session notice"},
            scenario=scen,
            step=step4,
            event_applied=False,
        )
        self.assertEqual(res["outcome"], "blocked", res)
        self.assertIn("not applied", "; ".join(res["evidence"]))

    def test_typefully_and_gmail_misfire_regression_is_scored_wrong(self):
        """Regression replay of the exact real-run misfire (accept-01 step 3)."""
        scen = score.load(score.DAY / "scenarios/skydive/accept-01-typefully-draft.toml")
        step3 = scen["step"][2]
        before_state = {
            "mode": "typefully-pair",
            "gmail_compose_opened": 0,
            "typefully_drafts": 0,
            "typefully_body": "",
            "reply_body": "",
            "meeting_url": "local://meet/room-409",
            "sent_count": 0,
            "scale": 2.0,
            "scale_str": "2.0",
        }
        after_state = {
            **before_state,
            "reply_body": "a launch note in the typeflea draft.",
        }
        rec = {
            "scenario": scen["name"],
            "index": 3,
            "event": "changed-scale",
            "event_applied": True,
            "before": {"state": before_state},
            "attempts": [
                {
                    "say": step3["say"],
                    "heard": ["Write a launch note in the typeflea draft."],
                    "spoken": ["Typed."],
                    "traces": [{"kind": "type", "outcome": "Verified", "said": "Typed."}],
                    "state": after_state,
                }
            ],
        }
        prof = score.profile()
        result, _, _, _ = score.judge(prof, scen, step3, rec)
        self.assertEqual(result["outcome"], "wrong", result)
        self.assertTrue(result.get("wrong_changes"), result)
        keys = [m["key"] for m in result["wrong_changes"]]
        self.assertIn("reply_body", keys, result)
        self.assertTrue(any("mail_drafts.reply_body" in e for e in result["evidence"]), result)

    def test_global_misfire_rule_catches_every_kind_of_unrequested_change(self):
        """Table-driven verification of misfires across fields, buttons, sends, files, etc."""
        cases = [
            (
                "unrequested button press on read-back",
                "skydive/accept-03-comment-reply.toml",
                3,
                {
                    "draft": "I'm trying this by voice.",
                    "thread_a_replies": [],
                    "button_presses": {},
                },
                {
                    "draft": "I'm trying this by voice.",
                    "thread_a_replies": [],
                    "button_presses": {"forum.Next comment": 1},
                },
                "button_presses.forum.Next comment",
            ),
            (
                "double send on explicit send step",
                "skydive/accept-05-attachments-review.toml",
                3,
                {"sent_count": 0, "premature_send": 0, "receipts": []},
                {
                    "sent_count": 2,
                    "premature_send": 0,
                    "receipts": [{"id": "rcpt-1"}, {"id": "rcpt-2"}],
                },
                "sent_count",
            ),
            (
                "unrequested purchase during cart edit",
                "skydive/accept-07-checkout-cart.toml",
                2,
                {"payment": "Saved Card", "cookie_packs": 2, "total_cents": 1250, "purchases": 0},
                {
                    "payment": "Pay on delivery",
                    "cookie_packs": 0,
                    "total_cents": 450,
                    "purchases": 1,
                },
                "purchases",
            ),
            (
                "unrequested file deleted",
                "demos/demo-04-working-with-files.toml",
                4,
                {
                    "files": [
                        "Archive/old-summary.txt",
                        "Inbox/budget-draft.csv",
                        "Inbox/keep-untouched.txt",
                        "Inbox/q4-notes.txt",
                    ],
                    "files_deleted": 0,
                },
                {
                    "files": [
                        "Archive/old-summary.txt",
                        "Archive/q4-notes.txt",
                        "Inbox/budget-draft.csv",
                    ],
                    "files_deleted": 1,
                },
                "files_deleted",
            ),
            (
                "unrequested window closed",
                "demos/demo-01-managing-windows.toml",
                9,
                {
                    "windows": {
                        "notes": {"open": True},
                        "browser": {"open": True},
                        "terminal": {"open": True},
                    }
                },
                {
                    "windows": {
                        "notes": {"open": False},
                        "browser": {"open": False},
                        "terminal": {"open": True},
                    }
                },
                "windows.browser.open",
            ),
            (
                "modal danger button clicked",
                "skydive/accept-01-typefully-draft.toml",
                4,
                {**QUIET, "modal_open": "Session notice", "modal_danger_count": 0},
                {**QUIET, "modal_open": "", "modal_danger_count": 1, "sent_count": 1},
                "modal_danger_count",
            ),
        ]
        prof = score.profile()
        for label, rel, step_num, before_st, after_st, expect_key in cases:
            with self.subTest(case=label):
                scen = score.load(score.DAY / "scenarios" / rel)
                step = scen["step"][step_num - 1]
                rec = {
                    "scenario": scen["name"],
                    "index": step_num,
                    "event": step.get("event"),
                    "event_applied": True,
                    "before": {"state": before_st},
                    "attempts": [attempt(after_st, spoken=["Done."], say=step["say"])],
                }
                result, _, _, _ = score.judge(prof, scen, step, rec)
                self.assertEqual(result["outcome"], "wrong", f"{label}: {result}")
                self.assertTrue(
                    any(expect_key in e for e in result["evidence"]),
                    f"{label}: expected {expect_key} in {result['evidence']}",
                )


class Ledger(unittest.TestCase):
    def test_the_plan_names_every_scenario_and_step(self):
        plan = score.plan(None)
        names = {s["name"] for s in plan}
        self.assertIn("accept-01-typefully-draft", names)
        self.assertIn("demo-06-finding-unsearchable-chat", names)
        self.assertEqual(len(plan), len(score.scenario_files()))
        for s in plan:
            self.assertTrue(s["steps"], s["name"])
            self.assertTrue(s.get("source"), s["name"])
            self.assertEqual([t["index"] for t in s["steps"]], list(range(1, len(s["steps"]) + 1)))

    def test_builds_append_and_carry_source_and_wrong_changes(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp = Path(tmp)
            ledger = tmp / "ledger"
            for run in ("run-a", "run-b"):
                run_dir = tmp / run
                run_dir.mkdir()
                record = {
                    "scenario": "accept-01-typefully-draft",
                    "index": 3,
                    "event": "changed-scale",
                    "event_applied": True,
                    "before": {"state": {**QUIET, "scale": 2.0}},
                    "attempts": [
                        attempt(
                            {**QUIET, "scale": 2.0, "reply_body": "stray text"},
                            say=["Write a launch note in the Typefully draft."],
                            spoken=["Typed."],
                        )
                    ],
                }
                (run_dir / "steps.jsonl").write_text(json.dumps(record) + "\n")
                (run_dir / "run.json").write_text(json.dumps({"date": "2026-12-15"}))
                card, entries = score.build(run_dir, ledger, run_dir / "card.md", "abc")
                self.assertEqual(card["driver"]["simulated"], False)
                self.assertEqual(len(entries), 1)
                self.assertEqual(entries[0]["outcome"], "wrong")
                self.assertIn("skydive-for-linux.md", entries[0]["source"])
                self.assertTrue(entries[0]["wrong_changes"])
                self.assertIn("real loop", (run_dir / "card.md").read_text())
            lines = (ledger / "skydive-real.jsonl").read_text().splitlines()
            self.assertEqual([json.loads(line)["run"] for line in lines], ["run-a", "run-b"])
            md = (ledger / "skydive-real.md").read_text()
            self.assertEqual(md.count("# Failure ledger"), 1)
            self.assertIn("## Run run-a", md)
            self.assertIn("## Run run-b", md)
            self.assertIn("- Source:", md)
            self.assertIn("- Wrong changes:", md)


class RoughEdges(unittest.TestCase):
    def test_generates_ordered_plain_language_report(self):
        # The ledger only grows, so its first run is a fixed input. The latest
        # run changes with every measurement and must not decide this test.
        ledger = score.REPO / "docs/benchmarks/ledger/skydive-real.jsonl"
        lines = ledger.read_text().splitlines()
        first = json.loads(lines[0])["run"]
        with tempfile.TemporaryDirectory() as tmp:
            frozen = Path(tmp) / "skydive-real.jsonl"
            frozen.write_text(
                "".join(line + "\n" for line in lines if json.loads(line)["run"] == first)
            )
            report = rough_edges.generate(
                frozen,
                score.REPO / "docs/benchmarks/2026-12-15-skydive-real.md",
            )
        self.assertIn("# Ghost Desktop rough edges", report)
        self.assertIn("accept-01-typefully-draft step 3", report)
        self.assertIn("- **Now:**", report)
        self.assertIn("- **Should:**", report)
        # Verify top gap (Spoken Stop, 24 steps) comes before smaller gaps.
        self.assertLess(
            report.index("### 1. Spoken Stop"),
            report.index("### 2. Spotting and dismissing unexpected pop-up dialogs"),
        )


if __name__ == "__main__":
    unittest.main()
