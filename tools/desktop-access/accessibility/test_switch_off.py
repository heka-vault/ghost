"""With the accessibility switch off, nothing changes.

See docs/benchmarks/2026-12-17-accessibility-evidence.md.

Compares this checkout against the commit before the switch (BASE):
- Ghost's launcher (compositor/open.c): the arguments a Chromium-family
  browser is started with, for every launch kind, are byte for byte the
  same with the switch unset and set to off; on adds only
  --force-renderer-accessibility (and, on a plain start, nothing else).
- The session (compositor/session): the environment its owner is given is
  the same with the switch unset and off (needs a compositor prefix:
  GHOST_ACTIONS_PREFIX; skipped without one).

python3 -B -m unittest tools/desktop-access/accessibility/test_switch_off.py
"""

import os
import shutil
import subprocess
import tempfile
import time
import unittest
from pathlib import Path

REPO = Path(__file__).resolve().parents[3]
BASE = os.environ.get("GHOST_SWITCH_BASE", "e81cb7f3")
APPLICATION, URL_WINDOW, URL_TAB, APP_URI = 1, 2, 3, 5
FLAG = "--force-renderer-accessibility"


def show(path):
    return subprocess.run(
        ["git", "-C", str(REPO), "show", f"{BASE}:{path}"], capture_output=True, check=True
    ).stdout


def compile_open(src_dir, out):
    flags = subprocess.run(
        ["pkg-config", "--cflags", "--libs", "gio-unix-2.0"],
        capture_output=True,
        text=True,
        check=True,
    ).stdout.split()
    subprocess.run(["cc", "-O2", str(src_dir / "open.c"), *flags, "-o", str(out)], check=True)


class Launcher(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        if not shutil.which("cc") or not shutil.which("pkg-config"):
            raise unittest.SkipTest("needs cc and pkg-config with gio")
        cls.tmp = Path(tempfile.mkdtemp(prefix="ghost-switch-"))
        for name, files in (
            ("base", {f: show(f"compositor/{f}") for f in ("open.c", "protocol.h")}),
            ("now", {f: (REPO / "compositor" / f).read_bytes() for f in ("open.c", "protocol.h")}),
        ):
            src = cls.tmp / name
            src.mkdir()
            for f, data in files.items():
                (src / f).write_bytes(data)
            compile_open(src, cls.tmp / f"open-{name}")
        # A fake Chromium that records its arguments, the default browser.
        bin_dir = cls.tmp / "bin"
        bin_dir.mkdir()
        fake = bin_dir / "google-chrome"
        fake.write_text('#!/bin/sh\nprintf "%s\\n" "$@" > "$GHOST_SWITCH_OUT"\n')
        fake.chmod(0o755)
        apps = cls.tmp / "data/applications"
        apps.mkdir(parents=True)
        (apps / "google-chrome.desktop").write_text(
            "[Desktop Entry]\nType=Application\nName=Chrome\n"
            f"Exec={fake} --entry-switch %U\nMimeType=x-scheme-handler/https;x-scheme-handler/http;\n"  # noqa: E501
        )
        (cls.tmp / "config").mkdir()
        (cls.tmp / "config/mimeapps.list").write_text(
            "[Default Applications]\nx-scheme-handler/https=google-chrome.desktop\n"
            "x-scheme-handler/http=google-chrome.desktop\n"
        )

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.tmp, ignore_errors=True)

    def launch(self, which, kind, value, switch):
        out = self.tmp / f"argv-{which}-{kind}-{switch}"
        out.unlink(missing_ok=True)
        env = {
            "PATH": f"{self.tmp / 'bin'}:/usr/bin:/bin",
            "HOME": str(self.tmp),
            "XDG_DATA_HOME": str(self.tmp / "data"),
            "XDG_DATA_DIRS": str(self.tmp / "data"),
            "XDG_CONFIG_HOME": str(self.tmp / "config"),
            "XDG_CONFIG_DIRS": str(self.tmp / "config"),
            "DBUS_SESSION_BUS_ADDRESS": "unix:path=/nonexistent",
            "GHOST_SWITCH_OUT": str(out),
        }
        if switch is not None:
            env["GHOST_DESKTOP_ACCESSIBILITY"] = switch
        subprocess.run(
            [str(self.tmp / f"open-{which}"), str(kind)],
            input=value.encode(),
            env=env,
            timeout=10,
            capture_output=True,
        )
        for _ in range(200):
            if out.exists() and out.stat().st_size:
                return out.read_text().splitlines()
            time.sleep(0.01)
        return None

    def test_off_is_byte_for_byte_the_launch_before_the_switch(self):
        address = "https://example.test/page"
        for kind, value in (
            (APPLICATION, "google-chrome.desktop"),
            (URL_WINDOW, address),
            (URL_TAB, address),
            (APP_URI, f"google-chrome.desktop\n{address}"),
        ):
            before = self.launch("base", kind, value, None)
            self.assertIsNotNone(before, (kind, value))
            for switch in (None, "off", ""):
                now = self.launch("now", kind, value, switch)
                self.assertEqual(now, before, (kind, value, switch))

    def test_on_adds_the_one_browser_switch(self):
        address = "https://example.test/page"
        for kind, value in (
            (APPLICATION, "google-chrome.desktop"),
            (URL_WINDOW, address),
            (URL_TAB, address),
            (APP_URI, f"google-chrome.desktop\n{address}"),
        ):
            before = self.launch("base", kind, value, None)
            now = self.launch("now", kind, value, "on")
            self.assertEqual(now.count(FLAG), 1, (kind, now))
            added = [a for a in now if a not in before]
            self.assertEqual(added, [FLAG], (kind, before, now))


class Session(unittest.TestCase):
    """The owner's environment from the session before and now, switch off."""

    def setUp(self):
        self.prefix = os.environ.get("GHOST_ACTIONS_PREFIX")
        if not self.prefix:
            self.skipTest("set GHOST_ACTIONS_PREFIX to a compositor prefix (a live session)")

    def owner_env(self, session, switch):
        with tempfile.TemporaryDirectory(prefix="ghost-switch-env-") as tmp:
            out = Path(tmp, "env")
            env = dict(os.environ)
            env.pop("GHOST_DESKTOP_ACCESSIBILITY", None)
            if switch is not None:
                env["GHOST_DESKTOP_ACCESSIBILITY"] = switch
            dump = f"import os,json;open({str(out)!r},'w').write(json.dumps(dict(os.environ)))"
            subprocess.run(
                [str(session), self.prefix, "/usr/bin/python3", "-c", dump],
                env=env,
                timeout=60,
                check=False,
                capture_output=True,
            )
            import json

            got = json.loads(out.read_text())
        root = got["HOME"]
        return {
            k: v.replace(root, "ROOT")
            for k, v in got.items()
            if k not in ("WAYLAND_DISPLAY", "DISPLAY")
        }

    def test_off_gives_the_owner_the_environment_before_the_switch(self):
        with tempfile.TemporaryDirectory(prefix="ghost-switch-base-") as tmp:
            base = Path(tmp, "session")
            base.write_bytes(show("compositor/session"))
            base.chmod(0o755)
            before = self.owner_env(base, None)
            for switch in (None, "off"):
                now = self.owner_env(REPO / "compositor/session", switch)
                self.assertEqual(now, before, switch)
            self.assertNotIn("AT_SPI_BUS_ADDRESS", before)
            self.assertEqual(before.get("GTK_A11Y"), "none")


if __name__ == "__main__":
    unittest.main()
