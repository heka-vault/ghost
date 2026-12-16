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

    def test_fixture_accepts_only_faithful_proposals(self):
        words = "open the sidebar and switch to release notes"
        for key, state, expected in [
            ("partition", {"words": words, "parts": ["open the sidebar", "switch"]}, "match"),
            ("partition", {"words": words, "parts": ["switch", "open the sidebar"]}, "none"),
            ("partition", {"words": words, "parts": ["close the sidebar"]}, "none"),
            ("slots", {"words": words, "slots": {"thread": "release notes"}}, "match"),
            ("slots", {"words": words, "slots": {}}, "match"),
            ("slots", {"words": words, "slots": {"thread": "launch notes"}}, "none"),
            ("skill", {"words": words, "skill": "sidebar"}, "match"),
            ("family", {"words": words, "operation": "activate"}, "activate"),
            ("family", {"words": words}, "none"),
        ]:
            with self.subTest(key=key, state=state):
                self.assertEqual(answer(key, state)["choice"], expected)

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

    def test_ghosts_words_name_the_failed_stage(self):
        from report import describe

        base = dict(name="save", events={}, journal=[], attached=True)
        for said, attached, journal, stage in [
            ("Did you mean to click or open?", True, [], "understanding"),
            ("Desktop mode. Say show choices or list windows.", True, [], "understanding"),
            ("I don't see saved draft.", True, [], "seeing"),
            ("I can't see the screen right now.", False, [], "seeing"),
            ("I couldn't do that.", True, [], "acting"),
            ("", True, [], "hearing"),
            ("", True, [["click", "save draft", "not_found", "unverified", 9]], "seeing"),
            ("", True, [["click", "save draft", "refused", "unverified", 9]], "acting"),
            ("Clicked.", True, [["click", "save draft", "done", "effect", 9]], "verifying"),
        ]:
            row = dict(base, said=[dict(at=1, text=said)], attached=attached, journal=journal)
            with self.subTest(said=said, journal=journal):
                self.assertEqual(describe(row)[0], stage)
        self.assertEqual(describe(dict(base, error="ssh timed out"))[0], "rig")

    def test_listening_windows_and_spans(self):
        from listen import QUIET_GAP, RATE, spans, windows

        rows = [dict(name="a", played=1.0), dict(name="b"), dict(name="c", played=4.5)]
        lengths = {"a": 0.5, "c": 1.0}
        self.assertEqual(
            windows(rows, 8 * RATE, lengths),
            {"a": (int(1.5 * RATE), int(5.5 * RATE)), "c": (int(5.5 * RATE), 8 * RATE)},
        )
        speech, gap, click = [True] * 10, [False] * (QUIET_GAP - 1), [True] * 3
        self.assertEqual(spans(speech + gap + speech), [(0, 10 + QUIET_GAP - 1 + 10)])
        self.assertEqual(spans(speech + [False] * QUIET_GAP + click), [(0, 10)])

    def test_last_result_comes_from_the_same_mode(self):
        from pathlib import Path
        from tempfile import TemporaryDirectory

        from report import previous

        with TemporaryDirectory() as work:
            reports = Path(work)
            for name, passed in [("1-offline", True), ("2-live", False), ("3-offline", None)]:
                (reports / name).mkdir()
                if passed is not None:
                    (reports / name / "wake.json").write_text(
                        f'{{"passed": {str(passed).lower()}}}'
                    )
            self.assertEqual(
                previous(reports, "4-offline", "offline"), ("1-offline", {"wake": True})
            )
            self.assertEqual(previous(reports, "4-live", "live"), ("2-live", {"wake": False}))
            self.assertEqual(previous(reports, "1-offline", "offline"), (None, {}))

    def test_guest_apt_waits_for_unattended_upgrades(self):
        # A fresh guest runs unattended-upgrades at boot; an apt call that
        # does not wait for its lock fails the run for the rig's reason.
        import re
        from pathlib import Path

        here = Path(__file__).parent
        for script in ("vm", "install", "fixtures"):
            for call in re.findall(r"apt-get [^&'\n]*", (here / script).read_text()):
                with self.subTest(script=script, call=call):
                    self.assertIn("DPkg::Lock::Timeout=", call)

    def test_dictation_is_judged_as_the_repository_judges_it(self):
        def lab(text, *more):
            return {"threads": [dict(kind="text", thread="login", text=text), *more]}

        sent = dict(kind="send", thread="login", key="k", duplicate=False, text="")
        for events, expected in [
            (lab("Ghost types every word I say. Then I send it."), True),
            (lab("Ghost types every word I say, then I send it"), True),
            (lab("Ghost types every word I say."), False),
            (lab("Ghost types every word I say.\nThen I send it."), False),
            (lab("Ghost types every word I say. Then I send it.", sent), False),
        ]:
            with self.subTest(events=events):
                self.assertEqual(matches("dictate", events, [], [], True, 1280), expected)

    def test_quiet_means_no_sample_over_the_peak(self):
        import array

        from drive import QUIET_PEAK, silent

        self.assertTrue(silent(b""))
        self.assertTrue(silent(array.array("h", [0, QUIET_PEAK - 1, -QUIET_PEAK + 1]).tobytes()))
        self.assertFalse(silent(array.array("h", [0, -QUIET_PEAK, 0]).tobytes()))

    def test_changed_region_is_the_union(self):
        from drive import changed

        self.assertIsNone(changed([None, None]))
        self.assertEqual(changed([(10, 20, 30, 40), None, (5, 25, 12, 60)]), [5, 20, 30, 60])

    def test_lost_worker_is_an_action_failure(self):
        from report import describe

        row = dict(name="sidebar", events={}, journal=[], attached=False)
        self.assertEqual(describe(row)[0], "acting")
