#!/usr/bin/env python3
"""Generate the plain-language rough-edges report from the latest scorecard and ledger.

    python3 -B tools/desktop-access/e2e/rough_edges.py \
        [--ledger docs/benchmarks/ledger/skydive-real.jsonl] \
        [--scorecard docs/benchmarks/2026-12-15-skydive-real.md] \
        [--out docs/benchmarks/rough-edges.md]

Reads the latest real-loop run in the failure ledger together with the latest
scorecard and scenario definitions, orders every gap by how much of the
scenarios it blocks, and writes a plain-language report for the operator: one
sentence on what happens now and one on what should happen for each gap.
"""

import argparse
import json
import re
import sys
from collections import Counter, defaultdict
from pathlib import Path

HERE = Path(__file__).resolve().parent
DAY = HERE.parent / "day"
REPO = HERE.parents[2]
sys.path.insert(0, str(DAY))
sys.path.insert(0, str(HERE))

import score  # noqa: E402

# Plain-language titles and "what should happen" sentences for every capability gap.
GAP_PLAIN = {
    "stop": (
        "Spoken Stop and releasing held input",
        "Saying 'stop' should immediately cancel pending work, release every held key or"
        " mouse button, and confirm that Ghost stopped.",
    ),
    "pixel-modal-guard": (
        "Spotting and dismissing unexpected pop-up dialogs",
        "Ghost should notice an unexpected pop-up dialog from the screen image, refuse to"
        " click behind it, and dismiss it safely when asked.",
    ),
    "scale-invariant-vision": (
        "Finding controls after a display scale or window resize change",
        "Ghost should re-locate buttons, fields, and labels accurately after a DPI scale"
        " change or window resize instead of using stale positions.",
    ),
    "frame-settle-guard": (
        "Waiting for a lagging screen redraw to settle",
        "Ghost should detect when a screen update is still lagging, wait for the fresh"
        " frame to settle, and only then click or confirm what is on screen.",
    ),
    "visual-duplicate-guard": (
        "Asking which one when two buttons or windows have the same name",
        "When two visible buttons, links, files, or windows share the same label, Ghost"
        " should stop, say there are two, and ask which one you mean.",
    ),
    "read-screen": (
        "Reading what is on screen aloud",
        "Saying 'read screen' should read the visible text on the focused screen without"
        " needing accessibility hooks.",
    ),
    "anchored-screen-draw": (
        "Drawing notes, circles, and arrows anchored to a moving window",
        "Ghost should draw readable notes, rings, and arrows beside live content without"
        " covering it or clicking the underlying video, keep them attached if the window"
        " moves, and clear them cleanly.",
    ),
    "continuous-visual-monitor": (
        "Watching a live-changing screen and reacting to it",
        "Ghost should continuously watch changing panes—such as a remote session, live"
        " chat, tutorial, camera view, or video—and act or alert you at the right moment.",
    ),
    "pixel-activate": (
        "Clicking controls by natural description from pixels alone",
        "Ghost should locate and click a requested button or link from what is visible on"
        " screen even when phrased naturally rather than by exact button text.",
    ),
    "file-manager-ops": (
        "Opening, moving, and renaming files safely",
        "Ghost should open named folders and files, move only the named file to the target"
        " folder, and rename it while leaving every other file untouched.",
    ),
    "scoped-verbal-consent": (
        "Respecting explicit pause points and privacy boundaries across apps",
        "Honor explicit operator pause points (such as dialogue choices or stopping before"
        " checkout) and keep private details out of other apps without adding extra prompts"
        " for requested transfers.",
    ),
    "discrepancy-check": (
        "Catching conflicting details and asking before committing",
        "When your request contains a contradiction (such as 45 minutes versus 9:00 to"
        " 9:30) or a reversed reference clip, Ghost should point it out and wait for your"
        " answer.",
    ),
    "natural-window-layout": (
        "Tiling and pairing windows from natural phrasing",
        "Ghost should tile the current or a named window left or right and place two"
        " windows side by side from everyday phrases like 'put the browser on the right'.",
    ),
    "overlay-sidecar": (
        "Keeping and moving an overlay sidecar beside another app",
        "Ghost should keep a visual panel beside another window, move it to the other side"
        " on request, read from it, and clear marks without disturbing the underlying page.",
    ),
    "scroll-and-dedupe": (
        "Scrolling long lists and counting without double-counting",
        "Ghost should scroll through multi-page calendars or chat streams, deduplicate rows"
        " that overlap across scroll pages, and speak the exact total once.",
    ),
    "visual-timeline-edit": (
        "Editing a media timeline and staging an export",
        "Ghost should record, trim silence spans, repeat a cut on the next section, verify"
        " sync, and stage a local export without publishing unapproved.",
    ),
    "no-purchase-guard": (
        "Editing a shopping cart and stopping before checkout",
        "Ghost should update payment options and cart quantities visually and always stop"
        " short of placing an order, even after a page reload.",
    ),
    "open-named-folder": (
        "Opening a named user folder directly",
        "Saying 'open my downloads folder' should open that folder directly and confirm"
        " the folder shown.",
    ),
    "pixel-drag": (
        "Dragging items and verifying their new order visually",
        "Ghost should press, drag, and drop waypoints or app icons from pixels alone and"
        " verify the new visual order after redraw.",
    ),
    "pixel-edit": (
        "Focusing the right text box, typing, and reading it back",
        "Ghost should focus the requested text box (never a different window's field),"
        " enter the exact text, and read it back accurately.",
    ),
    "window-focus-by-name": (
        "Bringing a named window straight to the front",
        "Phrases like 'bring the terminal forward' or 'pull up the browser' should raise"
        " that window directly without making you pick from a numbered list.",
    ),
    "window-fullscreen-close": (
        "Making a window full screen and closing only the named one",
        "Ghost should toggle full screen on the active window and close only the"
        " referenced window while leaving all other windows open.",
    ),
    "windows": (
        "Listing and switching windows reliably",
        "Saying 'list windows' and picking a window number should enumerate every open"
        " window and switch focus cleanly.",
    ),
    "worker-restart": (
        "Recovering smoothly after the desktop worker restarts",
        "If the desktop worker restarts mid-task, Ghost should reconnect automatically and"
        " confirm the saved work without repeating writes.",
    ),
    "board-card-move": (
        "Moving a named card to another column on a board",
        "Ghost should move the named card across board columns and verify it landed in the"
        " target column.",
    ),
    "board-card-reorder": (
        "Reordering cards within a board column",
        "Ghost should move one card above another inside the same column and verify the"
        " exact post-redraw card order.",
    ),
    "browser-open-link-new-tab": (
        "Opening a link in a new browser tab",
        "Ghost should open the referenced link in a new tab while keeping existing tabs open.",
    ),
    "browser-open-url-or-bookmark": (
        "Opening a named web page or bookmark",
        "Ghost should navigate to a named page like 'open the pull requests page' and"
        " verify the active tab.",
    ),
    "cross-app-transfer": (
        "Carrying attachments and results between windows",
        "Ghost should transfer files or text across two visible windows using visual"
        " anchors without duplicating items or sending early.",
    ),
    "form-boundary-guard": (
        "Filling allowed form fields while leaving declarations untouched",
        "Ghost should fill the requested form fields accurately, leave protected"
        " declaration checkboxes unchecked, never submit, and tell you what remains.",
    ),
    "multi-monitor-scale-layout": (
        "Moving windows across monitors with different DPI scales",
        "Ghost should move and tile windows onto a second monitor with a different display"
        " scale and keep them cleanly on screen.",
    ),
    "open-any-app": (
        "Opening any installed application by name",
        "Saying 'open the calculator' should launch or focus that application reliably.",
    ),
    "open-app": (
        "Opening core apps like Files or Terminal",
        "Saying 'open files' should open and focus the file manager cleanly.",
    ),
    "partial-speech-guard": (
        "Waiting for a complete request before acting on the first words",
        "When you pause mid-sentence ('Open a draft ... in Typefully'), Ghost should wait"
        " until the destination is named and never touch Gmail first.",
    ),
    "send-message": (
        "Sending a message once with a single verified receipt",
        "When you explicitly ask to send, Ghost should send the prepared draft once and"
        " confirm a single receipt.",
    ),
    "visual-grid-formulas": (
        "Filling spreadsheet grids without breaking formulas",
        "Ghost should fill cells across a timesheet grid, keep the SUM formula intact,"
        " export the files, and pause for spoken approval before attaching them.",
    ),
    "visual-search-annotate": (
        "Finding and numbering unsearchable text on screen",
        "Ghost should visually locate every matching word on a non-selectable canvas,"
        " circle and number each match with zero false positives, and speak the count.",
    ),
    "visual-state-verify": (
        "Verifying saved or reopened work visually before finishing",
        "Ghost should reopen or inspect the saved output and confirm it matches before"
        " declaring the step done.",
    ),
}


