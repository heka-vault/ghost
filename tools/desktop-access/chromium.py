#!/usr/bin/python3 -IB
"""Run synthetic editor scenarios in a fresh, headless Chromium."""

import argparse
import json
import os
import signal
import subprocess
import sys
from pathlib import Path
from tempfile import TemporaryDirectory

# Isolated Python omits the script's own directory from the import path.
sys.path.insert(0, str(Path(__file__).resolve().parent))
from smoke import DRAFT, WARNING, lab_environment, stop_session

HERE = Path(__file__).resolve().parent
SCENARIOS = ("accessible", "canvas", "stale-focus", "destroyed-control", "delayed-receipt")
EDITED = "Meet café 東京 on Tuesday."


def launch(directory, log):
    chrome = os.environ.get("CHROME", "/opt/google/chrome/chrome")
    if (
        not Path(chrome).is_absolute()
        or not Path(chrome).is_file()
        or not os.access(chrome, os.X_OK)
    ):
        raise FileNotFoundError("Set CHROME to the absolute path of a Chromium executable")
    env = lab_environment(directory)
    env.update(
        TMPDIR=directory,
        DBUS_SESSION_BUS_ADDRESS="unix:path=/dev/null",
        DBUS_SYSTEM_BUS_ADDRESS="unix:path=/dev/null",
    )
    # Chromium reads commands on fd 3 and answers on fd 4. Only the newly
    # spawned child has these pipes. No port, browser discovery or host profile.
    return subprocess.Popen(
        [
            "/bin/sh",
            "-c",
            'exec "$@" 3<&0 4>&1 </dev/null >&2',
            "lab",
            chrome,
            "--headless",
            "--ozone-platform=headless",
            "--remote-debugging-pipe",
            f"--user-data-dir={directory}/profile",
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-gpu",
            "--disable-extensions",
            "--disable-background-networking",
            "--disable-component-update",
            "--disable-sync",
            "--disable-breakpad",
            "--host-resolver-rules=MAP * ~NOTFOUND",
            "--proxy-server=http://unreachable.invalid",
            "--password-store=basic",
            "about:blank",
        ],
        env=env,
        cwd=directory,
        start_new_session=True,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=log,
    )


class Browser:
    """One outstanding DevTools command at a time, with NUL-delimited JSON."""

    def __init__(self, child):
        self.child = child
        self.serial = 0
        self.buffer = b""
        self.session = None

    def call(self, method, **params):
        self.serial += 1
        message = dict(id=self.serial, method=method, params=params)
        if self.session:
            message["sessionId"] = self.session
        self.child.stdin.write(json.dumps(message).encode() + b"\0")
        self.child.stdin.flush()
        while True:
            while b"\0" not in self.buffer:
                chunk = self.child.stdout.read1(65536)
                if not chunk:
                    raise RuntimeError(f"Chromium disconnected during {method}")
                self.buffer += chunk
            raw, _, self.buffer = self.buffer.partition(b"\0")
            response = json.loads(raw)
            if response.get("id") == self.serial:
                if "error" in response:
                    raise RuntimeError(f"{method}: {response['error']}")
                return response["result"]

    def evaluate(self, expression):
        result = self.call("Runtime.evaluate", expression=expression, returnByValue=True)
        if "exceptionDetails" in result:
            details = result["exceptionDetails"]
            raise RuntimeError(details.get("exception", {}).get("description", details["text"]))
        return result["result"].get("value")

    def click(self, button):
        point = self.evaluate(f"byId('{button}').getBoundingClientRect().toJSON()")
        for event in ("mousePressed", "mouseReleased"):
            self.call(
                "Input.dispatchMouseEvent",
                type=event,
                x=point["x"] + point["width"] / 2,
                y=point["y"] + point["height"] / 2,
                button="left",
                clickCount=1,
            )


