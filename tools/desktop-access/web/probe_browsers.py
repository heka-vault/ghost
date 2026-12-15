#!/usr/bin/python3 -I
"""Exercise Firefox and Chromium AT-SPI trees on local offline web fixtures.

Runs each browser inside an isolated headless Mutter Wayland session with its
own D-Bus session, temporary HOME and profile, and no network access. Reports
structured JSON describing which browser navigation capabilities work via
AT-SPI and where each browser has gaps.
"""

import argparse
import json
import os
import subprocess
import sys
import time
from contextlib import suppress
from pathlib import Path
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from smoke import lab_environment, stop_session  # noqa: E402

SCRIPT = ["/usr/bin/python3", "-I", str(Path(__file__).resolve())]
DEFAULT_CHROME = "/opt/google/chrome/chrome"
DEFAULT_FIREFOX = "/snap/firefox/current/usr/lib/firefox/firefox"

TAB_VERBS = ("switch", "select", "doDefault", "press", "click", "activate")
BUTTON_VERBS = ("press", "click", "doDefault", "activate")
LINK_VERBS = ("jump", "click", "press", "doDefault", "activate")


def find_browser(kind):
    if kind == "chromium":
        path = os.environ.get("CHROME", DEFAULT_CHROME)
    else:
        path = os.environ.get("FIREFOX", DEFAULT_FIREFOX)
    candidate = Path(path)
    if not candidate.is_absolute() or not candidate.is_file() or not os.access(candidate, os.X_OK):
        return None
    return str(candidate)


def write_firefox_prefs(profile_dir):
    profile_dir.mkdir(parents=True, exist_ok=True)
    prefs = """
user_pref("browser.shell.checkDefaultBrowser", false);
user_pref("browser.startup.homepage_override.mstone", "ignore");
user_pref("startup.homepage_welcome_url", "");
user_pref("startup.homepage_welcome_url.additional", "");
user_pref("browser.aboutwelcome.enabled", false);
user_pref("trailhead.firstrun.didSeeAboutWelcome", true);
user_pref("datareporting.policy.firstRunURL", "");
user_pref("datareporting.healthreport.uploadEnabled", false);
user_pref("toolkit.telemetry.enabled", false);
user_pref("app.update.auto", false);
user_pref("app.update.enabled", false);
user_pref("accessibility.force_disabled", -1);
user_pref("browser.tabs.warnOnClose", false);
user_pref("network.proxy.type", 1);
user_pref("network.proxy.http", "127.0.0.1");
user_pref("network.proxy.http_port", 1);
user_pref("network.proxy.ssl", "127.0.0.1");
user_pref("network.proxy.ssl_port", 1);
"""
    (profile_dir / "user.js").write_text(prefs.strip() + "\n")


def browser_command(kind, binary, directory, urls):
    if kind == "chromium":
        return [
            binary,
            "--ozone-platform=wayland",
            "--force-renderer-accessibility",
            f"--user-data-dir={directory}/chrome-profile",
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
            "--window-size=1280,720",
            *urls,
        ]
    profile = Path(directory) / "firefox-profile"
    write_firefox_prefs(profile)
    return [
        binary,
        "--no-remote",
        "--profile",
        str(profile),
        "--width",
        "1280",
        "--height",
        "720",
        *urls,
    ]