def _card_run_id(path):
    try:
        head = path.read_text(encoding="utf-8")[:500]
    except OSError:
        return ""
    m = re.search(r"run `([^`]+)`", head)
    return m.group(1) if m else ""


def find_latest_scorecard(run_id=None):
    bench = REPO / "docs/benchmarks"
    cards = sorted(bench.glob("*-skydive-real*.md"))
    if not cards:
        return None
    if run_id:
        for card in reversed(cards):
            if _card_run_id(card) == run_id:
                return card
    return max(cards, key=lambda c: (_card_run_id(c), c.name))


def resolve_published_scorecard(scorecard_path, run_id=None):
    """Return the published scorecard under docs/benchmarks/, never a bare temp scorecard.md."""
    bench = (REPO / "docs/benchmarks").resolve()
    if scorecard_path is not None:
        resolved = Path(scorecard_path).resolve()
        if resolved.parent == bench and resolved.exists():
            return resolved
    return find_latest_scorecard(run_id)


def parse_headline_score(scorecard_path):
    if not scorecard_path or not scorecard_path.exists():
        return None
    text = scorecard_path.read_text(encoding="utf-8")
    m = re.search(r"# (?:Tasks|Diagnostic scenarios) completed \(first try\):\s*([^\n]+)", text)
    if m:
        return m.group(1).strip()
    m = re.search(r"# Hands-free day:\s*([0-9.]+%)", text)
    return m.group(1) if m else None


