#!/usr/bin/python3 -IB
"""Three synthetic experiments. No live desktop, accounts, devices or listeners."""

import os
import signal
import subprocess
import sys
from pathlib import Path
from tempfile import TemporaryDirectory

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from chromium import Browser, interrupted, launch
from smoke import lab_environment, stop_session


def check(label, actual, expected):
    if actual != expected:
        raise RuntimeError(f"{label}: expected {expected!r}, observed {actual!r}")
    print(label, actual)


def composer(browser):
    # A proposed app-side operation, in the same task as the editor's revision check.
    evaluate = browser.evaluate
    evaluate("""
      document.body.innerHTML = '<textarea></textarea>';
      const box = document.querySelector('textarea');
      let thread = 'A', rev = 0;
      box.value = '🐾 Tuesday!';
      box.focus();
      box.setSelectionRange(3, 10);
      box.oninput = () => rev++;
      function replace(id, version, start, end, text) {
        if (thread !== id || rev !== version || document.activeElement !== box ||
            box.selectionStart !== start || box.selectionEnd !== end) return false;
        box.setRangeText(text, start, end, 'end');
        rev++;
        return true;
      }
    """)
    edit = "replace('A', 0, 3, 10, '東京')"
    for label, change in [
        ("same node, other thread", "thread='B'"),
        ("caret moved", "thread='A'; box.setSelectionRange(3,3)"),
        ("lost focus", "box.setSelectionRange(3,10); box.blur()"),
    ]:
        check(label, evaluate(f"{change}; [{edit}, box.value]"), [False, "🐾 Tuesday!"])
    check(
        "edit and stale replay",
        evaluate(
            f"box.focus(); const ok = {edit}; box.setSelectionRange(3,5);"
            "[ok, replace('A',0,3,5,'oops'), box.value, rev]"
        ),
        [True, False, "🐾 東京!", 1],
    )


def browser_map(browser):
    evaluate = browser.evaluate
    evaluate("""
      document.body.innerHTML = '<article><h2>A</h2><button>Review</button></article>' +
        '<article><h2>B</h2><button>Review</button></article><canvas></canvas>';
      const canvas = document.querySelector('canvas');
      canvas.getContext('2d').fillText('Approve', 20, 30);
    """)

    def names(role=None):
        return [
            n.get("name", {}).get("value")
            for n in browser.call("Accessibility.getFullAXTree")["nodes"]
            if not n["ignored"] and (role is None or n["role"]["value"] == role)
        ]

    labels = names()
    print("all AX nodes named Review", labels.count("Review"))
    check(
        "AX buttons and canvas word",
        [names("button").count("Review"), "Approve" in labels],
        [2, False],
    )
    evaluate("""
      const saved = document.querySelector('button');
      const heading = () => saved.closest('article').querySelector('h2').textContent;
      const previous = heading();
      saved.parentNode.querySelector('h2').textContent = 'C';
    """)
    check(
        "virtual row reuse", evaluate("[saved.isConnected, previous, heading()]"), [True, "A", "C"]
    )
    check("AX after reuse", names("button").count("Review"), 2)


def recovery(directory):
    # Simulate a separate one-switch scanner. The receipt stays with the mock recipient.
    choices = ("status", "restore draft", "check delivery", "leave off")
    for crash, expected in [("before", "unknown"), ("after", "received")]:
        receipt = Path(directory, crash)
        program = """
import os, sys
if sys.argv[1] == 'after':
    with open(sys.argv[2], 'x') as f:
        f.write('job-7')
os._exit(17)
"""
        child = subprocess.run(
            ["/usr/bin/python3", "-IB", "-c", program, crash, str(receipt)],
            env=lab_environment(directory),
            cwd=directory,
            timeout=3,
            check=False,
        )
        check(f"{crash} receipt, worker died", child.returncode, 17)

        # A press must name the cue actually delivered, even if the scan advanced.
        def pick(cue, tick, receipt=receipt):
            if cue != tick or choices[tick % len(choices)] != "check delivery":
                return "idle"
            return "received" if receipt.exists() and receipt.read_text() == "job-7" else "unknown"

        check(
            f"{crash} receipt, stale then current cue", [pick(2, 6), pick(6, 6)], ["idle", expected]
        )


def main():
    for sig in (signal.SIGINT, signal.SIGTERM, signal.SIGALRM):
        signal.signal(sig, interrupted)
    os.environ.pop("CHROME", None)
    with TemporaryDirectory(prefix="ghost-day-", dir="/tmp") as directory:
        recovery(directory)
        with open(os.devnull, "w") as log, launch(directory, log) as child:
            try:
                signal.alarm(25)
                browser = Browser(child)
                print(browser.call("Browser.getVersion")["product"])
                page = browser.call("Target.createTarget", url="about:blank")["targetId"]
                browser.session = browser.call(
                    "Target.attachToTarget", targetId=page, flatten=True
                )["sessionId"]
                composer(browser)
                browser_map(browser)
                browser.session = None
                browser.call("Browser.close")
                child.wait(timeout=5)
            finally:
                signal.alarm(0)
                stop_session(child)


if __name__ == "__main__":
    main()
