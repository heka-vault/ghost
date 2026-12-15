"""Generated data and offline scoring only."""

import json

import pytest
from jev_cases import GROUPS, sample
from jev_report import score


def test_replay_coverage():
    pytest.importorskip("PIL")
    for group, keys in GROUPS.items():
        seen = set()
        for i in range(36):
            body, truth = sample(group, i)
            assert tuple(body["questions"]) == keys, (group, i)
            assert tuple(truth) == keys, (group, i)
            assert set(body) == {"state", "model", "questions"}, (group, i)
            seen.add(json.dumps(body))
        assert len(seen) == 36, group


def test_confidence_and_box_presence():
    row = {"choice": "ordinary", "probabilities": {"ordinary": 1}}
    assert score("risk", {"risk": row}, 0) is None
    box = {"left": 0.1, "right": 0.4, "top": 0.4, "bottom": 0.7}
    for p, confidence, expected in [(1, 1, "1"), (0.94, 1, None), (1, 0.79, None)]:
        rows = {"present": {"noul": p}, "location": {"confidence": confidence, "box": box}}
        assert score("location", rows, 0) == expected, rows


def test_target_requires_support_despite_confident_choice():
    choice = {"choice": "2", "probabilities": {"2": 0.94}, "confidence": 0.91}
    for p, expected in [(0.39, None), (0.95, "2"), (1.1, None)]:
        rows = {"supported": {"noul": p}, "target": choice}
        assert score("target", rows, 8) == expected, rows
