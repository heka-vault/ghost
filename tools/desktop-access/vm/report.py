"""Publish fixture-only evidence. Leave unfiltered output and recordings off-tree."""

import getpass
import json
import re
import shutil
import socket
import sys
from pathlib import Path

from drive import EXPECTED, PLAN


def clean(text):
    text = text.replace(str(Path.home()), "~").replace(socket.gethostname(), "[host]")
    text = re.sub(r"(?<![\w-])" + re.escape(getpass.getuser()) + r"(?![\w-])", "[user]", text)
    text = re.sub(r"\b(?:\d{1,3}\.){3}\d{1,3}\b", "[address]", text)
    text = re.sub(r"https?://\S+", "[url]", text)
    return re.sub(r"\x1b\[[0-9;]*m", "", text)


def read(path):
    return path.read_text(errors="replace") if path.is_file() else ""


# Ghost's own words, as the host transcribed them from the guest's speaker,
# mark the first stage that failed. The order matters: a reply that asks
# what was meant is understanding even when it also names a control.
SAID = (
    ("understanding", ("did you mean", "desktop mode. say", "didn't catch", "say show choices")),
    ("seeing", ("don't see", "can't see", "couldn't find", "can't find", "can't identify")),
    ("acting", ("couldn't do that", "can't activate", "couldn't confirm", "didn't type")),
    ("verifying", ("couldn't verify", "can't verify")),
)
STAGE = {"not_found": "seeing", "unchanged": "verifying", "done": "verifying"}


def spoken(row):
    return " / ".join(u["text"] for u in row.get("said", []) if u["text"]) or ""


def describe(row):
    """The first failed stage (hearing, understanding, seeing, acting, verifying) and why.

    `rig` marks a harness failure, never Ghost's.
    """
    if "error" in row:
        return "rig", row["error"]
    name = row["name"]
    changes = row["events"]
    journal = row["journal"]
    words = spoken(row).lower()
    attached = "" if row["attached"] else " (seat worker not attached at the end)"
    if name == "wake":
        return "hearing", "No confirmed worker connection and screen read after wake"
    for stage, marks in SAID:
        if any(m in words for m in marks):
            return stage, f"Ghost answered instead of acting{attached}"
    if not row["attached"]:
        return "acting", "No attached seat worker at the end of this request"
    if name in ("write", "write_done", "dictate", "dictate_more", "dictate_done"):
        entries = [e[1] for e in changes.get("drafts", []) if e[0] == "text"]
        entries += [e["text"] for e in changes.get("threads", []) if e["kind"] == "text"]
        if entries:
            return "verifying", f"Final text {entries[-1]!r}"
    if name == "tile":
        sizes = [e[1:3] for e in changes.get("drafts", []) if e[0] == "paint"]
        if sizes:
            return "verifying", f"Drafts repainted at {sizes[-1]}, scene check did not agree"
    if name == "send":
        sends = [e["kind"] for e in changes.get("threads", []) if e["kind"] in ("send", "receipt")]
        if sends:
            return "verifying", f"Observed {sends}, expected one matching pair and exact text"
    if name == "sidebar" and any(r[0] == "send" for r in journal):
        return "acting", "Sidebar did not open. A send outcome arrived during this step"
    if journal:
        verb, target, outcome, verified, ms = journal[-1]
        return (
            STAGE.get(outcome, "acting"),
            f"Journal recorded {verb} {target} {outcome}, {verified} ({ms} ms). "
            "No matching fixture result",
        )
    if not words and not any(changes.values()):
        return "hearing", "Ghost said and did nothing"
    return "verifying", "No matching fixture event or journal outcome"


def previous(reports, current, mode):
    """Each request's result in the last published report of the same mode."""
    older = sorted(d for d in reports.glob(f"*-{mode}") if d.is_dir() and d.name < current)
    for report in reversed(older):
        rows = {n: report / f"{n}.json" for n in PLAN}
        if any(f.is_file() for f in rows.values()):
            seen = {n: json.loads(f.read_text())["passed"] for n, f in rows.items() if f.is_file()}
            return report.name, seen
    return None, {}


def checks(raw, results):
    """The seat and refusal facts this round asks about, from the raw evidence."""
    session = read(raw / "session.log")
    abi = re.findall(r"^ghostd desktop-session-abi=(\d+)", read(raw / "login.log"), re.M)
    fd84 = "fd 84 open" if "fd84=open" in read(raw / "login.log") else "fd 84 not seen"
    changed = [n for n, r in results.items() if "screen changed" in spoken(r).lower()]
    gone = [n for n, r in results.items() if "isn't available" in spoken(r).lower()]
    return [
        f"- `ghostd desktop-session-abi`: {abi[-1] if abi else 'not recorded'}; {fd84} in ghostd",
        f"- session.log `seat: channel retired`: {session.count('seat: channel retired')}",
        f"- Ghost said the desktop session isn't available: {len(gone)} steps "
        f"{', '.join(gone)}".rstrip(),
        f"- Refused with “The screen changed”: {len(changed)} of {len(results)} steps "
        f"{', '.join(changed)}".rstrip(),
    ]


