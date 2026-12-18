"""The desktop rig's fleet runner (tools/desktop-access/e2e/fleet): how it splits
scenarios into container sessions, what it hands a container, how shards come back
together, and how repeats become pass rates. No host, container or ssh is used."""

from __future__ import annotations

import importlib.util
import json
import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location(
    "fleet", ROOT / "tools/desktop-access/e2e/fleet/fleet.py"
)
fleet = importlib.util.module_from_spec(SPEC)
sys.modules["fleet"] = fleet
SPEC.loader.exec_module(fleet)

META = dict(commit="c0ffee", src_path="/tmp/snap/src", fx="abc123")


def jobs(*specs):
    return [fleet.Job(rep, name, weight) for rep, name, weight in specs]


@pytest.mark.parametrize(
    "specs, size, expected",
    [
        # Heaviest first, at most `size` per session.
        (
            [(1, "a", 1), (1, "b", 5), (1, "c", 3)],
            2,
            [[(1, "b"), (1, "c")], [(1, "a")]],
        ),
        # Repeats of one scenario never share a session (records are keyed by
        # scenario and step).
        (
            [(1, "a", 2), (2, "a", 2), (3, "a", 2), (1, "b", 1)],
            3,
            [[(1, "a"), (1, "b")], [(2, "a")], [(3, "a")]],
        ),
        ([], 3, []),
    ],
)
def test_chunks(specs, size, expected):
    got = [[(j.rep, j.scenario) for j in c] for c in fleet.chunks_of(jobs(*specs), size)]
    assert got == expected, f"chunks_of({specs}, {size})"


def host(**kw):
    return fleet.Host(name=kw.pop("name", "h"), **kw)


def cfg():
    return fleet.Config(
        scratch=Path("/tmp/x"),
        target=Path("/tmp/t"),
        build_host="h",
        image="ghost-rig-base:dev",
        build_image="ghost-rig-build:dev",
        build_cpus="",
        hosts=[host()],
    )


@pytest.mark.parametrize(
    "kw, live, present, absent",
    [
        (
            dict(ssh="x"),
            False,
            ["--device /dev/dri/renderD128", "--group-add 992", "--network none", "-i "],
            ["flock", "LIBGL_ALWAYS_SOFTWARE", "--cpuset-cpus"],
        ),
        (
            dict(ssh="x", software=True),
            True,
            ["LIBGL_ALWAYS_SOFTWARE=1", "GALLIUM_DRIVER=llvmpipe"],
            ["--device", "--network none"],
        ),
        (
            dict(ssh="x", llvmpipe=True),
            False,
            ["LIBGL_ALWAYS_SOFTWARE=1", "--device /dev/dri/renderD128"],
            [],
        ),
        (
            dict(cpuset="8-11", lock="/tmp/l.lock"),
            False,
            ["flock /tmp/l.lock docker run", "--cpuset-cpus 8-11"],
            [],
        ),
    ],
)
def test_docker_command(kw, live, present, absent):
    cmd = fleet.docker_command(cfg(), host(**kw), META, "out/r/1", "n", "992", live, ["s1", "s 2"])
    for p in present:
        assert p in cmd, f"{p!r} missing from {cmd}"
    for a in absent:
        assert a not in cmd, f"{a!r} in {cmd}"
    # The repository is mounted where the test binary was compiled, read-only.
    assert '/src":/tmp/snap/src:ro' in cmd, cmd
    assert cmd.endswith("inside.sh s1 's 2'"), cmd


def test_the_key_never_reaches_the_command_line():
    """A live shard's key travels on the container's standard input only."""
    cmd = fleet.docker_command(cfg(), host(ssh="x"), META, "o", "n", "1", True, ["s"])
    assert "TYPESAFE" not in cmd and "--env-file" not in cmd, cmd
    inside = (ROOT / "tools/desktop-access/e2e/fleet/inside.sh").read_text()
    assert "IFS= read -r key" in inside
    assert "echo" not in "".join(line for line in inside.splitlines() if "key" in line)


