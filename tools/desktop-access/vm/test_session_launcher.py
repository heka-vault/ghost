"""Ghost's launcher inside the installed session.

The installed session (compositor/install/launch.py) starts the browsers it
knows through its wrapper, which adds the Wayland switches. The launcher
(compositor/open.c) is the same source in the lab and in the package, so it
has to keep that wrapper and still add its own switches after the browser.
This runs the real launcher against the real wrapper and the entries the
session's own code writes, with a browser that only records its arguments.

Skipped without cc and the GIO headers.
"""

import importlib.util
import os
import shutil
import subprocess
import tempfile
import time
import unittest
from pathlib import Path

REPO = Path(__file__).resolve().parents[3]
APPLICATION, URL_WINDOW, URL_TAB, LOCAL_FILE, APP_URI = 1, 2, 3, 4, 5
ADDRESS = "https://example.test/page"
WAYLAND = ["--ozone-platform=wayland", "--enable-wayland-ime", "--wayland-text-input-version=3"]
FIRST_RUN = [
    "--no-first-run",
    "--no-default-browser-check",
    "--disable-search-engine-choice-screen",
]


def session_module(env, prefix, home):
    spec = importlib.util.spec_from_file_location(
        "ghost_session_launch", REPO / "compositor/install/launch.py"
    )
    module = importlib.util.module_from_spec(spec)
    saved = dict(os.environ)
    os.environ.setdefault("XDG_RUNTIME_DIR", str(home))
    try:
        spec.loader.exec_module(module)
    finally:
        os.environ.clear()
        os.environ.update(saved)
    module.ENV, module.PREFIX, module.HOME = env, prefix, home
    return module


