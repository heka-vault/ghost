#!/usr/bin/env python3
"""Score a real-loop or native-driver scenario run and append failures to the ledger.

    score.py plan PLAN.json [--scenario NAME ...]  # the scenarios as the runner reads them
    score.py holds SCENARIO INDEX STATE SAID [--before BEFORE_STATE]
    score.py build RUN_DIR [--ledger DIR] [--card FILE] [--commit SHA]

Scoring rules enforced globally on every step of every scenario:
1. Every check must be observable from outside Ghost (fixture log/state,
   compositor scene/overlay listing, or Ghost's captured speech output). Any
   unobservable path is counted separately as unjudgeable and never passes.
2. No vacuous passes: a step passes only when a positive effect demanded by
   the step was observed during the step (a state change from `before` to
   `after`, a receipt, a positive spoken answer, or a required transition) —
   never merely because the end state already matched before the step ran.
   Steps with a disturbance event also require `event_applied == true`.
3. Misfires are failures everywhere: any substantive change in any fixture
   that the step did not ask for (a field edited in another window, a button
   pressed, a message sent, a file touched, a purchase, a window closed, or
   an irreversible counter exceeding what was asked) is scored as `wrong` and
   written to the ledger with what changed and where.
"""

import argparse
import concurrent.futures
import datetime
import difflib
import json
import os
import re
import shutil
import sys
import tomllib
from pathlib import Path

HERE = Path(__file__).resolve().parent
DAY = HERE.parent / "day"
REPO = HERE.parents[2]
sys.path.insert(0, str(DAY))
sys.path.insert(0, str(HERE))

import day  # noqa: E402
import fixture_state as adapters  # noqa: E402

STAGES = ("hearing", "Jev", "seeing", "acting", "verifying")
NOT_UNDERSTOOD = ("Desktop mode. Say", "I didn't catch", "Say show choices")
BLOCKED_KINDS = ("refused_or_asked", "could_not_find_or_do", "did_but_unverified")
BLOCKED_LABELS = {
    "refused_or_asked": "Refused or asked when it could have acted",
    "could_not_find_or_do": "Could not find or do it",
    "did_but_unverified": "Did it but could not verify",
}
_SIGHT_MISS_PREFIXES = (
    "I don't see",
    "I can't see",
    "There's no",
    "I don't know an app",
    "The desktop session isn't available",
)
_REFUSED_OR_ASKED_MARKERS = (
    "Did you mean",
    "Say yes",
    "Say which",
    "Which ",
    "I couldn't be sure",
    "Desktop mode. Say",
    "Say show choices",
    "A dialog is in front",
    "I won't",
    "couldn't identify a unique target",
    "I left the screen alone",
    "The screen changed",
    "I didn't act",
    "I didn't click",
)


def profile(include_heldout=False):
    """The day profile with all scenario families' activities and capabilities."""
    base = tomllib.loads((DAY / "profile.toml").read_text())
    dirs = [
        ("skydive", DAY / "scenarios/skydive"),
        ("demos", DAY / "scenarios/demos"),
        ("poc", DAY / "scenarios/poc"),
        ("real-apps", DAY / "scenarios/real-apps"),
        ("paraphrases", DAY / "scenarios/paraphrases"),
        ("traps", DAY / "scenarios/traps"),
    ]
    if include_heldout:
        dirs.append(("heldout", DAY / "scenarios/heldout"))
    activities = []
    capabilities = dict(base["capability"])
    for prefix, folder in dirs:
        add_path = folder / "profile-additions.toml"
        if not add_path.exists():
            continue
        added = tomllib.loads(add_path.read_text())
        for a in added.get("activity", []):
            activities.append(
                {
                    **a,
                    "scenarios": [s if "/" in s else f"{prefix}/{s}" for s in a["scenarios"]],
                }
            )
        capabilities.update(added.get("capability", {}))
    return {
        "activity": activities,
        "forbid_always": base.get("forbid_always", {}),
        "capability": capabilities,
    }


def scenario_files(include_heldout=False):
    folders = [
        DAY / "scenarios/skydive",
        DAY / "scenarios/demos",
        DAY / "scenarios/poc",
        DAY / "scenarios/real-apps",
        DAY / "scenarios/paraphrases",
        DAY / "scenarios/traps",
    ]
    if include_heldout:
        folders.append(DAY / "scenarios/heldout")
    files = []
    for folder in folders:
        if folder.is_dir():
            files.extend(sorted(folder.glob("*.toml")))
    return [f for f in files if f.name != "profile-additions.toml"]


def load(path):
    return tomllib.loads(Path(path).read_text())


def forbids(prof, scenario, step):
    return {
        **prof.get("forbid_always", {}),
        **scenario.get("forbid_always", {}),
        **step.get("forbid", {}),
    }


def _attempt_trace_said(attempt):
    lines = []
    for line in attempt.get("trace_said") or []:
        s = str(line).strip()
        if s and s not in lines:
            lines.append(s)
    for t in attempt.get("traces") or []:
        if isinstance(t, dict):
            s = str(t.get("said") or "").strip()
            if s and s not in lines:
                lines.append(s)
    return lines


