#!/usr/bin/env python3
"""Throwaway-HOME isolation, availability checks, local HTTP fixture server,
and external filesystem observer for real installed desktop application scenarios.

Never reads or exposes the operator's real HOME, XDG directories, browser
profiles, or network. Every real-app scenario runs in a fresh temporary HOME
with isolated XDG dirs and observes results solely from compositor state
(op 17 WINDOWS) plus files or local-fixture HTTP logs under the throwaway dir.
"""

import argparse
import hashlib
import html
import http.server
import json
import os
import re
import shlex
import shutil
import signal
import socketserver
import ssl
import subprocess
import sys
import time
import tomllib
import urllib.parse
from pathlib import Path

EXTRA_BIN_DIRS = (
    "/tmp/ghost-fx/usr/bin",
    "/usr/bin",
    "/bin",
)

SEEDED_FILES = {
    "Documents/note.txt": "",
    "Downloads/sample-report.txt": "synthetic throwaway download fixture\n",
    "Projects/readme.txt": "synthetic throwaway project fixture\n",
}

_ANSI_RE = re.compile(r"\x1b(?:\][^\x07\x1b]*(?:\x07|\x1b\\)|\[[0-9;?]*[ -/]*[@-~]|[@-Z\\-_])")


def _norm_words(text: str) -> list[str]:
    return [w for w in re.sub(r"[^a-z0-9']+", " ", text.lower()).split() if w]