def run_browser(kind, timeout_secs=50):
    binary = find_browser(kind)
    if not binary:
        return {
            "browser": kind,
            "status": "missing-dependency",
            "error": f"Executable not found for {kind}",
        }
    with TemporaryDirectory(prefix=f"ghost-web-{kind}-", dir="/tmp") as directory:
        env = {
            **lab_environment(directory),
            "GDK_BACKEND": "wayland",
            "GDK_DEBUG": "no-portals",
            "GIO_USE_VFS": "local",
            "GTK_A11Y": "atspi",
            "GSK_RENDERER": "cairo",
            "ACCESSIBILITY_ENABLED": "1",
            "GNOME_ACCESSIBILITY": "1",
            "MOZ_ENABLE_WAYLAND": "1",
            "GHOST_WEB_BROWSER": kind,
            "GHOST_WEB_BINARY": binary,
            "GHOST_WEB_FIXTURES": str(HERE),
        }
        command = [
            "dbus-run-session",
            "--",
            "mutter",
            "--wayland",
            "--headless",
            "--no-x11",
            "--virtual-monitor",
            "1280x720",
            "--wayland-display",
            "ghost-lab",
            "--",
            *SCRIPT,
            "probe",
        ]
        log_path = Path(directory) / "session.log"
        report_path = Path(directory) / "report.json"
        with log_path.open("w") as log_file:
            session = subprocess.Popen(
                command,
                env=env,
                cwd=directory,
                start_new_session=True,
                stdout=log_file,
                stderr=subprocess.STDOUT,
            )
        try:
            status = session.wait(timeout=timeout_secs)
            if report_path.exists():
                data = json.loads(report_path.read_text())
                data["session_exit"] = status
                return data
            tail = log_path.read_text(errors="replace")[-2500:]
            return {
                "browser": kind,
                "status": "failed",
                "session_exit": status,
                "error": "No report written",
                "log_tail": tail,
            }
        except subprocess.TimeoutExpired:
            tail = log_path.read_text(errors="replace")[-2500:]
            return {
                "browser": kind,
                "status": "failed",
                "error": f"Timed out after {timeout_secs}s",
                "log_tail": tail,
            }
        finally:
            stop_session(session)


def safe_call(fn, default=None):
    try:
        return fn()
    except Exception:
        return default


