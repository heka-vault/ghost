"""The answers stay with the scorer and the gate compares individual trials."""

import json
from collections import Counter

import intent_tune as tune


def test_paired_trials_cover_every_recording_and_keep_the_answer_out_of_the_picture():
    trials = list(tune.cases())
    groups = Counter(g for g, *_ in trials)
    assert groups["recorded"] == 180
    assert groups["earlier"] == 51
    assert groups["dependency"] == 4
    assert groups["hearing"] == 5
    assert groups["positive"] >= 3
    assert len({(g, name) for g, name, *_ in trials}) == len(trials)
    for group, name, case, want in trials:
        assert set(case) <= {"heard", "windows", "labels", "apps", "focus", "modal", "previous"}
        if group == "dependency":
            assert want == "none", (name, case)
    assert trials[-1][2]["heard"][-2:] == ["Ghosts", "Stop dictating."]


def test_a_first_step_is_not_the_complete_outcome():
    recorded = {name: want for g, name, _, want in tune.recordings() if g == "recorded"}
    for name, incomplete in tune.INCOMPLETE.items():
        assert not incomplete.intersection(recorded[name].split("/")), name
    for group, name, _, want in tune.recordings():
        if name.startswith("accept-05.1"):
            assert want.endswith("read review result+reply to sam+compose unsent from review"), (
                group,
                name,
            )


def test_equal_totals_cannot_hide_a_new_wrong_acceptance(monkeypatch, tmp_path):
    trials = [
        ("recorded", name, {"heard": [name]}, "review")
        for name in ("Click Review", "Select Review")
    ]
    monkeypatch.setattr(tune, "cases", lambda: trials)

    def result(name, actions):
        path = tmp_path / name
        path.write_text(
            "".join(
                json.dumps(dict(case=case, got=action, ms=1)) + "\n"
                for (_, _, case, _), action in zip(trials, actions, strict=True)
            )
        )
        return path

    before = result("before", ["cancel", "review"])
    after = result("after", ["review", "cancel"])
    assert tune.report([before, before]) == 0
    assert tune.report([before, after]) == 1