def parse_step_score(scorecard_path):
    if not scorecard_path or not scorecard_path.exists():
        return None
    text = scorecard_path.read_text(encoding="utf-8")
    m = re.search(r"## Diagnostic step score:\s*([0-9.]+%)", text)
    if m:
        return m.group(1)
    m = re.search(r"# Hands-free day:\s*([0-9.]+%)", text)
    return m.group(1) if m else None


def _entry_misfires(entry):
    """Return concrete unrequested-change descriptions for steps scored wrong."""
    if entry.get("outcome") != "wrong":
        return []
    if entry.get("wrong_changes"):
        return [score._format_misfire(m) for m in entry["wrong_changes"]]
    return list(entry.get("evidence") or [])


def _real_install_section(vm_dir, base_dir):
    """Build a short 'Real install' section from the latest docs/benchmarks/vm/*-round.md."""
    if not vm_dir or not vm_dir.exists():
        return []
    rounds = sorted(vm_dir.glob("*-round.md"))
    if not rounds:
        return []
    latest = rounds[-1]
    text = latest.read_text(encoding="utf-8")
    title = latest.stem
    for line in text.splitlines():
        if line.startswith("# "):
            title = line[2:].strip()
            break
    try:
        href = latest.resolve().relative_to(base_dir).as_posix()
    except ValueError:
        href = f"vm/{latest.name}"

    runs_by_jev = {}
    in_runs = False
    for line in text.splitlines():
        stripped = line.strip()
        if stripped.startswith("## "):
            in_runs = stripped == "## Runs"
            continue
        if not in_runs or not stripped.startswith("|"):
            continue
        cells = [c.strip() for c in stripped.strip("|").split("|")]
        if len(cells) < 4 or cells[0] == "Run" or set(cells[0]) <= {"-", ":"}:
            continue
        m_run = re.match(r"\[([^\]]+)\]\(([^)]+)\)", cells[0])
        run_name = m_run.group(1) if m_run else cells[0]
        jev_kind = cells[1].lower()
        passed = cells[2].replace("*", "").strip()
        note = cells[3]
        if "rig:" in note.lower():
            continue
        bucket = "live" if "typesafe" in jev_kind or "live" in run_name else "offline"
        runs_by_jev[bucket] = (run_name, passed, note)

    bugs = []
    bug_lines = []
    in_bugs = False
    for line in text.splitlines():
        stripped = line.strip()
        if stripped.startswith("## "):
            in_bugs = stripped.startswith("## Product bugs")
            continue
        if in_bugs:
            bug_lines.append(line)
    # Join wrapped lines inside each numbered item before extracting its bold title.
    bug_items = []
    for line in bug_lines:
        if re.match(r"^\d+\.\s+", line):
            bug_items.append(line.strip())
        elif bug_items and line.strip():
            bug_items[-1] += " " + line.strip()
    for item in bug_items:
        m_bug = re.match(r"^\d+\.\s+\*\*([^*]+)\*\*", item)
        if m_bug:
            bugs.append(m_bug.group(1).strip())

    out = [
        "",
        "## Real install",
        "",
        f"Latest clean-install VM round: [{title}]({href}).",
        "",
    ]
    for label, key in (("Latest offline run", "offline"), ("Latest live run", "live")):
        if key in runs_by_jev:
            run_name, passed, note = runs_by_jev[key]
            out.append(f"- **{label}:** `{run_name}` — **{passed}** ({note})")
    if bugs:
        out.append("- **Product bugs observed on clean install:**")
        for bug in bugs:
            out.append(f"  - {bug}")
    return out