def inspect_in_session():
    import gi

    gi.require_version("Atspi", "2.0")
    from gi.repository import Atspi, GLib

    kind = os.environ["GHOST_WEB_BROWSER"]
    binary = os.environ["GHOST_WEB_BINARY"]
    fixtures = Path(os.environ["GHOST_WEB_FIXTURES"])
    urls = [
        (fixtures / "form.html").as_uri(),
        (fixtures / "tab2.html").as_uri(),
    ]
    directory = os.getcwd()
    browser_log = Path(directory) / "browser.log"
    cmd = browser_command(kind, binary, directory, urls)

    report = {
        "browser": kind,
        "binary": binary,
        "status": "failed",
        "capabilities": {},
        "observations": {},
        "checks": {},
        "errors": [],
    }

    with browser_log.open("w") as blog:
        proc = subprocess.Popen(
            cmd,
            cwd=directory,
            stdout=blog,
            stderr=subprocess.STDOUT,
            start_new_session=True,
        )

    def pump():
        while GLib.MainContext.default().iteration(False):
            pass

    def states_of(node):
        st = safe_call(node.get_state_set)
        if not st:
            return set()
        return {s.value_nick for s in st.get_states()}

    def find_app(deadline):
        while time.monotonic() < deadline:
            pump()
            desktop = Atspi.get_desktop(0)
            for i in range(desktop.get_child_count()):
                app = safe_call(lambda idx=i, d=desktop: d.get_child_at_index(idx))
                if not app:
                    continue
                name = (safe_call(app.get_name, "") or "").lower()
                pid = safe_call(app.get_process_id, -1)
                if (
                    pid == proc.pid
                    or (kind == "chromium" and "chrom" in name)
                    or (kind == "firefox" and "firefox" in name)
                ):
                    if safe_call(app.get_child_count, 0) > 0:
                        return app
            time.sleep(0.1)
        return None

    def walk(node, filter_mode="all", max_nodes=1800):
        # filter_mode:
        #   "chrome": require SHOWING & VISIBLE (excludes inactive background tabs)
        #   "document": require VISIBLE & !DEFUNCT & !STALE (includes below-the-fold page content)
        #   "all": no state filter
        stack = [(node, None, 0)]
        out = []
        while stack and len(out) < max_nodes:
            cur, parent, depth = stack.pop()
            if depth > 0 and filter_mode != "all":
                st = states_of(cur)
                if "defunct" in st or "stale" in st or "visible" not in st:
                    continue
                if filter_mode == "chrome" and "showing" not in st:
                    continue
            out.append((cur, parent, depth))
            count = safe_call(cur.get_child_count, 0) or 0
            if count > 250:
                count = 250
            kids = []
            for i in range(count):
                child = safe_call(lambda idx=i, c=cur: c.get_child_at_index(idx))
                if child is not None:
                    kids.append((child, cur, depth + 1))
            stack.extend(reversed(kids))
        return out

    def find_active_document(app):
        # Walk showing subtrees to find the top-level showing `document web`.
        # Exclude nested iframe `document web` nodes by taking the first one
        # whose ancestor chain has no `document web`.
        all_showing = walk(app, filter_mode="chrome")
        parents = {n: p for n, p, _ in all_showing}
        for n, _, _ in all_showing:
            if safe_call(n.get_role_name, "") == "document web":
                anc = parents.get(n)
                nested = False
                while anc is not None:
                    if safe_call(anc.get_role_name, "") == "document web":
                        nested = True
                        break
                    anc = parents.get(anc)
                if not nested:
                    return n, all_showing
        return None, all_showing

    def node_info(node):
        role = safe_call(node.get_role_name, "") or ""
        name = safe_call(node.get_name, "") or ""
        attrs = safe_call(node.get_attributes, {}) or {}
        ifaces = safe_call(node.get_interfaces, []) or []
        states = sorted(states_of(node))
        actions = []
        if "Action" in ifaces:
            n_act = safe_call(node.get_n_actions, 0) or 0
            for i in range(min(n_act, 12)):
                actions.append(safe_call(lambda idx=i: node.get_action_name(idx), "") or "")
        rels = {}
        rel_set = safe_call(node.get_relation_set, []) or []
        for rel in rel_set:
            rtype = safe_call(lambda r=rel: r.get_relation_type().value_nick, "unknown")
            targets = []
            nt = safe_call(rel.get_n_targets, 0) or 0
            for j in range(min(nt, 8)):
                t = safe_call(lambda idx=j, r=rel: r.get_target(idx))
                if t:
                    targets.append(
                        {
                            "role": safe_call(t.get_role_name, ""),
                            "name": safe_call(t.get_name, ""),
                            "text": (
                                safe_call(lambda n=t: Atspi.Text.get_text(n, 0, -1), "") or ""
                            )[:120],
                        }
                    )
            rels.setdefault(rtype, []).extend(targets)
        text = None
        if "Text" in ifaces and role != "password text":
            tval = safe_call(lambda: Atspi.Text.get_text(node, 0, -1))
            if tval is not None:
                text = tval[:200]
        return {
            "role": role,
            "name": name[:160],
            "attrs": {k: str(v)[:80] for k, v in attrs.items()},
            "ifaces": sorted(ifaces),
            "states": states,
            "actions": actions,
            "relations": rels,
            "text": text,
            "path": getattr(node, "path", None),
        }

    def do_named_action(node, preferred):
        ifaces = safe_call(node.get_interfaces, []) or []
        if "Action" not in ifaces:
            return False, None
        n_act = safe_call(node.get_n_actions, 0) or 0
        names = [safe_call(lambda idx=i: node.get_action_name(idx), "") or "" for i in range(n_act)]
        for verb in preferred:
            if verb in names:
                index = names.index(verb)
                ok = safe_call(lambda idx=index: node.do_action(idx), False)
                return bool(ok), verb
        return False, names

    def wait_for_doc_heading(app, expected_heading, timeout=10.0):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            pump()
            doc, chrome_nodes = find_active_document(app)
            if doc is not None:
                doc_nodes = walk(doc, filter_mode="document")
                for n, _, _ in doc_nodes:
                    if (
                        safe_call(n.get_role_name, "") == "heading"
                        and (safe_call(n.get_name, "") or "") == expected_heading
                    ):
                        return doc, doc_nodes, chrome_nodes
            time.sleep(0.15)
        return None, [], walk(app, filter_mode="chrome")

    def collect_tabs(chrome_nodes):
        tabs = []
        for n, _, _ in chrome_nodes:
            if safe_call(n.get_role_name, "") == "page tab":
                tabs.append((n, node_info(n)))
        return tabs

    try:
        app = find_app(time.monotonic() + 18.0)
        if not app:
            report["errors"].append("Browser app never appeared on AT-SPI bus")
            report["browser_log_tail"] = browser_log.read_text(errors="replace")[-1500:]
            return

        report["observations"]["app_name"] = safe_call(app.get_name, "")
        report["observations"]["app_pid"] = safe_call(app.get_process_id, -1)

        # Wait until at least one fixture document is visible.
        deadline = time.monotonic() + 14.0
        doc = None
        chrome_nodes = []
        while time.monotonic() < deadline:
            pump()
            doc, chrome_nodes = find_active_document(app)
            if doc is not None:
                title = safe_call(doc.get_name, "") or ""
                if "Ghost browser fixture" in title:
                    break
            time.sleep(0.15)

        tabs = collect_tabs(chrome_nodes)
        report["observations"]["initial_tabs"] = [
            {
                "name": info["name"],
                "states": info["states"],
                "actions": info["actions"],
                "path": info["path"],
                "posinset": info["attrs"].get("posinset"),
                "setsize": info["attrs"].get("setsize"),
            }
            for _, info in tabs
        ]
        report["capabilities"]["tabs_exposed"] = len(tabs) >= 2

        # Ensure Order form tab is selected.
        order_tab = next((t for t in tabs if "Order form" in t[1]["name"]), None)
        if order_tab and "selected" not in order_tab[1]["states"]:
            ok, verb = do_named_action(order_tab[0], TAB_VERBS)
            report["checks"]["initial_switch_to_order_tab"] = {"ok": ok, "verb": verb}

        doc, doc_nodes, chrome_nodes = wait_for_doc_heading(app, "Order form", timeout=10.0)
        report["checks"]["order_form_loaded"] = doc is not None
        if doc is None:
            report["errors"].append("Active Order form document web not found")
            return

        # 1. Scoped active document inventory (excludes browser chrome and background tabs!).
        infos = [(n, p, d, node_info(n)) for n, p, d in doc_nodes]
        headings = [
            {"name": i["name"], "level": i["attrs"].get("level"), "tag": i["attrs"].get("tag")}
            for _, _, _, i in infos
            if i["role"] == "heading"
        ]
        landmarks = [
            {
                "name": i["name"],
                "xml_roles": i["attrs"].get("xml-roles"),
                "tag": i["attrs"].get("tag"),
            }
            for _, _, _, i in infos
            if i["role"] == "landmark"
            or i["attrs"].get("xml-roles")
            in ("banner", "navigation", "main", "complementary", "contentinfo", "form", "region")
        ]
        links = [
            {"name": i["name"], "actions": i["actions"]}
            for _, _, _, i in infos
            if i["role"] == "link"
        ]
        fields = []
        for _n, p, _, i in infos:
            if i["role"] in ("entry", "text", "password text"):
                fields.append(
                    {
                        "role": i["role"],
                        "name": i["name"],
                        "parent_name": safe_call(p.get_name, "") if p else "",
                        "tag": i["attrs"].get("tag"),
                        "id": i["attrs"].get("id"),
                        "has_editable_text": "EditableText" in i["ifaces"],
                        "actions": i["actions"],
                        "relations": sorted(i["relations"].keys()),
                    }
                )
        unlabeled_doc_buttons = [
            {"id": i["attrs"].get("id"), "actions": i["actions"]}
            for _, _, _, i in infos
            if i["role"] in ("push button", "button") and not i["name"].strip()
        ]
        address_fields = [f for f in fields if f["name"] == "Address"]
        textarea_fields = [f for f in fields if f["tag"] == "textarea"]
        chrome_back = [
            node_info(n)
            for n, _, _ in chrome_nodes
            if safe_call(n.get_role_name, "") in ("push button", "button")
            and (safe_call(n.get_name, "") or "").lower() == "back"
        ]
        chrome_forward = [
            node_info(n)
            for n, _, _ in chrome_nodes
            if safe_call(n.get_role_name, "") in ("push button", "button")
            and (safe_call(n.get_name, "") or "").lower() == "forward"
        ]

        report["observations"].update(
            {
                "active_doc_title": safe_call(doc.get_name, ""),
                "headings": headings,
                "landmarks": landmarks,
                "links": links,
                "fields": fields,
                "unlabeled_doc_buttons": unlabeled_doc_buttons,
                "chrome_back": [
                    {"name": b["name"], "actions": b["actions"], "states": b["states"]}
                    for b in chrome_back
                ],
                "chrome_forward": [
                    {"name": b["name"], "actions": b["actions"], "states": b["states"]}
                    for b in chrome_forward
                ],
            }
        )
        report["capabilities"].update(
            {
                "background_tabs_excluded": not any(
                    h["name"] == "Mozilla Firefox" for h in headings
                ),
                "headings_with_level": all(h["level"] is not None for h in headings)
                and len(headings) == 8,
                "landmarks_exposed": len(landmarks) >= 6,
                "links_exposed": any(link["name"] == "Order summary" for link in links),
                "duplicate_address_fields_disambiguated_by_fieldset": (
                    len(address_fields) == 2
                    and {f["parent_name"] for f in address_fields} == {"Billing", "Shipping"}
                ),
                "label_relations_exposed": all("labelled-by" in f["relations"] for f in fields),
                "iframe_content_exposed": (
                    any(h["name"] == "Frame verification" for h in headings)
                    and any(f["name"] == "Reference code" for f in fields)
                    and any(link["name"] == "Verification rules" for link in links)
                ),
                "unlabeled_doc_button_isolated": len(unlabeled_doc_buttons) == 1,
                "password_role_protected": any(
                    f["role"] == "password text" and f["name"] == "Account PIN" for f in fields
                ),
                "back_forward_chrome_exposed": bool(chrome_back) and bool(chrome_forward),
                "input_editable_text_iface": any(
                    f["id"] == "billing-address" and f["has_editable_text"] for f in fields
                ),
                "textarea_editable_text_iface": any(
                    f["has_editable_text"] for f in textarea_fields
                ),
            }
        )

        # 2. Focus grab + EditableText Unicode fill + verify no form submission!
        billing_node = next(
            (n for n, _, _, i in infos if i["attrs"].get("id") == "billing-address"),
            None,
        )
        shipping_node = next(
            (n for n, _, _, i in infos if i["attrs"].get("id") == "shipping-address"),
            None,
        )
        validate_btn = next(
            (
                n
                for n, _, _, i in infos
                if i["role"] in ("push button", "button") and i["name"] == "Validate form"
            ),
            None,
        )
        if validate_btn:
            ok, verb = do_named_action(validate_btn, BUTTON_VERBS)
            time.sleep(0.35)
            pump()
            doc2, doc2_nodes, _ = wait_for_doc_heading(app, "Order form", timeout=5.0)
            after_infos = [(n, node_info(n)) for n, _, _ in doc2_nodes]
            addr_after = [
                {
                    "id": i["attrs"].get("id"),
                    "invalid_state": "invalid-entry" in i["states"],
                    "error_messages": [t["text"] for t in i["relations"].get("error-message", [])],
                    "described_by": [t["text"] for t in i["relations"].get("described-by", [])],
                }
                for _, i in after_infos
                if i["role"] in ("entry", "text") and i["name"] == "Address"
            ]
            report["checks"]["dynamic_error"] = {
                "validate_ok": ok,
                "validate_verb": verb,
                "address_fields": addr_after,
            }
            report["capabilities"]["error_message_relation"] = all(
                bool(f["error_messages"]) and f["invalid_state"] for f in addr_after
            )
            billing_node = next(
                (n for n, i in after_infos if i["attrs"].get("id") == "billing-address"),
                billing_node,
            )
            shipping_node = next(
                (n for n, i in after_infos if i["attrs"].get("id") == "shipping-address"),
                shipping_node,
            )

        edit_check = {}
        if billing_node is not None:
            grab_ok = safe_call(lambda: Atspi.Component.grab_focus(billing_node), False)
            time.sleep(0.15)
            pump()
            edit_check["component_grab_focus_ok"] = bool(grab_ok)
            edit_check["focused_after_grab"] = "focused" in states_of(billing_node)
            if "EditableText" in (safe_call(billing_node.get_interfaces, []) or []):
                sample_b = "123 Café Way 東京"
                sample_s = "456 Oak Ave"
                ok_b = safe_call(
                    lambda: billing_node.insert_text(0, sample_b, len(sample_b.encode("utf-8"))),
                    False,
                )
                ok_s = (
                    safe_call(
                        lambda: shipping_node.insert_text(
                            0, sample_s, len(sample_s.encode("utf-8"))
                        ),
                        False,
                    )
                    if shipping_node is not None
                    else False
                )
                time.sleep(0.2)
                pump()
                read_b = safe_call(lambda: Atspi.Text.get_text(billing_node, 0, -1), "")
                read_s = (
                    safe_call(lambda: Atspi.Text.get_text(shipping_node, 0, -1), "")
                    if shipping_node
                    else ""
                )
                edit_check.update(
                    {
                        "editable_text_supported": True,
                        "insert_billing_ok": bool(ok_b),
                        "insert_shipping_ok": bool(ok_s),
                        "billing_readback_exact": read_b == sample_b,
                        "shipping_readback_exact": read_s == sample_s,
                    }
                )
            else:
                edit_check["editable_text_supported"] = False

            # Check submission count is still 0 after filling!
            _, cur_nodes, _ = wait_for_doc_heading(app, "Order form", timeout=4.0)
            submit_status = [
                safe_call(lambda x=n: Atspi.Text.get_text(x, 0, -1), "")
                for n, _, _ in cur_nodes
                if "Submissions:"
                in (safe_call(lambda x=n: Atspi.Text.get_text(x, 0, -1), "") or "")
            ]
            edit_check["submissions_after_fill"] = submit_status

            # Explicit submit action test (only succeeds if both fields were filled).
            if edit_check.get("billing_readback_exact") and edit_check.get(
                "shipping_readback_exact"
            ):
                submit_btn = next(
                    (
                        n
                        for n, _, _ in cur_nodes
                        if safe_call(n.get_role_name, "") in ("push button", "button")
                        and (safe_call(n.get_name, "") or "") == "Submit order"
                    ),
                    None,
                )
                if submit_btn is not None:
                    sok, sverb = do_named_action(submit_btn, BUTTON_VERBS)
                    time.sleep(0.3)
                    pump()
                    _, after_submit_nodes, _ = wait_for_doc_heading(app, "Order form", timeout=4.0)
                    submit_after = [
                        safe_call(lambda x=n: Atspi.Text.get_text(x, 0, -1), "")
                        for n, _, _ in after_submit_nodes
                        if "Submissions:"
                        in (safe_call(lambda x=n: Atspi.Text.get_text(x, 0, -1), "") or "")
                    ]
                    edit_check["explicit_submit_ok"] = bool(sok)
                    edit_check["explicit_submit_verb"] = sverb
                    edit_check["submissions_after_explicit_submit"] = submit_after
        report["checks"]["editing_and_submit"] = edit_check
        report["capabilities"]["component_grab_focus"] = bool(edit_check.get("focused_after_grab"))
        report["capabilities"]["editable_text_unicode"] = bool(
            edit_check.get("billing_readback_exact")
        )

        # 3. Virtual list update + anchor reacquisition + lost anchor.
        _, cur_nodes, _ = wait_for_doc_heading(app, "Order form", timeout=4.0)
        before_beta = next(
            (
                node_info(n)
                for n, _, _ in cur_nodes
                if safe_call(n.get_role_name, "") == "link"
                and safe_call(n.get_name, "") == "Invoice Beta"
            ),
            None,
        )
        refresh_btn = next(
            (
                n
                for n, _, _ in cur_nodes
                if safe_call(n.get_role_name, "") in ("push button", "button")
                and safe_call(n.get_name, "") == "Refresh virtual list"
            ),
            None,
        )
        vlist = {"before_beta_found": before_beta is not None}
        if refresh_btn:
            ok, _ = do_named_action(refresh_btn, BUTTON_VERBS)
            time.sleep(0.3)
            pump()
            _, after_nodes, _ = wait_for_doc_heading(app, "Order form", timeout=4.0)
            after_beta = next(
                (
                    node_info(n)
                    for n, _, _ in after_nodes
                    if safe_call(n.get_role_name, "") == "link"
                    and safe_call(n.get_name, "") == "Invoice Beta"
                ),
                None,
            )
            vlist["refresh_ok"] = ok
            vlist["reacquired_after_rerender"] = after_beta is not None
            vlist["path_changed"] = (
                (before_beta["path"] != after_beta["path"])
                if (before_beta and after_beta)
                else None
            )
            remove_btn = next(
                (
                    n
                    for n, _, _ in after_nodes
                    if safe_call(n.get_role_name, "") in ("push button", "button")
                    and safe_call(n.get_name, "") == "Remove selected item"
                ),
                None,
            )
            if remove_btn:
                do_named_action(remove_btn, BUTTON_VERBS)
                time.sleep(0.3)
                pump()
                _, final_nodes, _ = wait_for_doc_heading(app, "Order form", timeout=4.0)
                vlist["lost_after_removal"] = not any(
                    safe_call(n.get_role_name, "") == "link"
                    and safe_call(n.get_name, "") == "Invoice Beta"
                    for n, _, _ in final_nodes
                )
        report["checks"]["virtual_list"] = vlist
        report["capabilities"]["virtual_list_reacquire_and_loss"] = bool(
            vlist.get("reacquired_after_rerender") and vlist.get("lost_after_removal")
        )

        # 4. Page change + Back + Forward + Back.
        _, cur_nodes, _ = wait_for_doc_heading(app, "Order form", timeout=4.0)
        summary_link = next(
            (
                n
                for n, _, _ in cur_nodes
                if safe_call(n.get_role_name, "") == "link"
                and safe_call(n.get_name, "") == "Order summary"
            ),
            None,
        )
        nav = {"summary_link_found": summary_link is not None}
        if summary_link:
            ok, verb = do_named_action(summary_link, LINK_VERBS)
            nav["link_ok"] = ok
            nav["link_verb"] = verb
            p2_doc, _, p2_chrome = wait_for_doc_heading(app, "Order summary", timeout=6.0)
            nav["page2_loaded"] = p2_doc is not None
            if p2_doc is not None:
                back_btn = next(
                    (
                        n
                        for n, _, _ in p2_chrome
                        if safe_call(n.get_role_name, "") in ("push button", "button")
                        and (safe_call(n.get_name, "") or "").lower() == "back"
                    ),
                    None,
                )
                if back_btn:
                    bok, bverb = do_named_action(back_btn, BUTTON_VERBS)
                    nav["back_ok"] = bok
                    nav["back_verb"] = bverb
                    p1_doc, _, p1_chrome = wait_for_doc_heading(app, "Order form", timeout=6.0)
                    nav["back_restored_form"] = p1_doc is not None
                    if p1_doc is not None:
                        fwd_btn = next(
                            (
                                n
                                for n, _, _ in p1_chrome
                                if safe_call(n.get_role_name, "") in ("push button", "button")
                                and (safe_call(n.get_name, "") or "").lower() == "forward"
                            ),
                            None,
                        )
                        if fwd_btn:
                            fok, fverb = do_named_action(fwd_btn, BUTTON_VERBS)
                            nav["forward_ok"] = fok
                            nav["forward_verb"] = fverb
                            p2_again, _, p2_again_chrome = wait_for_doc_heading(
                                app, "Order summary", timeout=6.0
                            )
                            nav["forward_restored_summary"] = p2_again is not None
                            if p2_again is not None:
                                back2 = next(
                                    (
                                        n
                                        for n, _, _ in p2_again_chrome
                                        if safe_call(n.get_role_name, "")
                                        in ("push button", "button")
                                        and (safe_call(n.get_name, "") or "").lower() == "back"
                                    ),
                                    None,
                                )
                                if back2:
                                    do_named_action(back2, BUTTON_VERBS)
                                    wait_for_doc_heading(app, "Order form", timeout=6.0)
        report["checks"]["page_navigation"] = nav
        report["capabilities"]["link_back_forward"] = bool(
            nav.get("page2_loaded")
            and nav.get("back_restored_form")
            and nav.get("forward_restored_summary")
        )

        # 5. Tab switching + URL/title mutation + URL-independent identity + switch back.
        _, _, chrome_now = wait_for_doc_heading(app, "Order form", timeout=4.0)
        tabs_now = collect_tabs(chrome_now)
        notes_tab = next((t for t in tabs_now if "Release notes" in t[1]["name"]), None)
        order_tab_now = next((t for t in tabs_now if "Order form" in t[1]["name"]), None)
        tab_check = {
            "notes_tab_found": notes_tab is not None,
            "order_tab_found": order_tab_now is not None,
        }
        if notes_tab and order_tab_now:
            notes_path_before = notes_tab[1]["path"]
            order_path_before = order_tab_now[1]["path"]
            ok, verb = do_named_action(notes_tab[0], TAB_VERBS)
            tab_check["switch_to_notes_ok"] = ok
            tab_check["switch_to_notes_verb"] = verb
            rn_doc, rn_nodes, _ = wait_for_doc_heading(app, "Release notes", timeout=6.0)
            tab_check["notes_doc_visible"] = rn_doc is not None
            if rn_doc is not None:
                mutate_btn = next(
                    (
                        n
                        for n, _, _ in rn_nodes
                        if safe_call(n.get_role_name, "") in ("push button", "button")
                        and (safe_call(n.get_name, "") or "") == "Change section and title"
                    ),
                    None,
                )
                if mutate_btn:
                    do_named_action(mutate_btn, BUTTON_VERBS)
                    time.sleep(0.4)
                    pump()
                    _, _, chrome_mut = wait_for_doc_heading(app, "Release notes", timeout=4.0)
                    tabs_mut = collect_tabs(chrome_mut)
                    mutated = next((t for t in tabs_mut if "Section 1" in t[1]["name"]), None)
                    tab_check["title_updated_in_tab"] = mutated is not None
                    if mutated:
                        tab_check["tab_path_stable_across_url_title_change"] = (
                            mutated[1]["path"] == notes_path_before
                        )
                    order_back = next(
                        (t for t in tabs_mut if t[1]["path"] == order_path_before), None
                    )
                    tab_check["order_tab_found_by_identity_only"] = order_back is not None
                    if order_back:
                        ok2, verb2 = do_named_action(order_back[0], TAB_VERBS)
                        back_doc, _, _ = wait_for_doc_heading(app, "Order form", timeout=6.0)
                        tab_check["switch_back_by_identity_ok"] = bool(ok2 and back_doc is not None)
                        tab_check["switch_back_verb"] = verb2
        report["checks"]["tabs"] = tab_check
        report["capabilities"]["tab_switching_and_identity"] = bool(
            tab_check.get("notes_doc_visible")
            and tab_check.get("tab_path_stable_across_url_title_change")
            and tab_check.get("switch_back_by_identity_ok")
        )

        report["status"] = "passed"
    except Exception as exc:
        report["errors"].append(f"{type(exc).__name__}: {exc}")
        report["browser_log_tail"] = browser_log.read_text(errors="replace")[-1500:]
    finally:
        with suppress(Exception):
            stop_session(proc)
        Path("report.json").write_text(json.dumps(report, indent=2, ensure_ascii=False))


def main():
    if sys.argv[1:] == ["probe"]:
        if not (
            os.environ.get("WAYLAND_DISPLAY") == "ghost-lab"
            and os.environ.get("DBUS_SESSION_BUS_ADDRESS")
            and os.environ.get("XDG_RUNTIME_DIR") == os.getcwd() == os.environ.get("HOME")
            and Path("ghost-lab").is_socket()
        ):
            sys.exit("Run probe_browsers.py without 'probe' to start a private desktop.")
        inspect_in_session()
        return

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--browser",
        choices=("firefox", "chromium", "all"),
        default="all",
        help="Which browser(s) to probe in isolated Wayland sessions",
    )
    args = parser.parse_args()
    targets = ("firefox", "chromium") if args.browser == "all" else (args.browser,)
    results = [run_browser(target) for target in targets]
    print(json.dumps({"version": 1, "results": results}, indent=2, ensure_ascii=False))
    if any(r.get("status") == "failed" for r in results):
        sys.exit(1)


if __name__ == "__main__":
    main()
