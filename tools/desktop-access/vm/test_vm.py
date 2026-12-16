import unittest

from drive import EXPECTED, PLAN, matches
from fixture_jev import answer


class VoiceChecks(unittest.TestCase):
    def test_no_empty_success(self):
        self.assertEqual(PLAN.keys(), EXPECTED.keys())
        for name in PLAN:
            with self.subTest(name=name):
                self.assertFalse(matches(name, {}, [], [], False, 1280))

    def test_receipt_must_match_one_send(self):
        event = dict(thread="login", key="login:5")
        send = dict(
            event,
            kind="send",
            duplicate=False,
            text="Ghost types every word I say. Then I send it.",
        )
        receipt = dict(event, kind="receipt")
        for events, expected in [
            ([send, receipt], True),
            ([send, send, receipt], False),
            ([send, receipt, receipt], False),
            ([send, dict(receipt, key="different")], False),
            ([send, dict(receipt, thread="notes")], False),
            ([dict(send, text=""), receipt], False),
        ]:
            with self.subTest(events=events):
                self.assertEqual(matches("send", {"threads": events}, [], [], True, 1280), expected)

    def test_fixture_chooses_exact_label(self):
        state = {"reference": "save draft", "candidates": [{"number": 7, "label": "Save draft"}]}
        self.assertEqual(answer("target", state)["choice"], "7")
        self.assertEqual(answer("target", dict(state, reference="save"))["choice"], "0")
        self.assertEqual(answer("mode", {"words": "Write this example"})["choice"], "literal")
        with self.assertRaises(KeyError):
            answer("unexpected", {})

    def test_blocked_report_retains_failures_without_credentials(self):
        from pathlib import Path
        from tempfile import TemporaryDirectory

        from report import publish

        with TemporaryDirectory() as work:
            root = Path(work)
            raw = root / "run"
            raw.mkdir()
            (raw / "stages").write_text("reset pass\nconfigure fail\n")
            (raw / "configure.log").write_text("private-placeholder\nYour keyring is locked\n")
            self.assertEqual(publish(raw, "live", root / "reports"), 1)
            public = root / "reports/run"
            diagnostics = (public / "session.txt").read_text()
            self.assertNotIn("private-placeholder", diagnostics)
            self.assertIn("Your keyring is locked", diagnostics)
            self.assertEqual((public / "README.md").read_text().count("| blocked |"), len(PLAN))
            with self.assertRaises(FileExistsError):
                publish(raw, "live", root / "reports")

    def test_lost_worker_is_an_action_failure(self):
        from report import describe

        row = dict(name="sidebar", events={}, journal=[], attached=False)
        self.assertEqual(describe(row)[0], "acting")