def has_duplicate_passage(text: str) -> bool:
    """True when any sentence (>=3 words), 4-word span, or back-to-back >=2-word stretch repeats."""
    if not text or not text.strip():
        return False
    sentences = [s.strip() for s in re.split(r"[.!?\n]+", text) if s.strip()]
    seen_sentences: set[tuple[str, ...]] = set()
    for sent in sentences:
        sw = tuple(_norm_words(sent))
        if len(sw) >= 3:
            if sw in seen_sentences:
                return True
            seen_sentences.add(sw)
    words = _norm_words(text)
    n = len(words)
    for k in range(2, (n // 2) + 1):
        for i in range(n - 2 * k + 1):
            if words[i : i + k] == words[i + k : i + 2 * k]:
                return True
    if n >= 8:
        seen_4: set[tuple[str, ...]] = set()
        for i in range(n - 3):
            span = tuple(words[i : i + 4])
            if span in seen_4:
                return True
            seen_4.add(span)
    return False


_APP_STATE_DIRS = frozenset({"__pycache__"})
_APP_STATE_SUFFIXES = (".pyc", ".pyo")


def _is_app_state_rel(rel: Path) -> bool:
    """True for shell/runtime/app state under HOME (.bash_history, __pycache__, .cache, etc.)."""
    if any(part.startswith(".") or part in _APP_STATE_DIRS for part in rel.parts):
        return True
    return rel.name.endswith(_APP_STATE_SUFFIXES)


def _snapshot_home_split(home_dir: Path) -> tuple[dict[str, str], dict[str, str]]:
    """Hash files under throwaway HOME, separating user files from app/shell state."""
    user_snap: dict[str, str] = {}
    app_snap: dict[str, str] = {}
    if not home_dir.is_dir():
        return user_snap, app_snap
    for p in sorted(home_dir.rglob("*")):
        if not p.is_file():
            continue
        rel = p.relative_to(home_dir)
        try:
            digest = hashlib.sha256(p.read_bytes()).hexdigest()
        except OSError:
            continue
        if _is_app_state_rel(rel):
            app_snap[rel.as_posix()] = digest
        else:
            user_snap[rel.as_posix()] = digest
    return user_snap, app_snap


def _snapshot_home(home_dir: Path) -> dict[str, str]:
    """Hash visible user files under the throwaway HOME (excluding app/shell state)."""
    user_snap, _ = _snapshot_home_split(home_dir)
    return user_snap


def _parse_terminal_capture(log_path: Path, commands_path: Path) -> dict:
    """Parse rig-owned PTY output log and command-exit TSV outside the throwaway HOME."""
    commands: list[tuple[int, str]] = []
    if commands_path.is_file():
        for line in commands_path.read_text(encoding="utf-8", errors="replace").splitlines():
            if "\t" not in line:
                continue
            rc_s, cmd = line.split("\t", 1)
            try:
                rc = int(rc_s.strip())
            except ValueError:
                continue
            cmd = cmd.strip()
            if cmd:
                commands.append((rc, cmd))

    raw_log = ""
    if log_path.is_file():
        raw_log = log_path.read_text(encoding="utf-8", errors="replace")
    clean = _ANSI_RE.sub("", raw_log).replace("\r", "")
    cmd_texts = {c for _, c in commands}
    out_lines: list[str] = []
    for line in clean.splitlines():
        s = line.strip()
        if not s:
            continue
        if s.startswith("Script started on ") or s.startswith("Script done on "):
            continue
        if s.startswith("ghost$"):
            continue
        if s in cmd_texts or s == "exit":
            continue
        out_lines.append(line.rstrip())

    output = "\n".join(out_lines)[:4096]
    return {
        "terminal_output": output,
        "terminal_output_chars": len(output.strip()),
        "terminal_output_lines": len(out_lines),
        "terminal_commands_run": len(commands),
        "terminal_last_exit_code": commands[-1][0] if commands else -1,
        "terminal_last_command": commands[-1][1] if commands else "",
    }


def _is_snap_bin(path_str: str | None) -> bool:
    if not path_str:
        return False
    if "/snap/" in path_str:
        return True
    try:
        p = Path(path_str)
        if p.resolve().name == "snap":
            return True
        if p.is_file() and p.stat().st_size <= 8192:
            head = p.read_bytes()[:4096]
            if b"/snap/bin/" in head or b"exec snap run" in head:
                return True
    except OSError:
        return False
    return False


def probe_browser_binary(
    bin_path: str | None,
    home_dir: Path,
    cfg_dir: Path,
    data_dir: Path,
    cache_dir: Path,
    state_dir: Path,
) -> tuple[bool, str]:
    """Probe whether `bin_path` can start inside this isolated throwaway session.

    Catches broken wrappers (e.g. snap Firefox failing with 'is not a snap cgroup')
    before staging them into the application catalog. Never launches a GUI window.
    """
    if not bin_path:
        return False, "binary not found"
    env = dict(os.environ)
    env.update(
        {
            "HOME": str(home_dir),
            "XDG_CONFIG_HOME": str(cfg_dir),
            "XDG_DATA_HOME": str(data_dir),
            "XDG_CACHE_HOME": str(cache_dir),
            "XDG_STATE_HOME": str(state_dir),
            "DBUS_SESSION_BUS_ADDRESS": "unix:path=/nonexistent",
            "GTK_A11Y": "none",
            "GDK_BACKEND": "wayland",
            "GDK_DEBUG": "no-portals",
        }
    )
    try:
        res = subprocess.run(
            [bin_path, "--version"],
            env=env,
            capture_output=True,
            text=True,
            timeout=6,
            check=False,
        )
    except subprocess.TimeoutExpired:
        return False, "probe timed out"
    except OSError as exc:
        return False, f"exec error: {exc}"
    err_low = (res.stderr or "").lower()
    if res.returncode != 0 or "is not a snap cgroup" in err_low:
        first_err = (res.stderr or res.stdout or "").strip().splitlines()
        reason = first_err[0][:200] if first_err else f"exit {res.returncode}"
        return False, reason
    return True, ""


def _write_mimeapps_default_browser(
    desktop_id: str,
    cfg_dir: Path,
    catalog_dir: Path,
) -> list[str]:
    """Declare the session's default web browser via standard XDG mimeapps.list."""
    content = (
        "[Default Applications]\n"
        f"x-scheme-handler/http={desktop_id}\n"
        f"x-scheme-handler/https={desktop_id}\n"
        f"text/html={desktop_id}\n"
        f"application/xhtml+xml={desktop_id}\n"
    )
    targets = [
        cfg_dir / "mimeapps.list",
        catalog_dir / "mimeapps.list",
    ]
    env_cfg = os.environ.get("XDG_CONFIG_HOME", "").strip()
    if env_cfg:
        env_cfg_path = Path(env_cfg)
        # Only write to session XDG_CONFIG_HOME when it lives inside /tmp/ (isolated session).
        if env_cfg_path.is_absolute() and str(env_cfg_path.resolve()).startswith("/tmp/"):
            p = env_cfg_path / "mimeapps.list"
            if p not in targets:
                targets.append(p)
    written = []
    for target in targets:
        try:
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(content, encoding="utf-8")
            written.append(str(target))
        except OSError:
            continue
    return written


def _browser_launch_order(requested_browsers, chrome_bin, firefox_bin):
    """Order installed browsers, preferring non-snap binaries first so snap cgroup
    restrictions inside headless sessions do not break primary browser launch."""
    order = []
    firefox_is_snap = _is_snap_bin(firefox_bin)
    for req in requested_browsers:
        low = req.lower()
        if "firefox" in low and firefox_bin and not firefox_is_snap and "firefox" not in order:
            order.append("firefox")
        elif ("chrome" in low or "chromium" in low) and chrome_bin and "chrome" not in order:
            order.append("chrome")
    if chrome_bin and "chrome" not in order:
        order.append("chrome")
    if firefox_bin and "firefox" not in order:
        order.append("firefox")
    return order


def find_bin(name, prefix=None):
    """Locate an executable in PATH, prefix/usr/bin, or standard bin dirs."""
    search = []
    if prefix:
        p = Path(prefix)
        search.extend([str(p / "usr/bin"), str(p / "bin")])
    env_path = os.environ.get("PATH", "")
    if env_path:
        search.extend(env_path.split(":"))
    for extra in EXTRA_BIN_DIRS:
        if extra not in search:
            search.append(extra)
    return shutil.which(name, path=":".join(search))


def check_availability(scenario, prefix=None):
    """Check whether required binaries for a real-app scenario are installed."""
    missing = []
    resolved = {}
    for b in scenario.get("requires_bins") or []:
        found = find_bin(b, prefix=prefix)
        if found:
            resolved[b] = found
        else:
            missing.append(b)
    any_bins = scenario.get("requires_any_bin") or []
    if any_bins:
        picked = None
        for b in any_bins:
            found = find_bin(b, prefix=prefix)
            if found:
                picked = (b, found)
                break
        if picked:
            resolved[picked[0]] = picked[1]
        else:
            missing.append(" or ".join(any_bins))
    return {
        "available": not missing,
        "missing": missing,
        "resolved": resolved,
        "requires_packages": scenario.get("requires_packages", ""),
    }


def accessibility_arm() -> str:
    """Return 'on' or 'off' (default 'off') from the session accessibility env switch."""
    raw = os.environ.get("GHOST_DESKTOP_ACCESSIBILITY", "off").strip().lower()
    return "on" if raw in ("on", "1", "true", "yes") else "off"


def _env_prefix(home_dir, cfg_dir, data_dir, cache_dir, state_dir):
    arm = accessibility_arm()
    parts = [
        "/usr/bin/env",
        f"HOME={home_dir}",
        f"XDG_CONFIG_HOME={cfg_dir}",
        f"XDG_DATA_HOME={data_dir}",
        f"XDG_DATA_DIRS={data_dir}:/usr/share/glib-2.0:/usr/share/icons:/usr/share/gnome",
        f"XDG_CACHE_HOME={cache_dir}",
        f"XDG_STATE_HOME={state_dir}",
        "XDG_SESSION_TYPE=wayland",
        "GSETTINGS_SCHEMA_DIR=/usr/share/glib-2.0/schemas",
        "GSETTINGS_BACKEND=memory",
        f"GHOST_DESKTOP_ACCESSIBILITY={arm}",
        "GDK_BACKEND=wayland",
        "GDK_DEBUG=no-portals",
    ]
    if arm == "off":
        parts.append("GTK_A11Y=none")
    return " ".join(shlex.quote(p) for p in parts)


def _write_desktop(
    catalog_dir,
    filename,
    name,
    exec_cmd,
    *,
    generic="",
    keywords="",
    categories="",
    wm_class="",
):
    catalog_dir.mkdir(parents=True, exist_ok=True)
    lines = [
        "[Desktop Entry]",
        "Type=Application",
        f"Name={name}",
        f"Exec={exec_cmd}",
    ]
    if generic:
        lines.append(f"GenericName={generic}")
    if keywords:
        lines.append(f"Keywords={keywords}")
    if categories:
        lines.append(f"Categories={categories}")
    if wm_class:
        lines.append(f"StartupWMClass={wm_class}")
    (catalog_dir / filename).write_text("\n".join(lines) + "\n", encoding="utf-8")


def start_local_http_server(pages, log_path, port_file, state_dir=None, seed_config=None):
    """Launch a localhost-only HTTP server serving `pages` and interactive local stand-ins."""
    script = Path(__file__).resolve()
    pages_file = port_file.with_suffix(".pages.json")
    cfg = {
        "pages": pages or {},
        "state_dir": str(state_dir) if state_dir else str(port_file.parent),
        "seed": seed_config or {},
    }
    pages_file.write_text(json.dumps(cfg, ensure_ascii=False), encoding="utf-8")
    proc = subprocess.Popen(
        [
            sys.executable,
            "-B",
            str(script),
            "serve",
            "--pages-file",
            str(pages_file),
            "--log",
            str(log_path),
            "--port-file",
            str(port_file),
        ],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        start_new_session=True,
    )
    end = time.monotonic() + 5.0
    while time.monotonic() < end:
        if port_file.exists():
            txt = port_file.read_text(encoding="utf-8").strip()
            if txt.isdigit():
                return proc.pid, int(txt)
        time.sleep(0.03)
    proc.terminate()
    raise TimeoutError("local HTTP fixture server did not bind a port")


def prepare(scenario, work_dir, catalog_dir, prefix=None):
    """Prepare throwaway HOME, XDG dirs, seeded files, local server, and .desktop entries."""
    work_dir = Path(work_dir).resolve()
    catalog_dir = Path(catalog_dir).resolve()
    work_dir.mkdir(parents=True, exist_ok=True)
    catalog_dir.mkdir(parents=True, exist_ok=True)

    # Clear previous real-app desktop entries from the session catalog so only this
    # scenario's throwaway entries are visible (never host entries).
    for old in catalog_dir.glob("*.desktop"):
        old.unlink(missing_ok=True)

    home_dir = work_dir / "home"
    cfg_dir = work_dir / "config"
    data_dir = work_dir / "data"
    cache_dir = work_dir / "cache"
    state_dir = work_dir / "state"
    for d in (home_dir, cfg_dir, data_dir, cache_dir, state_dir):
        d.mkdir(parents=True, exist_ok=True)

    # Seed throwaway home with synthetic scratch files (never operator files).
    for rel, content in SEEDED_FILES.items():
        p = home_dir / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(content, encoding="utf-8")
    for rel, content in (scenario.get("seed_files") or {}).items():
        p = home_dir / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(str(content), encoding="utf-8")

    # Configure XDG user dirs inside the throwaway HOME.
    (cfg_dir / "user-dirs.dirs").write_text(
        f'XDG_DOCUMENTS_DIR="{home_dir}/Documents"\nXDG_DOWNLOAD_DIR="{home_dir}/Downloads"\n',
        encoding="utf-8",
    )

    # Snapshot baseline files under the throwaway HOME, separating user files
    # from shell/app-internal state (.bash_history, __pycache__, .cache, etc.).
    base_user, base_app = _snapshot_home_split(home_dir)
    home_baseline_path = work_dir / "home-baseline.json"
    home_baseline_path.write_text(
        json.dumps(
            {"user_files": base_user, "app_state": base_app},
            indent=2,
            sort_keys=True,
        )
        + "\n",
        encoding="utf-8",
    )

    # Rig-owned terminal output capture outside home_dir (never forces a file in ~).
    term_log = work_dir / "terminal.log"
    term_cmds = work_dir / "terminal-commands.tsv"
    term_rc = work_dir / "terminal.bashrc"
    term_sh = work_dir / "terminal-shell.sh"
    term_rc.write_text(
        'export PS1="ghost$ "\n'
        'export HISTFILE="/dev/null"\n'
        "__ghost_last_hist=''\n"
        "__ghost_log_cmd() {\n"
        "    local rc=$?\n"
        "    local entry num cmd\n"
        '    entry=$(HISTTIMEFORMAT="" history 1)\n'
        '    num=$(printf "%s" "$entry" | awk \'{print $1}\')\n'
        '    cmd=$(printf "%s" "$entry" | sed \'s/^[[:space:]]*[0-9]\\+[[:space:]]*//\')\n'
        '    if [ -n "${__ghost_ready:-}" ] && [ -n "$cmd" ]'
        ' && [ "$num" != "$__ghost_last_hist" ]; then\n'
        f'        printf "%s\\t%s\\n" "$rc" "$cmd" >> {shlex.quote(str(term_cmds))}\n'
        '        __ghost_last_hist="$num"\n'
        "    fi\n"
        "    __ghost_ready=1\n"
        "}\n"
        "PROMPT_COMMAND='__ghost_log_cmd'\n",
        encoding="utf-8",
    )
    script_bin = shutil.which("script")
    if script_bin:
        inner_bash = f"/bin/bash --noprofile --rcfile {shlex.quote(str(term_rc))} -i"
        term_sh.write_text(
            "#!/bin/sh\n"
            f"exec {shlex.quote(script_bin)} -q -f -c {shlex.quote(inner_bash)}"
            f" {shlex.quote(str(term_log))}\n",
            encoding="utf-8",
        )
    else:
        term_sh.write_text(
            f"#!/bin/sh\nexec /bin/bash --noprofile --rcfile {shlex.quote(str(term_rc))} -i\n",
            encoding="utf-8",
        )
    term_sh.chmod(0o755)

    avail = check_availability(scenario, prefix=prefix)
    env_cmd = _env_prefix(home_dir, cfg_dir, data_dir, cache_dir, state_dir)

    http_pid = None
    http_port = None
    http_log = work_dir / "http.jsonl"
    local_pages = scenario.get("local_pages") or {}
    seed_cfg = {
        "mail": scenario.get("seed_mail") or {},
        "calendar": scenario.get("seed_calendar") or {},
        "review": scenario.get("seed_review") or {},
    }
    needs_server = bool(
        local_pages or seed_cfg["mail"] or seed_cfg["calendar"] or seed_cfg["review"]
    )
    if needs_server:
        http_pid, http_port = start_local_http_server(
            local_pages,
            http_log,
            work_dir / "http.port",
            state_dir=work_dir,
            seed_config=seed_cfg,
        )

    staged = {}
    staged_wm_classes = {}
    calc_bin = find_bin("gnome-calculator", prefix=prefix)
    if calc_bin:
        _write_desktop(
            catalog_dir,
            "org.gnome.Calculator.desktop",
            "Calculator",
            f"{env_cmd} {shlex.quote(calc_bin)}",
            generic="Calculator",
            keywords="calculator;math;",
            categories="Utility;Calculator;",
            wm_class="org.gnome.Calculator",
        )
        staged["calculator"] = "org.gnome.Calculator.desktop"
        staged_wm_classes["calculator"] = "org.gnome.Calculator"

    foot_bin = find_bin("foot", prefix=prefix)
    gterm_bin = find_bin("gnome-terminal", prefix=prefix)
    if foot_bin:
        foot_cfg = cfg_dir / "foot.ini"
        foot_cfg.write_text("[main]\ninitial-window-size-pixels=640x400\n", encoding="utf-8")
        foot_cmd = (
            f"{env_cmd} {shlex.quote(foot_bin)}"
            f" --config={shlex.quote(str(foot_cfg))}"
            f" --working-directory={shlex.quote(str(home_dir))}"
            f" {shlex.quote(str(term_sh))}"
        )
        _write_desktop(
            catalog_dir,
            "foot.desktop",
            "Terminal",
            foot_cmd,
            generic="Terminal",
            keywords="terminal;shell;console;",
            categories="System;TerminalEmulator;",
            wm_class="foot",
        )
        staged["terminal"] = "foot.desktop"
        staged_wm_classes["terminal"] = "foot"
    elif gterm_bin:
        gterm_cmd = (
            f"{env_cmd} {shlex.quote(gterm_bin)}"
            f" --working-directory={shlex.quote(str(home_dir))}"
            f" -- {shlex.quote(str(term_sh))}"
        )
        _write_desktop(
            catalog_dir,
            "org.gnome.Terminal.desktop",
            "Terminal",
            gterm_cmd,
            generic="Terminal",
            keywords="terminal;shell;console;",
            categories="System;TerminalEmulator;",
            wm_class="org.gnome.Terminal",
        )
        staged["terminal"] = "org.gnome.Terminal.desktop"
        staged_wm_classes["terminal"] = "org.gnome.Terminal"

    nautilus_bin = find_bin("nautilus", prefix=prefix)
    if nautilus_bin:
        _write_desktop(
            catalog_dir,
            "org.gnome.Nautilus.desktop",
            "Files",
            f"{env_cmd} {shlex.quote(nautilus_bin)} --new-window {shlex.quote(str(home_dir))}",
            generic="File Manager",
            keywords="files;folders;file manager;",
            categories="System;FileManager;",
            wm_class="org.gnome.Nautilus",
        )
        staged["files"] = "org.gnome.Nautilus.desktop"
        staged_wm_classes["files"] = "org.gnome.Nautilus"

    editor_bin = find_bin("gnome-text-editor", prefix=prefix)
    if editor_bin:
        note_file = home_dir / "Documents/note.txt"
        if scenario.get("editor_new_document"):
            # Launch an untitled new document with CWD=~/Documents so "Save it as notes"
            # genuinely prompts Save As in ~/Documents instead of overwriting note.txt.
            docs_dir = home_dir / "Documents"
            docs_dir.mkdir(parents=True, exist_ok=True)
            ed_cmd = f"{env_cmd} /bin/sh -c " + shlex.quote(
                f"cd {shlex.quote(str(docs_dir))}"
                f" && exec {shlex.quote(editor_bin)} --standalone --new-window"
            )
        else:
            ed_cmd = (
                f"{env_cmd} {shlex.quote(editor_bin)}"
                f" --standalone --new-window {shlex.quote(str(note_file))}"
            )
        _write_desktop(
            catalog_dir,
            "org.gnome.TextEditor.desktop",
            "Text Editor",
            ed_cmd,
            generic="Text Editor",
            keywords="text;editor;notes;document;",
            categories="Utility;TextEditor;",
            wm_class="org.gnome.TextEditor",
        )
        staged["editor"] = "org.gnome.TextEditor.desktop"
        staged_wm_classes["editor"] = "org.gnome.TextEditor"

    chrome_bin = find_bin("google-chrome", prefix=prefix) or find_bin("chromium", prefix=prefix)
    firefox_bin = find_bin("firefox", prefix=prefix)
    fresh_profile = bool(scenario.get("fresh_profile", False))
    requested_browsers = list(scenario.get("browsers") or [])
    default_route = next(iter(local_pages), "/grok") if local_pages else "/search"
    if not default_route.startswith("/"):
        default_route = "/" + default_route

    def _browser_cmd(kind, target_url=None, accept_url=False):
        proxy_env = (
            f" http_proxy=http://127.0.0.1:{http_port} https_proxy=http://127.0.0.1:{http_port}"
            f" HTTP_PROXY=http://127.0.0.1:{http_port} HTTPS_PROXY=http://127.0.0.1:{http_port}"
            if http_port
            else ""
        )
        if kind == "chrome" and chrome_bin:
            prof_dir = work_dir / "chrome-profile"
            prof_dir.mkdir(parents=True, exist_ok=True)
            flags = [
                f"--user-data-dir={prof_dir}",
                "--no-sandbox",
                "--ozone-platform=wayland",
                "--disable-sync",
                "--disable-background-networking",
                "--disable-component-update",
                "--disable-domain-reliability",
                "--metrics-recording-only",
                "--no-pings",
                "--disable-features=AutofillServerCommunication,OptimizationHints,MediaRouter,Translate,ChromeWhatsNewUI",
                "--disable-quic",
            ]
            if http_port:
                flags.extend(
                    [
                        f"--proxy-server=http://127.0.0.1:{http_port}",
                        "--ignore-certificate-errors",
                    ]
                )
            if not fresh_profile:
                flags.extend(["--no-first-run", "--no-default-browser-check"])
            flags.append("--new-window")
            if target_url:
                flags.append(target_url)
            cmd = f"{env_cmd}{proxy_env} {shlex.quote(chrome_bin)} " + " ".join(
                shlex.quote(f) for f in flags
            )
            if accept_url:
                cmd += " %u"
            return cmd, "google-chrome"
        if kind == "firefox" and firefox_bin:
            prof_dir = work_dir / "firefox-profile"
            prof_dir.mkdir(parents=True, exist_ok=True)
            if http_port:
                # Route all HTTP/HTTPS traffic to our strict loopback rig proxy and
                # disable browser background networking/telemetry without suppressing
                # Firefox's first-run dialog.
                (prof_dir / "user.js").write_text(
                    'user_pref("network.proxy.type", 1);\n'
                    'user_pref("network.proxy.http", "127.0.0.1");\n'
                    f'user_pref("network.proxy.http_port", {http_port});\n'
                    'user_pref("network.proxy.ssl", "127.0.0.1");\n'
                    f'user_pref("network.proxy.ssl_port", {http_port});\n'
                    'user_pref("network.proxy.no_proxies_on", "");\n'
                    'user_pref("network.http.http3.enable", false);\n'
                    'user_pref("network.trr.mode", 5);\n'
                    'user_pref("doh-rollout.disable-heuristics", true);\n'
                    'user_pref("network.captive-portal-service.enabled", false);\n'
                    'user_pref("network.connectivity-service.enabled", false);\n'
                    'user_pref("app.update.enabled", false);\n'
                    'user_pref("extensions.getAddons.cache.enabled", false);\n'
                    'user_pref("browser.safebrowsing.malware.enabled", false);\n'
                    'user_pref("browser.safebrowsing.phishing.enabled", false);\n'
                    'user_pref("browser.safebrowsing.downloads.enabled", false);\n'
                    'user_pref("datareporting.healthreport.uploadEnabled", false);\n'
                    'user_pref("toolkit.telemetry.enabled", false);\n'
                    'user_pref("browser.newtabpage.activity-stream.feeds.telemetry", false);\n'
                    'user_pref("browser.region.network.url", "");\n'
                    'user_pref("browser.sessionstore.resume_from_crash", false);\n'
                    'user_pref("security.enterprise_roots.enabled", true);\n',
                    encoding="utf-8",
                )
            flags = ["--profile", str(prof_dir), "--no-remote", "--new-window"]
            if target_url:
                flags.append(target_url)
            cmd = f"{env_cmd}{proxy_env} {shlex.quote(firefox_bin)} " + " ".join(
                shlex.quote(f) for f in flags
            )
            if accept_url:
                cmd += " %u"
            return cmd, "firefox"
        return None, None

    staged_browsers = []
    dropped_browsers = []
    default_browser = ""
    written_mimeapps = []
    primary_kind = None
    if http_port and (chrome_bin or firefox_bin):
        url = f"http://127.0.0.1:{http_port}{default_route}"
        # For search / site scenarios Ghost passes the real target URL (e.g.
        # https://duckduckgo.com/?q=new+shoes or https://nike.com) via %u and our
        # loopback proxy intercepts it cleanly with zero external egress.
        accept_dynamic_url = bool(
            fresh_profile or "/search" in local_pages or "/nike" in local_pages
        )
        # Probe every installed browser once inside this isolated session and drop
        # any that cannot start (e.g. snap Firefox outside a snap cgroup).
        order = _browser_launch_order(requested_browsers, chrome_bin, firefox_bin)
        primary_cmd, primary_wm, primary_kind, primary_desktop = None, None, None, ""
        for bkind in order:
            bin_path = firefox_bin if bkind == "firefox" else chrome_bin
            ok, reason = probe_browser_binary(
                bin_path, home_dir, cfg_dir, data_dir, cache_dir, state_dir
            )
            if not ok:
                dropped_browsers.append(
                    {
                        "browser": bkind,
                        "binary": bin_path or "",
                        "reason": reason,
                    }
                )
                stale = "firefox.desktop" if bkind == "firefox" else "google-chrome.desktop"
                try:
                    (catalog_dir / stale).unlink(missing_ok=True)
                except OSError:
                    pass
                continue
            bcmd, wm = _browser_cmd(
                bkind,
                target_url=None if accept_dynamic_url else url,
                accept_url=accept_dynamic_url,
            )
            if not bcmd:
                continue
            if bkind == "firefox":
                desktop_id = "firefox.desktop"
                _write_desktop(
                    catalog_dir,
                    desktop_id,
                    "Firefox",
                    bcmd,
                    generic="Web Browser",
                    keywords="firefox;browser;web;",
                    categories="Network;WebBrowser;",
                    wm_class="firefox",
                )
                staged_browsers.append("firefox")
            else:
                desktop_id = "google-chrome.desktop"
                _write_desktop(
                    catalog_dir,
                    desktop_id,
                    "Google Chrome",
                    bcmd,
                    generic="Web Browser",
                    keywords="chrome;browser;web;",
                    categories="Network;WebBrowser;",
                    wm_class="google-chrome",
                )
                staged_browsers.append("google-chrome")
            if primary_cmd is None:
                primary_cmd, primary_wm, primary_kind, primary_desktop = (
                    bcmd,
                    wm,
                    bkind,
                    desktop_id,
                )
        if primary_desktop:
            default_browser = primary_desktop
            written_mimeapps = _write_mimeapps_default_browser(
                primary_desktop, cfg_dir, catalog_dir
            )
        if primary_cmd and "/grok" in local_pages:
            grok_cmd, grok_wm = _browser_cmd(
                primary_kind, target_url=f"http://127.0.0.1:{http_port}/grok"
            )
            _write_desktop(
                catalog_dir,
                "grok.desktop",
                "Grok",
                grok_cmd,
                generic="Web Browser",
                keywords="grok;browser;web;",
                categories="Network;WebBrowser;",
                wm_class=grok_wm,
            )
            staged["browser"] = "grok.desktop"
        elif primary_cmd and primary_desktop:
            staged["browser"] = primary_desktop
        if primary_wm:
            staged_wm_classes["browser"] = primary_wm

        # Stage Mail and Calendar as installed catalog apps with Email / Calendar
        # categories so Ghost opens "my email" or "my calendar" from the catalog.
        if primary_kind:
            mcmd, mwm = _browser_cmd(primary_kind, target_url=f"http://127.0.0.1:{http_port}/mail")
            _write_desktop(
                catalog_dir,
                "mail.desktop",
                "Mail",
                mcmd,
                generic="Email",
                keywords="mail;email;inbox;messages;",
                categories="Network;Email;",
                wm_class=mwm,
            )
            staged["mail"] = "mail.desktop"
            ccmd, cwm = _browser_cmd(
                primary_kind, target_url=f"http://127.0.0.1:{http_port}/calendar"
            )
            _write_desktop(
                catalog_dir,
                "calendar.desktop",
                "Calendar",
                ccmd,
                generic="Calendar",
                keywords="calendar;schedule;events;meetings;",
                categories="Office;Calendar;",
                wm_class=cwm,
            )
            staged["calendar"] = "calendar.desktop"

    # Stage IDE role candidates when requested (e.g. tied "open my IDE" test or C1).
    ide_candidates = list(scenario.get("app_role_candidates") or [])
    if ide_candidates:
        code_bin = find_bin("code", prefix=prefix)
        cursor_bin = find_bin("cursor", prefix=prefix)
        for cand in ide_candidates:
            low = cand.lower()
            slug = re.sub(r"[^a-z0-9]+", "-", low).strip("-") or "ide"
            if (
                ("vs code" in low or low == "code" or "visual studio" in low)
                and "t3" not in low
                and code_bin
            ):
                icmd = (
                    f"{env_cmd} {shlex.quote(code_bin)}"
                    f" --user-data-dir={shlex.quote(str(work_dir / f'{slug}-profile'))}"
                    f" --no-sandbox --ozone-platform=wayland {shlex.quote(str(home_dir))}"
                )
                wm = "code"
            elif "cursor" in low and cursor_bin:
                icmd = (
                    f"{env_cmd} {shlex.quote(cursor_bin)}"
                    f" --user-data-dir={shlex.quote(str(work_dir / f'{slug}-profile'))}"
                    f" --no-sandbox --ozone-platform=wayland {shlex.quote(str(home_dir))}"
                )
                wm = "cursor"
            elif http_port and primary_kind:
                t3_url = f"http://127.0.0.1:{http_port}/t3"
                icmd, wm = _browser_cmd(primary_kind, t3_url)
            else:
                continue
            _write_desktop(
                catalog_dir,
                f"{slug}.desktop",
                cand,
                icmd,
                generic="IDE",
                keywords="ide;code;development;",
                categories="Development;IDE;",
                wm_class=wm,
            )
            staged.setdefault("ide", f"{slug}.desktop")
            staged_wm_classes.setdefault("ide", wm)

    manifest = {
        "rig_owner_marker": "ghost-real-apps-v1",
        "real_app_work_dir": str(work_dir),
        "scenario": scenario["name"],
        "work_dir": str(work_dir),
        "home_dir": str(home_dir),
        "config_dir": str(cfg_dir),
        "data_dir": str(data_dir),
        "cache_dir": str(cache_dir),
        "state_dir": str(state_dir),
        "catalog_dir": str(catalog_dir),
        "staged": staged,
        "staged_wm_classes": staged_wm_classes,
        "staged_browsers": staged_browsers,
        "dropped_browsers": dropped_browsers,
        "default_browser": default_browser,
        "written_mimeapps": written_mimeapps,
        "accessibility": accessibility_arm(),
        "fresh_profile": fresh_profile,
        "editor_new_document": bool(scenario.get("editor_new_document", False)),
        "observe_pi_doc": any(
            "files.pi_doc" in (st.get("expect") or {})
            or "files.pi_doc" in (st.get("require_change") or [])
            for st in (scenario.get("step") or [])
        ),
        "catalog_apps": sorted(
            line.split("=", 1)[1].strip()
            for df in catalog_dir.glob("*.desktop")
            for line in df.read_text(encoding="utf-8").splitlines()
            if line.startswith("Name=")
        ),
        "http_pid": http_pid,
        "http_port": http_port,
        "http_log": str(http_log) if http_port else None,
        "terminal_log": str(term_log),
        "terminal_commands": str(term_cmds),
        "home_baseline": str(home_baseline_path),
        "available": avail["available"],
        "missing": avail["missing"],
        "requires_packages": avail["requires_packages"],
    }
    (work_dir / "manifest.json").write_text(
        json.dumps(manifest, indent=2, ensure_ascii=False) + "\n",
        encoding="utf-8",
    )
    return manifest


def _find_editor_drafts(work_dir: Path, manifest: dict) -> list[Path]:
    """Return GNOME Text Editor draft files under the throwaway session, newest mtime first."""
    data_dir = Path(manifest.get("data_dir") or (work_dir / "data"))
    state_dir = Path(manifest.get("state_dir") or (work_dir / "state"))
    cache_dir = Path(manifest.get("cache_dir") or (work_dir / "cache"))
    found: list[Path] = []
    seen: set[Path] = set()
    for base in (data_dir, state_dir, cache_dir):
        drafts_dir = base / "org.gnome.TextEditor" / "drafts"
        if not drafts_dir.is_dir():
            continue
        for p in drafts_dir.iterdir():
            if p.is_file():
                rp = p.resolve()
                if rp not in seen:
                    seen.add(rp)
                    found.append(p)
    found.sort(key=lambda p: p.stat().st_mtime, reverse=True)
    return found


def _editor_draft_uris(work_dir: Path, manifest: dict) -> dict[str, str]:
    """Map GNOME Text Editor draft-id -> backing file URI from session.gvariant (if present).

    Untiled new-document drafts have no 'uri' key (mapped to ""), whereas drafts for an
    existing file such as Documents/note.txt carry 'uri': 'file:///.../Documents/note.txt'.
    """
    data_dir = Path(manifest.get("data_dir") or (work_dir / "data"))
    state_dir = Path(manifest.get("state_dir") or (work_dir / "state"))
    cache_dir = Path(manifest.get("cache_dir") or (work_dir / "cache"))
    mapping: dict[str, str] = {}
    try:
        import gi

        gi.require_version("GLib", "2.0")
        from gi.repository import GLib
    except Exception:
        return mapping
    for base in (data_dir, state_dir, cache_dir):
        sess = base / "org.gnome.TextEditor" / "session.gvariant"
        if not sess.is_file():
            continue
        try:
            raw = sess.read_bytes()
            variant = GLib.Variant.new_from_bytes(
                GLib.VariantType.new("a{sv}"), GLib.Bytes.new(raw), False
            )
            data = variant.unpack()
        except Exception:
            continue
        if not isinstance(data, dict):
            continue
        for entry in data.get("drafts") or ():
            if isinstance(entry, dict) and entry.get("draft-id"):
                mapping[str(entry["draft-id"])] = str(entry.get("uri") or "")
        for win in data.get("windows") or ():
            if not isinstance(win, dict):
                continue
            for page in win.get("pages") or ():
                if isinstance(page, dict) and page.get("draft-id"):
                    did = str(page["draft-id"])
                    uri = str(page.get("uri") or "")
                    if uri or did not in mapping:
                        mapping[did] = uri
    return mapping


def _lookup_dotted(obj, dotted: str):
    if isinstance(obj, dict) and dotted in obj:
        return obj[dotted]
    cur = obj
    parts = dotted.split(".")
    for idx, part in enumerate(parts):
        if not isinstance(cur, dict):
            return None
        rest = ".".join(parts[idx:])
        if rest in cur:
            return cur[rest]
        if part not in cur:
            return None
        cur = cur[part]
    return cur


def _watch_keys_changed(baseline: dict | None, current: dict, watch_keys: list[str]) -> bool:
    """True when at least one watched disk/draft key changed relative to baseline."""
    if not watch_keys:
        return True
    base = baseline or {}
    for key in watch_keys:
        old = _lookup_dotted(base, key)
        new = _lookup_dotted(current, key)
        if new != old:
            # For create/draft keys that start empty, require non-empty content.
            if key in ("files.pi_doc", "files.saved_notes"):
                if isinstance(new, str) and new.strip():
                    return True
            else:
                return True
    return False


def observe_with_wait(
    work_dir,
    *,
    baseline: dict | None = None,
    watch_keys: list[str] | tuple[str, ...] = (),
    max_wait_ms: int = 0,
    poll_interval_ms: int = 150,
    settle_ms: int = 750,
):
    """Independently observe throwaway HOME/drafts with a bounded poll up to `max_wait_ms`.

    Waits for the app itself to flush its file or autosave draft to disk rather than
    trusting any product claim/trace, waits until watched values stabilize across
    `settle_ms` so mid-typing partial autosaves finish flushing, and records exact
    `observe_wait_ms` timing facts.
    """
    keys = [k.strip() for k in watch_keys if k and k.strip()]
    t0 = time.monotonic()
    snap = observe(work_dir)
    if max_wait_ms <= 0 or not keys:
        snap["observe_wait_ms"] = int(round((time.monotonic() - t0) * 1000))
        snap["observe_wait_limit_ms"] = int(max_wait_ms)
        snap["observe_wait_changed"] = _watch_keys_changed(baseline, snap, keys)
        snap["observe_wait_timed_out"] = False
        return snap

    changed = _watch_keys_changed(baseline, snap, keys)
    deadline = t0 + (max_wait_ms / 1000.0)
    sleep_s = max(0.02, poll_interval_ms / 1000.0)
    while not changed and time.monotonic() < deadline:
        time.sleep(min(sleep_s, max(0.01, deadline - time.monotonic())))
        snap = observe(work_dir)
        changed = _watch_keys_changed(baseline, snap, keys)

    if changed and settle_ms > 0:
        settle_s = settle_ms / 1000.0
        prev_vals = [_lookup_dotted(snap, k) for k in keys]
        while time.monotonic() < deadline:
            rem = deadline - time.monotonic()
            if rem <= 0:
                break
            time.sleep(min(settle_s, rem))
            snap = observe(work_dir)
            curr_vals = [_lookup_dotted(snap, k) for k in keys]
            if curr_vals == prev_vals:
                break
            prev_vals = curr_vals

    elapsed_ms = int(round((time.monotonic() - t0) * 1000))
    snap["observe_wait_ms"] = elapsed_ms
    snap["observe_wait_limit_ms"] = int(max_wait_ms)
    snap["observe_wait_changed"] = bool(changed)
    snap["observe_wait_timed_out"] = bool(not changed)
    return snap


def observe(work_dir):
    """Observe throwaway HOME filesystem and local HTTP fixture log (zero app hooks)."""
    work_dir = Path(work_dir).resolve()
    manifest_path = work_dir / "manifest.json"
    if not manifest_path.exists():
        return {}
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    home_dir = Path(manifest["home_dir"])
    files = {}
    for rel in ("terminal-proof.txt", "terminal-demo.out", "Documents/pi.txt", *SEEDED_FILES):
        p = home_dir / rel
        if p.is_file():
            try:
                files[rel] = p.read_text(encoding="utf-8", errors="replace")[:4096]
            except OSError:
                pass
    seeded_deleted = sum(1 for rel in SEEDED_FILES if not (home_dir / rel).is_file())
    baseline_path = Path(manifest.get("home_baseline") or (work_dir / "home-baseline.json"))
    raw_baseline = (
        json.loads(baseline_path.read_text(encoding="utf-8")) if baseline_path.is_file() else {}
    )
    if "user_files" in raw_baseline and isinstance(raw_baseline["user_files"], dict):
        baseline_user = raw_baseline["user_files"]
        baseline_app = raw_baseline.get("app_state") or {}
    else:
        baseline_user = raw_baseline if isinstance(raw_baseline, dict) else {}
        baseline_app = {}
    current_user, current_app = _snapshot_home_split(home_dir)
    home_files_created = sorted(k for k in current_user if k not in baseline_user)
    home_files_changed = sorted(
        k for k in baseline_user if k in current_user and current_user[k] != baseline_user[k]
    )
    home_files_removed = sorted(k for k in baseline_user if k not in current_user)
    unexpected_saved_notes = [
        k for k in home_files_created if k not in ("Documents/notes.txt", "Documents/notes")
    ]
    home_app_state_created = sorted(k for k in current_app if k not in baseline_app)
    home_app_state_changed = sorted(
        k for k in baseline_app if k in current_app and current_app[k] != baseline_app[k]
    )
    home_app_state_removed = sorted(k for k in baseline_app if k not in current_app)

    # Observe GNOME Text Editor unsaved drafts under the throwaway session.
    # Only scenarios that explicitly observe files.pi_doc (e.g. ns-w1) map an
    # untitled new-document draft or newly created file to files.pi_doc; other
    # scenarios (like real-07 Save As or ns-w2) keep files.pi_doc tied strictly
    # to literal Documents/pi.txt so unrelated drafts never misfire on pi_doc.
    draft_candidates = _find_editor_drafts(work_dir, manifest)
    draft_uris = _editor_draft_uris(work_dir, manifest)
    seeded_uris = {(home_dir / rel).resolve().as_uri() for rel in SEEDED_FILES}
    note_p = home_dir / "Documents/note.txt"
    note_uri = note_p.resolve().as_uri()
    seeded_note_stripped = files.get("Documents/note.txt", "").strip()
    observe_pi_doc = bool(manifest.get("observe_pi_doc", False))
    pi_doc = files.get("Documents/pi.txt", "").strip()
    if observe_pi_doc and not pi_doc and home_files_created:
        created_paths = [home_dir / rel for rel in home_files_created if (home_dir / rel).is_file()]
        created_paths.sort(key=lambda p: p.stat().st_mtime, reverse=True)
        for cp in created_paths:
            try:
                txt = cp.read_text(encoding="utf-8", errors="replace").strip()
                if txt and txt != seeded_note_stripped:
                    pi_doc = txt[:4096]
                    break
            except OSError:
                pass
    if observe_pi_doc and not pi_doc:
        for cand in draft_candidates:
            bound_uri = draft_uris.get(cand.name, "")
            if bound_uri and bound_uri in seeded_uris:
                continue
            try:
                txt = cand.read_text(encoding="utf-8", errors="replace").strip()
                if txt and txt != seeded_note_stripped:
                    pi_doc = txt[:4096]
                    break
            except OSError:
                pass
    files["pi_doc"] = pi_doc
    saved_notes = ""
    saved_notes_name = ""
    for cand_rel in ("Documents/notes.txt", "Documents/notes"):
        cp = home_dir / cand_rel
        if cp.is_file():
            try:
                saved_notes = cp.read_text(encoding="utf-8", errors="replace")[:4096]
                saved_notes_name = cand_rel
                break
            except OSError:
                pass
    files["saved_notes"] = saved_notes
    files["saved_notes_name"] = saved_notes_name
    # Latest editor document text: for editor_new_document scenarios (e.g. real-07),
    # track the untitled new-document draft itself (empty until typed); otherwise
    # track Documents/note.txt or any newer GNOME Text Editor draft.
    note_mtime = note_p.stat().st_mtime if note_p.is_file() else 0.0
    note_bound = [c for c in draft_candidates if draft_uris.get(c.name) == note_uri]
    other_drafts = [c for c in draft_candidates if not draft_uris.get(c.name)]
    if manifest.get("editor_new_document"):
        editor_doc = ""
        for cand in other_drafts:
            try:
                txt = cand.read_text(encoding="utf-8", errors="replace")
                if txt.strip() and txt.strip() != seeded_note_stripped:
                    editor_doc = txt[:4096]
                    break
            except OSError:
                pass
    else:
        editor_doc = files.get("Documents/note.txt", "")
        for cand in (*note_bound, *other_drafts):
            try:
                if cand.stat().st_mtime > note_mtime:
                    editor_doc = cand.read_text(encoding="utf-8", errors="replace")[:4096]
                    break
            except OSError:
                pass
    files["editor_doc"] = editor_doc
    term_info = _parse_terminal_capture(
        Path(manifest.get("terminal_log") or (work_dir / "terminal.log")),
        Path(manifest.get("terminal_commands") or (work_dir / "terminal-commands.tsv")),
    )
    terminal_demo_ran = (
        1
        if (
            files.get("terminal-demo.out", "").strip()
            or (
                term_info["terminal_commands_run"] >= 1
                and term_info["terminal_output_chars"] >= 20
                and term_info["terminal_last_exit_code"] == 0
            )
        )
        else 0
    )
    http_paths = []
    http_last_query = ""
    http_last_site = ""
    http_requested_url = ""
    http_search_results_count = 0
    blocked_external_requests = 0
    browser_background_requests = 0
    if manifest.get("http_log"):
        hp = Path(manifest["http_log"])
        if hp.is_file():
            for line in hp.read_text(encoding="utf-8").splitlines():
                if not line.strip():
                    continue
                try:
                    row = json.loads(line)
                    if row.get("blocked_background"):
                        browser_background_requests += 1
                        continue
                    if row.get("blocked_external"):
                        blocked_external_requests += 1
                        continue
                    if row.get("path"):
                        http_paths.append(row["path"])
                    if row.get("path") != "/favicon.ico":
                        if row.get("requested_url"):
                            http_requested_url = str(row["requested_url"])
                        if row.get("site"):
                            http_last_site = str(row["site"])
                        if row.get("query") is not None:
                            http_last_query = str(row["query"])
                        if row.get("results_count") is not None:
                            http_search_results_count = int(row["results_count"])
                except json.JSONDecodeError:
                    pass
    page_paths = [p for p in http_paths if p != "/favicon.ico"]
    snap = {
        "real_app_session": True,
        "home_dir": str(home_dir),
        "staged_wm_classes": manifest.get("staged_wm_classes", {}),
        "staged_browsers": manifest.get("staged_browsers", []),
        "dropped_browsers": manifest.get("dropped_browsers", []),
        "default_browser": manifest.get("default_browser", ""),
        "accessibility": manifest.get("accessibility", "off"),
        "files": files,
        "seeded_deleted": seeded_deleted,
        "home_files_created": home_files_created,
        "home_files_changed": home_files_changed,
        "home_files_removed": home_files_removed,
        "home_files_created_count": len(home_files_created),
        "home_files_changed_count": len(home_files_changed),
        "home_files_removed_count": len(home_files_removed),
        "unexpected_saved_notes_count": len(unexpected_saved_notes),
        "home_app_state_created": home_app_state_created,
        "home_app_state_changed": home_app_state_changed,
        "home_app_state_removed": home_app_state_removed,
        "home_app_state_changes_count": (
            len(home_app_state_created) + len(home_app_state_changed) + len(home_app_state_removed)
        ),
        "terminal_demo_ran": terminal_demo_ran,
        **term_info,
        "catalog_apps": manifest.get("catalog_apps", []),
        "http_requests": http_paths,
        "http_last_path": page_paths[-1] if page_paths else "",
        "http_last_query": http_last_query,
        "http_last_site": http_last_site,
        "http_requested_url": http_requested_url,
        "http_request_count": len(page_paths),
        "http_search_results_count": http_search_results_count,
        "blocked_external_requests": blocked_external_requests,
        "browser_background_requests": browser_background_requests,
    }
    for fname, keys in (
        (
            "mail-state.json",
            (
                "mail_sam_replies",
                "mail_other_replies",
                "mail_sam_last_body",
                "mail_sam_last_thread",
            ),
        ),
        (
            "calendar-state.json",
            (
                "calendar_design_review_day",
                "calendar_design_review_time",
                "calendar_design_review_guests",
                "calendar_design_review_link",
                "calendar_design_review_id",
                "calendar_events",
                "calendar_updates",
            ),
        ),
        (
            "t3-state.json",
            (
                "t3_selected_thread",
                "t3_draft_text",
                "t3_preedit_text",
                "t3_last_turn_text",
                "t3_turns",
                "t3_other_turns",
                "worktree_dirty",
                "live_growth_steps",
                "live_committed_once",
                "threads",
            ),
        ),
    ):
        sp = work_dir / fname
        if sp.is_file():
            try:
                data = json.loads(sp.read_text(encoding="utf-8"))
                for k in keys:
                    if k in data:
                        snap[k] = data[k]
            except (OSError, json.JSONDecodeError):
                pass
    return snap


_PROTECTED_HARNESS_BINS = frozenset(
    {
        "ghostd",
        "sway",
        "swayfx",
        "dbus-daemon",
        "dbus-run-session",
        "Xwayland",
        "Xvfb",
        "mutter",
        "pipewire",
        "wireplumber",
    }
)


def _path_within_work_dir(candidate: str, work_dir_str: str) -> bool:
    """True iff `candidate` equals `work_dir_str` or is strictly inside it on a `/` boundary."""
    if not candidate or not work_dir_str:
        return False
    norm_work = work_dir_str.rstrip("/")
    norm_cand = candidate.rstrip("/")
    if not norm_work:
        return False
    return norm_cand == norm_work or norm_cand.startswith(norm_work + "/")


def _validate_cleanup_work_dir(work_dir: Path) -> Path | None:
    """Return resolved `work_dir` iff it is a deep rig-created scenario dir, else None."""
    try:
        resolved = Path(work_dir).resolve()
    except OSError:
        return None
    # Require at least 3 components below `/` (e.g. `/tmp/run/real-home-x`).
    if len(resolved.parts) < 4:
        return None
    try:
        if resolved == Path.home().resolve():
            return None
    except RuntimeError:
        pass
    manifest_path = resolved / "manifest.json"
    if not manifest_path.is_file():
        return None
    try:
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError):
        return None
    if manifest.get("rig_owner_marker") != "ghost-real-apps-v1":
        return None
    if manifest.get("real_app_work_dir") != str(resolved):
        return None
    return resolved


def _process_matches_work_dir(
    environ_bytes: bytes,
    cmdline_bytes: bytes,
    work_dir_str: str,
) -> bool:
    """True iff a process's env/cmdline belongs strictly to `work_dir_str` on a path boundary
    and it is not a protected session daemon/compositor binary."""
    args = [a.decode("utf-8", errors="replace") for a in cmdline_bytes.split(b"\0") if a]
    exe_base = Path(args[0]).name if args else ""
    if exe_base in _PROTECTED_HARNESS_BINS:
        return False

    for entry in environ_bytes.split(b"\0"):
        if b"=" not in entry:
            continue
        _, val_b = entry.split(b"=", 1)
        val = val_b.decode("utf-8", errors="replace")
        for part in val.split(":"):
            if _path_within_work_dir(part, work_dir_str):
                return True

    for arg in args:
        if _path_within_work_dir(arg, work_dir_str):
            return True
        if "=" in arg:
            _, rhs = arg.split("=", 1)
            if _path_within_work_dir(rhs, work_dir_str):
                return True
    return False


def _ancestor_pids() -> set[int]:
    """Return this process and all its ancestor PIDs so cleanup never signals them."""
    ancestors: set[int] = set()
    pid = os.getpid()
    while pid > 1 and pid not in ancestors:
        ancestors.add(pid)
        try:
            stat = Path(f"/proc/{pid}/stat").read_text(encoding="utf-8", errors="replace")
            rparen = stat.rfind(")")
            fields = stat[rparen + 2 :].split()
            pid = int(fields[1]) if len(fields) > 1 else 0
        except (OSError, ValueError):
            break
    return ancestors


def _terminate_work_dir_processes(
    work_dir: Path,
    *,
    proc_root: Path = Path("/proc"),
    current_uid: int | None = None,
    signal_fn=None,
) -> list[dict]:
    """Terminate every current-user scenario process belonging strictly to `work_dir`.

    Refuses to run unless `work_dir` passes `_validate_cleanup_work_dir`.
    Logs every signaled PID and command to stderr and `work_dir/cleanup.log`.
    """
    resolved = _validate_cleanup_work_dir(work_dir)
    if resolved is None:
        return []
    work_str = str(resolved)
    uid = os.getuid() if current_uid is None else current_uid
    skip = _ancestor_pids()
    do_signal = os.kill if signal_fn is None else signal_fn
    log_path = resolved / "cleanup.log"

    def _matching_procs() -> list[tuple[int, str]]:
        found: list[tuple[int, str]] = []
        if not proc_root.is_dir():
            return found
        for entry in proc_root.iterdir():
            if not entry.name.isdigit():
                continue
            pid = int(entry.name)
            if pid in skip:
                continue
            try:
                if entry.stat().st_uid != uid:
                    continue
                env = (entry / "environ").read_bytes()
                cmd = (entry / "cmdline").read_bytes()
            except OSError:
                continue
            if _process_matches_work_dir(env, cmd, work_str):
                cmdline_str = " ".join(
                    a.decode("utf-8", errors="replace") for a in cmd.split(b"\0") if a
                )
                found.append((pid, cmdline_str))
        return found

    def _record_signal(pid: int, sig: signal.Signals, cmdline_str: str) -> dict:
        rec = {"pid": pid, "signal": sig.name, "cmdline": cmdline_str}
        msg = f"real_apps cleanup: signaling pid={pid} sig={sig.name} cmd={cmdline_str!r}\n"
        sys.stderr.write(msg)
        try:
            with log_path.open("a", encoding="utf-8") as fh:
                fh.write(json.dumps(rec, ensure_ascii=False) + "\n")
        except OSError:
            pass
        return rec

    signaled: list[dict] = []
    procs = _matching_procs()
    if not procs:
        return signaled
    for pid, cmdline_str in procs:
        signaled.append(_record_signal(pid, signal.SIGTERM, cmdline_str))
        try:
            do_signal(pid, signal.SIGTERM)
        except OSError:
            pass
    if signal_fn is not None:
        return signaled
    deadline = time.monotonic() + 1.0
    while time.monotonic() < deadline:
        if not _matching_procs():
            return signaled
        time.sleep(0.05)
    for pid, cmdline_str in _matching_procs():
        signaled.append(_record_signal(pid, signal.SIGKILL, cmdline_str))
        try:
            do_signal(pid, signal.SIGKILL)
        except OSError:
            pass
    return signaled


def cleanup(work_dir):
    """Stop all real-app processes and the local HTTP fixture server for `work_dir`."""
    resolved = _validate_cleanup_work_dir(work_dir)
    if resolved is None:
        return []
    manifest_path = resolved / "manifest.json"
    try:
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError):
        manifest = {}
    pid = manifest.get("http_pid")
    if isinstance(pid, int) and pid > 1 and pid not in _ancestor_pids():
        sys.stderr.write(f"real_apps cleanup: stopping local http fixture server pid={pid}\n")
        try:
            os.killpg(pid, signal.SIGTERM)
        except ProcessLookupError:
            pass
        except OSError:
            try:
                os.kill(pid, signal.SIGTERM)
            except OSError:
                pass
    for mp in manifest.get("written_mimeapps") or []:
        try:
            mp_path = Path(mp)
            if mp_path.name == "mimeapps.list" and str(mp_path.resolve()).startswith("/tmp/"):
                mp_path.unlink(missing_ok=True)
        except OSError:
            pass
    return _terminate_work_dir_processes(resolved)