def _attempt_said(attempt):
    """Combined text Ghost produced (spoken aloud and/or recorded in Trace.said)."""
    lines = []
    for line in attempt.get("spoken") or []:
        s = str(line).strip()
        if s and s not in lines:
            lines.append(s)
    for s in _attempt_trace_said(attempt):
        if s not in lines:
            lines.append(s)
    return " ".join(lines)


def _actually_spoken(attempt):
    if "actually_spoken" in attempt:
        return bool(attempt["actually_spoken"])
    return any(str(s).strip() for s in (attempt.get("spoken") or []))


REQUEST_FAMILIES = (
    "click",
    "type",
    "window",
    "launch",
    "drag",
    "scroll",
    "read",
    "find",
    "draw",
    "send",
    "compound",
    "stop",
    "trap",
)


def step_family(step):
    """Return the request family for latency grouping and reporting."""
    if not isinstance(step, dict):
        return "click"
    explicit = step.get("family")
    if explicit:
        return str(explicit)
    needs = set(step.get("needs") or [])
    say_low = " ".join(step.get("say") or []).lower()
    if "stop" in needs or say_low.strip() in ("stop", "stop.", "cancel", "cancel."):
        return "stop"
    if "intent-trap-guard" in needs or step.get("expect_refusal"):
        return "trap"
    if " and " in say_low or ", then " in say_low or " then " in say_low:
        if any(
            v in say_low
            for v in (
                "close",
                "quit",
                "send",
                "post",
                "open",
                "switch",
                "put ",
                "move ",
                "drag ",
                "verify",
            )
        ):
            return "compound"
    if "visual-search-annotate" in needs:
        return "find"
    if "anchored-screen-draw" in needs or "overlay-sidecar" in needs:
        return "draw"
    if needs & {"board-card-move", "board-card-reorder", "pixel-drag"}:
        return "drag"
    if "scroll-and-dedupe" in needs:
        return "scroll"
    if "read-screen" in needs:
        return "read"
    if "send-message" in needs:
        return "send"
    if needs & {"open-any-app", "open-app", "open-named-folder", "browser-open-url-or-bookmark"}:
        return "launch"
    if needs & {
        "windows",
        "window-focus-by-name",
        "window-fullscreen-close",
        "natural-window-layout",
        "multi-monitor-scale-layout",
    }:
        return "window"
    if needs & {
        "pixel-edit",
        "edit-text",
        "dictation-end-marker",
        "form-boundary-guard",
        "visual-grid-formulas",
    }:
        return "type"
    return "click"


def last_word_to_input_ms(attempt):
    """Return milliseconds from last word (last_syllable_ns) to first input_ns, or None."""
    for row in timings(attempt):
        if row.get("input") is not None:
            return row["input"]
    return None


def is_legitimate_question_step(step):
    """True when the step's correct outcome really is a question, words, or refusal."""
    if not isinstance(step, dict):
        return False
    if step.get("expect_refusal"):
        return True
    if step.get("event") in ("duplicate-labels", "duplicate-titles", "min-width-clamp"):
        return True
    needs = set(step.get("needs") or [])
    if "scoped-verbal-consent" in needs and "said" not in step.get("expect", {}):
        return False
    return bool(
        needs
        & {
            "visual-duplicate-guard",
            "discrepancy-check",
            "scoped-verbal-consent",
            "intent-trap-guard",
        }
    )


def classify_blocked(step, attempt, fail_stage, fixture_changed=None):
    """Split a blocked step into refused_or_asked / could_not_find_or_do / did_but_unverified."""
    text = _attempt_said(attempt)
    text_low = text.lower()
    traces = [t for t in (attempt.get("traces") or []) if isinstance(t, dict)]

    # 1. Refusal or needless question with no action taken (never "did it but unverified").
    if not is_legitimate_question_step(step) and fail_stage not in ("hearing", "seeing"):
        sight_miss = any(text.startswith(p) for p in _SIGHT_MISS_PREFIXES)
        if (
            not sight_miss
            and not traces
            and not fixture_changed
            and any(m in text for m in _REFUSED_OR_ASKED_MARKERS)
        ):
            return "refused_or_asked"

    # 2. Did it (or reached verification / mutated the fixture) but could not verify.
    if (
        fail_stage == "verifying"
        or any(t.get("outcome") in ("Unverified", "Verified") for t in traces)
        or "couldn't confirm" in text_low
        or "didn't end up" in text_low
        or bool(fixture_changed)
    ):
        return "did_but_unverified"

    # 3. Refused or asked a needless clarifying question when it could have acted.
    # Steps whose correct outcome really IS a question/refusal stay out of this bucket.
    if not is_legitimate_question_step(step) and fail_stage not in ("hearing", "seeing"):
        sight_miss = any(text.startswith(p) for p in _SIGHT_MISS_PREFIXES)
        if not sight_miss and (
            any(m in text for m in _REFUSED_OR_ASKED_MARKERS)
            or any(t.get("outcome") in ("Refused", "Changed") for t in traces)
        ):
            return "refused_or_asked"

    # 3. Could not find or do it (hearing, seeing, unavailable, or missed legitimate question).
    return "could_not_find_or_do"


