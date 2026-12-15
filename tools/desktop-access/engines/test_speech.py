"""No credentials, transport, operator data, Rust compilation or desktop."""

import unittest

from adapters import JEV
from speech import requests
from speech_adapters import LIMITS
from speech_cases import DEV, TEST, TRANSFER


def reply(request):
    choices = request.body()["questions"]["decision"]["criteria"]
    choice = next(iter(choices))
    return {
        "key": request.key,
        "elapsed_ms": 1,
        "response": {
            "model": JEV,
            "answers": {
                "decision": {
                    "type": "choice",
                    "choice": choice,
                    "confidence": 1,
                    "probabilities": {k: int(k == choice) for k in choices},
                },
                "certain": {"type": "noul", "noul": 1},
            },
        },
    }


class Speech(unittest.TestCase):
    def test_split_and_clocks(self):
        for attr in ("layout", "final", "labels"):
            self.assertFalse(
                {getattr(t, attr) for t in DEV + TEST} & {getattr(t, attr) for t in TRANSFER}, attr
            )
            self.assertFalse(
                {getattr(t, attr) for t in DEV} & {getattr(t, attr) for t in TEST}, attr
            )
        keys = set()
        for t in DEV + TEST + TRANSFER:
            self.assertLess(t.eos, t.final_at, t.case)
            self.assertEqual(sorted(t.prefixes), list(t.prefixes), t.case)
            self.assertLess(t.prefixes[-1][0], t.eos, t.case)
            for start, resume in t.pauses:
                self.assertTrue(0 < start < resume < t.eos, t.case)
            for r in requests(t):
                self.assertNotIn(r.key, keys)
                keys.add(r.key)
                self.assertNotIn("target", r.state)
                self.assertNotIn("eos", r.state)
                if r.task in ("targets", "endpoint"):
                    self.assertNotIn("final", r.state)
                self.assertNotIn("tools", r.body())
            if t.mode == "literal":
                self.assertEqual(list(requests(t)), [])

    def test_only_current_on_time_closed_answers(self):
        for r in requests(TEST[0]):
            limit = LIMITS[r.task]
            row = reply(r)
            expected = row["response"]["answers"]["decision"]["choice"]
            self.assertEqual(r.decode(dict(row, elapsed_ms=limit - 1)), expected, r.key)
            for ms in (-1, limit, limit + 1, 299, 300, 301, float("nan"), True):
                with self.assertRaises(ValueError, msg=(r.key, ms)):
                    r.decode(dict(row, elapsed_ms=ms))
            with self.assertRaises(ValueError, msg=r.key):
                r.decode(dict(row, key=r.key + "old"))
            row["response"]["answers"]["decision"]["choice"] = "id999"
            with self.assertRaises(ValueError, msg=r.key):
                r.decode(row)

    def test_confidence_cannot_override_uncertainty(self):
        for r in requests(TEST[0]):
            row = reply(r)
            row["response"]["answers"]["certain"]["noul"] = 0.79
            self.assertIn(r.decode(row), ("Unknown", "none", "Ambiguous", "Abstain"), r.key)

    def test_saved_answers_are_scored_separately_from_missing_and_late(self):
        from speech import hosted

        trace = TEST[0]
        rs = list(requests(trace))
        rows = {r.key: reply(r) for r in rs}
        del rows[rs[0].key]
        rows[rs[1].key]["elapsed_ms"] = 25
        result = hosted([trace], rows)
        self.assertEqual(result["missing"], 1)
        self.assertEqual(result["rejected"], 1)
        self.assertEqual(result["repair_ok"], 1)
        self.assertEqual(result["route_ok"], 1)
        self.assertNotIn("top2", result)