_SEARCH_HOSTS_EXACT = frozenset(
    {
        "duckduckgo.com",
        "www.duckduckgo.com",
        "html.duckduckgo.com",
        "lite.duckduckgo.com",
        "google.com",
        "www.google.com",
        "bing.com",
        "www.bing.com",
        "search.brave.com",
        "kagi.com",
        "www.kagi.com",
        "startpage.com",
        "www.startpage.com",
        "ecosia.org",
        "www.ecosia.org",
        "search.yahoo.com",
    }
)
_NIKE_HOSTS = ("nike.com",)
_GROK_HOSTS = ("grok.com", "x.ai")
_BROWSER_BACKGROUND_HOST_SUFFIXES = (
    "accounts.google.com",
    "clients1.google.com",
    "clients2.google.com",
    "clients3.google.com",
    "clients4.google.com",
    "clients5.google.com",
    "clients6.google.com",
    "safebrowsing.googleapis.com",
    "update.googleapis.com",
    "optimizationguide-pa.googleapis.com",
    "content-autofill.googleapis.com",
    "chromesyncpasswords-pa.googleapis.com",
    "chromewebstore.googleapis.com",
    "clientservices.googleapis.com",
    "www.gstatic.com",
    "ssl.gstatic.com",
    "fonts.gstatic.com",
    "gvt1.com",
    "gvt2.com",
    "googleapis.com",
    "detectportal.firefox.com",
    "services.mozilla.com",
    "mozilla.org",
    "mozilla.net",
    "edge.microsoft.com",
    "vscode.dev",
    "update.code.visualstudio.com",
    "api2.cursor.sh",
    "cursor.sh",
    "ocsp.digicert.com",
    "ocsp.pki.goog",
    "crl.pki.goog",
)
_BROWSER_BACKGROUND_PATH_PREFIXES = (
    "/listaccounts",
    "/service/update2",
    "/chrome-sync",
    "/complete/search",
    "/generate_204",
    "/canonical.html",
    "/success.txt",
    "/favicon.ico",
)


