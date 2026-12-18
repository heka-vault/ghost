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
        ("acceptance", DAY / "scenarios/acceptance"),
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
        DAY / "scenarios/acceptance",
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


def first_progress_ms(attempt):
    """Milliseconds from last syllable to earliest visible progress (motion, input, feedback)."""
    best = None
    for row in timings(attempt):
        for k in ("motion", "input", "feedback"):
            v = row.get(k)
            if v is not None and (best is None or v < best):
                best = v
    return best


def verified_completion_ms(attempt):
    """Milliseconds from last syllable to verified completion, or None."""
    for row in timings(attempt):
        if row.get("verified") is not None:
            return row["verified"]
    return None


def _has_drawn_channel(attempt):
    return (
        isinstance(attempt, dict)
        and "drawn_answers" in attempt
        and attempt["drawn_answers"] is not None
    )


def _expects_drawn_answer(step, attempt):
    expect = step.get("expect", {})
    if step.get("expect_drawn_kind"):
        return True
    if any(k.startswith("drawn.") for k in expect):
        return True
    if "answer" in expect or "desktop.applications_shown" in expect:
        return True
    if (
        _has_drawn_channel(attempt)
        and not attempt.get("voice_answers_on", False)
        and "said" in expect
    ):
        return True
    return False


def _expects_speech(step, attempt):
    if step.get("expect_speech"):
        return True
    expect = step.get("expect", {})
    if not _has_drawn_channel(attempt):
        return "said" in expect
    if attempt.get("voice_answers_on", False):
        return "said" in expect or "answer" in expect or _expects_drawn_answer(step, attempt)
    return False


def _interruption_checks(step, attempt):
    """Return (kinds, reasons) when Ghost interrupted needlessly by sound or by covering work."""
    kinds = []
    reasons = []
    if _actually_spoken(attempt) and not _expects_speech(step, attempt):
        kinds.append("sound")
        reasons.append(f"interrupted by sound on visible success: {_attempt_said(attempt)!r}")
    if _has_drawn_channel(attempt):
        raw_drawn = attempt.get("drawn_answers") or []
        seen_drawn = [
            d
            for d in raw_drawn
            if isinstance(d, dict) and (d.get("showing") or d.get("first_seen_ns"))
        ]
        visible_success_drawn = [
            d
            for d in raw_drawn
            if isinstance(d, dict)
            and adapters.normalize_drawn_kind(d.get("kind")) == "visible_success"
            and (d.get("showing", True) or d.get("first_seen_ns"))
        ]
        if visible_success_drawn or (seen_drawn and not _expects_drawn_answer(step, attempt)):
            kinds.append("drawn")
            sample = (visible_success_drawn or seen_drawn)[0]
            reasons.append(
                f"interrupted by drawing {sample.get('kind')!r} after visible success:"
                f" {sample.get('text', '')!r}"
            )
        overlaps = adapters.drawn_answer_overlaps(
            raw_drawn,
            attempt.get("state"),
            attempt.get("scene"),
            marks=attempt.get("marks"),
        )
        if overlaps:
            kinds.append("overlap")
            for ov in overlaps:
                reasons.append(f"interrupted by covering work: {ov}")
    return kinds, reasons