@pytest.mark.parametrize(
    "load, process, max_load, expected",
    [
        (0.5, "", 2.5, ""),
        (3.1, "", 2.5, "load 3.1 over 2.5"),
        (0.1, "qemu-system", 2.5, "running qemu-system"),
    ],
)
def test_busy(load, process, max_load, expected):
    got = fleet.busy_reason(host(max_load=max_load), load, process)
    assert got == expected, (load, process, max_load)


def test_shards_merge_with_local_paths(tmp_path):
    run_dir = tmp_path / "run"
    for sid, recs in (
        ("001-a", [("s1", 1), ("s1", 2)]),
        ("002-b", [("s2", 1)]),
    ):
        d = run_dir / "shards" / sid / "20261217T000000Z"
        d.mkdir(parents=True)
        lines = [
            json.dumps(
                dict(scenario=s, index=i, screenshots=[f"/rig/out/20261217T000000Z/f{i}.png"])
            )
            for s, i in recs
        ]
        (d / "steps.jsonl").write_text("\n".join(lines) + "\n")
    fl = dict(
        shards=[
            dict(id="001-a", host="a", jobs=[[1, "s1"]]),
            dict(id="002-b", host="b", jobs=[[2, "s2"]]),
        ]
    )
    got = fleet.shard_records(run_dir, fl)
    assert [(h, rep, r["scenario"], r["index"]) for h, rep, r in got] == [
        ("a", 1, "s1", 1),
        ("a", 1, "s1", 2),
        ("b", 2, "s2", 1),
    ]
    shot = got[2][2]["screenshots"][0]
    assert shot == f"{run_dir}/shards/002-b/20261217T000000Z/f1.png", shot

    out = tmp_path / "merged"
    plan = [dict(name="s2"), dict(name="s1")]
    fleet.write_merged(out, [r for _, _, r in reversed(got)], plan, dict(commit="c"))
    order = [json.loads(x)["scenario"] for x in (out / "steps.jsonl").read_text().splitlines()]
    assert order == ["s2", "s1", "s1"], "records follow the plan's order"


def card(*steps):
    return dict(steps=[dict(scenario=s, index=i, outcome=o) for s, i, o in steps])


def test_pass_rates():
    cards = [
        card(("a", 1, "hands_free"), ("a", 2, "hands_free"), ("b", 1, "blocked")),
        card(("a", 1, "hands_free"), ("a", 2, "blocked"), ("b", 1, "recovered")),
        card(("a", 1, "hands_free"), ("a", 2, "hands_free"), ("b", 1, "wrong")),
    ]
    tasks, steps = fleet.pass_rates(cards)
    assert tasks == {"a": pytest.approx(2 / 3), "b": 0.0}, tasks
    assert steps[("a", 1)] == 1.0
    assert steps[("a", 2)] == pytest.approx(2 / 3)
    # A recovered step passes, but its task is not completed hands-free.
    assert steps[("b", 1)] == pytest.approx(1 / 3)


def test_compare_lists_every_step_of_either_run():
    a = card(("a", 1, "hands_free"), ("a", 2, "blocked"))
    b = card(("a", 1, "hands_free"), ("c", 1, "wrong"))
    assert fleet.compare(a, b) == [
        ("a", 1, "hands_free", "hands_free"),
        ("a", 2, "blocked", "-"),
        ("c", 1, "-", "wrong"),
    ]


def test_speech_lines_cover_says_and_recoveries():
    plan = [
        dict(steps=[dict(say=["Open it.", " "], recover=["Try again."])]),
        dict(steps=[dict(say=["Open it."], recover=[])]),
    ]
    assert fleet.speech_lines(plan) == ["Open it.", "Try again."]


def test_no_host_name_is_committed():
    """Host names live in the local host file; the example has placeholders."""
    example = (ROOT / "tools/desktop-access/e2e/fleet/hosts.example.toml").read_text()
    for line in example.splitlines():
        if line.strip().startswith(("ssh", "# ssh")) and "=" in line:
            value = line.split("=", 1)[1].split("#")[0].strip().strip('"')
            assert value.endswith(".example"), line


@pytest.mark.parametrize(
    "text, expected",
    [
        ("x\nfleet: memory.peak 3500000000\n", 3.5),
        ("fleet: memory.peak unknown\n", None),
        ("nothing here\n", None),
    ],
)
def test_memory_peak(text, expected):
    assert fleet.memory_peak(text) == expected, text