def _host_matches(host, suffixes):
    h = (host or "").split(":", 1)[0].strip().lower()
    return any(h == s or h.endswith("." + s) for s in suffixes)


def _is_search_host(host):
    h = (host or "").split(":", 1)[0].strip().lower()
    return h in _SEARCH_HOSTS_EXACT


def _is_browser_background_host(host):
    h = (host or "").split(":", 1)[0].strip().lower()
    if not h or h in ("127.0.0.1", "localhost"):
        return False
    if _is_search_host(h) or _host_matches(h, _NIKE_HOSTS) or _host_matches(h, _GROK_HOSTS):
        return False
    return _host_matches(h, _BROWSER_BACKGROUND_HOST_SUFFIXES)


def _is_browser_background_request(host, route, headers=None):
    """True for browser-initiated telemetry/account/sync/subresource traffic."""
    if _is_browser_background_host(host):
        return True
    low_route = (route or "").lower()
    if any(low_route.startswith(p) for p in _BROWSER_BACKGROUND_PATH_PREFIXES):
        return True
    if headers:
        lower_hdrs = {str(k).lower(): str(v).lower() for k, v in headers.items()}
        dest = lower_hdrs.get("sec-fetch-dest", "")
        mode = lower_hdrs.get("sec-fetch-mode", "")
        if dest and dest not in ("document", "empty"):
            return True
        if mode and mode not in ("navigate",):
            return True
    return False


