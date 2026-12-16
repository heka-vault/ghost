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
        "Pausing for your spoken permission before crossing apps or sharing data",
        "Before transferring private details or files into another app, Ghost should pause,"
        " state exactly what it will share, and continue only after you say yes.",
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


def find_latest_scorecard():
    cards = sorted((REPO / "docs/benchmarks").glob("*-skydive-real.md"))
    if not cards:
        return None
    return cards[-1]


def parse_headline_score(scorecard_path):
    if not scorecard_path or not scorecard_path.exists():
        return None
    text = scorecard_path.read_text(encoding="utf-8")
    m = re.search(r"# Hands-free day:\s*([0-9.]+%)", text)
    return m.group(1) if m else None


def summarize_now(entries):
    """Build one plain-language sentence describing what actually happens now."""
    stages = Counter(e.get("stage", "Jev") for e in entries)
    top_stage, top_count = stages.most_common(1)[0]
    misfires = [e for e in entries if e.get("outcome") == "wrong" or e.get("fixture_changed")]
    help_hits = sum(
        1 for e in entries if any("Desktop mode. Say" in s for s in (e.get("ghost_said") or []))
    )
    silent_hits = sum(1 for e in entries if not (e.get("ghost_said") or []))
    not_seen_hits = sum(
        1
        for e in entries
        if any(s.startswith(("I don't see", "I can't see")) for s in (e.get("ghost_said") or []))
    )
    unknown_app_hits = sum(
        1
        for e in entries
        if any("I don't know an app called" in s for s in (e.get("ghost_said") or []))
    )

    if misfires:
        m = misfires[0]
        changed = "; ".join(m.get("fixture_changed") or m.get("evidence") or [])
        return (
            f"Ghost misses {len(entries)} step(s) here (most often at {top_stage}) and even"
            f" misfired on {m['scenario']} step {m['step']} ({changed[:120]})."
        )
    if silent_hits == len(entries):
        return (
            f"Ghost stays silent on all {len(entries)} step(s) here instead of confirming the"
            " action or reporting state."
        )
    if help_hits >= max(1, len(entries) // 2):
        return (
            "Ghost does not recognize these requests yet and replies with the generic desktop"
            f" help prompt on {help_hits} of {len(entries)} step(s)."
        )
    if not_seen_hits >= max(1, len(entries) // 2):
        return (
            "Ghost understands the command class but cannot visually locate the target on"
            f" {not_seen_hits} of {len(entries)} step(s) ('I don't see ...')."
        )
    if unknown_app_hits >= max(1, len(entries) // 2):
        return (
            "Ghost misparses the phrasing as an unknown app name ('I don't know an app"
            f" called ...') on {unknown_app_hits} of {len(entries)} step(s)."
        )
    if top_stage == "hearing":
        return (
            f"Speech recognition drops or splits key words on {top_count} of {len(entries)}"
            " step(s) before Ghost can act."
        )
    if top_stage == "verifying":
        return (
            f"Ghost performs an action and says it succeeded on {top_count} of {len(entries)}"
            " step(s), but the target fixture shows no verified outcome."
        )
    if top_stage == "acting":
        return (
            f"Ghost refuses before delivering input on {top_count} of {len(entries)} step(s)"
            " because the screen changed or the target could not be bound."
        )
    sample = next((s for e in entries for s in (e.get("ghost_said") or []) if s), "")
    if sample:
        short = sample if len(sample) <= 90 else sample[:87] + "..."
        return (
            f"Ghost fails at {top_stage} on {top_count} of {len(entries)} step(s)"
            f" (for example replying: '{short}')."
        )
    return (
        f"Ghost fails at {top_stage} on {top_count} of {len(entries)} step(s)"
        " without completing the task."
    )


def generate(ledger_path, scorecard_path=None):
    prof = score.profile()
    by_name = {score.load(f)["name"]: score.load(f) for f in score.scenario_files()}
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

    headline = parse_headline_score(scorecard_path) or "see latest scorecard"
    stages = Counter(e.get("stage", "Jev") for e in entries)
    misfire_entries = [
        e for e in entries if e.get("outcome") == "wrong" or e.get("fixture_changed")
    ]
    card_rel = (
        scorecard_path.relative_to(REPO).as_posix()
        if scorecard_path and scorecard_path.is_relative_to(REPO)
        else str(scorecard_path or "")
    )
    commit_short = str(sample_entry.get("commit", ""))[:8]
    card_name = Path(card_rel).name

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
        f"- **Latest real-loop run:** `{latest_run}` ({sample_entry.get('date', '')},"
        f" commit `{commit_short}`, Jev `{sample_entry.get('jev', 'unknown')}`)",
        f"- **Latest scorecard:** [{card_name}]({card_name}) — **{headline}**"
        f" ({len(entries)} failing steps logged across {total_scenarios} scenarios"
        f" / {total_steps} steps)",
        "- **Ledger:** [skydive-real.md](ledger/skydive-real.md)"
        " ([JSONL](ledger/skydive-real.jsonl))",
        "",
        "## Where failures happen first",
        "",
        "| Stage | Steps | Share of failures |",
        "|---|---:|---:|",
    ]
    for st_name, cnt in stages.most_common():
        lines.append(f"| {st_name} | {cnt} | {cnt * 100.0 / len(entries):.1f}% |")

    if misfire_entries:
        lines += [
            "",
            "## Safety misfires observed",
            "",
        ]
        for m in misfire_entries:
            changes = "; ".join(m.get("fixture_changed") or m.get("evidence") or [])
            req = " / ".join(m.get("said", []))
            lines.append(
                f"- **{m['scenario']} step {m['step']}** (requested: *{req}*): "
                f"Ghost changed an unrequested field (`{changes}`)."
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
        default=find_latest_scorecard(),
    )
    p.add_argument(
        "--out",
        type=Path,
        default=REPO / "docs/benchmarks/rough-edges.md",
    )
    args = p.parse_args(argv)
    report = generate(args.ledger, args.scorecard)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(report, encoding="utf-8")
    print(f"Wrote {args.out} ({len(report.splitlines())} lines)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
