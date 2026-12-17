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
        self.assertEqual(answer("target", dict(state, reference="save"))["choice"], "none")
        self.assertEqual(answer("mode", {"words": "Write this example"})["choice"], "literal")
        with self.assertRaises(KeyError):
            answer("unexpected", {})

    def test_fixture_reads_what_the_person_meant_while_writing(self):
        # The fleet check's recogniser outputs and the requests it typed.
        base = dict(quoted=False, continues_sentence=False, name_like_first=False)
        for words, pause, named, want in [
            ("Go stop dictating.", 1.5, True, "finish"),
            ("Stapen!", 1.5, False, "stop"),
            ("Save it as heating.", 1.6, False, "request"),
            ("Open Files.", 1.6, False, "request"),
            ("I told him to stop dictating terms.", 0.4, False, "text"),
        ]:
            state = dict(base, words=words, pause_seconds=pause, name_like_first=named)
            with self.subTest(words=words):
                self.assertEqual(answer("writing", state)["choice"], want)
        opening = {"words": "I'm going to write a short note about the heating."}
        self.assertEqual(answer("passage", opening)["choice"], "intro")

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

    def test_fixture_answers_intent_as_the_in_tree_stand_in_does(self):
        # coordinator/desk/intent/fixture.rs: items carry their own `number`.
        windows = [
            {"number": 1, "title": "Browser", "focused": True},
            {"number": 2, "title": "Notes", "focused": False},
        ]
        apps = [{"number": 1, "name": "Terminal"}, {"number": 2, "name": "Calculator"}]
        save = [{"number": 1, "label": "Save draft"}, {"number": 2, "label": "Discard"}]
        cases = [
            ("intent", {"words": "open calculator", "plans": [{"number": 1}]}, "plan"),
            ("intent", {"words": "open calculator", "plans": []}, "none"),
            ("intent", {"words": "Click Save draft.", "candidates": save}, "activate"),
            ("intent", {"words": "Don't click Save draft.", "candidates": save}, "none"),
            ("intent", {"words": "Close it.", "candidates": save}, "close"),
            ("intent", {"words": "open calculator"}, "none"),
            ("then", {"words": "Save and close."}, "close"),
            ("then", {"words": "save it"}, "none"),
            ("limit", {"words": "stop before sending"}, "none"),
            ("secondary", {"words": "move login bug to done"}, "none"),
            ("window", {"words": "close the notes window", "windows": windows}, "2"),
            ("window", {"words": "close this window", "windows": windows}, "none"),
            ("app", {"words": "open the calculator", "apps": apps}, "2"),
            ("app", {"words": "open the calculator", "apps": apps[:1]}, "none"),
            ("target", {"words": "Click Save draft.", "candidates": save}, "1"),
            ("skill", {"words": "open the sidebar", "plans": [{"number": 1}]}, "1"),
            ("skill", {"words": "open the sidebar", "plans": []}, "none"),
        ]
        from fixture_jev import answers

        for key, state, expected in cases:
            with self.subTest(key=key, state=state):
                # Ghost asks these with `intent` in one request.
                row = answers(state, sorted({"intent", key}))[key]
                self.assertEqual(row["type"], "choice")
                self.assertEqual(row["choice"], expected)

    def test_fixture_picks_the_application_list_plan_by_purpose(self):
        from fixture_jev import answers

        plans = [
            {"number": 1, "skill": "open the application"},
            {"number": 2, "skill": "show the applications"},
            {"number": 3, "skill": "read the applications"},
        ]
        for words, expected in [
            ("Show me my applications.", "2"),
            ("What applications do I have?", "3"),
            ("Open files.", "1"),
        ]:
            state = {"words": words, "plans": plans, "catalog": True}
            with self.subTest(words=words):
                got = answers(state, ["intent", "skill"])
                self.assertEqual(got["intent"]["choice"], "plan")
                self.assertEqual(got["skill"]["choice"], expected)

    def test_fixture_knows_every_question_in_decide_questions_json(self):
        import json
        from pathlib import Path

        qpath = (
            Path(__file__).resolve().parents[3] / "crates/ghostd/src/desktop/decide/questions.json"
        )
        catalog = json.loads(qpath.read_text(encoding="utf-8"))
        words = "open the sidebar and switch to release notes"
        for key, spec in catalog.items():
            state = {
                "words": words,
                "reference": "Save draft",
                "candidates": [
                    {"number": 7, "label": "Save draft"},
                    {"number": 8, "label": "Release notes"},
                ],
                "windows": [{"title": "Notes", "focused": True}],
                "apps": [{"name": "Calculator"}],
                "plans": [{"skill": "open_sidebar", "slots": {"t": "sidebar"}}],
                "options": (
                    [["open the sidebar", "switch to release notes"]]
                    if key == "partition"
                    else [
                        {
                            "skill": "open_sidebar",
                            "operation": "activate",
                            "slots": {"t": "sidebar"},
                        }
                    ]
                ),
            }
            with self.subTest(key=key):
                row = answer(key, state)
                self.assertEqual(row["type"], spec["type"])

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

    def test_dictation_is_judged_only_at_stop_dictating(self):
        def lab(*events):
            return {"threads": list(events)}

        text_ev = dict(
            kind="text",
            thread="login",
            text="Ghost types every word I say. Then I send it.",
        )
        sent = dict(kind="send", thread="login", key="k", duplicate=False, text="")
        # Mid-dictation endpoints must see NO text insert and NO command/send.
        for step_name in ("dictate", "dictate_more"):
            self.assertTrue(matches(step_name, lab(), [], [], True, 1280), step_name)
            self.assertFalse(matches(step_name, lab(text_ev), [], [], True, 1280), step_name)
            self.assertFalse(matches(step_name, lab(sent), [], [], True, 1280), step_name)
        self.assertTrue(matches("write", {"drafts": []}, [], [], True, 1280))
        self.assertFalse(matches("write", {"drafts": [["text", "early"]]}, [], [], True, 1280))
        self.assertTrue(
            matches(
                "write_done",
                {"drafts": [["text", "I'm trying this by voice."]]},
                [],
                [],
                True,
                1280,
            )
        )
        # Finish endpoint requires exactly one insert matching DICTATION_EXPECTED_TEXT and no send.
        for events, expected in [
            (lab(text_ev), True),
            (lab(text_ev, text_ev), False),
            (lab(dict(text_ev, text="Ghost types every word I say.")), False),
            (lab(dict(text_ev, text="Ghost types every word I say.\nThen I send it.")), False),
            (lab(text_ev, sent), False),
        ]:
            with self.subTest(events=events):
                self.assertEqual(matches("dictate_done", events, [], [], True, 1280), expected)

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

    def test_verify_script_checks_session_abi_and_fd84_for_abi_2(self):
        from pathlib import Path

        src = (Path(__file__).resolve().parent / "verify").read_text(encoding="utf-8")
        self.assertIn("ghostd desktop-session-abi", src)
        self.assertIn('if [ "$abi" -ge 2 ]', src)
        self.assertIn('/proc/"$daemon"/fd/84', src)

    def test_a_request_passes_only_when_every_step_passes(self):
        from report import request_of, requests_passed

        self.assertEqual(request_of("dictate_more"), "dictate")
        everything = dict.fromkeys(PLAN, True)
        self.assertEqual(requests_passed(everything), (10, 10))
        self.assertEqual(requests_passed({**everything, "write_done": False}), (9, 10))
        # An earlier round recorded `write` alone; it is judged on that.
        self.assertEqual(requests_passed({"write": True, "save": False}), (1, 10))

    def test_real_install_checks_read_the_effect_in_the_vm(self):
        from drive import REAL, REAL_EXPECTED, real_matches

        self.assertEqual(set(REAL), set(REAL_EXPECTED))
        procs = dict.fromkeys(
            ("gnome-calculator", "gnome-text-editor", "foot", "nautilus", "firefox"), 0
        )

        def world(**kw):
            return dict(
                dict(procs=procs, windows={}, texts={}, hello=False, files=[], sites=[]), **kw
            )

        start = world()
        ozone = [
            "/opt/google/chrome/chrome",
            "--ozone-platform=wayland",
            "--enable-wayland-ime",
            "--wayland-text-input-version=3",
            "--no-first-run",
            "https://search.test/?q=new+shoes",
        ]
        editor = world(windows={"TextEditor": 1})
        done = [["type", "", "done", "receipt", 5]]
        for name, journal, now, before, shown, expected in [
            ("real_editor", [], editor, start, None, True),
            ("real_editor", [], start, start, None, False),
            # A process without a window is not an open editor.
            (
                "real_editor",
                [],
                world(procs=dict(procs, **{"gnome-text-editor": 1})),
                start,
                None,
                False,
            ),
            ("real_files", [], world(windows={"Nautilus": 1}), start, None, True),
            ("real_line", [], editor, editor, None, True),
            ("real_line", [], world(texts={"notes": "x"}), editor, None, False),
            ("real_line_done", done, editor, editor, None, True),
            ("real_line_done", [], editor, editor, None, False),
            ("real_save_as", [], world(texts={"notes": "Ghost was here."}), start, None, True),
            ("real_save_as", [], world(texts={"other": "Ghost was here."}), start, None, False),
            ("real_close_it", [], start, editor, None, True),
            ("real_run", [], world(hello=True), start, None, True),
            ("real_run", [], world(hello=True), world(hello=True), None, False),
            ("real_save_close", [], world(texts={"x.txt": "A second note."}), editor, None, True),
            ("real_save_close", [], world(texts={"x.txt": "A second note."}), start, None, False),
            (
                "real_search",
                [],
                world(sites=["search.test /?q=new+shoes"], chrome=[ozone]),
                start,
                None,
                True,
            ),
            # Served, but by a browser started without the session's switches.
            (
                "real_search",
                [],
                world(sites=["search.test /?q=new+shoes"], chrome=[["chrome", "--no-first-run"]]),
                start,
                None,
                False,
            ),
            ("real_search", [], world(sites=["search.test /?q=new+shoes"]), start, None, False),
            (
                "real_search",
                [],
                world(sites=["shoeshop.test /"], chrome=[ozone]),
                start,
                None,
                False,
            ),
            (
                "real_search",
                [],
                world(sites=["search.test /?q=new+shoes"], chrome=[ozone]),
                world(chrome_profile=True),
                None,
                False,
            ),
            ("real_site", [], world(sites=["shoeshop.test /"]), start, None, True),
            ("real_site_domain", [], world(sites=["shoeshop.test /"]), start, None, True),
            ("real_editor_again", [], editor, editor, None, True),
            ("real_editor_again", [], start, start, None, False),
            ("real_apps_show", [], start, start, (0, 0, 640, 480), True),
            ("real_apps_show", [], start, start, (1200, 0, 1230, 30), False),
            ("real_apps_ask", [], start, start, None, False),
        ]:
            with self.subTest(name=name, now=now, shown=shown):
                self.assertEqual(real_matches(name, journal, True, now, before, shown), expected)

    def test_cycle_5_checks_read_frames_and_the_session(self):
        from drive import real_matches

        def world(**kw):
            return dict(dict(procs={"gnome-calculator": 0, "foot": 0}, texts={}, windows={}), **kw)

        start = world()
        typed = "Notes\nThe heating works again and the plumber came on Tuesday.\n"
        twice = typed + "the plumber came on Tuesday"
        ordinary = "INFO session 0f start (desk)"
        for name, now, shown, lines, seen, expected in [
            ("real_draft_words", start, None, (), typed, True),
            ("real_draft_words", start, None, (), twice, False),
            ("real_draft_words", start, None, (), "Notes", False),
            ("real_replace", start, None, (), "Meet Alex at noon to review the checklist.", True),
            ("real_replace", start, None, (), "Meet Alex at noon", False),
            ("real_draft_save", world(texts={"heating": typed}), None, (), None, True),
            ("real_draft_save", world(texts={"heating": twice}), None, (), None, False),
            ("real_stop", start, (0, 0, 90, 30), (), "Stopped", True),
            ("real_stop", start, (0, 0, 90, 30), (), "Stop", False),
            ("real_unknown", start, (0, 0, 300, 80), (), "I didn't understand", True),
            # The panel's clock ticking over is not something shown.
            ("real_unknown", start, (1200, 0, 1240, 20), (), "10:42", False),
            ("real_unknown", start, None, (), None, False),
            ("real_hey", start, None, ['INFO wake phrase: "hey ghost"'], None, True),
            ("real_hey", start, None, [ordinary], None, False),
            ("real_calculator_again", world(procs={"gnome-calculator": 1}), None, (), None, True),
            ("real_terminal_open", world(procs={"foot": 1}), None, (), None, True),
            ("real_terminal_open", start, None, (), None, False),
        ]:
            with self.subTest(name=name, seen=seen, lines=lines):
                self.assertEqual(
                    real_matches(name, [], True, now, start, shown, lines, seen), expected
                )

    def test_the_calculator_is_the_packages_own(self):
        procs = dict.fromkeys(("gnome-calculator",), 0)
        start = dict(procs=procs)
        now = dict(procs={"gnome-calculator": 1})
        self.assertTrue(matches("calculator", {}, [], [], True, 1280, world=now, start=start))
        self.assertFalse(matches("calculator", {}, [], [], True, 1280, world=start, start=start))

    def test_wake_is_desktop_mode_not_an_ordinary_session(self):
        heard = 'INFO wake phrase: "ghost"'
        ordinary = "INFO session 0f start (desk)"
        for lines, expected in [([heard], True), ([heard, ordinary], False), ([], False)]:
            with self.subTest(lines=lines):
                self.assertEqual(matches("wake", {}, [], lines, False, 1280), expected)