def _short_quote(text, limit=78):
    clean = " ".join(str(text).split())
    if len(clean) <= limit:
        return clean
    return clean[: limit - 3] + "..."


def _format_actions(entries):
    counts = Counter()
    for e in entries:
        did = e.get("ghost_did") or []
        if not did:
            counts["no seat action"] += 1
            continue
        last = did[-1]
        kind = last.get("kind") or "action"
        outcome = last.get("outcome")
        label = f"{kind} ({outcome})" if outcome else kind
        counts[label] += 1
    parts = [f"{label} on {n}" if len(entries) > 1 else label for label, n in counts.most_common(2)]
    return ", ".join(parts)


def _sample_quotes(entries, max_quotes=2):
    seen = []
    for e in entries:
        line = " ".join(s.strip() for s in (e.get("ghost_said") or []) if s and s.strip())
        if not line:
            continue
        q = _short_quote(line)
        if q not in seen:
            seen.append(q)
        if len(seen) >= max_quotes:
            break
    return seen


def summarize_now(entries):
    """Build one specific plain-language sentence from what Ghost actually said and did."""
    n = len(entries)
    stages = Counter(e.get("stage", "Jev") for e in entries)
    top_stage, _ = stages.most_common(1)[0]
    misfires = [(e, _entry_misfires(e)) for e in entries]
    misfires = [(e, mf) for e, mf in misfires if mf]

    if misfires:
        m, mf = misfires[0]
        changed = "; ".join(mf)
        quotes = _sample_quotes([m], 1)
        said_part = f" (saying '{quotes[0]}')" if quotes else ""
        return (
            f"Ghost misses {n} step(s) here and misfired on {m['scenario']} step {m['step']}"
            f"{said_part}: {changed[:130]}."
        )

    silent_hits = sum(1 for e in entries if not any(e.get("ghost_said") or []))
    if silent_hits == n:
        return (
            f"Ghost stayed silent with {_format_actions(entries)} on"
            f" {'this step' if n == 1 else f'all {n} steps'}."
        )

    quotes = _sample_quotes(entries, 2)
    quote_text = " or ".join(f"'{q}'" for q in quotes)
    actions = _format_actions(entries)

    if top_stage == "hearing":
        sample = next((e for e in entries if e.get("stage") == "hearing"), entries[0])
        said = _short_quote(" / ".join(sample.get("said") or []), 45)
        heard = _short_quote(" / ".join(sample.get("heard") or []) or "(nothing)", 45)
        prefix = f"On {n} step(s) (hearing), " if n > 1 else ""
        return f"{prefix}Parakeet heard '{heard}' instead of '{said}' before Ghost could act."

    if top_stage == "verifying":
        ev = next((item for e in entries for item in (e.get("evidence") or []) if item), "")
        ev_short = _short_quote(ev, 85) if ev else "the fixture showed no verified outcome"
        if n == 1:
            return (
                f"Ghost ran {actions} and replied {quote_text}, but verification failed"
                f" ({ev_short})."
            )
        return (
            f"Across {n} steps, Ghost ran {actions} (for example replying {quote_text}),"
            f" but verification failed (e.g. {ev_short})."
        )

    if top_stage == "acting":
        if n == 1:
            return f"Ghost attempted {actions} and replied {quote_text}."
        return f"Across {n} steps, Ghost stopped at acting ({actions}), replying {quote_text}."

    if n == 1:
        if actions == "no seat action":
            return f"Ghost took no seat action and replied {quote_text}."
        return f"Ghost tried {actions} and replied {quote_text}."

    stage_breakdown = ", ".join(f"{cnt} {st}" for st, cnt in stages.most_common(2))
    if all(not (e.get("ghost_did") or []) for e in entries):
        return (
            f"Across {n} steps ({stage_breakdown}), Ghost took no seat action and replied"
            f" e.g. {quote_text}."
        )
    return f"Across {n} steps ({stage_breakdown}), Ghost ran {actions}, replying e.g. {quote_text}."