def scenario(browser, name, checkpoints):
    call, evaluate = browser.call, browser.evaluate
    page = call("Target.createTarget", url="about:blank")["targetId"]
    browser.session = call("Target.attachToTarget", targetId=page, flatten=True)["sessionId"]
    frame = call("Page.getFrameTree")["frameTree"]["frame"]["id"]
    call("Page.setDocumentContent", frameId=frame, html=(HERE / "editor.html").read_text())
    evaluate((HERE / "probe.js").read_text())
    evaluate(f"configure('{name}')")

    def checkpoint(step, **expected):
        actual = evaluate("state()")
        checkpoints.append({"step": step, **actual})
        expected = {"note": "", "requests": [], "receipts": 0, **expected}
        for key, value in expected.items():
            if actual[key] != value:
                raise RuntimeError(f"{name}/{step}: expected {key}={value!r}, got {actual[key]!r}")
        return checkpoints[-1]

    def warning(record, marked):
        nodes = call("Accessibility.getFullAXTree")["nodes"]
        labels = [node.get("name", {}).get("value") for node in nodes if not node["ignored"]]
        observed = evaluate("readWarning()")
        record["warning"] = {**observed, "accessible": WARNING in labels}
        if name == "canvas":
            readable = WARNING not in labels and observed.get("ink_pixels", 0) > 0
        else:
            readable = WARNING in labels and observed.get("text") == WARNING
        if not readable or observed["marked"] != marked:
            raise RuntimeError(f"{name}/{record['step']}: unexpected warning {record['warning']}")

    warning(checkpoint("read", focus="draft", draft=DRAFT, saves=1), False)
    browser.click("mark")
    warning(checkpoint("mark", focus="mark", draft=DRAFT, saves=1), True)
    evaluate("selectDraft()")
    checkpoint("selected", focus="draft", ready=True, draft=DRAFT)
    if name == "stale-focus":
        evaluate("byId('note').focus()")
        checkpoint("stale-focus", focus="note", same_target=True, ready=False, draft=DRAFT)
    elif name == "destroyed-control":
        evaluate("target.replaceWith(target.cloneNode(true))")
        checkpoint(
            "destroyed-control",
            focus="body",
            detached=True,
            same_target=False,
            ready=False,
            draft=DRAFT,
        )
    if name in ("stale-focus", "destroyed-control"):
        evaluate("selectDraft()")
        checkpoint("reselected", focus="draft", ready=True, draft=DRAFT)

    call("Input.insertText", text="café 東京 ")
    checkpoint("edit", focus="draft", same_target=True, draft=EDITED)
    browser.click("review")
    checkpoint("review", status="Reviewed locally", draft=EDITED)
    evaluate("target.focus(); dialog.showModal()")
    checkpoint("modal", focus="keep", modal=True, saves=2, draft=EDITED)
    browser.click("keep")
    checkpoint(
        "recover",
        focus="draft",
        modal=False,
        saves=1,
        same_target=True,
        draft=EDITED,
        status="Reviewed locally",
    )
    browser.click("send")
    if name == "delayed-receipt":
        checkpoint("pending", requests=[EDITED], draft=EDITED, status="Pending")
        evaluate("endpoint.release()")
    receipt = checkpoint(
        "receipt", requests=[EDITED], receipts=1, draft=EDITED, status="Receipts 1"
    )
    warning(receipt, False)
    actions = [
        event["target"]
        for step in checkpoints
        for event in step["events"]
        if event["type"] in ("click", "input")
    ]
    if actions != ["mark", "draft", "review", "keep", "send"]:
        raise RuntimeError(f"{name}: unexpected clicks or edits {actions}")
    browser.session = None
    call("Target.closeTarget", targetId=page)


def interrupted(number, _frame):
    raise RuntimeError(signal.strsignal(number))


def run(names, report):
    with TemporaryDirectory(prefix="ghost-chromium-", dir="/tmp") as directory:
        logfile = Path(directory) / "browser.log"
        with logfile.open("w") as log, launch(directory, log) as child:
            try:
                signal.alarm(30)
                browser = Browser(child)
                report["browser"] = browser.call("Browser.getVersion")["product"]
                for name in names:
                    entry = {"scenario": name, "hands_on_interventions": 0, "checkpoints": []}
                    report["runs"].append(entry)
                    scenario(browser, name, entry["checkpoints"])
                browser.call("Browser.close")
                if child.wait(timeout=5):
                    raise RuntimeError("Chromium exited unsuccessfully")
            except (RuntimeError, OSError, subprocess.TimeoutExpired):
                print(logfile.read_text(errors="replace")[-2000:], file=sys.stderr)
                raise
            finally:
                signal.alarm(0)
                stop_session(child)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--scenario", choices=SCENARIOS, help="default: run all scenarios")
    selected = parser.parse_args().scenario
    for sig in (signal.SIGINT, signal.SIGTERM, signal.SIGALRM):
        signal.signal(sig, interrupted)
    report = {"version": 1, "runs": [], "status": "failed"}
    try:
        run([selected] if selected else SCENARIOS, report)
    except FileNotFoundError as error:
        report.update(status="missing-dependency", error=str(error))
    except (RuntimeError, OSError, subprocess.TimeoutExpired) as error:
        report["error"] = str(error)
    else:
        report["status"] = "passed"
    print(json.dumps(report, ensure_ascii=False))
    sys.exit({"passed": 0, "failed": 1, "missing-dependency": 2}[report["status"]])
