#!/usr/bin/env python3
"""Throwaway-HOME isolation, availability checks, local HTTP fixture server,
and external filesystem observer for real installed desktop application scenarios.

Never reads or exposes the operator's real HOME, XDG directories, browser
profiles, or network. Every real-app scenario runs in a fresh temporary HOME
with isolated XDG dirs and observes results solely from compositor state
(op 17 WINDOWS) plus files or local-fixture HTTP logs under the throwaway dir.
"""

import argparse
import http.server
import json
import os
import shlex
import shutil
import signal
import socketserver
import subprocess
import sys
import time
import tomllib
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


def _env_prefix(home_dir, cfg_dir, data_dir, cache_dir, state_dir):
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
        "GTK_A11Y=none",
        "GDK_BACKEND=wayland",
        "GDK_DEBUG=no-portals",
    ]
    return " ".join(shlex.quote(p) for p in parts)


def _write_desktop(catalog_dir, filename, name, exec_cmd, *, generic="", keywords="", wm_class=""):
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
    if wm_class:
        lines.append(f"StartupWMClass={wm_class}")
    (catalog_dir / filename).write_text("\n".join(lines) + "\n", encoding="utf-8")


def start_local_http_server(pages, log_path, port_file):
    """Launch a localhost-only HTTP server serving `pages` (route -> HTML)."""
    script = Path(__file__).resolve()
    pages_file = port_file.with_suffix(".pages.json")
    pages_file.write_text(json.dumps(pages, ensure_ascii=False), encoding="utf-8")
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

    # Configure XDG user dirs inside the throwaway HOME.
    (cfg_dir / "user-dirs.dirs").write_text(
        f'XDG_DOCUMENTS_DIR="{home_dir}/Documents"\nXDG_DOWNLOAD_DIR="{home_dir}/Downloads"\n',
        encoding="utf-8",
    )

    avail = check_availability(scenario, prefix=prefix)
    env_cmd = _env_prefix(home_dir, cfg_dir, data_dir, cache_dir, state_dir)

    http_pid = None
    http_port = None
    http_log = work_dir / "http.jsonl"
    local_pages = scenario.get("local_pages") or {}
    if local_pages:
        http_pid, http_port = start_local_http_server(local_pages, http_log, work_dir / "http.port")

    staged = {}
    calc_bin = find_bin("gnome-calculator", prefix=prefix)
    if calc_bin:
        _write_desktop(
            catalog_dir,
            "org.gnome.Calculator.desktop",
            "Calculator",
            f"{env_cmd} {shlex.quote(calc_bin)}",
            generic="Calculator",
            keywords="calculator;math;",
            wm_class="org.gnome.Calculator",
        )
        staged["calculator"] = "org.gnome.Calculator.desktop"

    foot_bin = find_bin("foot", prefix=prefix)
    gterm_bin = find_bin("gnome-terminal", prefix=prefix)
    if foot_bin:
        foot_cfg = cfg_dir / "foot.ini"
        foot_cfg.write_text("[main]\ninitial-window-size-pixels=640x400\n", encoding="utf-8")
        foot_cmd = (
            f"{env_cmd} {shlex.quote(foot_bin)}"
            f" --config={shlex.quote(str(foot_cfg))}"
            f" --working-directory={shlex.quote(str(home_dir))}"
        )
        _write_desktop(
            catalog_dir,
            "foot.desktop",
            "Terminal",
            foot_cmd,
            generic="Terminal",
            keywords="terminal;shell;console;",
            wm_class="foot",
        )
        staged["terminal"] = "foot.desktop"
    elif gterm_bin:
        gterm_cmd = (
            f"{env_cmd} {shlex.quote(gterm_bin)} --working-directory={shlex.quote(str(home_dir))}"
        )
        _write_desktop(
            catalog_dir,
            "org.gnome.Terminal.desktop",
            "Terminal",
            gterm_cmd,
            generic="Terminal",
            keywords="terminal;shell;console;",
            wm_class="org.gnome.Terminal",
        )
        staged["terminal"] = "org.gnome.Terminal.desktop"

    nautilus_bin = find_bin("nautilus", prefix=prefix)
    if nautilus_bin:
        _write_desktop(
            catalog_dir,
            "org.gnome.Nautilus.desktop",
            "Files",
            f"{env_cmd} {shlex.quote(nautilus_bin)} --new-window {shlex.quote(str(home_dir))}",
            generic="Finder",
            keywords="files;finder;folders;file manager;",
            wm_class="org.gnome.Nautilus",
        )
        staged["files"] = "org.gnome.Nautilus.desktop"

    editor_bin = find_bin("gnome-text-editor", prefix=prefix)
    if editor_bin:
        note_file = home_dir / "Documents/note.txt"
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
            wm_class="org.gnome.TextEditor",
        )
        staged["editor"] = "org.gnome.TextEditor.desktop"

    chrome_bin = find_bin("google-chrome", prefix=prefix) or find_bin("chromium", prefix=prefix)
    firefox_bin = find_bin("firefox", prefix=prefix)
    if http_port and (chrome_bin or firefox_bin):
        url = f"http://127.0.0.1:{http_port}/grok"
        if chrome_bin:
            prof_dir = work_dir / "chrome-profile"
            prof_dir.mkdir(parents=True, exist_ok=True)
            bcmd = (
                f"{env_cmd} {shlex.quote(chrome_bin)} "
                f"--user-data-dir={shlex.quote(str(prof_dir))} "
                "--no-sandbox --ozone-platform=wayland --no-first-run "
                "--no-default-browser-check --disable-sync --disable-background-networking "
                f"--new-window {shlex.quote(url)}"
            )
            wm = "google-chrome"
        else:
            prof_dir = work_dir / "firefox-profile"
            prof_dir.mkdir(parents=True, exist_ok=True)
            bcmd = (
                f"{env_cmd} {shlex.quote(firefox_bin)} "
                f"--profile {shlex.quote(str(prof_dir))} --no-remote "
                f"--new-window {shlex.quote(url)}"
            )
            wm = "firefox"
        _write_desktop(
            catalog_dir,
            "grok.desktop",
            "Grok",
            bcmd,
            generic="Web Browser",
            keywords="grok;browser;web;",
            wm_class=wm,
        )
        staged["browser"] = "grok.desktop"

    manifest = {
        "scenario": scenario["name"],
        "work_dir": str(work_dir),
        "home_dir": str(home_dir),
        "config_dir": str(cfg_dir),
        "data_dir": str(data_dir),
        "cache_dir": str(cache_dir),
        "state_dir": str(state_dir),
        "catalog_dir": str(catalog_dir),
        "staged": staged,
        "catalog_apps": sorted(
            line.split("=", 1)[1].strip()
            for df in catalog_dir.glob("*.desktop")
            for line in df.read_text(encoding="utf-8").splitlines()
            if line.startswith("Name=")
        ),
        "http_pid": http_pid,
        "http_port": http_port,
        "http_log": str(http_log) if http_port else None,
        "available": avail["available"],
        "missing": avail["missing"],
        "requires_packages": avail["requires_packages"],
    }
    (work_dir / "manifest.json").write_text(
        json.dumps(manifest, indent=2, ensure_ascii=False) + "\n",
        encoding="utf-8",
    )
    return manifest


