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


def describe(row):
    if "error" in row:
        return "verifying", row["error"]
    name = row["name"]
    changes = row["events"]
    journal = row["journal"]
    if name == "wake":
        return "hearing", "No confirmed worker connection and screen read after wake"
    if not row["attached"]:
        return "acting", "No attached seat worker at the end of this request"
    if name in ("write", "dictate"):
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
    if name == "send" and not journal:
        return "verifying", "No send or receipt arrived during the observation window"
    if journal:
        verb, target, outcome, verified, ms = journal[-1]
        stage = {"not_found": "seeing", "unchanged": "verifying", "done": "verifying"}.get(
            outcome, "acting"
        )
        return (
            stage,
            f"Journal recorded {verb} {target} {outcome}, {verified} ({ms} ms). "
            "No matching fixture result",
        )
    return (
        "verifying",
        "No matching fixture event or journal outcome. Earlier failure point unknown",
    )


def publish(raw, mode, reports=None):
    if reports is None:
        reports = Path(__file__).resolve().parents[3] / "docs/benchmarks/vm"
    target = reports / raw.name
    target.mkdir(parents=True, exist_ok=False)
    stages = dict(line.split() for line in read(raw / "stages").splitlines())
    results = {r["name"]: r for r in map(json.loads, read(raw / "results.jsonl").splitlines())}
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
                    r"|Session never registered|gkr-pam:|^seat: channel retired",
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
    provider = "Offline fixture Jev" if mode == "offline" else "Live TypeSafe Jev requested"
    if mode == "live" and any(
        entry[3] == "effect" for r in results.values() for entry in r.get("journal", [])
    ):
        provider = "Live TypeSafe Jev, observed effect confirmed in the desktop journal"
    lines = [
        f"# Ghost Desktop VM · {raw.name}",
        "",
        f"{provider}. **{score}/{len(PLAN)}** requests passed. "
        f"Checkout `{read(raw / 'revision').strip()}`.",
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
            f"[{p.stem}]({p.name})" for p in sorted(target.glob("*.png")) if p.stem not in PLAN
        ),
        "",
        "## Requests",
        "",
        "Times are milliseconds from playback return to the first passing observation, including "
        "polling and SSH. A dash means no measured success. Audio buffering and late events can "
        "shift a result into a later request. Journal durations measure the action only. "
        "The first fixture event can be a partial edit or a focus change.",
        "",
        "| Request | Result | ms | QEMU | Evidence |",
        "|---|---|---:|---|---|",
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
                ledger.append(
                    f"- **{stage}** · “{words}” · {actual}. Goal — {EXPECTED[name]}. "
                    f"{timing}{shot} · {evidence}"
                )
        else:
            status, duration, evidence = "blocked", "—", "—"
            ledger.append(
                f"- **setup** · “{words}” did not complete. Goal — {EXPECTED[name]}. "
                "See [diagnostics](session.txt)."
            )
        lines.append(f"| {words} | {status} | {duration} | {shot} | {evidence} |")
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