class InstalledSession(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        gio = (
            shutil.which("pkg-config")
            and not subprocess.run(
                ["pkg-config", "--exists", "gio-unix-2.0"], check=False
            ).returncode
        )
        if not shutil.which("cc") or not gio:
            raise unittest.SkipTest("needs cc and pkg-config with gio")
        cls.tmp = Path(tempfile.mkdtemp(prefix="ghost-launcher-"))
        flags = subprocess.run(
            ["pkg-config", "--cflags", "--libs", "gio-unix-2.0"],
            capture_output=True,
            text=True,
            check=True,
        ).stdout.split()
        cls.open = cls.tmp / "ghost-open"
        subprocess.run(
            ["cc", "-O2", str(REPO / "compositor/open.c"), *flags, "-o", str(cls.open)], check=True
        )
        cls.prefix = cls.tmp / "prefix"
        (cls.prefix / "bin").mkdir(parents=True)
        shutil.copy(REPO / "compositor/install/ozone", cls.prefix / "bin/ghost-ozone")
        (cls.prefix / "bin/ghost-ozone").chmod(0o755)
        (cls.tmp / "bin").mkdir()
        cls.browser = cls.tmp / "bin/google-chrome"
        cls.browser.write_text('#!/bin/sh\nprintf "%s\\n" "$@" > "$GHOST_LAUNCH_OUT"\n')
        cls.browser.chmod(0o755)
        (cls.tmp / "config").mkdir()
        (cls.tmp / "config/mimeapps.list").write_text(
            "[Default Applications]\nx-scheme-handler/https=google-chrome.desktop\n"
            "x-scheme-handler/http=google-chrome.desktop\n"
        )

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.tmp, ignore_errors=True)

    def layout(self, name, *, own_entry, session):
        """One desktop: a system entry or the person's own, in a session or the lab."""
        root = self.tmp / name
        apps = root / ("home-data" if own_entry else "system") / "applications"
        apps.mkdir(parents=True)
        (root / "home-data").mkdir(exist_ok=True)
        (root / "system").mkdir(exist_ok=True)
        (apps / "google-chrome.desktop").write_text(
            "[Desktop Entry]\nType=Application\nName=Chrome\n"
            f"Exec={self.browser} --entry-switch %U\n"
            "MimeType=x-scheme-handler/https;x-scheme-handler/http;\n"
        )
        env = {
            "PATH": "/usr/bin:/bin",
            "HOME": str(root),
            "XDG_DATA_HOME": str(root / "home-data"),
            "XDG_DATA_DIRS": str(root / "system"),
            "XDG_CONFIG_HOME": str(self.tmp / "config"),
            "XDG_CONFIG_DIRS": str(self.tmp / "config"),
            "DBUS_SESSION_BUS_ADDRESS": "unix:path=/nonexistent",
        }
        if session:
            # What the session does before it starts anything: its own entries
            # ahead of the system's, and its programs ahead on the PATH.
            module = session_module(env, self.prefix, root)
            (root / "session").mkdir()
            module.configure_apps(root / "session")
            env["PATH"] = f"{self.prefix}/bin:{env['PATH']}"
        return env

    def launch(self, env, kind, value, accessibility=None):
        out = self.tmp / "argv"
        out.unlink(missing_ok=True)
        env = dict(env, GHOST_LAUNCH_OUT=str(out))
        if accessibility:
            env["GHOST_DESKTOP_ACCESSIBILITY"] = accessibility
        subprocess.run(
            [str(self.open), str(kind)],
            input=value.encode(),
            env=env,
            timeout=10,
            capture_output=True,
            check=False,
        )
        for _ in range(200):
            if out.exists() and out.stat().st_size:
                return out.read_text().splitlines()
            time.sleep(0.01)
        return None

    def test_the_session_keeps_its_wrapper_and_the_launcher_its_switches(self):
        entry = "google-chrome.desktop"
        for own_entry in (False, True):
            env = self.layout(f"session-{own_entry}", own_entry=own_entry, session=True)
            for kind, value, expected in (
                # A named app with no address starts as its entry says.
                (APPLICATION, entry, [*WAYLAND, "--entry-switch"]),
                (APP_URI, f"{entry}\n{ADDRESS}", [*WAYLAND, *FIRST_RUN, "--entry-switch", ADDRESS]),
                (
                    URL_WINDOW,
                    ADDRESS,
                    [*WAYLAND, *FIRST_RUN, "--new-window", "--entry-switch", ADDRESS],
                ),
                (URL_TAB, ADDRESS, [*WAYLAND, *FIRST_RUN, "--entry-switch", ADDRESS]),
            ):
                with self.subTest(own_entry=own_entry, kind=kind):
                    self.assertEqual(self.launch(env, kind, value), expected)

    def test_the_session_adds_the_accessibility_switch_once(self):
        env = self.layout("session-accessible", own_entry=False, session=True)
        flag = "--force-renderer-accessibility"
        for kind, value in (
            (APPLICATION, "google-chrome.desktop"),
            (APP_URI, f"google-chrome.desktop\n{ADDRESS}"),
            (URL_WINDOW, ADDRESS),
        ):
            with self.subTest(kind=kind):
                got = self.launch(env, kind, value, "on")
                self.assertEqual(got[:3], WAYLAND, got)
                self.assertEqual(got.count(flag), 1, got)

    def test_a_browser_the_session_did_not_wrap_still_goes_through_the_wrapper(self):
        # The default browser by an entry id the session has no rule for.
        env = self.layout("session-unwrapped", own_entry=False, session=True)
        session = Path(env["HOME"]) / "session/applications/google-chrome.desktop"
        session.unlink()
        self.assertEqual(
            self.launch(env, URL_WINDOW, ADDRESS), [*WAYLAND, *FIRST_RUN, "--new-window", ADDRESS]
        )

    def test_the_lab_has_no_wrapper_and_no_wayland_switches(self):
        env = self.layout("lab", own_entry=False, session=False)
        for kind, value, expected in (
            (APPLICATION, "google-chrome.desktop", ["--entry-switch"]),
            (
                APP_URI,
                f"google-chrome.desktop\n{ADDRESS}",
                [*FIRST_RUN, "--entry-switch", ADDRESS],
            ),
            (URL_WINDOW, ADDRESS, [*FIRST_RUN, "--new-window", ADDRESS]),
            (URL_TAB, ADDRESS, [*FIRST_RUN, ADDRESS]),
        ):
            with self.subTest(kind=kind):
                self.assertEqual(self.launch(env, kind, value), expected)


# An application started over the session bus, as Text Editor and Files are.
# It takes a moment to come up, then records the request it was given.
BUS_APP = r"""
#include <gio/gio.h>
#include <stdio.h>
static void note(const char *what) {
	FILE *f = fopen(g_getenv("GHOST_LAUNCH_OUT"), "a");
	if (!f) return;
	fprintf(f, "%s\n", what);
	fclose(f);
}
static void activate(GApplication *app, gpointer data) { note("activate"); }
static void open(GApplication *app, GFile **files, int n, char *hint, gpointer data) {
	for (int i = 0; i < n; ++i) {
		char *uri = g_file_get_uri(files[i]);
		note(uri);
		g_free(uri);
	}
}
int main(int argc, char **argv) {
	g_usleep(400000);
	GApplication *app = g_application_new("org.example.GhostLaunch",
		G_APPLICATION_IS_SERVICE | G_APPLICATION_HANDLES_OPEN);
	g_signal_connect(app, "activate", G_CALLBACK(activate), NULL);
	g_signal_connect(app, "open", G_CALLBACK(open), NULL);
	g_application_set_inactivity_timeout(app, 300);
	return g_application_run(app, argc, argv);
}
"""