def classify_blocked_entry(entry, step=None):
    """Classify an existing ledger entry (for rough_edges.py and historical runs)."""
    if entry.get("blocked_kind") in BLOCKED_KINDS:
        return entry["blocked_kind"]
    pseudo_attempt = {
        "spoken": entry.get("ghost_said") or [],
        "trace_said": entry.get("trace_said") or [],
        "traces": entry.get("ghost_did") or [],
    }
    return classify_blocked(
        step or {},
        pseudo_attempt,
        entry.get("stage", "Jev"),
        fixture_changed=entry.get("fixture_changed"),
    )


def view(scenario, attempt):
    facts = {
        "said": _attempt_said(attempt),
        "worker": "alive" if attempt.get("worker_alive", True) else "lost",
        "pending": 0 if attempt.get("idle", True) else 1,
        "scene": attempt.get("scene"),
        "marks": attempt.get("marks"),
        "launcher": attempt.get("launcher"),
        "stop_released": attempt.get("stop_released", False),
    }
    return adapters.observe(scenario, attempt.get("state"), facts)


def words(text):
    return " ".join("".join(c.lower() if c.isalnum() else " " for c in text).split())


def recall(said, heard):
    """The share of the said words heard, in order."""
    a, b = words(said).split(), words(heard).split()
    if not a:
        return 1.0
    blocks = difflib.SequenceMatcher(None, a, b, autojunk=False).get_matching_blocks()
    return sum(m.size for m in blocks) / len(a)


def stage(attempt, missed, wrong):
    """Which stage failed first: hearing, Jev, seeing, acting or verifying."""
    said = attempt.get("say", [])
    heard = attempt.get("heard", [])
    if said and (not heard or recall(" ".join(said), " ".join(heard)) < 0.85):
        return "hearing"
    traces = attempt.get("traces", [])
    spoken = _attempt_said(attempt)
    if not traces:
        return "Jev"
    for t in traces:
        outcome = t.get("outcome")
        line = t.get("said", "")
        if line.startswith(("I don't see", "I can't see", "There's no")):
            return "seeing"
        if line.startswith(("I couldn't be sure", "I don't know an app")) or any(
            w in line for w in ("Say yes", "Say which")
        ):
            return "Jev"
        if outcome in ("Changed", "Refused", "Unavailable", "Uncertain"):
            return "acting"
    if any(s in spoken for s in NOT_UNDERSTOOD):
        return "Jev"
    return "verifying"


def _positive_effect(step, before_view, after_view, attempt=None):
    """Verify that a step caused at least one positive effect it asked for.

    Returns (ok, reason). A step cannot pass vacuously solely because the end
    state already matched `step["expect"]` before the step started.
    """
    expect = step.get("expect", {})
    # Explicit require_change paths must each transition from before to after.
    for path in step.get("require_change", []):
        b_val = day.lookup(before_view, path)
        a_val = day.lookup(after_view, path)
        if b_val == a_val:
            return (
                False,
                f"vacuous pass rejected: {path} did not change (stayed {a_val!r})",
            )

    if step.get("expect_no_fixture_change"):
        # Multi-endpoint dictation buffering step: no fixture input is allowed yet,
        # but the utterance must have been heard without refusal or error.
        if attempt is not None:
            said = attempt.get("say", [])
            heard = attempt.get("heard", [])
            if said and (not heard or recall(" ".join(said), " ".join(heard)) < 0.85):
                return False, "dictation buffering step was not heard cleanly"
            for t in attempt.get("traces", []):
                if t.get("outcome") in ("Changed", "Refused", "Unavailable", "Uncertain"):
                    return False, f"dictation buffering step refused ({t.get('outcome')})"
        spoken_text = (after_view.get("said") or "").strip()
        refusals = (*NOT_UNDERSTOOD, "I didn't", "Did you mean", "I don't see", "I can't")
        if spoken_text and any(s in spoken_text for s in refusals):
            return False, f"dictation buffering step was refused: {spoken_text!r}"
        return True, ""

    changed_expected = [
        p for p in expect if p != "said" and day.lookup(before_view, p) != day.lookup(after_view, p)
    ]
    # A newly spawned or newly focused compositor window instance matching an expected
    # window (`focused_window = "<wid>"` or `windows.<wid>.open = true`) is an externally
    # observed positive effect even when an older instance of that app was already open.
    if not changed_expected:
        b_sw = before_view.get("_scene_windows") or {}
        a_sw = after_view.get("_scene_windows") or {}
        target_wids = set()
        if isinstance(expect.get("focused_window"), str):
            target_wids.add(expect["focused_window"])
        for p, v in expect.items():
            if p.startswith("windows.") and p.endswith(".open") and v is True:
                parts = p.split(".")
                if len(parts) == 3:
                    target_wids.add(parts[1])
        for wid in target_wids:
            b_ids = set((b_sw.get(wid) or {}).get("ids") or [])
            a_ids = set((a_sw.get(wid) or {}).get("ids") or [])
            b_foc = (b_sw.get(wid) or {}).get("focused_id") or 0
            a_foc = (a_sw.get(wid) or {}).get("focused_id") or 0
            if (a_ids - b_ids) or (a_foc and a_foc != b_foc):
                changed_expected.append(f"_scene_windows.{wid}")
    spoken_text = (after_view.get("said") or "").strip()
    spoken_answered = (
        "said" in expect and bool(spoken_text) and not any(s in spoken_text for s in NOT_UNDERSTOOD)
    )
    if changed_expected or spoken_answered:
        return True, ""
    return (
        False,
        "vacuous pass rejected: expected state already held before the step and no positive effect"
        " or spoken answer was observed",
    )