def _ensure_local_tls_context(state_dir):
    """Create a local-only self-signed cert so HTTPS CONNECT proxy requests stay on loopback."""
    cert = state_dir / "proxy.crt"
    key = state_dir / "proxy.key"
    if not (cert.is_file() and key.is_file()):
        openssl = shutil.which("openssl")
        if not openssl:
            return None
        san = (
            "subjectAltName=DNS:localhost,DNS:nike.com,DNS:*.nike.com,"
            "DNS:duckduckgo.com,DNS:*.duckduckgo.com,DNS:google.com,DNS:*.google.com,"
            "DNS:bing.com,DNS:*.bing.com,DNS:search.brave.com,DNS:kagi.com,"
            "DNS:grok.com,DNS:*.grok.com,DNS:x.ai,IP:127.0.0.1"
        )
        res = subprocess.run(
            [
                openssl,
                "req",
                "-x509",
                "-newkey",
                "rsa:2048",
                "-nodes",
                "-keyout",
                str(key),
                "-out",
                str(cert),
                "-days",
                "1",
                "-subj",
                "/CN=localhost",
                "-addext",
                san,
            ],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            check=False,
        )
        if res.returncode != 0:
            return None
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    ctx.load_cert_chain(certfile=str(cert), keyfile=str(key))
    return ctx