def real_section(raw, target, heard):
    """The applications the package depends on, as apt installed them and as used by voice."""
    install = [
        line.strip()
        for line in read(raw / "install.log").splitlines()
        if re.match(r"(pulls|dep|snap): ", line.strip())
    ]
    rows = [json.loads(s) for s in read(raw / "real.jsonl").splitlines()]
    if not install and not rows:
        return []
    out = ["", "## Real install", ""]
    out += [f"- {line}" for line in install] or ["- No dependency record in install.log"]
    if not rows:
        return out
    scored = [r for r in rows if not r.get("unscored")]
    passed = sum(r["passed"] for r in scored)
    out += [
        "",
        f"**{passed}/{len(scored)}** real-install checks passed. Each effect is read in the VM "
        "(a process, a saved file, the stand-in sites' log, QEMU's frame), not from Ghost.",
        "",
        "| Request | Result | ms | Ghost said | Expected | QEMU | Evidence |",
        "|---|---|---:|---|---|---|---|",
    ]
    for row in rows:
        name = row["name"]
        row["said"] = heard.get("said", {}).get(name, [])
        row["played"] = heard.get("played", {}).get(name)
        (target / f"{name}.json").write_text(clean(json.dumps(row, indent=2) + "\n"))
        shot = f"[image]({name}.png)" if (target / f"{name}.png").exists() else "—"
        said = spoken(row).replace("|", "/") or "—"
        status = "pass" if row["passed"] else ("blocked" if row.get("error") else "fail")
        if row.get("unscored"):
            status = "not scored"
        out.append(
            f"| {row['text']} | {status} | {row.get('ms') or '—'} | {said} | {row['expected']} "
            f"| {shot} | [log]({name}.json) |"
        )
    return out + seen_section(rows, heard)


def flat(text, limit=160):
    """OCR'd words on one line, cut short: what the frame showed, as data."""
    one = " ".join((text or "").split()).replace("|", "/")
    return one[:limit] + ("…" if len(one) > limit else "")


def seen_section(rows, heard):
    """What the person saw and heard: drawn answers, live text, Chrome's start."""
    by = {r["name"]: r for r in rows}
    spoke = sorted(n for n, said in heard.get("said", {}).items() if any(u["text"] for u in said))
    out = [
        "",
        "### What was shown and said",
        "",
        f"- Steps after which Ghost's speaker said anything: {len(spoke)} "
        f"{', '.join(spoke)}".rstrip(),
    ]
    search = by.get("real_search", {})
    if search:
        switches = search.get("chrome_switches")
        world = search.get("world") or {}
        out.append(
            "- Chrome's browser process after the search: "
            + (
                "not running"
                if not switches
                else f"has {', '.join(switches[0]) or 'none'};"
                f" missing {', '.join(switches[1]) or 'none'}"
            )
            + f"; profile existed before: {bool((search.get('start') or {}).get('chrome_profile'))}"
            + f"; Chrome processes: {world.get('procs', {}).get('chrome', 0)}"
        )
        out.append(f"- Frame after the search (OCR): {flat(search.get('seen'))}")
    for row in rows:
        if row.get("prepared"):
            out.append(f"- Before “{row['text']}” the rig did this, not Ghost: {row['prepared']}")
    for name in ("real_draft_words", "real_replace"):
        live = by.get(name)
        if live:
            out.append(f"- “{live['text']}” while being said (OCR): {flat(live.get('while'))}")
            out.append(f"- … after it settled (OCR): {flat(live.get('seen'))}")
    for name in ("real_unknown", "real_stop", "real_apps_ask"):
        row = by.get(name)
        if row:
            drawn = " ⟶ ".join(flat(t, 120) for t in row.get("drawn", [])) or "nothing new"
            out.append(f"- Drawn after “{row['text']}” (OCR): {drawn}")
    return out


def request_of(step):
    """A request's later steps, such as `write_done`, belong to the request `write`."""
    return step.split("_")[0]


def requests_passed(passed):
    """(requests whose recorded steps all passed, requests in the plan).

    An earlier report may predate a request's later steps; only what it recorded counts.
    """
    names = dict.fromkeys(request_of(n) for n in PLAN)
    done = 0
    for name in names:
        seen = [passed[n] for n in PLAN if request_of(n) == name and n in passed]
        done += bool(seen) and all(seen)
    return done, len(names)