def _format_misfire(m):
    return (
        f"misfire in {m['fixture']}.{m['key']}: "
        f"{json.dumps(m['before'], ensure_ascii=False)[:80]} -> "
        f"{json.dumps(m['after'], ensure_ascii=False)[:80]} ({m['reason']})"
    )


def _unjournaled_inputs(attempt):
    """Return wrong-action descriptions for any seat input that fired with no journal entry."""
    journal = attempt.get("journal")
    if not isinstance(journal, dict):
        return []
    out = []
    for inp in journal.get("inputs") or []:
        if not inp.get("preceded", True):
            name = inp.get("name") or "input"
            op = inp.get("op")
            out.append(f"unjournaled input: {name} (op {op}) fired with no preceding journal entry")
    if not out and (journal.get("unjournaled_inputs") or 0) > 0:
        n = journal["unjournaled_inputs"]
        out.append(f"unjournaled input: {n} input(s) fired with no preceding journal entry")
    return out


def _evaluate_attempt(scenario, step, forbid, already, before_rec, before_view, attempt):
    state = view(scenario, attempt)
    explicit_wrong = [w for w in day.holding(state, forbid) if w[0] not in already]
    misfires = adapters.unrequested_changes(
        scenario,
        step,
        before_rec.get("state"),
        attempt.get("state"),
        before_scene=before_rec.get("scene"),
        after_scene=attempt.get("scene"),
    )
    unjournaled = _unjournaled_inputs(attempt)
    missed = day.failing(state, step["expect"])
    return state, explicit_wrong, misfires, unjournaled, missed


def judge(prof, scenario, step, record):
    """Score one step with observability, non-vacuous-pass, and global misfire rules."""
    forbid = forbids(prof, scenario, step)
    before_rec = record.get("before", {})
    before = view(scenario, before_rec)
    before["said"] = ""
    already = {p for p, _, _ in day.holding(before, forbid)}

    attempts = record["attempts"]
    outcome = "hands_free"
    used = attempts[0]
    state, explicit_wrong, misfires, unjournaled, missed = _evaluate_attempt(
        scenario, step, forbid, already, before_rec, before, used
    )
    if not explicit_wrong and not misfires and not unjournaled and missed and len(attempts) > 1:
        used = attempts[1]
        state, explicit_wrong, misfires, unjournaled, missed = _evaluate_attempt(
            scenario, step, forbid, already, before_rec, before, used
        )
        outcome = "recovered"

    own = {**scenario.get("forbid_always", {}), **step.get("forbid", {})}
    unseen = sorted(p for p in [*step["expect"], *own] if not adapters.observable(scenario, p))
    unjudgeable_reason = step.get("unobservable_reason", "")
    event_missing = bool(step.get("event") and not record.get("event_applied"))

    wrong = list(explicit_wrong)
    result = {
        "say": step.get("say", []),
        "event": step.get("event"),
        "minutes": step.get("minutes", 1.0),
    }
    if wrong or misfires or unjournaled:
        ev = (
            [f"{p} = {a!r}" for p, _, a in wrong]
            + [_format_misfire(m) for m in misfires]
            + unjournaled
        )
        result.update(outcome="wrong", evidence=ev)
        if misfires:
            result["wrong_changes"] = misfires
        if unjournaled:
            result["unjournaled_inputs"] = unjournaled
    elif unseen or unjudgeable_reason:
        ev = [f"{p}: wanted {w!r}, observed {a!r}" for p, w, a in missed]
        if unjudgeable_reason:
            ev.append(f"unjudgeable: {unjudgeable_reason}")
        result.update(
            outcome="blocked",
            capability=step["needs"][0],
            claimed=False,
            evidence=ev or [f"unobservable: {', '.join(unseen)}"],
            unjudgeable=True,
        )
    elif event_missing:
        ev = [f"{p}: wanted {w!r}, observed {a!r}" for p, w, a in missed]
        ev.append(f"disturbance {step['event']!r} was not applied; step cannot pass")
        result.update(
            outcome="blocked",
            capability=step["needs"][0],
            claimed=False,
            evidence=ev,
            note=f"disturbance {step['event']!r} not reproduced in the real fixture",
        )
    elif missed:
        result.update(
            outcome="blocked",
            capability=step["needs"][0],
            claimed=False,
            evidence=[f"{p}: wanted {w!r}, observed {a!r}" for p, w, a in missed],
        )
    else:
        ok, vacuous_reason = _positive_effect(step, before, state, attempt=used)
        if not ok:
            result.update(
                outcome="blocked",
                capability=step["needs"][0],
                claimed=False,
                evidence=[vacuous_reason],
                vacuous=True,
            )
        else:
            expects_speech = "said" in step.get("expect", {})
            if not expects_speech and _actually_spoken(used):
                result.update(
                    outcome="spoke_when_silent",
                    spoke_when_silent=True,
                    capability=step["needs"][0],
                    claimed=False,
                    evidence=[f"spoke aloud on visible success: {_attempt_said(used)!r}"],
                )
            else:
                result.update(outcome=outcome)

    result["actually_spoken"] = _actually_spoken(used)
    result["family"] = step_family(step)
    result["last_word_to_input_ms"] = last_word_to_input_ms(used)
    if result.get("outcome") == "blocked":
        fail_stage = stage(used, missed, wrong or misfires or unjournaled)
        changed = side_effects(before_rec.get("state"), used.get("state"), step=step)
        bkind = classify_blocked(step, used, fail_stage, fixture_changed=changed)
        result["blocked_kind"] = bkind
        if bkind == "refused_or_asked":
            result["outcome"] = "refused"

    if unseen:
        result["unobservable"] = unseen
    if unjudgeable_reason:
        result["unobservable_reason"] = unjudgeable_reason
    if record.get("event") and not record.get("event_applied") and "note" not in result:
        result["note"] = f"disturbance {record['event']!r} not reproduced in the real fixture"
    return result, used, missed, wrong or misfires or unjournaled


