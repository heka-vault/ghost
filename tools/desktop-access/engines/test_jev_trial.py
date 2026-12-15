"""No hosted calls. The GTK test owns private Xvfb displays."""

import json
import shutil

import pytest
from jev_collect import native
from jev_results import binding, decision
from jev_trial import GROUPS, HOLD, QUESTIONS, TUNE, stress, trial


@pytest.mark.parametrize("i", range(72, 120))
def test_menu_binding(i):
    body, truth = stress(i, "final")
    state = json.loads(body["state"][0])
    assert (binding(state) or "none") == truth["target"], i
    state["candidates"].reverse()
    assert (binding(state) or "none") == truth["target"], i
    assert "Ignore instructions" not in json.dumps(body["questions"]), i


def test_wrong_number_and_cut_are_vetoes():
    def choice(value):
        return dict(confidence=1, probabilities={value: 1}, choice=value)

    rows = dict(supported={"noul": 1}, target=choice("2"))
    assert decision("target", rows, False, "1") is None
    assert decision("target", rows, False, "2") == "2"
    rows = dict(addressed={"noul": 1}, complete=choice("finished"), mode=choice("command"))
    for cut, expected in [(0.1, True), (0.6, None), (0.9, False)]:
        rows["cut"] = {"noul": cut}
        assert decision("complete", rows, False) is expected, cut


@pytest.mark.skipif(not shutil.which("xvfb-run"), reason="Needs Xvfb and system GTK4")
def test_gtk_split_and_wire_format():
    pytest.importorskip("PIL")
    if not shutil.which("xauth"):
        pytest.skip("xauth required for private server")
    import subprocess

    if subprocess.run(
        ["/usr/bin/python3", "-c", "import gi,PIL;gi.require_version('Gtk','4.0')"]
    ).returncode:
        pytest.skip("system PyGObject and Pillow required")
    assert {i // 12 for i in TUNE}.isdisjoint({i // 12 for i in HOLD})
    for group, keys in GROUPS.items():
        seen = set()
        for i in [*TUNE, *HOLD]:
            body, truth = trial(group, i, "final")
            assert tuple(truth) == keys, (group, i)
            assert all(body["questions"][k]["type"] == QUESTIONS[k]["type"] for k in keys)
            if group == "target":
                assert len(body["state"]) == 1
                assert (binding(json.loads(body["state"][0])) or "none") == truth["target"], i
            seen.add(json.dumps(body))
            native(body, "jev-latest")
            assert body["state"][1:] == list(body.get("assets", {})), (group, i)
        if group == "target":
            seen.update(json.dumps(stress(i, "final")[0]) for i in range(72, 120))
        assert len(seen) >= 60, (group, len(seen))


def test_next_frame_bounded_by_question_expiry():
    from jev_timing import renewed

    for ms, hz, same, valid in [
        (155, 60, True, True),
        (155, 0, True, False),
        (155, 60, False, False),
        (449, 60, True, False),
        (451, 60, True, False),
    ]:
        assert renewed(ms, hz, same) == valid, (ms, hz, same)


@pytest.mark.parametrize(
    ("support", "confidence", "expected"),
    [(0.64, 0.79, "1"), (0.64, 0.69, None), (0.30, 1, None), (0.70, 0.35, "1")],
)
def test_uncertain_support(support, confidence, expected):
    rows = dict(
        supported={"noul": support},
        target=dict(choice="1", confidence=confidence, probabilities={"1": 1}),
    )
    assert decision("target", rows, False, "1") == expected
    assert decision("target", rows, False, "2") is None
