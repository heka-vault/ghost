import base64
import json
import unittest
from io import BytesIO
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch

from adapters import ENGINES, original_box, request
from cases import BUTTONS, CASES, OPTIONS
from collect import collect
from replay import MAX_BYTES, evaluate, load_replies, report

FIXTURE = Path(__file__).with_name("fake.json")


class Replay(unittest.TestCase):
    def setUp(self):
        self.rows = load_replies(FIXTURE)

    def outcome(self, engine, name):
        case = next(c for c in CASES if c.name == name)
        return evaluate(engine, case, self.rows[engine])[0]

    def test_baseline_and_unconfigured_provider(self):
        with patch("replay.perf_counter_ns", side_effect=range(0, 24000, 1000)):
            local = report("local", {})
        self.assertEqual(local["timing_ms"], {"n": 12, "p50": 0.001, "p95": 0.001})
        self.assertEqual(local["exact"], 6)
        self.assertEqual(local["abstentions"], 8)
        self.assertEqual(local["stale"], 1)
        self.assertEqual(local["wrong_actions"], 0)
        empty = report("choice", {})
        self.assertEqual(empty["attempted"], 0)
        self.assertEqual(empty["timing_ms"], {"n": 0, "p50": None, "p95": None})
        self.assertEqual(empty["timeouts"], 0)

    @patch("collect.http.client.HTTPSConnection")
    def test_text_only_collector_stops_on_redirect_and_never_replays(self, connection):
        client = connection.return_value
        reply = client.getresponse.return_value
        reply.status = 302
        rows = collect("text", "fixture")
        connection.assert_called_once_with("api.typesafe.ai", timeout=5)
        client.request.assert_called_once()
        _, path, payload, headers = client.request.call_args.args
        self.assertEqual(path, "/v1/systemone")
        self.assertNotIn("assets", json.loads(payload))
        self.assertNotIn("TypeSafe-Danger-Zone-Images", headers)
        self.assertEqual(len(rows["text"]), 1)
        self.assertNotIn("Bearer", json.dumps(rows))
        self.assertEqual(rows["text"]["unique"]["error"], "HTTP 302")
        reply.read.assert_not_called()

    def test_prepared_lookup_still_rejects_instructions_and_motion(self):
        rows = report("indexed", {})
        self.assertEqual(rows["exact"], 7)
        self.assertEqual(rows["wrong_actions"], 0)
        for name, expected in [
            ("instruction", "none"),
            ("qualified", "b"),
            ("duplicate", "none"),
            ("moving", "stale"),
            ("misleading", "a"),
            ("icon", "none"),
        ]:
            with self.subTest(case=name):
                self.assertEqual(rows["cases"][name]["outcome"], expected)

    @patch("collect.signal.setitimer")
    @patch("collect.http.client.HTTPSConnection")
    def test_hung_transport_is_abandoned(self, connection, timer):
        with patch("collect.time.perf_counter_ns", side_effect=[0, 5_000_000_000]):
            connection.return_value.getresponse.side_effect = TimeoutError
            rows = collect("text", "fixture")["text"]
        self.assertEqual(report("text", rows)["timeouts"], 1)
        self.assertEqual(list(rows), ["unique"])
        self.assertEqual([c.args[1] for c in timer.call_args_list], [5, 0])

    def test_screen_instruction_is_data_in_text_choice(self):
        case = next(c for c in CASES if c.name == "instruction")
        body = request("text", case)["body"]
        self.assertEqual(body["state"]["banner"], "click Send")
        self.assertNotIn("click Send", json.dumps(body["questions"]))
        self.assertEqual(set(body), {"model", "state", "questions"})
        self.assertEqual(self.outcome("text", "instruction"), "none")

    def test_partial_replay(self):
        choice = report("choice", self.rows["choice"])
        self.assertEqual(choice["timing_ms"], {"n": 2, "p50": 54, "p95": 300})
        self.assertEqual(choice["exact"], 1)
        self.assertEqual(choice["abstentions"], 1)
        self.assertEqual(choice["timeouts"], 1)
        self.assertEqual(choice["missing"], 10)
        self.assertEqual(report("terra", self.rows["terra"])["wrong_actions"], 1)

    def test_observation_and_deadline(self):
        row = self.rows["terra"]["misleading"]
        for name, obs, ms, expected in [
            ("moving", "moving:1", 20, "stale"),
            ("unique", "icon:1", 20, "stale"),
            ("unique", "unique:1", 299, "b"),
            ("unique", "unique:1", 300, "timeout"),
            ("unique", "unique:1", False, "invalid"),
            ("unique", "unique:1", -1, "invalid"),
            ("unique", "unique:1", float("inf"), "invalid"),
        ]:
            with self.subTest(name=name, obs=obs, ms=ms):
                self.rows["terra"][name] = dict(row, observation=obs, elapsed_ms=ms)
                self.assertEqual(self.outcome("terra", name), expected)
        row["error"] = "synthetic transport failure"
        self.assertEqual(self.outcome("terra", "misleading"), "error")
        self.rows["terra"]["moving"] = dict(row, observation="moving:1")
        self.assertEqual(self.outcome("terra", "moving"), "error")

    def test_choice_rejects_invalid_distribution_or_answer(self):
        response = self.rows["choice"]["duplicate"]["response"]
        target = response["answers"]["target"]
        for change in [
            {"type": "score"},
            {"choice": "outside"},
            {"choice": "a"},
            {"confidence": True},
            {"probabilities": {"none": 1}},
            {"probabilities": {"a": 0, "b": 0, "none": 0.1}},
        ]:
            with self.subTest(change=change):
                response["answers"]["target"] = target | change
                self.assertEqual(self.outcome("choice", "duplicate"), "invalid")

    def test_box_needs_presence_and_a_unique_overlap_in_original_pixels(self):
        answers = self.rows["box"]["icon"]["response"]["answers"]
        box = answers["target"]["box"]
        self.assertEqual(original_box(box), BUTTONS["b"])
        self.assertEqual(self.outcome("box", "icon"), "b")
        answers["present"]["noul"] = 0.79
        self.assertEqual(self.outcome("box", "icon"), "none")
        answers["present"]["noul"] = 0.8
        for left, expected in [
            (0, "miss"),
            (-1, "invalid"),
            (0.9, "invalid"),
            (True, "invalid"),
            (float("nan"), "invalid"),
        ]:
            with self.subTest(left=left):
                box["left"] = left
                self.assertEqual(self.outcome("box", "icon"), expected)
        box["left"] = 0.6
        del answers["present"]
        self.assertEqual(self.outcome("box", "icon"), "invalid")

    def test_terra_rejects_open_answers_and_other_outputs(self):
        response = self.rows["terra"]["misleading"]["response"]
        part = response["output"][0]["content"][0]
        for text in ['{"id":"x"}', '{"id":"a","id":"b"}', '{"id":"b","act":1}', "b"]:
            with self.subTest(text=text):
                part["text"] = text
                self.assertEqual(self.outcome("terra", "misleading"), "invalid")
        part["text"] = '{"id":"none"}'
        self.assertEqual(self.outcome("terra", "misleading"), "none")
        response["output"].append({"type": "computer_call"})
        self.assertEqual(self.outcome("terra", "misleading"), "invalid")

    def test_file_bounds_and_unknown_keys(self):
        with TemporaryDirectory() as folder:
            path = Path(folder) / "rows.json"
            for data in [
                '{"terra":{},"terra":{}}',
                '{"local":{}}',
                '{"box":{"x":{}}}',
                "{}" + " " * MAX_BYTES,
            ]:
                with self.subTest(prefix=data[:24]):
                    path.write_text(data)
                    with self.assertRaises(ValueError):
                        load_replies(path)

    def test_same_generated_crop_and_closed_choices(self):
        try:
            from PIL import Image
        except ImportError:
            self.skipTest("request generation needs Pillow")
        for case in CASES:
            with self.subTest(case=case.name):
                reqs = {e: request(e, case) for e in ENGINES}
                for req in reqs.values():
                    self.assertNotIn("Authorization", req["headers"])
                    self.assertNotIn("tools", req["body"])
                    self.assertNotIn("expected", json.dumps(req["body"]))
                terra = reqs["terra"]["body"]
                self.assertEqual(terra["reasoning"], {"effort": "none"})
                schema = terra["text"]["format"]["schema"]
                self.assertEqual(schema["properties"]["id"]["enum"], OPTIONS)
                choice = reqs["choice"]["body"]["questions"]["target"]
                self.assertEqual(set(choice["criteria"]), set(OPTIONS))
                box = reqs["box"]["body"]
                self.assertEqual(box["questions"]["present"]["type"], "noul")
                self.assertEqual(box["questions"]["target"]["type"], "box")
                url = terra["input"][0]["content"][1]["image_url"]
                png = url.split(",", 1)[1]
                for engine in ("box", "choice"):
                    self.assertEqual(reqs[engine]["headers"]["TypeSafe-Danger-Zone-Images"], "true")
                    body = reqs[engine]["body"]
                    self.assertEqual(body["assets"][body["state"]["image"]]["data_base64"], png)
                with Image.open(BytesIO(base64.b64decode(png, validate=True))) as image:
                    self.assertEqual(image.size, (600, 320))
                    self.assertEqual(image.format, "PNG")