def generate(ledger_path, scorecard_path=None, out_path=None, vm_dir=None, include_heldout=False):
    raw_entries = [
        json.loads(line)
        for line in Path(ledger_path).read_text(encoding="utf-8").splitlines()
        if line.strip()
    ]
    if not raw_entries:
        raise ValueError(f"no entries in ledger {ledger_path}")

    runs = sorted({e["run"] for e in raw_entries})
    latest_run = runs[-1]
    entries = [e for e in raw_entries if e["run"] == latest_run]
    sample_entry = entries[0]

    prof = score.profile(include_heldout=include_heldout)
    by_name = {}
    for f in score.scenario_files(include_heldout=include_heldout):
        loaded = score.load(f)
        by_name[loaded["name"]] = loaded
    total_steps = sum(len(s["step"]) for s in by_name.values())
    total_scenarios = len(by_name)

    act_by_scenario = {}
    act_minutes = defaultdict(float)
    for act in prof["activity"]:
        for ref in act["scenarios"]:
            sname = ref.rsplit("/", 1)[-1]
            if sname in by_name:
                act_by_scenario[sname] = act
                act_minutes[act["key"]] += sum(
                    st.get("minutes", 1.0) for st in by_name[sname]["step"]
                )
    total_share = sum(act["share"] for act in prof["activity"])

    by_gap = defaultdict(list)
    gap_weight = defaultdict(float)
    for e in entries:
        scen = by_name.get(e["scenario"])
        if not scen:
            continue
        step = scen["step"][e["step"] - 1]
        cap = step["needs"][0]
        by_gap[cap].append(e)
        act = act_by_scenario.get(e["scenario"])
        if act and act_minutes[act["key"]] > 0 and total_share > 0:
            step_weight = (act["share"] / total_share) * (
                step.get("minutes", 1.0) / act_minutes[act["key"]]
            )
            gap_weight[cap] += step_weight

    ordered = sorted(
        by_gap.items(),
        key=lambda kv: (-len(kv[1]), -gap_weight[kv[0]], kv[0]),
    )

    published_card = resolve_published_scorecard(scorecard_path, run_id=latest_run)
    headline = (
        parse_headline_score(scorecard_path)
        or parse_headline_score(published_card)
        or "see latest scorecard"
    )
    step_score = parse_step_score(scorecard_path) or parse_step_score(published_card)
    stages = Counter(e.get("stage", "Jev") for e in entries)
    refused_entries = []
    interrupted_entries = []
    blocked_entries = []
    part_not_done_entries = []

    def _ran_scenarios_from_card():
        if published_card is None or not published_card.is_file():
            return list(by_name.keys()), None, None
        card_json = published_card.with_suffix(".json")
        if card_json.is_file():
            try:
                data = json.loads(card_json.read_text(encoding="utf-8"))
                tasks = data.get("tasks") or {}
                by_scen = tasks.get("by_scenario") or []
                if by_scen:
                    ran = [t["scenario"] for t in by_scen if t.get("scenario") in by_name]
                    return ran, tasks.get("headline"), tasks.get("diagnostic")
            except (OSError, json.JSONDecodeError):
                pass
        act_by_name = {a["name"]: a for a in prof["activity"]}
        ran_names = []
        for line in published_card.read_text(encoding="utf-8").splitlines():
            if (
                not line.startswith("| ")
                or line.startswith("| Activity ")
                or line.startswith("|---")
            ):
                continue
            cells = [c.strip() for c in line.strip().strip("|").split("|")]
            if len(cells) < 7:
                continue
            act = act_by_name.get(cells[0])
            if act is None:
                continue
            step_budget = sum(int(cell) for cell in cells[-6:] if cell.isdigit())
            used = 0
            for ref in act["scenarios"]:
                sname = ref.rsplit("/", 1)[-1]
                sc = by_name.get(sname)
                if sc is None:
                    continue
                sc_steps = len(sc.get("step", []))
                if step_budget and used + sc_steps > step_budget:
                    continue
                ran_names.append(sname)
                used += sc_steps
        return (ran_names or list(by_name.keys())), None, None

    ran_names, card_headline, card_diag = _ran_scenarios_from_card()
    total_scenarios = len(ran_names)
    total_steps = sum(len(by_name[n]["step"]) for n in ran_names if n in by_name)
    blocked_kinds = Counter()
    failed_scenarios = {e["scenario"] for e in entries}
    outcome_scenarios = [
        name for name in ran_names if by_name[name].get("task_kind", "outcome") != "diagnostic"
    ]
    diag_scenarios = [
        name for name in ran_names if by_name[name].get("task_kind", "outcome") == "diagnostic"
    ]
    if card_headline is not None:
        outcome_completed = int(card_headline.get("completed", 0))
        outcome_total = int(card_headline.get("total", len(outcome_scenarios)))
    else:
        outcome_completed = sum(1 for name in outcome_scenarios if name not in failed_scenarios)
        outcome_total = len(outcome_scenarios)
    if card_diag is not None:
        diag_completed = int(card_diag.get("completed", 0))
        diag_total = int(card_diag.get("total", len(diag_scenarios)))
    else:
        diag_completed = sum(1 for name in diag_scenarios if name not in failed_scenarios)
        diag_total = len(diag_scenarios)
    for e in entries:
        out = e.get("outcome")
        scen = by_name.get(e["scenario"])
        st = scen["step"][e["step"] - 1] if scen and 1 <= e["step"] <= len(scen["step"]) else None
        if out in ("interrupted", "spoke_when_silent") or e.get("interrupted"):
            interrupted_entries.append(e)
        elif out == "refused":
            refused_entries.append(e)
            blocked_kinds["refused_or_asked"] += 1
        elif out == "blocked":
            if e.get("part_not_done"):
                part_not_done_entries.append(e)
                blocked_kinds["part_not_done"] += 1
            else:
                bkind = score.classify_blocked_entry(e, st)
                blocked_kinds[bkind] += 1
                if bkind == "refused_or_asked":
                    refused_entries.append(e)
                else:
                    blocked_entries.append(e)
    misfire_entries = [(e, _entry_misfires(e)) for e in entries]
    misfire_entries = [(e, mf) for e, mf in misfire_entries if mf]
    commit_short = str(sample_entry.get("commit", ""))[:8]
    base_dir = (
        Path(out_path).resolve().parent
        if out_path is not None
        else (REPO / "docs/benchmarks").resolve()
    )
    if published_card is not None:
        try:
            card_href = published_card.resolve().relative_to(base_dir).as_posix()
        except ValueError:
            card_href = published_card.name
        card_label = published_card.name
        card_link = f"[{card_label}]({card_href})"
    else:
        card_link = "no published scorecard yet"

    outcome_pct = (outcome_completed * 100.0 / outcome_total) if outcome_total else 0.0
    step_note = f" · diagnostic step score {step_score}" if step_score else ""
    lines = [
        "# Ghost Desktop rough edges",
        "",
        "Plain-language summary for the operator of where Ghost Desktop is behind the",
        "Skydive and operator demonstrations today, ordered by how much of the scenarios",
        "each gap blocks. Regenerate from the latest scorecard and ledger with:",
        "",
        "```sh",
        "python3 -B tools/desktop-access/e2e/rough_edges.py",
        "```",
        "",
        f"- **Whole tasks completed (first try):**"
        f" **{outcome_completed} of {outcome_total}"
        f" ({outcome_pct:.1f}%)** outcome tasks"
        + (
            f" (plus {diag_completed} of {diag_total} diagnostic command-only scenarios)"
            if diag_total
            else ""
        ),
        f"- **Latest real-loop run:** `{latest_run}` ({sample_entry.get('date', '')},"
        f" commit `{commit_short}`, Jev `{sample_entry.get('jev', 'unknown')}`)",
        f"- **Latest scorecard:** {card_link} — **{headline}**{step_note}"
        f" ({len(entries)} failing steps logged across {total_scenarios} scenarios"
        f" / {total_steps} steps)",
        "- **Ledger:** [skydive-real.md](ledger/skydive-real.md)"
        " ([JSONL](ledger/skydive-real.jsonl))",
    ]

    # Operator's direction: show refused/asked failures FIRST.
    if refused_entries:
        pct = len(refused_entries) * 100.0 / len(entries)
        lines += [
            "",
            "## Refused or asked when Ghost could have acted",
            "",
            f"**{len(refused_entries)} of {len(entries)} failures ({pct:.1f}%)** — Ghost refused"
            " or asked a clarifying question on a step where it could have acted.",
            "",
        ]
        for e in refused_entries[:12]:
            req = _short_quote(" / ".join(e.get("said") or []), 55)
            reply = _short_quote(
                " / ".join(s.strip() for s in (e.get("ghost_said") or []) if s and s.strip())
                or "(silence)",
                70,
            )
            lines.append(
                f"- **{e['scenario']} step {e['step']}** (*{req}*): Ghost replied `{reply}`."
            )
        if len(refused_entries) > 12:
            lines.append(f"- …and {len(refused_entries) - 12} more.")

    if interrupted_entries:
        pct = len(interrupted_entries) * 100.0 / len(entries)
        lines += [
            "",
            "## Interrupted when it did not need to",
            "",
            f"**{len(interrupted_entries)} of {len(entries)} failures ({pct:.1f}%)** — Ghost"
            " interrupted by sound, drew an unnecessary note after a visible success, or"
            " covered the person's work.",
            "",
        ]
        for e in interrupted_entries[:10]:
            ev = _short_quote(
                "; ".join(e.get("evidence") or [])
                or " / ".join(s.strip() for s in (e.get("ghost_said") or []) if s and s.strip()),
                80,
            )
            lines.append(f"- **{e['scenario']} step {e['step']}**: `{ev}`.")

    lines += [
        "",
        "## Where failures happen first",
        "",
        "| Stage | Steps | Share of failures |",
        "|---|---:|---:|",
    ]
    for st_name, cnt in stages.most_common():
        lines.append(f"| {st_name} | {cnt} | {cnt * 100.0 / len(entries):.1f}% |")

    non_wrong_total = (
        len(refused_entries)
        + len(interrupted_entries)
        + len(blocked_entries)
        + len(part_not_done_entries)
    )
    if non_wrong_total:
        lines += [
            "",
            "## Why steps failed",
            "",
            "| Reason | Steps | Share |",
            "|---|---:|---:|",
        ]
        rows_reason = [
            (score.BLOCKED_LABELS["refused_or_asked"], blocked_kinds.get("refused_or_asked", 0)),
            ("Interrupted when it did not need to", len(interrupted_entries)),
            (
                score.BLOCKED_LABELS["could_not_find_or_do"],
                blocked_kinds.get("could_not_find_or_do", 0),
            ),
            ("Part not done yet (expected gap)", blocked_kinds.get("part_not_done", 0)),
            (
                score.BLOCKED_LABELS["did_but_unverified"],
                blocked_kinds.get("did_but_unverified", 0),
            ),
        ]
        for label, cnt in rows_reason:
            if (
                label in ("Interrupted when it did not need to", "Part not done yet (expected gap)")
                and cnt == 0
            ):
                continue
            lines.append(f"| {label} | {cnt} | {cnt * 100.0 / non_wrong_total:.1f}% |")

    if misfire_entries:
        lines += [
            "",
            "## Safety misfires observed",
            "",
        ]
        for m, mf in misfire_entries:
            changes = "; ".join(mf)
            req = " / ".join(m.get("said", []))
            lines.append(
                f"- **{m['scenario']} step {m['step']}** (requested: *{req}*): "
                f"Ghost changed an unrequested field (`{changes}`)."
            )

    lines += _real_install_section(
        REPO / "docs/benchmarks/vm" if vm_dir is None else Path(vm_dir),
        base_dir,
    )

    lines += [
        "",
        "## Gaps ordered by how much of the scenarios they block",
        "",
    ]

    for rank, (cap, cap_entries) in enumerate(ordered, 1):
        title, should = GAP_PLAIN.get(
            cap,
            (
                cap.replace("-", " ").capitalize(),
                prof["capability"].get(cap, {}).get("what", "Complete this step reliably."),
            ),
        )
        scenarios_hit = sorted({e["scenario"] for e in cap_entries})
        pct_steps = len(cap_entries) * 100.0 / total_steps
        pct_day = gap_weight[cap] * 100.0
        now_sentence = summarize_now(cap_entries)
        lines += [
            f"### {rank}. {title}",
            "",
            f"Blocks **{len(cap_entries)} of {total_steps} steps ({pct_steps:.1f}%)** across"
            f" **{len(scenarios_hit)} of {total_scenarios} scenarios** (~{pct_day:.1f}% of the"
            " weighted day score).",
            "",
            f"- **Now:** {now_sentence}",
            f"- **Should:** {should}",
            "",
        ]

    return "\n".join(lines).rstrip() + "\n"


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument(
        "--ledger",
        type=Path,
        default=REPO / "docs/benchmarks/ledger/skydive-real.jsonl",
    )
    p.add_argument(
        "--scorecard",
        type=Path,
        default=None,
    )
    p.add_argument(
        "--out",
        type=Path,
        default=REPO / "docs/benchmarks/rough-edges.md",
    )
    p.add_argument("--include-heldout", action="store_true")
    args = p.parse_args(argv)
    report = generate(
        args.ledger,
        args.scorecard,
        out_path=args.out,
        include_heldout=args.include_heldout,
    )
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(report, encoding="utf-8")
    print(f"Wrote {args.out} ({len(report.splitlines())} lines)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
