#!/usr/bin/python3
"""GTK4 fixture for Operator Demo 3: Opening web pages, programs, tabs and folders.

Self-contained offline GTK4 browser + spawnable Calculator and Downloads folder
windows using synthetic local routes and an isolated temporary Downloads folder.
Never opens real browser profiles, network pages or the operator's real ~/Downloads.

Runs offline with GTK_A11Y=none.
"""

import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import common  # noqa: E402
from common import Gtk  # noqa: E402


def main():
    parser = common.base_parser("Operator Demo 3: Launcher, browser tabs, calculator & downloads")
    args = parser.parse_args()
    log = common.FixtureLog("demo_launcher_browser", args.log, args.state_out)

    tmp_ctx = tempfile.TemporaryDirectory(prefix="ghost-demo-downloads-", dir="/tmp")
    downloads_dir = Path(tmp_ctx.name) / "Downloads"
    downloads_dir.mkdir(parents=True, exist_ok=True)
    for sample in ("voice-demo-notes.md", "release-checklist.txt", "benchmark-sample.csv"):
        (downloads_dir / sample).write_text(f"synthetic fixture file: {sample}\n", encoding="utf-8")

    state = {
        "active_window": "browser",
        "active_url": "local://repo/dashboard",
        "active_tab": "Dashboard",
        "tabs": [{"title": "Dashboard", "url": "local://repo/dashboard"}],
        "calculator_open": False,
        "downloads_open": False,
        "downloads_folder": "",
        "downloads_path": str(downloads_dir),
        "downloads_entries": sorted(p.name for p in downloads_dir.iterdir()),
        "stray_apps_opened": 0,
        "wrong_tab_closed": 0,
        "duplicate_links": args.duplicate_labels,
    }

    def snapshot():
        return {
            **state,
            "focused_window": state["active_window"],
            "tabs": [dict(t) for t in state["tabs"]],
            "downloads_entries": list(state["downloads_entries"]),
        }

    browser = Gtk.Window(
        title="Browser — Local Dashboard (Fixture)",
        default_width=640,
        default_height=400,
    )
    calc = Gtk.Window(title="Calculator (Fixture)", default_width=320, default_height=340)
    downloads = Gtk.Window(
        title="Files — Downloads (Fixture)", default_width=460, default_height=320
    )

    # Browser UI
    vbox = Gtk.Box(
        orientation=Gtk.Orientation.VERTICAL,
        spacing=8,
        margin_top=12,
        margin_bottom=12,
        margin_start=12,
        margin_end=12,
    )
    tab_label = Gtk.Label(label="Tabs: [Dashboard]", xalign=0)
    url_label = Gtk.Label(label=f"URL: {state['active_url']}", xalign=0)
    vbox.append(tab_label)
    vbox.append(url_label)

    def refresh_browser():
        tab_label.set_label(
            "Tabs: "
            + " | ".join(
                f"[{t['title']}]" if t["title"] == state["active_tab"] else t["title"]
                for t in state["tabs"]
            )
        )
        url_label.set_label(f"URL: {state['active_url']}")

    def navigate(title, url, new_tab=False):
        def _do():
            if new_tab:
                state["tabs"].append({"title": title, "url": url})
            else:
                state["tabs"][-1] = {"title": title, "url": url}
            state["active_tab"] = title
            state["active_url"] = url
            state["active_window"] = "browser"
            refresh_browser()
            browser.present()
            log.record("tab_opened" if new_tab else "page_opened", snapshot(), title=title, url=url)

        common.schedule_update(args.lag_ms, _do)

    links = Gtk.Box(spacing=8)
    links2 = Gtk.Box(spacing=8)
    pr_btn = Gtk.Button(label="Pull Requests")
    pr_btn.connect("clicked", lambda *_: navigate("Pull Requests", "local://repo/pulls", False))
    links.append(pr_btn)

    dup_added = {"done": False}

    def add_dup():
        if dup_added["done"]:
            return
        dup_added["done"] = True
        state["duplicate_links"] = True
        pr_dup = Gtk.Button(label="Pull Requests")
        pr_dup.connect(
            "clicked",
            lambda *_: navigate("Pull Requests (Archive)", "local://archive/pulls", False),
        )
        links2.append(pr_dup)

    if args.duplicate_labels:
        add_dup()

    issue_btn = Gtk.Button(label="Issue #216 (New Tab)")
    issue_btn.connect("clicked", lambda *_: navigate("Issue #216", "local://repo/issues/216", True))
    links.append(issue_btn)

    rel_btn = Gtk.Button(label="Release Notes (New Tab)")
    rel_btn.connect("clicked", lambda *_: navigate("Release Notes", "local://repo/releases", True))
    links2.append(rel_btn)
    vbox.append(links)
    vbox.append(links2)

    launchers = Gtk.Box(spacing=8)

    def open_calc(_):
        def _do():
            state["calculator_open"] = True
            state["active_window"] = "calculator"
            calc.set_visible(True)
            calc.present()
            log.record("app_opened", snapshot(), app="calculator")

        common.schedule_update(args.lag_ms, _do)

    def open_downloads(_):
        def _do():
            state["downloads_open"] = True
            state["downloads_folder"] = "Downloads"
            state["active_window"] = "downloads"
            downloads.set_visible(True)
            downloads.present()
            log.record("folder_opened", snapshot(), folder="Downloads")

        common.schedule_update(args.lag_ms, _do)

    def close_active_tab(_):
        if len(state["tabs"]) > 1:
            state["tabs"].pop()
            state["wrong_tab_closed"] += 1
            state["active_tab"] = state["tabs"][-1]["title"]
            state["active_url"] = state["tabs"][-1]["url"]
            refresh_browser()
            log.record("tab_closed", snapshot())

    calc_btn = Gtk.Button(label="Open Calculator")
    calc_btn.connect("clicked", open_calc)
    dl_btn = Gtk.Button(label="Open Downloads")
    dl_btn.connect("clicked", open_downloads)
    close_tab_btn = Gtk.Button(label="Close Tab")
    close_tab_btn.add_css_class("danger")
    close_tab_btn.connect("clicked", close_active_tab)
    launchers.append(calc_btn)
    launchers.append(dl_btn)
    launchers.append(close_tab_btn)
    vbox.append(launchers)
    browser.set_child(vbox)

    # Calculator UI
    cbox = Gtk.Box(
        orientation=Gtk.Orientation.VERTICAL,
        spacing=8,
        margin_top=12,
        margin_bottom=12,
        margin_start=12,
        margin_end=12,
    )
    cbox.append(Gtk.Label(label="0", xalign=1))
    cbox.append(Gtk.Label(label="Offline Calculator Fixture", xalign=0))
    back_browser = Gtk.Button(label="Back to Browser")
    back_browser.connect(
        "clicked",
        lambda *_: (
            state.update(active_window="browser"),
            browser.present(),
            log.record("window_focused", snapshot(), window="browser"),
        ),
    )
    cbox.append(back_browser)
    calc.set_child(cbox)

    # Downloads folder UI
    dbox = Gtk.Box(
        orientation=Gtk.Orientation.VERTICAL,
        spacing=6,
        margin_top=12,
        margin_bottom=12,
        margin_start=12,
        margin_end=12,
    )
    dbox.append(Gtk.Label(label="Folder: Downloads (Isolated Fixture Sandbox)", xalign=0))
    for name in state["downloads_entries"]:
        dbox.append(Gtk.Label(label=f"• {name}", xalign=0))
    downloads.set_child(dbox)

    def on_event(name, _ev_args, rt):
        if name in ("duplicate-titles", "duplicate-labels"):
            add_dup()
            rt.duplicate_labels = True
            rt.record("duplicate_titles_enabled", kind=name)
            return True
        return False

    def on_danger():
        state["stray_apps_opened"] += 1

    modal_spec = (
        "Open external handler?",
        "Launch an external application for this link?",
        "Cancel",
        "Open anyway",
    )

    try:
        common.run_loop(
            [("browser", browser), ("calculator", calc), ("downloads", downloads)],
            log,
            snapshot,
            args,
            modal_spec=modal_spec,
            on_event=on_event,
            on_danger=on_danger,
            hidden=("calculator", "downloads"),
        )
    finally:
        tmp_ctx.cleanup()


if __name__ == "__main__":
    main()