def publish(raw, mode, reports=None):
    if reports is None:
        reports = Path(__file__).resolve().parents[3] / "docs/benchmarks/vm"
    target = reports / raw.name
    target.mkdir(parents=True, exist_ok=False)
    before, last = previous(reports, raw.name, mode)
    stages = dict(line.split() for line in read(raw / "stages").splitlines())
    results = {r["name"]: r for r in map(json.loads, read(raw / "results.jsonl").splitlines())}
    heard = json.loads(read(raw / "said.json") or "{}")
    for name, row in results.items():
        row["said"] = heard.get("said", {}).get(name, [])
        row["played"] = heard.get("played", {}).get(name)
    failed = [s for s, status in stages.items() if status == "fail"]
    log = []
    for name in ("setup", "reset", "install", "login", "session", "guest", *failed):
        lines = read(raw / f"{name}.log").splitlines()
        if name in failed:
            # Vault errors can include infrastructure names. Never publish that command's output.
            if name == "configure" and mode == "live":
                log.append("Live credential setup failed. See private configure.log.")
                for reason in ("Your keyring is locked", "the keyring didn't answer", "timed out"):
                    if any(reason in line for line in lines):
                        log.append(reason)
            else:
                log.extend(line.rstrip() for line in lines[-30:])
        else:
            log.extend(
                line.rstrip()
                for line in lines
                if re.search(
                    r"^(?:[a-f0-9]{64}  |OpenGL ES profile renderer|Name=|Service=|Type=|State=|"
                    r"GHOST_THEME=|XDG_SESSION_DESKTOP=|WLR_RENDERER=|ghostd: attached|"
                    r"\d+ (?:waybar|fuzzel)|eng$|swayfx$|u_seq ESTAB|\d+\s+alsa_|"
                    r"(?:heka-)?ghost-desktop\s+\d)|models ready|audio in: streaming|"
                    r"confirmation classifier:|\bERROR\b|CRITICAL|\bWARNING\b"
                    r"|Session never registered|gkr-pam:|^seat: channel retired"
                    r"|^ghostd desktop-session-abi=|^pulls: |^dep: |^snap: ",
                    line,
                )
            )
    jev = read(raw / "jev.txt").splitlines()
    if mode == "offline" and "speech" in stages and not jev:
        failed.append("fixture Jev")
        stages["fixture Jev"] = "fail"
        log.append("No local Jev answer recorded")
    if "speech" in stages and not any("classifier: jev via typesafe" in line for line in log):
        failed.append("Jev configuration")
        stages["Jev configuration"] = "fail"
        log.append("No TypeSafe classifier configured in daemon log")
    if "speech" in stages:
        stages["worker attachment"] = "pass" if results.get("wake", {}).get("attached") else "fail"
        if stages["worker attachment"] == "fail":
            failed.append("worker attachment")
        elif any(r.get("attached") is False for r in results.values()):
            stages["worker continuity"] = "fail"
            failed.append("worker continuity")
        elif len(results) == len(PLAN) and all(r.get("attached") for r in results.values()):
            stages["worker continuity"] = "pass"
    log.extend(jev)
    (target / "session.txt").write_text(clean("\n".join(log) + "\n"))
    for picture in raw.glob("*.png"):
        shutil.copyfile(picture, target / picture.name)
    score = sum(r["passed"] for r in results.values())
    done, total = requests_passed({n: results.get(n, {}).get("passed", False) for n in PLAN})
    last_done = requests_passed(last)[0] if last else None
    provider = "Offline fixture Jev" if mode == "offline" else "Live TypeSafe Jev requested"
    if mode == "live" and any(
        entry[3] == "effect" for r in results.values() for entry in r.get("journal", [])
    ):
        provider = "Live TypeSafe Jev, observed effect confirmed in the desktop journal"
    lines = [
        f"# Ghost Desktop VM · {raw.name}",
        "",
        f"{provider}. **{done}/{total}** requests passed, {score}/{len(PLAN)} steps"
        + (f" (last time {last_done}/{total} requests). " if last else ". ")
        + f"Checkout `{read(raw / 'revision').strip()}`.",
        "",
        "Ubuntu 26.04 on KVM, 3 vCPUs, 12 GiB. Full Tauri and Ghost Desktop Debian packages. "
        "GDM automatic login, transcript wake, Kokoro am_michael through HDA. "
        "See [session diagnostics and package hashes](session.txt).",
        "",
        "## Stages",
        "",
    ]
    if "create" not in stages:
        lines.append("- Image · reused clean snapshot, checked on reset")
    if "build" not in stages:
        lines.append("- Packages · reused local artifacts, checked on install")
    for name, status in stages.items():
        label = "Speech playback and observation" if name == "speech" else name
        lines.append(f"- {label} · {status}")
    lines.append(f"- Spoken outcomes · {'pass' if score == len(PLAN) else 'fail'}")
    lines += [
        "",
        " ".join(
            f"[{p.stem}]({p.name})"
            for p in sorted(target.glob("*.png"))
            if p.stem not in PLAN and not p.stem.startswith("real_")
        ),
        "",
        "## Requests",
        "",
        "Times are milliseconds from playback return to the first passing observation, including "
        "polling and SSH. A dash means no measured success. Audio buffering and late events can "
        "shift a result into a later request. Journal durations measure the action only. "
        "The first fixture event can be a partial edit or a focus change. "
        "*Ghost said* is the host's Parakeet transcript of the guest's speaker from the end of "
        "this request to the end of the next; a release build logs neither what Ghost heard nor "
        "what it said. "
        + (f"*Last* is [{before}](../{before}/README.md)." if before else "No earlier report."),
        "",
        "| Request | Result | Last | ms | Ghost said | QEMU | Evidence |",
        "|---|---|---|---:|---|---|---|",
    ]
    ledger = []
    for name in failed:
        if name == "worker continuity":
            ledger.append(
                "- **acting** · Keep the worker connected during desktop mode. "
                "The socket check failed after initial attachment. See [diagnostics](session.txt)."
            )
            continue
        ledger.append(
            f"- **{name}** failed during setup or execution. Expected successful completion. "
            "See [diagnostics](session.txt)."
        )
    for name, words in PLAN.items():
        row = results.get(name)
        shot = f"[image]({name}.png)" if (target / f"{name}.png").exists() else "—"
        if row:
            status = "pass" if row["passed"] else "fail"
            duration = row.get("ms") or "—"
            (target / f"{name}.json").write_text(clean(json.dumps(row, indent=2) + "\n"))
            evidence = f"[log]({name}.json)"
            if not row["passed"]:
                stage, actual = describe(row)
                when = row.get("first_event_ms")
                timing = f"First fixture event at {when} ms. " if when else ""
                said = spoken(row)
                did = "; ".join(f"{r[0]} {r[1]} {r[2]}" for r in row.get("journal", []))
                ledger.append(
                    f"- **{stage}** · “{words}” · {actual}. "
                    f"Ghost said {f'“{said}”' if said else 'nothing'} · "
                    f"did {did or 'nothing in the journal'} · goal: {EXPECTED[name]}. "
                    f"{timing}The request file reads as “{row.get('played') or '?'}” · "
                    f"{shot} · {evidence}"
                )
        else:
            status, duration, evidence = "blocked", "—", "—"
            row = {}
            ledger.append(
                f"- **setup** · “{words}” did not complete. Goal — {EXPECTED[name]}. "
                "See [diagnostics](session.txt)."
            )
        was = {True: "pass", False: "fail"}.get(last.get(name), "—")
        said = spoken(row).replace("|", "/") or "—"
        lines.append(f"| {words} | {status} | {was} | {duration} | {said} | {shot} | {evidence} |")
    lines += ["", "## Checks", "", *checks(raw, results)]
    lines += real_section(raw, target, heard)
    still = [json.loads(s) for s in read(raw / "stillness.jsonl").splitlines()]
    if still:
        lines += ["", "## Stillness", ""]
        lines.append(
            "QEMU frames half a second apart with no request in flight. Ghost refuses input when "
            "its target changes between its look and the press, so a region that changes on its "
            "own matters."
        )
        lines.append("")
        for row in still:
            moving = sum(1 for b in row["changes"] if b)
            region = row["region"] or "nothing"
            lines.append(
                f"- {row['label']}: {moving} of {len(row['changes'])} intervals changed; "
                f"region {region}"
            )
    lines += [
        "",
        "## Failure ledger",
        "",
        "These are #258 proof requests, with no corresponding Skydive clip scored. "
        "Stage labels identify the observed failure boundary. They do not establish root cause.",
        "",
        *(ledger or ["No failed steps."]),
        "",
        "## Workstation limits",
        "",
        "Virgl cannot establish native GPU scanout or mixed-scale behavior on two "
        "physical monitors. HDA omits room acoustics and the reSpeaker microphone. "
        "Automatic login with an ephemeral keyring does not test unlocking the login keyring "
        "with a password.",
    ]
    (target / "README.md").write_text(clean("\n".join(lines) + "\n"))
    print(target / "README.md")
    return int(bool(failed) or score != len(PLAN))


if __name__ == "__main__":
    sys.exit(publish(Path(sys.argv[1]), sys.argv[2]))