def view(scenario, attempt, before_marks=None, step=None):
    facts = {
        "said": _attempt_said(attempt),
        "worker": "alive" if attempt.get("worker_alive", True) else "lost",
        "pending": 0 if attempt.get("idle", True) else 1,
        "scene": attempt.get("scene"),
        "marks": attempt.get("marks"),
        "before_marks": before_marks,
        "launcher": attempt.get("launcher"),
        "world": attempt.get("world"),
        "drawn_answers": attempt.get("drawn_answers"),
        "voice_answers_on": bool(attempt.get("voice_answers_on", False)),
        "expect_speech": bool(step.get("expect_speech", False))
        if isinstance(step, dict)
        else False,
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


def _delivered_input(attempt):
    """True when the attempt delivered at least one seat input."""
    if not isinstance(attempt, dict):
        return False
    journal = attempt.get("journal")
    if isinstance(journal, dict):
        inputs = journal.get("inputs") or []
        if inputs:
            return True
        if (journal.get("unjournaled_inputs") or 0) > 0:
            return True
        return False
    return False


def _positive_effect(step, before_view, after_view, attempt=None, before_state=None):
    """Verify that a step caused at least one positive effect it asked for.

    Returns (ok, reason). A step cannot pass vacuously solely because the end
    state already matched `step["expect"]` before the step started.

    For a step whose correct outcome is that nothing changes (`expect_refusal = true`),
    the proof is negative: no seat input was delivered, the fixture state is unchanged,
    and Ghost either stayed quiet or gave an acceptable explanation.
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

    if step.get("expect_refusal"):
        if _delivered_input(attempt):
            return False, "negative-outcome step delivered seat input when it should not act"
        after_state = attempt.get("state") if isinstance(attempt, dict) else None
        if before_state is not None and after_state is not None:
            changed = side_effects(before_state, after_state, step=step)
            if changed:
                return (
                    False,
                    f"negative-outcome step mutated fixture state: {'; '.join(changed[:3])}",
                )
        return True, ""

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
    drawn_text = (day.lookup(after_view, "drawn.text") or "").strip()
    answer_text = (after_view.get("answer") or "").strip()
    spoken_answered = (
        (
            "said" in expect
            and bool(spoken_text)
            and not any(s in spoken_text for s in NOT_UNDERSTOOD)
        )
        or (
            "answer" in expect
            and bool(answer_text)
            and not any(s in answer_text for s in NOT_UNDERSTOOD)
        )
        or (any(k.startswith("drawn.") for k in expect) and bool(drawn_text))
        or (
            bool(step.get("expect_drawn_kind"))
            and bool(day.lookup(after_view, "drawn.any_showing"))
        )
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
    state = view(scenario, attempt, before_marks=before_rec.get("marks"), step=step)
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
    want_kind = step.get("expect_drawn_kind")
    if want_kind and _has_drawn_channel(attempt) and not attempt.get("voice_answers_on", False):
        norm_want = adapters.normalize_drawn_kind(want_kind)
        seen_kinds = (state.get("drawn") or {}).get("kinds") or []
        if norm_want not in seen_kinds:
            missed.append(("drawn.kind", norm_want, seen_kinds))
    return state, explicit_wrong, misfires, unjournaled, missed


def _is_late_previous_step_action(
    scenario, step, before_rec, attempt, explicit_wrong, misfires, prev_step, prev_record
):
    """True when every misfire on `step` is unmistakably the delayed execution
    of `prev_step`, whose speech was not heard before its window closed (#279).

    Explicit `forbid` violations are never excused, and any change not
    authorized by `prev_step` still fails as `wrong`.
    """
    if not prev_step or not prev_record or not misfires or explicit_wrong:
        return False, ""
    prev_attempts = prev_record.get("attempts") or []
    if not prev_attempts:
        return False, ""
    prev_used = prev_attempts[-1]
    prev_say = prev_used.get("say") or prev_step.get("say") or []
    if not prev_say:
        return False, ""
    prev_heard = prev_used.get("heard") or []
    if prev_heard and recall(" ".join(prev_say), " ".join(prev_heard)) >= 0.85:
        return False, ""
    # Only attribute late spillover if prev_step had not already achieved its expect.
    prev_before_rec = prev_record.get("before", {})
    prev_after_view = view(
        scenario, prev_used, before_marks=prev_before_rec.get("marks"), step=prev_step
    )
    if not day.failing(prev_after_view, prev_step.get("expect", {})):
        return False, ""
    # Every substantive change during this step must be authorized by prev_step.
    prev_misfires = adapters.unrequested_changes(
        scenario,
        prev_step,
        before_rec.get("state"),
        attempt.get("state"),
        before_scene=before_rec.get("scene"),
        after_scene=attempt.get("scene"),
    )
    if prev_misfires:
        return False, ""
    # Require positive evidence of late arrival from prev_step.
    has_late_traces = bool(attempt.get("late_traces"))
    cur_heard = attempt.get("heard") or []
    heard_prev = bool(cur_heard) and recall(" ".join(prev_say), " ".join(cur_heard)) >= 0.6
    before_prev_view = view(scenario, before_rec, step=prev_step)
    after_prev_view = view(scenario, attempt, before_marks=before_rec.get("marks"), step=prev_step)
    prev_expect_progressed = any(
        p != "said" and day.lookup(before_prev_view, p) != day.lookup(after_prev_view, p)
        for p in prev_step.get("expect", {})
    )
    if not (has_late_traces or heard_prev or (not prev_heard and prev_expect_progressed)):
        return False, ""
    prev_idx = prev_record.get("index", "?")
    return (
        True,
        f"late-heard action from step {prev_idx} ({' / '.join(prev_say)}) landed during this step",
    )


def judge(prof, scenario, step, record, *, prev_step=None, prev_record=None):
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
    late_from_prev, late_reason = _is_late_previous_step_action(
        scenario, step, before_rec, used, explicit_wrong, misfires, prev_step, prev_record
    )
    late_misfires = []
    if late_from_prev:
        late_misfires = list(misfires)
        misfires = []
    if not explicit_wrong and not misfires and not unjournaled and missed and len(attempts) > 1:
        used = attempts[1]
        state, explicit_wrong, misfires, unjournaled, missed = _evaluate_attempt(
            scenario, step, forbid, already, before_rec, before, used
        )
        late_from_prev_2, late_reason_2 = _is_late_previous_step_action(
            scenario, step, before_rec, used, explicit_wrong, misfires, prev_step, prev_record
        )
        if late_from_prev_2:
            late_from_prev = True
            late_reason = late_reason_2
            late_misfires = list(misfires)
            misfires = []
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
    if late_from_prev:
        result["late_from_previous_step"] = True
        result["late_attribution"] = late_reason
        result["late_misfires"] = late_misfires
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
        if step.get("part_not_done"):
            result["part_not_done"] = True
            if step.get("expected_not_done_reason"):
                result["expected_not_done_reason"] = step["expected_not_done_reason"]
    else:
        ok, vacuous_reason = _positive_effect(
            step, before, state, attempt=used, before_state=before_rec.get("state")
        )
        if not ok:
            result.update(
                outcome="blocked",
                capability=step["needs"][0],
                claimed=False,
                evidence=[vacuous_reason],
                vacuous=True,
            )
            if step.get("part_not_done"):
                result["part_not_done"] = True
        else:
            int_kinds, int_reasons = _interruption_checks(step, used)
            if int_kinds:
                result.update(
                    outcome="interrupted",
                    interrupted=True,
                    interruption_kinds=int_kinds,
                    spoke_when_silent=("sound" in int_kinds),
                    capability=step["needs"][0],
                    claimed=False,
                    evidence=int_reasons,
                )
            else:
                result.update(outcome=outcome)
                if step.get("expect_refusal"):
                    result["negative_pass"] = True

    result["actually_spoken"] = _actually_spoken(used)
    result["family"] = step_family(step)
    result["last_word_to_input_ms"] = last_word_to_input_ms(used)
    result["first_progress_ms"] = first_progress_ms(used)
    result["verified_ms"] = verified_completion_ms(used)
    said_list = used.get("say") or []
    heard_list = used.get("heard") or []
    result["word_recall"] = recall(" ".join(said_list), " ".join(heard_list)) if said_list else 1.0
    result["heard"] = heard_list
    if used.get("audio_source"):
        result["audio_source"] = used["audio_source"]
    if used.get("audio_files"):
        result["audio_files"] = list(used["audio_files"])
    if used.get("observe_wait_ms") is not None:
        result["observe_wait_ms"] = used["observe_wait_ms"]
    if used.get("paint_wait_ms") is not None:
        result["paint_wait_ms"] = used["paint_wait_ms"]
    if used.get("paint_changed") is not None:
        result["paint_changed"] = bool(used["paint_changed"])
    if result.get("outcome") == "blocked":
        fail_stage = stage(used, missed, wrong or misfires or unjournaled)
        changed = side_effects(before_rec.get("state"), used.get("state"), step=step)
        bkind = classify_blocked(step, used, fail_stage, fixture_changed=changed)
        result["blocked_kind"] = bkind
        if bkind == "refused_or_asked" and not result.get("part_not_done"):
            result["outcome"] = "refused"

    if unseen:
        result["unobservable"] = unseen
    if unjudgeable_reason:
        result["unobservable_reason"] = unjudgeable_reason
    if record.get("event") and not record.get("event_applied") and "note" not in result:
        result["note"] = f"disturbance {record['event']!r} not reproduced in the real fixture"
    return result, used, missed, wrong or misfires or unjournaled


_AFTER_PAINT_RE = re.compile(r"^after-paint-(\d+)-(\d+)\.png$")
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
        m_paint = _AFTER_PAINT_RE.match(name)
        m_after = _AFTER_LOOK_RE.match(name) if not m_paint else None
        m_look = _LOOK_RE.match(name) if not (m_paint or m_after) else None
        if m_paint:
            ts, out = int(m_paint.group(1)), int(m_paint.group(2))
            key = (2, ts)
        elif m_after:
            ts, out = int(m_after.group(1)), int(m_after.group(2))
            key = (1, ts)
        elif m_look:
            out, ts = int(m_look.group(1)), int(m_look.group(2))
            key = (0, ts)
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
    if event_name == "lagging-frame":
        lag_ms = int(args.get("lag_ms", 250))
        args["lag_ms"] = lag_ms
        args.setdefault("auto_settle_ms", lag_ms)
    return args


_EDITOR_FILE_WATCH_MAP = {
    "files.pi_doc": "files.pi_doc",
    "files.editor_doc": "files.editor_doc",
    "files.doc_note": "files.Documents/note.txt",
    "files.saved_notes": "files.saved_notes",
}


def _editor_observe_config(scenario, step):
    """Return (observe_wait_ms, watch_keys, paint_wait_ms) for real-app editor file/draft steps."""
    if not scenario.get("real_app"):
        return (int(step.get("observe_wait_ms", 0)), [], int(step.get("paint_wait_ms", 0)))
    watch = []
    for k in list(step.get("require_change") or []):
        raw = _EDITOR_FILE_WATCH_MAP.get(k)
        if raw and raw not in watch:
            watch.append(raw)
    explicit_wait = step.get("observe_wait_ms")
    if explicit_wait is not None:
        wait_ms = int(explicit_wait)
        if wait_ms > 0 and not watch:
            for k in list((step.get("expect") or {}).keys()):
                raw = _EDITOR_FILE_WATCH_MAP.get(k)
                if raw and raw not in watch:
                    watch.append(raw)
    else:
        wait_ms = 8000 if watch else 0
    paint_ms = int(step.get("paint_wait_ms", 2000 if wait_ms > 0 else 0))
    return (wait_ms, watch, paint_ms)


def plan(names, include_heldout=False):
    out = []
    # Never read scenarios/heldout/ unless --include-heldout is explicitly set.
    all_files = scenario_files(include_heldout=include_heldout)
    for f in all_files:
        s = load(f)
        if names and s["name"] not in names:
            continue
        fixture = s.get("fixture", {})
        step_rows = []
        for i, step in enumerate(s["step"], 1):
            obs_wait_ms, obs_watch, paint_wait_ms = _editor_observe_config(s, step)
            step_rows.append(
                {
                    "index": i,
                    "family": step_family(step),
                    "needs": list(step.get("needs", [])),
                    "commit_wait_ms": int(
                        step.get(
                            "commit_wait_ms",
                            4500
                            if (
                                "live-text-edit" in (step.get("needs") or [])
                                or step_family(step) == "dictate"
                            )
                            else 0,
                        )
                    ),
                    "observe_wait_ms": obs_wait_ms,
                    "observe_watch_keys": obs_watch,
                    "paint_wait_ms": paint_wait_ms,
                    "say": step.get("say", []),
                    "recover": step.get("recover", []),
                    "event": step.get("event"),
                    "event_args": _event_args(s, step.get("event")),
                }
            )
        out.append(
            {
                "name": s["name"],
                "file": str(f.relative_to(REPO)),
                "source": s.get("source", ""),
                "task_kind": s.get("task_kind", "outcome"),
                "real_app": bool(s.get("real_app", False)),
                "fresh_profile": bool(s.get("fresh_profile", False)),
                "browsers": list(s.get("browsers", [])),
                "requires_bins": list(s.get("requires_bins", [])),
                "requires_any_bin": list(s.get("requires_any_bin", [])),
                "requires_packages": s.get("requires_packages", ""),
                "local_pages": dict(s.get("local_pages", {})),
                "fixture_app": fixture.get("fixture_app"),
                "fixture_args": [str(a) for a in fixture.get("fixture_args", [])],
                "launch_on_demand": bool(fixture.get("launch_on_demand", False)),
                "desktop_name": fixture.get("desktop_name"),
                "steps": step_rows,
            }
        )
    if names:
        # Named scenarios run in the order given, so a scenario can be
        # proven both as the session's first and after others.
        out.sort(key=lambda row: list(names).index(row["name"]))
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


def strict_gate_failures(card, *, rig_exit=0, min_pass_rate=None, require_all_pass=False):
    """Return failure reasons for `--strict` CI / smoke gating (empty list = pass)."""
    failures = []
    if rig_exit:
        failures.append(f"rig process exited with status {rig_exit}")
    steps = card.get("steps") or []
    totals = card.get("totals") or {}
    if not steps:
        failures.append("zero steps executed")
    wrong = int(totals.get("wrong", 0))
    if wrong > 0:
        failures.append(f"{wrong} wrong action(s)")
    unjudgeable = len(card.get("unjudgeable") or [])
    if unjudgeable > 0:
        failures.append(f"{unjudgeable} unjudgeable step(s)")
    rig_contam = int(((card.get("tasks") or {}).get("rig_contaminated") or {}).get("count", 0))
    if rig_contam > 0:
        failures.append(f"{rig_contam} rig-contaminated scenario(s)")
    worker_lost = int(card.get("worker_lost", 0))
    if worker_lost > 0:
        failures.append(f"{worker_lost} step(s) lost the seat worker")
    passed = int(totals.get("hands_free", 0)) + int(totals.get("recovered", 0))
    if require_all_pass and steps and passed < len(steps):
        failures.append(f"{len(steps) - passed} of {len(steps)} step(s) did not pass")
    if min_pass_rate is not None and steps:
        rate = passed / len(steps)
        if rate < float(min_pass_rate):
            failures.append(f"step pass rate {rate:.1%} below minimum {float(min_pass_rate):.1%}")
    return failures


def build(
    run_dir,
    ledger_dir,
    card_path,
    commit,
    include_heldout=False,
    *,
    ledger_shots=True,
    rig_exit=0,
):
    steps_path = run_dir / "steps.jsonl"
    if steps_path.exists():
        records = [json.loads(line) for line in steps_path.read_text().splitlines() if line]
    else:
        records = []
    skipped = [r for r in records if r.get("skipped")]
    records_by_key = {(r["scenario"], r["index"]): r for r in records if not r.get("skipped")}
    worker_lost = sum(
        1
        for r in records
        if not r.get("skipped")
        and any(a.get("worker_alive") is False for a in (r.get("attempts") or []))
    )
    prof = profile(include_heldout=include_heldout)
    by_name = {}
    for f in scenario_files(include_heldout=include_heldout):
        s = load(f)
        by_name[s["name"]] = (f, s)
    run_id = run_dir.name
    meta = json.loads((run_dir / "run.json").read_text()) if (run_dir / "run.json").exists() else {}
    is_transcript = meta.get("audio") is False or meta.get("audio_source") == "transcript"
    # Never copy PNGs into the git-tracked docs/benchmarks/ledger/shots/ for
    # transcript runs even if the caller did not pass --no-ledger-shots.
    repo_ledger = (REPO / "docs/benchmarks/ledger").resolve()
    copy_ledger_shots = bool(ledger_shots) and not (
        is_transcript and ledger_dir is not None and ledger_dir.resolve() == repo_ledger
    )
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
            prev_step = None
            prev_record = None
            for i, step in enumerate(scenario["step"], 1):
                record = records_by_key.get((name, i))
                if record is None:
                    prev_step = step
                    prev_record = None
                    continue
                result, used, missed, wrong = judge(
                    prof, scenario, step, record, prev_step=prev_step, prev_record=prev_record
                )
                prev_step = step
                prev_record = record
                result["scenario"], result["index"] = name, i
                steps.append(result)
                fam = result["family"]
                if result.get("last_word_to_input_ms") is not None:
                    latency_by_family.setdefault(fam, []).append(result["last_word_to_input_ms"])
                if result.get("first_progress_ms") is not None:
                    latency.setdefault("last syllable to first visible progress", []).append(
                        result["first_progress_ms"]
                    )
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
                        "accessibility": record.get("accessibility")
                        or meta.get("accessibility")
                        or "off",
                        "scenario": name,
                        "task_kind": scenario.get("task_kind", "outcome"),
                        "real_app": bool(scenario.get("real_app", False)),
                        "file": str(path.relative_to(REPO)),
                        "demonstration": scenario.get("title", ""),
                        "source": scenario.get("source", ""),
                        "step": i,
                        "family": fam,
                        "step_note": step.get("note", ""),
                        "said": used.get("say", []),
                        "heard": used.get("heard", []),
                        "word_recall": result.get("word_recall"),
                        "audio_source": used.get(
                            "audio_source", meta.get("audio_source", "synthetic")
                        ),
                        "ghost_said": used.get("spoken", []),
                        "drawn_answers": used.get("drawn_answers"),
                        "actually_spoken": _actually_spoken(used),
                        "interrupted": bool(result.get("interrupted", False)),
                        "interruption_kinds": result.get("interruption_kinds", []),
                        "spoke_when_silent": bool(result.get("spoke_when_silent", False)),
                        "part_not_done": bool(result.get("part_not_done", False)),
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
                        "observe_wait_ms": result.get("observe_wait_ms"),
                        "paint_wait_ms": result.get("paint_wait_ms"),
                        "paint_changed": result.get("paint_changed"),
                        "screenshot": None,
                        "status": "open",
                    }
                    ledger.append(entry)
                    if ledger_dir and copy_ledger_shots:
                        target = ledger_dir / "shots" / run_id / f"{name}-{i}.png"
                        picture_jobs.append((entry, used.get("screenshots", []), target))
            if steps:
                first_rec = records_by_key.get((name, 1), {})
                start_open = int(first_rec.get("start_open_windows") or 0)
                start_titles = list(first_rec.get("start_open_window_titles") or [])
                activities.append(
                    {
                        "activity": activity,
                        "scenario": name,
                        "task_kind": scenario.get("task_kind", "outcome"),
                        "real_app": bool(scenario.get("real_app", False)),
                        "rig_contaminated": start_open > 0,
                        "start_open_windows": start_open,
                        "start_open_window_titles": start_titles,
                        "steps": steps,
                    }
                )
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
    step_audio_sources = sorted(
        {
            s.get("audio_source", meta.get("audio_source", "synthetic"))
            for act in activities
            for s in act["steps"]
        }
    )
    transcript_run = is_transcript or (
        bool(step_audio_sources) and all(src == "transcript" for src in step_audio_sources)
    )
    run_audio = False if transcript_run else bool(meta.get("audio", True))
    run_audio_source = (
        "transcript"
        if transcript_run
        else (
            meta.get("audio_source")
            or (step_audio_sources[0] if len(step_audio_sources) == 1 else "synthetic")
        )
    )
    hello = {
        "driver": meta.get(
            "driver",
            "transcript loop (skip-audio)" if transcript_run else "real loop",
        ),
        "simulated": bool(meta.get("simulated", False)),
        "audio": run_audio,
        "capabilities": [],
    }
    card = day.score(prof, activities, latency, hello, latency_by_family=latency_by_family)
    arm = str(meta.get("accessibility") or "").strip().lower()
    if arm not in ("on", "off"):
        step_arms = {
            str(r.get("accessibility") or "").strip().lower()
            for r in records
            if r.get("accessibility") in ("on", "off")
        }
        arm = next(iter(step_arms)) if len(step_arms) == 1 else "off"
    card["source"] = meta.get(
        "source", "transcript loop (skip-audio)" if transcript_run else "real"
    )
    card["audio"] = run_audio
    card["audio_source"] = run_audio_source
    card["rig_exit"] = int(rig_exit)
    card["worker_lost"] = worker_lost
    card["run_id"] = run_id
    card["commit"] = commit or meta.get("commit") or ""
    card["accessibility"] = arm
    for s in card["steps"]:
        s["accessibility"] = arm
    audio_sources = sorted(
        {s.get("audio_source", meta.get("audio_source", "synthetic")) for s in card["steps"]}
    )
    recalls = [s["word_recall"] for s in card["steps"] if s.get("word_recall") is not None]
    if recalls:
        recorded_steps = sum(
            1
            for s in card["steps"]
            if s.get("audio_source", meta.get("audio_source", "synthetic")) in ("recorded", "mixed")
        )
        heard_vs_said = [
            {
                "step": f"{s['scenario']} {s['index']}",
                "audio_source": s.get("audio_source", meta.get("audio_source", "synthetic")),
                "recall": round(s.get("word_recall", 1.0), 3),
                "said": s.get("say", []),
                "heard": s.get("heard", []),
            }
            for s in card["steps"]
            if s.get("say")
            and (
                s.get("audio_source", meta.get("audio_source", "synthetic"))
                in ("recorded", "mixed")
                or (s.get("word_recall") if s.get("word_recall") is not None else 1.0) < 0.85
            )
        ]
        card["speech_recognition"] = {
            "audio_sources": audio_sources,
            "utterance_steps": len(recalls),
            "recorded_steps": recorded_steps,
            "synthetic_steps": len(recalls) - recorded_steps,
            "mean_word_recall": sum(recalls) / len(recalls),
            "exact_or_high_recall": sum(1 for r in recalls if r >= 0.85),
            "low_recall": [
                {
                    "step": f"{s['scenario']} {s['index']}",
                    "recall": round(s["word_recall"], 3),
                    "said": s.get("say", []),
                    "heard": s.get("heard", []),
                }
                for s in card["steps"]
                if (s.get("word_recall") if s.get("word_recall") is not None else 1.0) < 0.85
            ],
            "heard_vs_said": heard_vs_said,
        }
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
    is_transcript = (
        card.get("audio") is False
        or card.get("audio_source") == "transcript"
        or meta.get("audio") is False
        or meta.get("audio_source") == "transcript"
    )
    source_label = meta.get(
        "source", "transcript loop (skip-audio)" if is_transcript else "real loop"
    )
    arm = card.get("accessibility") or meta.get("accessibility") or "off"
    audio_note = (
        ", **audio: false (`audio_source=transcript`; do NOT mix with real-audio headline scores)**"
        if is_transcript
        else ""
    )
    lines = [
        f"<!-- {source_label}. Never merge these numbers with the fake driver's (fake.py)"
        + (" or with real-audio headline scores." if is_transcript else ".")
        + " -->",
        f"Source: **{source_label}**, run `{run_id}`"
        + (f" at {meta['commit'][:8]}" if meta.get("commit") else "")
        + (f", Jev {meta['jev']}" if meta.get("jev") else "")
        + f", accessibility: **{arm}**"
        + audio_note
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
    sr = card.get("speech_recognition")
    if sr and any(src not in ("synthetic", "transcript") for src in sr.get("audio_sources", [])):
        lines += [
            "",
            f"## Speech recognition ({', '.join(sr['audio_sources'])})",
            "",
            f"Mean word recall: {sr['mean_word_recall'] * 100:.1f}%"
            f" ({sr['exact_or_high_recall']} of {sr['utterance_steps']} steps >= 85%;"
            f" recorded: {sr.get('recorded_steps', 0)},"
            f" synthetic: {sr.get('synthetic_steps', 0)}).",
            "",
            "| Step | Source | Recall | Said | Heard |",
            "|---|---|---:|---|---|",
        ]
        for row in sr.get("heard_vs_said", [])[:30]:
            said_s = " / ".join(row.get("said") or []).replace("|", "\\|")
            heard_s = " / ".join(row.get("heard") or []).replace("|", "\\|") or "(nothing)"
            lines.append(
                f"| {row['step']} | {row.get('audio_source', 'recorded')} |"
                f" {row['recall'] * 100:.0f}% | {said_s} | {heard_s} |"
            )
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
        tasks = card.get("tasks") or {}
        hl = tasks.get("headline") or {"completed": 0, "total": 0, "rate": 0.0}
        all_t = tasks.get("all") or hl
        primary = hl if hl["total"] > 0 else all_t
        f.write(
            f"\n## Run {run_id}\n\n"
            f"{meta.get('date', '')} · commit {str(meta.get('commit', ''))[:8]} · Jev"
            f" {meta.get('jev', '?')} · **Tasks (1st try):"
            f" {primary['completed']}/{primary['total']}"
            f" ({primary['rate'] * 100:.1f}%)** · Steps: {t['hands_free']} hands-free"
            f" ({t.get('positive_passes', t['hands_free'])} positive,"
            f" {t.get('negative_passes', 0)} negative), {t['recovered']}"
            f" recovered, {t.get('refused', 0)} refused, {t.get('interrupted', 0)} interrupted,"
            f" {t['wrong']} wrong, {t['blocked']} blocked\n"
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


def _load_arm_card(path: Path, include_heldout: bool = False):
    """Load a scorecard dict and metadata from a run directory or scorecard.json path."""
    p = Path(path).resolve()
    if p.is_file():
        card = json.loads(p.read_text(encoding="utf-8"))
        run_dir = p.parent
    else:
        run_dir = p
        card_json = run_dir / "scorecard.json"
        if card_json.is_file():
            card = json.loads(card_json.read_text(encoding="utf-8"))
        else:
            card, _ = build(run_dir, None, None, None, include_heldout=include_heldout)
    meta_path = run_dir / "run.json"
    meta = json.loads(meta_path.read_text(encoding="utf-8")) if meta_path.is_file() else {}
    arm = (card.get("accessibility") or meta.get("accessibility") or "off").strip().lower()
    if arm not in ("on", "off"):
        arm = "off"
    commit = card.get("commit") or meta.get("commit") or ""
    run_id = card.get("run_id") or run_dir.name
    return {
        "card": card,
        "meta": meta,
        "arm": arm,
        "commit": commit,
        "run_id": run_id,
        "field_sources": _field_sources(run_dir),
    }


def _field_sources(run_dir):
    """Count FocusField presses by where the pressed place came from
    (Pixels, Offered, Both) over every trace in a run's step records."""
    counts = {}

    def walk(value):
        if isinstance(value, dict):
            source = value.get("field_source")
            if isinstance(source, str) and source:
                counts[source] = counts.get(source, 0) + 1
            for v in value.values():
                walk(v)
        elif isinstance(value, list):
            for v in value:
                walk(v)

    steps = Path(run_dir) / "steps.jsonl"
    if steps.is_file():
        for line in steps.read_text(encoding="utf-8").splitlines():
            try:
                walk(json.loads(line))
            except json.JSONDecodeError:
                continue
    return counts


def _fmt_sources(counts):
    return "/".join(str(counts.get(k, 0)) for k in ("Pixels", "Offered", "Both"))


def _fmt_ms(block, field):
    if not block or block.get(field) is None:
        return "—"
    return f"{block[field]:.0f} ms"


def _fmt_delta_num(a, b, unit=""):
    if a is None or b is None:
        return "—"
    d = b - a
    sign = "+" if d > 0 else ""
    if isinstance(d, float) and not d.is_integer():
        return f"{sign}{d:.1f}{unit}"
    return f"{sign}{int(round(d))}{unit}"


def compare_arms(run_a, run_b, *, out_path=None, json_path=None, include_heldout=False):
    """Compare two runs (accessibility off vs on) side by side, discordant scenarios first."""
    a = _load_arm_card(run_a, include_heldout=include_heldout)
    b = _load_arm_card(run_b, include_heldout=include_heldout)
    # Place accessibility=off on the left and accessibility=on on the right when distinct.
    if a["arm"] == "on" and b["arm"] == "off":
        off_arm, on_arm = b, a
    else:
        off_arm, on_arm = a, b

    off_c, on_c = off_arm["card"], on_arm["card"]
    off_tasks = (off_c.get("tasks") or {}).get("by_scenario") or []
    on_tasks = (on_c.get("tasks") or {}).get("by_scenario") or []
    off_by_s = {r["scenario"]: r for r in off_tasks}
    on_by_s = {r["scenario"]: r for r in on_tasks}
    all_scens = sorted(set(off_by_s) | set(on_by_s))

    warnings = []
    if off_arm["commit"] and on_arm["commit"] and off_arm["commit"] != on_arm["commit"]:
        warnings.append(
            f"commit mismatch: OFF={off_arm['commit'][:8]} vs ON={on_arm['commit'][:8]}"
        )
    if set(off_by_s) != set(on_by_s):
        only_off = sorted(set(off_by_s) - set(on_by_s))
        only_on = sorted(set(on_by_s) - set(off_by_s))
        warnings.append(
            f"scenario set mismatch: only in OFF={only_off or 'none'},"
            f" only in ON={only_on or 'none'}"
        )
    for label, arm_obj in (("OFF", off_arm), ("ON", on_arm)):
        contam = ((arm_obj["card"].get("tasks") or {}).get("rig_contaminated") or {}).get(
            "count", 0
        )
        if contam:
            warnings.append(f"{label} run has {contam} rig-contaminated scenario(s)")

    per_scenario = []
    for name in all_scens:
        r_off = off_by_s.get(name)
        r_on = on_by_s.get(name)
        pass_off = bool(r_off and r_off.get("status") == "completed")
        pass_on = bool(r_on and r_on.get("status") == "completed")
        if pass_on and not pass_off:
            diff = "ON only"
            rank = 0
        elif pass_off and not pass_on:
            diff = "OFF only"
            rank = 1
        elif pass_off and pass_on:
            diff = "both passed"
            rank = 2
        else:
            diff = "neither passed"
            rank = 3
        kind = (r_on or r_off or {}).get("task_kind", "outcome")
        per_scenario.append(
            {
                "scenario": name,
                "task_kind": kind,
                "diff": diff,
                "discordant": rank in (0, 1),
                "_rank": rank,
                "off": r_off,
                "on": r_on,
            }
        )
    per_scenario.sort(key=lambda r: (r["_rank"], r["scenario"]))
    for r in per_scenario:
        r.pop("_rank", None)

    def _arm_summary(card):
        tasks = card.get("tasks") or {}
        hl = tasks.get("headline") or {"completed": 0, "total": 0, "rate": 0.0}
        all_t = tasks.get("all") or hl
        primary = hl if hl.get("total", 0) > 0 else all_t
        totals = card.get("totals") or {}
        ht = card.get("headline_timing_ms") or {}
        fvp = ht.get("first_visible_progress_ms")
        vc = ht.get("verified_completion_ms")
        return {
            "tasks_completed": primary.get("completed", 0),
            "tasks_total": primary.get("total", 0),
            "tasks_rate": primary.get("rate", 0.0),
            "tasks_label": "whole tasks" if hl.get("total", 0) > 0 else "diagnostic scenarios",
            "steps_hands_free": totals.get("hands_free", 0),
            "steps_positive": totals.get("positive_passes", totals.get("hands_free", 0)),
            "steps_negative": totals.get("negative_passes", 0),
            "steps_total": len(card.get("steps") or []),
            "step_score": float(card.get("day_score", 0.0)),
            "wrong": totals.get("wrong", 0),
            "refused": totals.get("refused", 0),
            "interrupted": totals.get("interrupted", 0),
            "first_visible_progress_ms": fvp,
            "verified_completion_ms": vc,
        }

    s_off = _arm_summary(off_c)
    s_on = _arm_summary(on_c)
    discordant_on = sum(1 for r in per_scenario if r["diff"] == "ON only")
    discordant_off = sum(1 for r in per_scenario if r["diff"] == "OFF only")

    commit_str = (
        off_arm["commit"][:8]
        if off_arm["commit"] and off_arm["commit"] == on_arm["commit"]
        else f"{off_arm['commit'][:8] or '?'} vs {on_arm['commit'][:8] or '?'}"
    )
    lines = [
        "# Accessibility Two-Arm Comparison (OFF vs ON)",
        "",
        f"Commit: `{commit_str}` | OFF run: `{off_arm['run_id']}`"
        f" (`accessibility={off_arm['arm']}`)"
        f" | ON run: `{on_arm['run_id']}` (`accessibility={on_arm['arm']}`)",
        "",
    ]
    if warnings:
        for w in warnings:
            lines.append(f"> **WARNING:** {w}")
        lines.append("")

    off_fvp = s_off["first_visible_progress_ms"]
    on_fvp = s_on["first_visible_progress_ms"]
    med_delta = _fmt_delta_num(
        off_fvp.get("median") if off_fvp else None,
        on_fvp.get("median") if on_fvp else None,
        " ms",
    )
    p95_delta = _fmt_delta_num(
        off_fvp.get("p95") if off_fvp else None,
        on_fvp.get("p95") if on_fvp else None,
        " ms",
    )
    lines += [
        "| Metric | Accessibility OFF | Accessibility ON | Delta (ON - OFF) |",
        "|---|---:|---:|---:|",
        f"| Whole tasks (1st try) | {s_off['tasks_completed']}/{s_off['tasks_total']}"
        f" ({s_off['tasks_rate'] * 100:.1f}%) | {s_on['tasks_completed']}/{s_on['tasks_total']}"
        f" ({s_on['tasks_rate'] * 100:.1f}%) |"
        f" {_fmt_delta_num(s_off['tasks_completed'], s_on['tasks_completed'])} |",
        f"| Steps hands-free (1st try) | {s_off['steps_hands_free']}/{s_off['steps_total']}"
        f" ({s_off['steps_positive']} pos, {s_off['steps_negative']} neg) |"
        f" {s_on['steps_hands_free']}/{s_on['steps_total']}"
        f" ({s_on['steps_positive']} pos, {s_on['steps_negative']} neg) |"
        f" {_fmt_delta_num(s_off['steps_hands_free'], s_on['steps_hands_free'])} |",
        f"| Diagnostic step score | {s_off['step_score'] * 100:.1f}% |"
        f" {s_on['step_score'] * 100:.1f}% |"
        f" {_fmt_delta_num(s_off['step_score'] * 100, s_on['step_score'] * 100, ' pp')} |",
        f"| Wrong actions | {s_off['wrong']} | {s_on['wrong']} |"
        f" {_fmt_delta_num(s_off['wrong'], s_on['wrong'])} |",
        f"| Needless refusals / questions | {s_off['refused']} | {s_on['refused']} |"
        f" {_fmt_delta_num(s_off['refused'], s_on['refused'])} |",
        f"| Needless interruptions | {s_off['interrupted']} | {s_on['interrupted']} |"
        f" {_fmt_delta_num(s_off['interrupted'], s_on['interrupted'])} |",
        f"| Time to visible progress (median) | {_fmt_ms(off_fvp, 'median')} |"
        f" {_fmt_ms(on_fvp, 'median')} | {med_delta} |",
        f"| Time to visible progress (p95) | {_fmt_ms(off_fvp, 'p95')} |"
        f" {_fmt_ms(on_fvp, 'p95')} | {p95_delta} |",
        f"| Field presses by source (Pixels/Offered/Both) |"
        f" {_fmt_sources(off_arm['field_sources'])} | {_fmt_sources(on_arm['field_sources'])} | |",
        "",
        f"Discordant scenarios (passed in one arm only): **{discordant_on + discordant_off}**"
        f" (ON only: {discordant_on}, OFF only: {discordant_off}).",
        "",
        "| Scenario | Kind | Arm result | OFF | ON |",
        "|---|---|---|---|---|",
    ]

    def _fmt_scen_cell(row):
        if not row:
            return "—"
        st = row.get("status", "?")
        sp = row.get("steps_passed", 0)
        tot = row.get("steps_total", 0)
        wr = row.get("wrong_steps", 0)
        extra = f", {wr} wrong" if wr else ""
        return f"{st} ({sp}/{tot}{extra})"

    for row in per_scenario:
        diff_cell = f"**{row['diff']}**" if row["discordant"] else row["diff"]
        lines.append(
            f"| `{row['scenario']}` | {row['task_kind']} | {diff_cell} |"
            f" {_fmt_scen_cell(row['off'])} | {_fmt_scen_cell(row['on'])} |"
        )
    text = "\n".join(lines) + "\n"
    report = {
        "commit": commit_str,
        "warnings": warnings,
        "off": {
            "run_id": off_arm["run_id"],
            "arm": off_arm["arm"],
            "field_sources": off_arm["field_sources"],
            **s_off,
        },
        "on": {
            "run_id": on_arm["run_id"],
            "arm": on_arm["arm"],
            "field_sources": on_arm["field_sources"],
            **s_on,
        },
        "discordant_count": discordant_on + discordant_off,
        "discordant_on_only": discordant_on,
        "discordant_off_only": discordant_off,
        "scenarios": per_scenario,
    }
    if out_path:
        Path(out_path).parent.mkdir(parents=True, exist_ok=True)
        Path(out_path).write_text(text, encoding="utf-8")
    if json_path:
        Path(json_path).parent.mkdir(parents=True, exist_ok=True)
        Path(json_path).write_text(
            json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
        )
    return report, text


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
    b.add_argument(
        "--no-ledger-shots",
        action="store_true",
        help="Do not copy raw frame PNGs into <ledger>/shots/ (keeps ledger compact for git)",
    )
    b.add_argument(
        "--rig-exit",
        type=int,
        default=0,
        help="Exit status of the Rust e2e runner process (propagated as failure)",
    )
    b.add_argument(
        "--strict",
        action="store_true",
        help="Exit non-zero on rig crash, zero steps, wrong actions, or unjudgeable/rig failures",
    )
    b.add_argument(
        "--min-pass-rate",
        type=float,
        default=None,
        help="Minimum step pass rate in [0.0, 1.0] (implies strict exit code checking)",
    )
    b.add_argument(
        "--require-all-pass",
        action="store_true",
        help="Fail unless every executed step passed (implies strict exit code checking)",
    )
    cmp_p = sub.add_parser("compare")
    cmp_p.add_argument("run_a", type=Path)
    cmp_p.add_argument("run_b", type=Path)
    cmp_p.add_argument("--out", type=Path)
    cmp_p.add_argument("--json", type=Path)
    cmp_p.add_argument("--include-heldout", action="store_true")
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
    if args.command == "compare":
        _, text = compare_arms(
            args.run_a,
            args.run_b,
            out_path=args.out,
            json_path=args.json,
            include_heldout=args.include_heldout,
        )
        print(text, end="")
        return 0
    card, _ = build(
        args.run_dir.resolve(),
        args.ledger.resolve() if args.ledger else None,
        args.card,
        args.commit,
        include_heldout=args.include_heldout,
        ledger_shots=not args.no_ledger_shots,
        rig_exit=args.rig_exit,
    )
    if args.strict or args.min_pass_rate is not None or args.require_all_pass:
        failures = strict_gate_failures(
            card,
            rig_exit=args.rig_exit,
            min_pass_rate=args.min_pass_rate,
            require_all_pass=args.require_all_pass,
        )
        if failures:
            print(
                f"score.py: STRICT GATE FAILED: {'; '.join(failures)}",
                file=sys.stderr,
            )
            return args.rig_exit if (args.rig_exit and len(failures) == 1) else 1
    if args.rig_exit:
        return args.rig_exit
    return 0


if __name__ == "__main__":
    sys.exit(main())