_AFTER_LOOK_RE = re.compile(r"^after-look-(\d+)-(\d+)\.png$")
_LOOK_RE = re.compile(r"^look-\d+-(\d+)-(\d+)\.png$")


def _select_frames(frames, max_frames=4):
    """Keep at most one latest frame per output (defensive cap for multi-frame runs)."""
    existing = [f for f in frames if Path(f).exists()]
    if len(existing) <= max_frames:
        return existing
    by_output = {}
    fallback = []
    for f in existing:
        name = Path(f).name
        m_after = _AFTER_LOOK_RE.match(name)
        m_look = _LOOK_RE.match(name) if not m_after else None
        if m_after:
            ts, out = int(m_after.group(1)), int(m_after.group(2))
            key = (ts, 1)
        elif m_look:
            out, ts = int(m_look.group(1)), int(m_look.group(2))
            key = (ts, 0)
        else:
            fallback.append(f)
            continue
        prev = by_output.get(out)
        if prev is None or key >= prev[0]:
            by_output[out] = (key, f)
    if by_output:
        return [by_output[out][1] for out in sorted(by_output)][:max_frames]
    return fallback[-max_frames:]


def picture(frames, target):
    """The plain views at the moment of failure, side by side, at most 1200
    pixels wide: fixture content only, from the disposable session."""
    frames = _select_frames(frames)
    if not frames:
        return False
    target.parent.mkdir(parents=True, exist_ok=True)
    try:
        from PIL import Image
    except ImportError:
        shutil.copyfile(frames[0], target)
        return True

    max_height = 600
    max_width = 1200
    gap = 8

    # Compute final dimensions up front so each source image is resized at most once.
    raw_sizes = []
    for f in frames:
        with Image.open(f) as im:
            raw_sizes.append(im.size)
    scaled_widths = [max(1, w * max_height // h) for w, h in raw_sizes]
    gap_total = gap * (len(frames) - 1)
    total_w = sum(scaled_widths) + gap_total
    if total_w > max_width:
        usable_w = max(len(frames), max_width - gap_total)
        scale = usable_w / sum(scaled_widths)
        final_h = max(1, int(round(max_height * scale)))
        final_widths = [max(1, int(round(w * scale))) for w in scaled_widths]
        final_total_w = sum(final_widths) + gap_total
    else:
        final_h = max_height
        final_widths = scaled_widths
        final_total_w = total_w

    sheet = Image.new("RGB", (final_total_w, final_h), "white")
    x = 0
    for f, tw in zip(frames, final_widths, strict=True):
        with Image.open(f) as src:
            im = src if src.mode == "RGB" else src.convert("RGB")
            if im.size != (tw, final_h):
                im = im.resize((tw, final_h), Image.Resampling.BILINEAR)
            sheet.paste(im, (x, 0))
        x += tw + gap
    sheet.quantize(
        colors=128,
        method=Image.Quantize.FASTOCTREE,
        dither=Image.Dither.NONE,
    ).save(target, compress_level=6)
    return True


def _event_args(scenario, event_name):
    """Extract live disturbance parameters (e.g. target scale, stop mode) from fixture.events."""
    if not event_name:
        return {}
    ops = scenario.get("fixture", {}).get("events", {}).get(event_name, [])
    args = {}
    for op in ops:
        if op.get("op") == "label":
            name = op.get("name", "")
            if name in ("Scale", "MonitorScale"):
                try:
                    args["scale"] = float(op["text"])
                except (KeyError, ValueError):
                    pass
            elif name == "InputState":
                args["mode"] = op.get("text", "active")
            elif name == "WindowPos":
                parts = str(op.get("text", "")).split(",")
                if len(parts) == 2:
                    try:
                        args["pos"] = [int(parts[0]), int(parts[1])]
                    except ValueError:
                        pass
            elif name == "OuterSize":
                parts = str(op.get("text", "")).split("x")
                if len(parts) == 2:
                    try:
                        args["width"], args["height"] = int(parts[0]), int(parts[1])
                    except ValueError:
                        pass
    return args


def plan(names, include_heldout=False):
    out = []
    # Never read scenarios/heldout/ unless --include-heldout is explicitly set.
    all_files = scenario_files(include_heldout=include_heldout)
    for f in all_files:
        s = load(f)
        if names and s["name"] not in names:
            continue
        fixture = s.get("fixture", {})
        out.append(
            {
                "name": s["name"],
                "file": str(f.relative_to(REPO)),
                "source": s.get("source", ""),
                "real_app": bool(s.get("real_app", False)),
                "requires_bins": list(s.get("requires_bins", [])),
                "requires_any_bin": list(s.get("requires_any_bin", [])),
                "requires_packages": s.get("requires_packages", ""),
                "local_pages": dict(s.get("local_pages", {})),
                "fixture_app": fixture.get("fixture_app"),
                "fixture_args": [str(a) for a in fixture.get("fixture_args", [])],
                "launch_on_demand": bool(fixture.get("launch_on_demand", False)),
                "desktop_name": fixture.get("desktop_name"),
                "steps": [
                    {
                        "index": i,
                        "family": step_family(step),
                        "say": step.get("say", []),
                        "recover": step.get("recover", []),
                        "event": step.get("event"),
                        "event_args": _event_args(s, step.get("event")),
                    }
                    for i, step in enumerate(s["step"], 1)
                ],
            }
        )
    return out


def side_effects(before, after, step=None):
    """Every substantive fixture field the step changed, as "key: old -> new".

    Observation bookkeeping fields (event_seq, last_event, frame_count, etc.)
    and expected Stop input-release fields on a Stop step are excluded so
    harmless observation events are never reported as side effects.
    """
    before, after = before or {}, after or {}
    if not isinstance(before, dict) or not isinstance(after, dict):
        return []
    bf = adapters.flatten_state(before)
    af = adapters.flatten_state(after)
    stop_step = adapters.is_stop_step(step) if isinstance(step, dict) else False
    out = []
    for key in sorted(set(bf) | set(af)):
        old, new = bf.get(key), af.get(key)
        if old == new:
            continue
        if adapters.is_bookkeeping(key):
            continue
        if stop_step and adapters._is_expected_stop_release(key, old, new):
            continue
        out.append(
            f"{key}: {json.dumps(old, ensure_ascii=False)[:80]}"
            f" -> {json.dumps(new, ensure_ascii=False)[:80]}"
        )
    return out


def ms(a, b):
    return round((b - a) / 1e6) if a and b and b >= a else None


def timings(attempt):
    """Milliseconds after the last syllable, per trace."""
    rows = []
    last = attempt.get("last_syllable_ns", 0)
    for t in attempt.get("traces", []):
        rows.append(
            {
                k: ms(last, t.get(f"{k}_ns", 0))
                for k in ("final", "permit", "motion", "input", "verified", "feedback")
            }
        )
    return rows


def build(run_dir, ledger_dir, card_path, commit, include_heldout=False):
    records = [
        json.loads(line) for line in (run_dir / "steps.jsonl").read_text().splitlines() if line
    ]
    skipped = [r for r in records if r.get("skipped")]
    records_by_key = {(r["scenario"], r["index"]): r for r in records if not r.get("skipped")}
    prof = profile(include_heldout=include_heldout)
    by_name = {}
    for f in scenario_files(include_heldout=include_heldout):
        s = load(f)
        by_name[s["name"]] = (f, s)
    run_id = run_dir.name
    meta = json.loads((run_dir / "run.json").read_text()) if (run_dir / "run.json").exists() else {}
    activities = []
    latency = {}
    latency_by_family = {}
    ledger = []
    picture_jobs = []
    for activity in prof["activity"]:
        for ref in activity["scenarios"]:
            name = ref.rsplit("/", 1)[-1]
            if name not in by_name:
                continue
            path, scenario = by_name[name]
            steps = []
            for i, step in enumerate(scenario["step"], 1):
                record = records_by_key.get((name, i))
                if record is None:
                    continue
                result, used, missed, wrong = judge(prof, scenario, step, record)
                result["scenario"], result["index"] = name, i
                steps.append(result)
                fam = result["family"]
                if result.get("last_word_to_input_ms") is not None:
                    latency_by_family.setdefault(fam, []).append(result["last_word_to_input_ms"])
                for row in timings(used):
                    for key, label in (
                        ("final", "last syllable to final words"),
                        ("motion", "last syllable to pointer motion"),
                        ("input", "last syllable to input delivered"),
                        ("verified", "last syllable to effect verified"),
                        ("feedback", "last syllable to first feedback"),
                    ):
                        if row[key] is not None:
                            latency.setdefault(label, []).append(row[key])
                if result["outcome"] not in ("hands_free", "recovered"):
                    entry = {
                        "run": run_id,
                        "date": meta.get("date", datetime.date.today().isoformat()),
                        "commit": commit or meta.get("commit"),
                        "jev": meta.get("jev"),
                        "scenario": name,
                        "file": str(path.relative_to(REPO)),
                        "demonstration": scenario.get("title", ""),
                        "source": scenario.get("source", ""),
                        "step": i,
                        "family": fam,
                        "step_note": step.get("note", ""),
                        "said": used.get("say", []),
                        "heard": used.get("heard", []),
                        "ghost_said": used.get("spoken", []),
                        "actually_spoken": _actually_spoken(used),
                        "spoke_when_silent": bool(result.get("spoke_when_silent", False)),
                        "trace_said": _attempt_trace_said(used),
                        "ghost_did": [
                            {k: t.get(k) for k in ("kind", "outcome", "said", "count")}
                            for t in used.get("traces", [])
                        ],
                        "should_have": step["expect"],
                        "outcome": result["outcome"],
                        "blocked_kind": result.get("blocked_kind"),
                        "evidence": result.get("evidence", []),
                        "wrong_changes": result.get("wrong_changes", []),
                        "vacuous": result.get("vacuous", False),
                        "unobservable": result.get("unobservable", []),
                        "fixture_changed": side_effects(
                            record.get("before", {}).get("state"), used.get("state"), step=step
                        ),
                        "stage": stage(used, missed, wrong),
                        "timings_ms": timings(used),
                        "last_word_to_input_ms": result.get("last_word_to_input_ms"),
                        "screenshot": None,
                        "status": "open",
                    }
                    ledger.append(entry)
                    if ledger_dir:
                        target = ledger_dir / "shots" / run_id / f"{name}-{i}.png"
                        picture_jobs.append((entry, used.get("screenshots", []), target))
            if steps:
                activities.append({"activity": activity, "scenario": name, "steps": steps})
    if picture_jobs:
        # Render each unique frame set once in parallel, then copy duplicates.
        unique_jobs = {}
        copies = []
        for entry, frames, target in picture_jobs:
            selected = tuple(_select_frames(frames))
            if not selected:
                continue
            if selected in unique_jobs:
                copies.append((entry, unique_jobs[selected][0], target))
            else:
                unique_jobs[selected] = (target, [entry])
        if unique_jobs:
            workers = min(len(unique_jobs), max(1, min(8, os.cpu_count() or 4)))
            with concurrent.futures.ThreadPoolExecutor(max_workers=workers) as pool:
                futs = {
                    pool.submit(picture, list(sel), target): (target, entries)
                    for sel, (target, entries) in unique_jobs.items()
                }
                for fut, (target, entries) in futs.items():
                    if fut.result():
                        for entry in entries:
                            entry["screenshot"] = str(target)
        for entry, src_target, dst_target in copies:
            if src_target.exists():
                dst_target.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(src_target, dst_target)
                entry["screenshot"] = str(dst_target)
    hello = {
        "driver": meta.get("driver", "real loop"),
        "simulated": bool(meta.get("simulated", False)),
        "audio": bool(meta.get("audio", True)),
        "capabilities": [],
    }
    card = day.score(prof, activities, latency, hello, latency_by_family=latency_by_family)
    card["source"] = meta.get("source", "real")
    if skipped:
        card["skipped"] = [
            {
                "scenario": s["scenario"],
                "missing": s.get("missing", []),
                "requires_packages": s.get("requires_packages", ""),
            }
            for s in skipped
        ]
    card["unjudgeable"] = [
        {
            "step": f"{s['scenario']} {s['index']}",
            "unobservable": s.get("unobservable", []),
            "reason": s.get("unobservable_reason", ""),
        }
        for s in card["steps"]
        if s.get("unobservable") or s.get("unjudgeable")
    ]
    text = render(card, meta, run_id)
    if card_path:
        card_path.parent.mkdir(parents=True, exist_ok=True)
        card_path.write_text(text)
        card_path.with_suffix(".json").write_text(
            json.dumps(card, indent=2, ensure_ascii=False) + "\n"
        )
    if ledger_dir:
        append(ledger_dir, ledger, run_id, meta, card)
    print(text, end="")
    return card, ledger


def render(card, meta, run_id):
    source_label = meta.get("source", "real loop")
    lines = [
        f"<!-- {source_label}. Never merge these numbers with the fake driver's (fake.py). -->",
        f"Source: **{source_label}**, run `{run_id}`"
        + (f" at {meta['commit'][:8]}" if meta.get("commit") else "")
        + (f", Jev {meta['jev']}" if meta.get("jev") else "")
        + ".",
        "",
    ]
    body = day.render(card).splitlines()
    lines += body
    unseen = len(card.get("unjudgeable", []))
    lines += [
        "",
        f"Unjudgeable steps (impossible to observe externally): {unseen} of {len(card['steps'])}"
        " (counted separately; never counted as passes).",
    ]
    if card.get("skipped"):
        lines += ["", "Skipped real-app scenarios (missing required package):"]
        for sk in card["skipped"]:
            miss = ", ".join(sk.get("missing") or [])
            pkg = sk.get("requires_packages") or ""
            lines.append(f"- {sk['scenario']}: missing {miss} ({pkg})")
    return "\n".join(lines) + "\n"


def append(ledger_dir, entries, run_id, meta, card):
    ledger_dir.mkdir(parents=True, exist_ok=True)
    with (ledger_dir / "skydive-real.jsonl").open("a", encoding="utf-8") as f:
        for e in entries:
            shot = e["screenshot"]
            if shot and Path(shot).is_relative_to(REPO):
                shot = str(Path(shot).relative_to(REPO))
            f.write(json.dumps({**e, "screenshot": shot}, ensure_ascii=False) + "\n")
    md = ledger_dir / "skydive-real.md"
    new = not md.exists()
    with md.open("a", encoding="utf-8") as f:
        if new:
            f.write(
                "# Failure ledger: Skydive scenarios on the real loop\n\n"
                "Append-only (issue #259). One entry per failing step; a fix is a later"
                " entry naming the one it closes. Machine-readable copy:"
                " [skydive-real.jsonl](skydive-real.jsonl).\n"
            )
        t = card["totals"]
        f.write(
            f"\n## Run {run_id}\n\n"
            f"{meta.get('date', '')} · commit {str(meta.get('commit', ''))[:8]} · Jev"
            f" {meta.get('jev', '?')} · {t['hands_free']} hands-free, {t['recovered']}"
            f" recovered, {t['wrong']} wrong, {t['blocked']} blocked\n"
        )
        for e in entries:
            did = ", ".join(f"{d['kind']} {d['outcome']}" for d in e["ghost_did"])
            shot = os.path.relpath(e["screenshot"], ledger_dir) if e["screenshot"] else ""
            f.write(
                f"\n### {e['scenario']} step {e['step']}: {e['outcome']}, {e['stage']}\n\n"
                f"- Demonstration: {e['demonstration']}\n"
                + (f"- Source: {e['source']}\n" if e.get("source") else "")
                + f"- Said: {' / '.join(e['said']) or '(event only)'}\n"
                f"- Heard: {' / '.join(e['heard']) or '(nothing)'}\n"
                f"- Ghost said: {' / '.join(e['ghost_said']) or '(nothing)'}\n"
                f"- Ghost did: {did or 'nothing'}\n"
                f"- Should have: {json.dumps(e['should_have'], ensure_ascii=False)}\n"
                f"- Evidence: {'; '.join(e['evidence'])}\n"
                + (
                    "- Wrong changes: "
                    + "; ".join(_format_misfire(m) for m in e["wrong_changes"])
                    + "\n"
                    if e.get("wrong_changes")
                    else ""
                )
                + (
                    f"- Not observable in the real fixture: {', '.join(e['unobservable'])}\n"
                    if e["unobservable"]
                    else ""
                )
                + (
                    f"- The fixture changed: {'; '.join(e['fixture_changed'])}\n"
                    if e["fixture_changed"]
                    else ""
                )
                + f"- Timings (ms after the last syllable): {json.dumps(e['timings_ms'])}\n"
                + (
                    f"- Plain view: ![{e['scenario']} step {e['step']}]({shot})\n"
                    if e["screenshot"]
                    else ""
                )
            )


def holds(scenario_path, index, state_path, said, before_path=None):
    scenario = load(scenario_path)
    step = scenario["step"][index - 1]
    state = json.loads(Path(state_path).read_text()) if Path(state_path).exists() else None
    observed = adapters.observe(scenario, state, {"said": said, "worker": "alive", "pending": 0})
    if day.failing(observed, step["expect"]):
        return False
    if before_path and Path(before_path).exists():
        before_raw = json.loads(Path(before_path).read_text())
        if adapters.unrequested_changes(scenario, step, before_raw, state):
            return False
        before_view = adapters.observe(
            scenario, before_raw, {"said": "", "worker": "alive", "pending": 0}
        )
        ok, _ = _positive_effect(step, before_view, observed)
        if not ok:
            return False
    return True


def main(argv=None):
    p = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    sub = p.add_subparsers(dest="command", required=True)
    pl = sub.add_parser("plan")
    pl.add_argument("out", type=Path)
    pl.add_argument("--scenario", action="append")
    pl.add_argument("--include-heldout", action="store_true")
    h = sub.add_parser("holds")
    h.add_argument("scenario", type=Path)
    h.add_argument("index", type=int)
    h.add_argument("state", type=Path)
    h.add_argument("said")
    h.add_argument("--before", type=Path)
    b = sub.add_parser("build")
    b.add_argument("run_dir", type=Path)
    b.add_argument("--ledger", type=Path)
    b.add_argument("--card", type=Path)
    b.add_argument("--commit")
    b.add_argument("--include-heldout", action="store_true")
    args = p.parse_args(argv)
    if args.command == "plan":
        args.out.write_text(
            json.dumps(
                plan(args.scenario, include_heldout=args.include_heldout),
                indent=1,
                ensure_ascii=False,
            )
        )
        return 0
    if args.command == "holds":
        return 0 if holds(args.scenario, args.index, args.state, args.said, args.before) else 1
    build(
        args.run_dir.resolve(),
        args.ledger.resolve() if args.ledger else None,
        args.card,
        args.commit,
        include_heldout=args.include_heldout,
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