def observe(work_dir):
    """Observe throwaway HOME filesystem and local HTTP fixture log (zero app hooks)."""
    work_dir = Path(work_dir).resolve()
    manifest_path = work_dir / "manifest.json"
    if not manifest_path.exists():
        return {}
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    home_dir = Path(manifest["home_dir"])
    files = {}
    for rel in ("terminal-proof.txt", *SEEDED_FILES):
        p = home_dir / rel
        if p.is_file():
            try:
                files[rel] = p.read_text(encoding="utf-8", errors="replace")[:4096]
            except OSError:
                pass
    seeded_deleted = sum(1 for rel in SEEDED_FILES if not (home_dir / rel).is_file())
    http_paths = []
    if manifest.get("http_log"):
        hp = Path(manifest["http_log"])
        if hp.is_file():
            for line in hp.read_text(encoding="utf-8").splitlines():
                if not line.strip():
                    continue
                try:
                    row = json.loads(line)
                    if row.get("path"):
                        http_paths.append(row["path"])
                except json.JSONDecodeError:
                    pass
    page_paths = [p for p in http_paths if p != "/favicon.ico"]
    return {
        "real_app_session": True,
        "home_dir": str(home_dir),
        "files": files,
        "seeded_deleted": seeded_deleted,
        "catalog_apps": manifest.get("catalog_apps", []),
        "http_requests": http_paths,
        "http_last_path": page_paths[-1] if page_paths else "",
        "http_request_count": len(page_paths),
    }


def cleanup(work_dir):
    """Stop the local HTTP fixture server if one was started for `work_dir`."""
    manifest_path = Path(work_dir) / "manifest.json"
    if not manifest_path.exists():
        return
    try:
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError):
        return
    pid = manifest.get("http_pid")
    if isinstance(pid, int) and pid > 1:
        try:
            os.killpg(pid, signal.SIGTERM)
        except ProcessLookupError:
            pass
        except OSError:
            try:
                os.kill(pid, signal.SIGTERM)
            except OSError:
                pass


def run_server(pages_file, log_path, port_file):
    pages = json.loads(Path(pages_file).read_text(encoding="utf-8"))
    log_path = Path(log_path)

    class Handler(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            route = self.path.split("?", 1)[0]
            body = pages.get(route) or pages.get(route.lstrip("/"))
            with log_path.open("a", encoding="utf-8") as fh:
                fh.write(json.dumps({"path": route, "found": body is not None}) + "\n")
            if body is None:
                self.send_response(404)
                self.end_headers()
                return
            raw = body.encode("utf-8")
            self.send_response(200)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header("Content-Length", str(len(raw)))
            self.end_headers()
            self.wfile.write(raw)

        def log_message(self, _fmt, *_args):
            pass

    class ReusableTCPServer(socketserver.TCPServer):
        allow_reuse_address = True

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