class OverTheBus(unittest.TestCase):
    """An entry started over the session bus gets its request.

    The launcher used to exit as soon as the launch call returned. The bus
    then started the application and dropped the request, because its sender
    was gone: Text Editor and Files started and opened no window in the
    installed session.
    """

    @classmethod
    def setUpClass(cls):
        gio = (
            shutil.which("pkg-config")
            and not subprocess.run(
                ["pkg-config", "--exists", "gio-unix-2.0"], check=False
            ).returncode
        )
        if not shutil.which("cc") or not gio or not shutil.which("dbus-run-session"):
            raise unittest.SkipTest("needs cc, pkg-config with gio and dbus-run-session")
        cls.tmp = Path(tempfile.mkdtemp(prefix="ghost-launcher-bus-"))
        flags = subprocess.run(
            ["pkg-config", "--cflags", "--libs", "gio-unix-2.0"],
            capture_output=True,
            text=True,
            check=True,
        ).stdout.split()
        cls.open = cls.tmp / "ghost-open"
        subprocess.run(
            ["cc", "-O2", str(REPO / "compositor/open.c"), *flags, "-o", str(cls.open)], check=True
        )
        (cls.tmp / "app.c").write_text(BUS_APP)
        subprocess.run(
            ["cc", "-O2", str(cls.tmp / "app.c"), *flags, "-o", str(cls.tmp / "app")], check=True
        )
        data = cls.tmp / "data"
        (data / "applications").mkdir(parents=True)
        (data / "dbus-1/services").mkdir(parents=True)
        (data / "applications/org.example.GhostLaunch.desktop").write_text(
            "[Desktop Entry]\nType=Application\nName=Example\nExec=/bin/false %U\n"
            "DBusActivatable=true\nMimeType=inode/directory;\n"
        )
        (data / "dbus-1/services/org.example.GhostLaunch.service").write_text(
            f"[D-BUS Service]\nName=org.example.GhostLaunch\nExec={cls.tmp / 'app'}\n"
        )
        (cls.tmp / "config").mkdir()
        (cls.tmp / "config/mimeapps.list").write_text(
            "[Default Applications]\ninode/directory=org.example.GhostLaunch.desktop\n"
        )
        (cls.tmp / "run").mkdir(mode=0o700)
        (cls.tmp / "folder").mkdir()

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.tmp, ignore_errors=True)

    def launch(self, kind, value):
        out = self.tmp / "requests"
        out.unlink(missing_ok=True)
        env = {
            "PATH": "/usr/bin:/bin",
            "HOME": str(self.tmp),
            "XDG_RUNTIME_DIR": str(self.tmp / "run"),
            "XDG_DATA_HOME": str(self.tmp / "data"),
            "XDG_DATA_DIRS": str(self.tmp / "data"),
            "XDG_CONFIG_HOME": str(self.tmp / "config"),
            "XDG_CONFIG_DIRS": str(self.tmp / "config"),
            "GHOST_LAUNCH_OUT": str(out),
        }
        # The bus outlives the launcher by a second, as a session does, so a
        # request the launcher left behind would still have time to arrive.
        subprocess.run(
            [
                "dbus-run-session",
                "--",
                "sh",
                "-c",
                f'"{self.open}" {kind}; code=$?; sleep 1; exit $code',
            ],
            input=value.encode(),
            env=env,
            timeout=40,
            capture_output=True,
            check=False,
        )
        return out.read_text().splitlines() if out.exists() else []

    def test_a_named_application_gets_its_request(self):
        self.assertEqual(self.launch(APPLICATION, "org.example.GhostLaunch.desktop"), ["activate"])

    def test_a_folder_reaches_its_default_application(self):
        folder = self.tmp / "folder"
        self.assertEqual(self.launch(LOCAL_FILE, str(folder)), [folder.as_uri()])


if __name__ == "__main__":
    unittest.main()
