"""Tables from the accessibility lab's records (structure_lab, JSON lines).

python3 -B tools/desktop-access/accessibility/summarise.py ON.jsonl [OFF.jsonl]

Prints Markdown: per application and output, the structure read against
the Look, what the tree offers by kind, the product's FocusField in each arm,
and the cost of having accessibility on. Numbers and kinds only.
"""

import json
import sys


def rows(path):
    with open(path, encoding="utf-8") as f:
        return [json.loads(line) for line in f if line.strip()]


def scale(r):
    return {1000: "1x", 2000: "2x"}.get(r.get("scale_milli"), "?")


def med(block, key="median"):
    return "—" if not block else f"{block[key]:.0f}"


def main(on_path, off_path=None):
    on = rows(on_path)
    off = rows(off_path) if off_path else []
    print("### Read against Look (switch on), ms\n")
    print(
        "| App | Output | Bound to | Agreed | Read median | Read p95 | Editables median | Editables p95"  # noqa: E501
        " | Look median | Look p95 | First Look |"
    )
    print("|---|---|---|---:|---:|---:|---:|---:|---:|---:|---:|")
    for r in on:
        if "app" not in r or "skipped" in r:
            continue
        print(
            f"| {r['app']} | {scale(r)} | {r.get('bound_to', 'no agreement')} |"
            f" {r['reads_agreed']}/{r['reads']} | {med(r['read_ms'])} | {med(r['read_ms'], 'p95')} |"  # noqa: E501
            f" {med(r.get('editables_ms'))} | {med(r.get('editables_ms'), 'p95')} |"
            f" {med(r['look_ms'])} | {med(r['look_ms'], 'p95')} | {r['look_first_ms']:.0f} |"
        )
    print("\n### What the tree offers (switch on)\n")
    print(
        "| App | Output | Editable (pixel box over it) | Controls | Unnamed | Same label (told apart)"  # noqa: E501
        " | Named, no pixel words | Rows | Dialog | Dropped |"
    )
    print("|---|---|---|---:|---:|---|---:|---:|---|---:|")
    for r in on:
        c = r.get("coverage")
        if not c:
            continue
        ed = (
            ", ".join(
                f"{e['role']} {e['logical'][0]}×{e['logical'][1]} ({'yes' if e['pixel_box'] else 'no'})"  # noqa: E501
                for e in c["editable"]
            )
            or "none"
        )
        print(
            f"| {r['app']} | {scale(r)} | {ed} | {c['controls']} | {c['controls_unnamed']} |"
            f" {c['duplicate_labels']} ({c['duplicates_told_apart_by_parent']}) | {c['icon_only_named']} |"  # noqa: E501
            f" {c['rows']} | {'yes' if c['dialog'] else 'no'} | {c['dropped']} |"
        )
    print("\n### FocusField, product path, each arm\n")
    print(
        "| App | Arm | Field had keyboard | Outcome | Source | Request to press ms | Total ms | Type ms (3) | CPU while typing % | RSS MB |"  # noqa: E501
    )
    print("|---|---|---|---|---|---:|---:|---|---:|---:|")
    for arm, data in (("off", off), ("on", on)):
        for r in data:
            f = r.get("focus_field")
            if not f:
                continue
            press = f.get("request_to_press_ms")
            print(
                f"| {r['app']} | {arm} | {f.get('had_keyboard')} | {f.get('outcome')} |"
                f" {f.get('field_source') or '—'} | {'—' if press is None else f'{press:.0f}'} |"
                f" {f['total_ms']:.0f} | {f.get('type_ms', '—')} | {f.get('type_cpu_pct', '—')} |"
                f" {'—' if 'type_rss_kb' not in f else round(f['type_rss_kb'] / 1024)} |"
            )
    print("\n### Cost of having it on\n")
    print(
        "| App | Start off ms | Start on ms | Idle CPU off % | Idle CPU on % | RSS off MB | RSS on MB |"  # noqa: E501
    )
    print("|---|---:|---:|---:|---:|---:|---:|")
    firsts = lambda data: {  # noqa: E731
        r["app"]: r for r in data if "start_ms" in r and "skipped" not in r
    }
    a, b = firsts(off), firsts(on)
    for app in sorted(set(a) | set(b)):
        x, y = a.get(app, {}), b.get(app, {})
        g = lambda d, k, div=1: "—" if k not in d else f"{d[k] / div:.1f}"  # noqa: E731
        print(
            f"| {app} | {g(x, 'start_ms')} | {g(y, 'start_ms')} | {g(x, 'idle_cpu_pct')} |"
            f" {g(y, 'idle_cpu_pct')} | {g(x, 'rss_kb', 1024)} | {g(y, 'rss_kb', 1024)} |"
        )
    for label, data in (("off", off), ("on", on)):
        for r in data:
            if "session_start_ms" in r:
                print(f"\nSession start to owner, {label}: {r['session_start_ms']:.0f} ms")
            if "bus_rss_kb" in r:
                print(
                    f"\nAccessibility bus and registry: {r['bus_processes']} processes,"
                    f" {r['bus_rss_kb'] / 1024:.1f} MB, {r['bus_idle_cpu_pct']}% CPU idle"
                )


if __name__ == "__main__":
    main(*sys.argv[1:3])