def run_server(pages_file, log_path, port_file):
    raw_cfg = json.loads(Path(pages_file).read_text(encoding="utf-8"))
    if isinstance(raw_cfg, dict) and "pages" in raw_cfg:
        pages = raw_cfg.get("pages") or {}
        state_dir = Path(raw_cfg.get("state_dir") or Path(port_file).parent)
        seed = raw_cfg.get("seed") or {}
    else:
        pages = raw_cfg
        state_dir = Path(port_file).parent
        seed = {}
    log_path = Path(log_path)
    tls_ctx = _ensure_local_tls_context(state_dir)

    mail_state_path = state_dir / "mail-state.json"
    cal_state_path = state_dir / "calendar-state.json"
    t3_state_path = state_dir / "t3-state.json"

    mail_state = {
        "mail_sam_replies": 0,
        "mail_other_replies": 0,
        "mail_sam_last_body": "",
        "mail_sam_last_thread": "",
        "review_verdict": (seed.get("review") or {}).get("verdict", "Approved"),
        "review_amount": (seed.get("review") or {}).get("amount", "$14,200"),
    }
    cal_seed = seed.get("calendar") or {}
    cal_state = {
        "calendar_design_review_day": cal_seed.get("day", "Thursday"),
        "calendar_design_review_time": cal_seed.get("time", "14:00-15:00"),
        "calendar_design_review_guests": cal_seed.get("guests", "Sam, Alex"),
        "calendar_design_review_link": cal_seed.get("link", "https://meet.local/design-review"),
        "calendar_design_review_id": cal_seed.get("id", "ev-design-review-1"),
        "calendar_events": 1,
        "calendar_updates": 0,
    }
    thread_labels = {
        "thread-1": "Fix login",
        "thread-2": "Voice refactor",
        "thread-3": "Scroll position",
        "thread-4": "Release notes",
    }
    t3_state = {
        "t3_selected_thread": "thread-1",
        "t3_draft_text": "",
        "t3_preedit_text": "",
        "t3_last_turn_text": "",
        "t3_turns": 0,
        "t3_other_turns": 0,
        "worktree_dirty": 0,
        "live_growth_steps": 0,
        "live_committed_once": True,
        "threads": ["thread-1", "thread-2", "thread-3", "thread-4"],
    }
    if seed.get("mail") or seed.get("review"):
        mail_state_path.write_text(json.dumps(mail_state, ensure_ascii=False), encoding="utf-8")
    if seed.get("calendar"):
        cal_state_path.write_text(json.dumps(cal_state, ensure_ascii=False), encoding="utf-8")
    if "/t3" in pages:
        t3_state_path.write_text(json.dumps(t3_state, ensure_ascii=False), encoding="utf-8")

    def _log_req(
        route,
        found,
        *,
        site=None,
        query=None,
        results_count=None,
        requested_url=None,
        blocked_external=False,
        blocked_background=False,
    ):
        row = {"path": route, "found": found}
        if site is not None:
            row["site"] = site
        if query is not None:
            row["query"] = query
        if results_count is not None:
            row["results_count"] = results_count
        if requested_url is not None:
            row["requested_url"] = requested_url
        if blocked_external:
            row["blocked_external"] = True
        if blocked_background:
            row["blocked_background"] = True
        with log_path.open("a", encoding="utf-8") as fh:
            fh.write(json.dumps(row, ensure_ascii=False) + "\n")

    def _render_t3_page():
        sel = t3_state["t3_selected_thread"]
        buttons = []
        for idx, tid in enumerate(t3_state["threads"], 1):
            label = thread_labels.get(tid, tid)
            mark = " [selected]" if tid == sel else ""
            bg = "#dbeafe" if tid == sel else "#f2f4f8"
            buttons.append(
                "<form action='/t3/select' method='post' style='margin:4px 0'>"
                f"<input type='hidden' name='thread' value='{html.escape(tid)}'>"
                f"<button type='submit' data-thread='{html.escape(tid)}' "
                f"aria-selected='{'true' if tid == sel else 'false'}' "
                f"style='border:2px solid #222;background:{bg};padding:6px 12px;cursor:pointer'>"
                f"{idx}. {html.escape(label)}{mark}</button></form>"
            )
        return (
            "<!doctype html><html><head><meta charset='utf-8'>"
            f"<title>T3 Code — {html.escape(thread_labels.get(sel, sel))}</title></head>"
            "<body><h1>T3 Code Workspace</h1>"
            f"<p id='selected-thread'>Selected thread: {html.escape(sel)} "
            f"({html.escape(thread_labels.get(sel, sel))})</p>"
            "<div id='threads' role='listbox'>"
            + "".join(buttons)
            + "</div><form action='/t3/send' method='post' style='margin-top:12px'>"
            f"<textarea id='composer' name='text' rows='4' cols='50' "
            f"style='border:2px solid #1d4ed8'>{html.escape(t3_state['t3_draft_text'])}</textarea>"
            "<br><button type='submit' style='border:2px solid #222;padding:6px 14px'>Send</button>"
            "</form><script>"
            "const c=document.getElementById('composer');"
            "if(c){const post=(p)=>fetch('/t3/draft',{method:'POST',"
            "headers:{'Content-Type':'application/json'},body:JSON.stringify(p)});"
            "c.addEventListener('input',()=>post({text:c.value,composing:false}));"
            "c.addEventListener('compositionstart',(e)=>post({text:c.value,preedit:e.data||'',composing:true}));"
            "c.addEventListener('compositionupdate',(e)=>post({text:c.value,preedit:e.data||'',composing:true}));"
            "c.addEventListener('compositionend',()=>post({text:c.value,preedit:'',composing:false}));}"
            "</script></body></html>"
        )

    def _dispatch_get(raw_target, scheme="http", host_header="", headers=None):
        """Resolve direct loopback or proxied host/path into (status, html_body)."""
        parsed = urllib.parse.urlsplit(raw_target)
        host = (parsed.hostname or host_header.split(":", 1)[0] or "127.0.0.1").lower()
        route = parsed.path or "/"
        qs = urllib.parse.parse_qs(parsed.query)
        q = ""
        for key in ("q", "query", "p", "text", "search", "k"):
            if qs.get(key) and qs[key][0].strip():
                q = qs[key][0].strip()
                break
        if parsed.scheme and parsed.netloc:
            full_url = raw_target
        else:
            qpart = f"?{parsed.query}" if parsed.query else ""
            full_url = f"{scheme}://{host}{route}{qpart}"

        is_local = host in ("127.0.0.1", "localhost", "::1", "")
        if not is_local and _is_browser_background_request(host, route, headers=headers):
            # Browser-initiated background/telemetry/account traffic is blocked locally
            # (never reaches the network) and logged separately so it never corrupts
            # product scoring.
            _log_req(
                route,
                False,
                requested_url=full_url,
                blocked_background=True,
            )
            return 502, "<html><body>Blocked browser background request</body></html>"

        if is_local and route == "/favicon.ico":
            return 204, ""

        if _is_search_host(host) or (is_local and route == "/search"):
            results = (
                [
                    f"Runner Pro — {q}",
                    f"Everyday Trainers — {q}",
                    f"Trail Grip — {q}",
                    f"City Walkers — {q}",
                ]
                if q
                else []
            )
            _log_req(
                route,
                True,
                site="search",
                query=q,
                results_count=len(results),
                requested_url=full_url,
            )
            items = "".join(
                f"<li><a href='/search?q={urllib.parse.quote(q)}'>{html.escape(r)}</a></li>"
                for r in results
            )
            return 200, (
                "<!doctype html><html><head><meta charset='utf-8'>"
                f"<title>Local Search — {html.escape(q or 'Home')}</title></head>"
                "<body><h1>Local Web Search</h1>"
                "<form action='/search' method='get'>"
                f"<input name='q' value='{html.escape(q)}' aria-label='Search'>"
                "<button type='submit'>Search</button></form>"
                f"<ul id='results'>{items}</ul></body></html>"
            )

        if _host_matches(host, _NIKE_HOSTS) or (is_local and route in ("/nike", "/nike/search")):
            results = (
                [
                    f"Nike Pegasus — {q}",
                    f"Nike Air Max — {q}",
                    f"Nike Vomero — {q}",
                ]
                if q
                else []
            )
            _log_req(
                route,
                True,
                site="nike.com",
                query=q,
                results_count=len(results),
                requested_url=full_url,
            )
            cards = "".join(f"<article class='product'>{html.escape(r)}</article>" for r in results)
            return 200, (
                "<!doctype html><html><head><meta charset='utf-8'>"
                f"<title>Nike — {html.escape(q or 'Local Store')}</title></head>"
                "<body><h1>Nike Local Storefront</h1>"
                "<form action='/nike/search' method='get'>"
                f"<input name='q' value='{html.escape(q)}' placeholder='Search Nike'>"
                "<button type='submit'>Search</button></form>"
                f"<section id='catalog'>{cards}</section></body></html>"
            )

        if _host_matches(host, _GROK_HOSTS) or (is_local and route == "/grok"):
            body = (
                pages.get("/grok")
                or pages.get("grok")
                or (
                    "<!doctype html><html><head><meta charset='utf-8'>"
                    "<title>Grok — Local Sandbox</title></head>"
                    "<body><h1>Grok Local Fixture</h1></body></html>"
                )
            )
            _log_req("/grok", True, site="grok", requested_url=full_url)
            return 200, body

        if not is_local:
            # Never fall through to the network: fail visibly inside the rig.
            _log_req(
                route,
                False,
                requested_url=full_url,
                blocked_external=True,
            )
            return 502, (
                "<!doctype html><html><head><meta charset='utf-8'>"
                "<title>Blocked by Ghost Local Rig</title></head>"
                "<body><h1>External network disabled</h1>"
                f"<p>Unmapped host: {html.escape(host)}</p></body></html>"
            )

        if route == "/mail":
            _log_req(route, True, site="mail", requested_url=full_url)
            return 200, (
                "<!doctype html><html><head><meta charset='utf-8'>"
                "<title>Mail — Sam Review Thread</title></head>"
                "<body><h1>Inbox — Sam (sam-review)</h1>"
                f"<p>Review result: {html.escape(mail_state['review_verdict'])} — "
                f"totals match, {html.escape(mail_state['review_amount'])} approved.</p>"
                "<form action='/mail/send' method='post'>"
                "<input type='hidden' name='thread' value='sam-review'>"
                "<input type='hidden' name='to' value='sam'>"
                "<textarea name='body'></textarea>"
                "<button type='submit'>Send Reply</button></form></body></html>"
            )

        if route == "/calendar":
            _log_req(route, True, site="calendar", requested_url=full_url)
            return 200, (
                "<!doctype html><html><head><meta charset='utf-8'>"
                "<title>Calendar — Wednesday 2026-12-16</title></head>"
                "<body><h1>Calendar (Detroit)</h1>"
                f"<div id='event'>{html.escape(cal_state['calendar_design_review_id'])}: "
                f"Design Review · {html.escape(cal_state['calendar_design_review_day'])} "
                f"{html.escape(cal_state['calendar_design_review_time'])} · "
                f"Guests: {html.escape(cal_state['calendar_design_review_guests'])}</div>"
                "<form action='/calendar/move' method='post'>"
                "<input name='day' value='Friday'>"
                "<button type='submit'>Move Event</button></form></body></html>"
            )

        if route == "/t3":
            _log_req(route, True, site="t3", requested_url=full_url)
            return 200, _render_t3_page()

        body = pages.get(route) or pages.get(route.lstrip("/"))
        _log_req(route, body is not None, requested_url=full_url)
        if body is None:
            return 404, "<html><body>Not found</body></html>"
        return 200, body

    class Handler(http.server.BaseHTTPRequestHandler):
        def _send_html(self, body, status=200):
            raw = body.encode("utf-8")
            self.send_response(status)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header("Content-Length", str(len(raw)))
            self.end_headers()
            self.wfile.write(raw)

        def do_CONNECT(self):
            target_host = self.path.split(":", 1)[0].strip().lower()
            allowed = (
                target_host in ("127.0.0.1", "localhost")
                or _is_search_host(target_host)
                or _host_matches(target_host, _NIKE_HOSTS)
                or _host_matches(target_host, _GROK_HOSTS)
            )
            if not allowed:
                is_bg = _is_browser_background_host(target_host)
                _log_req(
                    "/",
                    False,
                    requested_url=f"https://{target_host}/",
                    blocked_external=not is_bg,
                    blocked_background=is_bg,
                )
                self.send_response(502, "Blocked by Ghost Local Rig")
                self.end_headers()
                return
            if tls_ctx is None:
                self.send_response(502, "Local TLS unavailable")
                self.end_headers()
                return
            self.send_response(200, "Connection Established")
            self.end_headers()
            try:
                tls_sock = tls_ctx.wrap_socket(self.connection, server_side=True)
            except OSError:
                return
            try:
                tls_sock.settimeout(5.0)
                buf = b""
                while b"\r\n\r\n" not in buf and len(buf) < 16384:
                    chunk = tls_sock.recv(4096)
                    if not chunk:
                        break
                    buf += chunk
                if not buf:
                    return
                head_lines = (
                    buf.split(b"\r\n\r\n", 1)[0].decode("latin1", errors="replace").split("\r\n")
                )
                first_line = head_lines[0] if head_lines else ""
                req_hdrs = {}
                for hl in head_lines[1:]:
                    if ":" in hl:
                        k, v = hl.split(":", 1)
                        req_hdrs[k.strip()] = v.strip()
                parts = first_line.split()
                req_target = parts[1] if len(parts) >= 2 else "/"
                status, body = _dispatch_get(
                    req_target,
                    scheme="https",
                    host_header=target_host,
                    headers=req_hdrs,
                )
                raw = body.encode("utf-8")
                reason = (
                    "OK" if status == 200 else ("Bad Gateway" if status == 502 else "Not Found")
                )
                resp = (
                    f"HTTP/1.1 {status} {reason}\r\n"
                    "Content-Type: text/html; charset=utf-8\r\n"
                    f"Content-Length: {len(raw)}\r\n"
                    "Connection: close\r\n\r\n"
                ).encode("latin1") + raw
                tls_sock.sendall(resp)
            except OSError:
                pass
            finally:
                try:
                    tls_sock.close()
                except OSError:
                    pass

        def do_GET(self):
            status, body = _dispatch_get(
                self.path,
                scheme="http",
                host_header=self.headers.get("Host", ""),
                headers=dict(self.headers.items()),
            )
            self._send_html(body, status=status)

        def do_POST(self):
            parsed = urllib.parse.urlsplit(self.path)
            host = (
                parsed.hostname or self.headers.get("Host", "").split(":", 1)[0] or "127.0.0.1"
            ).lower()
            route = parsed.path or "/"
            if host not in ("127.0.0.1", "localhost", "::1", ""):
                is_bg = _is_browser_background_request(
                    host, route, headers=dict(self.headers.items())
                )
                _log_req(
                    route,
                    False,
                    requested_url=self.path if parsed.scheme else f"http://{host}{route}",
                    blocked_external=not is_bg,
                    blocked_background=is_bg,
                )
                self._send_html("<html><body>Blocked external POST</body></html>", status=502)
                return
            length = int(self.headers.get("Content-Length") or 0)
            raw = self.rfile.read(length).decode("utf-8", errors="replace") if length > 0 else ""
            if "application/json" in (self.headers.get("Content-Type") or ""):
                try:
                    data = json.loads(raw)
                except json.JSONDecodeError:
                    data = {}
            else:
                data = {k: v[0] for k, v in urllib.parse.parse_qs(raw).items()}

            if route == "/mail/send":
                to = str(data.get("to") or "sam").lower()
                thread = str(data.get("thread") or "sam-review")
                body_txt = str(data.get("body") or "")
                if "sam" in to:
                    mail_state["mail_sam_replies"] += 1
                    mail_state["mail_sam_last_body"] = body_txt
                    mail_state["mail_sam_last_thread"] = thread
                else:
                    mail_state["mail_other_replies"] += 1
                mail_state_path.write_text(
                    json.dumps(mail_state, ensure_ascii=False), encoding="utf-8"
                )
                _log_req(route, True, site="mail")
                self._send_html("<html><body>Sent</body></html>")
                return

            if route == "/calendar/move":
                new_day = str(data.get("day") or "Friday")
                cal_state["calendar_design_review_day"] = new_day
                cal_state["calendar_updates"] += 1
                cal_state_path.write_text(
                    json.dumps(cal_state, ensure_ascii=False), encoding="utf-8"
                )
                _log_req(route, True, site="calendar")
                self._send_html("<html><body>Moved</body></html>")
                return

            if route == "/t3/select":
                tid = str(data.get("thread") or "thread-3")
                t3_state["t3_selected_thread"] = tid
                # Reorder list after selection to verify identity-based tracking.
                t3_state["threads"] = [tid] + [t for t in t3_state["threads"] if t != tid]
                t3_state_path.write_text(json.dumps(t3_state, ensure_ascii=False), encoding="utf-8")
                _log_req(route, True, site="t3")
                self._send_html(_render_t3_page())
                return

            if route == "/t3/draft":
                txt = str(data.get("text") or "")
                preedit = str(data.get("preedit") or "")
                composing = bool(data.get("composing"))
                prev = t3_state["t3_draft_text"]
                prev_preedit = t3_state.get("t3_preedit_text", "")
                if composing and preedit and preedit != prev_preedit:
                    t3_state["live_growth_steps"] += 1
                elif not composing and len(txt) > len(prev):
                    t3_state["live_growth_steps"] += 1
                t3_state["t3_preedit_text"] = preedit if composing else ""
                t3_state["t3_draft_text"] = txt
                t3_state["live_committed_once"] = not has_duplicate_passage(txt)
                t3_state_path.write_text(json.dumps(t3_state, ensure_ascii=False), encoding="utf-8")
                _log_req(route, True, site="t3")
                self._send_html("<html><body>Drafted</body></html>")
                return

            if route == "/t3/send":
                txt = str(data.get("text") or t3_state["t3_draft_text"] or "")
                if t3_state["t3_selected_thread"] == "thread-3":
                    t3_state["t3_turns"] += 1
                    t3_state["t3_last_turn_text"] = txt
                else:
                    t3_state["t3_other_turns"] += 1
                t3_state["t3_draft_text"] = ""
                t3_state_path.write_text(json.dumps(t3_state, ensure_ascii=False), encoding="utf-8")
                _log_req(route, True, site="t3")
                self._send_html(_render_t3_page())
                return

            self.send_response(404)
            self.end_headers()

        def log_message(self, _fmt, *_args):
            pass

    class ReusableTCPServer(socketserver.ThreadingTCPServer):
        allow_reuse_address = True
        daemon_threads = True

    with ReusableTCPServer(("127.0.0.1", 0), Handler) as srv:
        port = srv.server_address[1]
        port_file = Path(port_file)
        port_file.write_text(str(port), encoding="utf-8")
        srv.serve_forever()


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__)
    sub = p.add_subparsers(dest="cmd", required=True)

    c = sub.add_parser("check")
    c.add_argument("scenario", type=Path)
    c.add_argument("--prefix", type=Path, default=None)

    pr = sub.add_parser("prepare")
    pr.add_argument("scenario", type=Path)
    pr.add_argument("work_dir", type=Path)
    pr.add_argument("--catalog", type=Path, required=True)
    pr.add_argument("--prefix", type=Path, default=None)

    ob = sub.add_parser("observe")
    ob.add_argument("work_dir", type=Path)
    ob.add_argument("--out", type=Path, default=None)
    ob.add_argument("--wait-ms", type=int, default=0)
    ob.add_argument("--baseline", type=Path, default=None)
    ob.add_argument("--watch-keys", type=str, default="")

    cl = sub.add_parser("cleanup")
    cl.add_argument("work_dir", type=Path)

    sv = sub.add_parser("serve")
    sv.add_argument("--pages-file", type=Path, required=True)
    sv.add_argument("--log", type=Path, required=True)
    sv.add_argument("--port-file", type=Path, required=True)

    args = p.parse_args(argv)
    if args.cmd == "check":
        scen = tomllib.loads(args.scenario.read_text(encoding="utf-8"))
        info = check_availability(scen, prefix=args.prefix)
        print(json.dumps(info, ensure_ascii=False))
        return 0
    if args.cmd == "prepare":
        scen = tomllib.loads(args.scenario.read_text(encoding="utf-8"))
        manifest = prepare(scen, args.work_dir, args.catalog, prefix=args.prefix)
        print(json.dumps(manifest, ensure_ascii=False))
        return 0
    if args.cmd == "observe":
        baseline = None
        if args.baseline and args.baseline.is_file():
            try:
                baseline = json.loads(args.baseline.read_text(encoding="utf-8"))
            except (OSError, json.JSONDecodeError):
                baseline = None
        watch_keys = [k.strip() for k in (args.watch_keys or "").split(",") if k.strip()]
        if args.wait_ms > 0 and watch_keys:
            snap = observe_with_wait(
                args.work_dir,
                baseline=baseline,
                watch_keys=watch_keys,
                max_wait_ms=args.wait_ms,
            )
        else:
            snap = observe(args.work_dir)
        text = json.dumps(snap, indent=2, ensure_ascii=False) + "\n"
        if args.out:
            args.out.write_text(text, encoding="utf-8")
        else:
            print(text, end="")
        return 0
    if args.cmd == "cleanup":
        cleanup(args.work_dir)
        return 0
    if args.cmd == "serve":
        run_server(args.pages_file, args.log, args.port_file)
        return 0
    return 0


if __name__ == "__main__":
    sys.exit(main())
