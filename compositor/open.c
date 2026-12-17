// Disposable session launcher. Never parse a shell command or a desktop
// file supplied as a path. A spawned process is not proof of a new window.
#include <gio/gdesktopappinfo.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include "protocol.h"

// Chromium-family browsers by executable name. On a fresh profile they
// open a first-run window ("make it your own", sign-in, the default
// browser question, a search engine choice) over or instead of the page;
// these switches skip it and change nothing on a profile already set up.
static bool chromium(const char *exe) {
	char *name = g_path_get_basename(exe);
	bool yes = !strcmp(name, "chromium") || !strcmp(name, "chromium-browser") ||
		!strcmp(name, "google-chrome") || !strcmp(name, "google-chrome-stable") ||
		!strcmp(name, "google-chrome-beta") || !strcmp(name, "chrome");
	g_free(name);
	return yes;
}

// With the session's accessibility switch on (GHOST_DESKTOP_ACCESSIBILITY,
// docs/benchmarks/2026-12-17-accessibility-evidence.md), a Chromium-family
// browser is told to build its accessibility tree: with no session bus it
// cannot see the standard org.a11y.Status signal, and ACCESSIBILITY_ENABLED
// alone exposes only its window. No debugging port, no extension.
static bool accessible(void) {
	const char *v = getenv("GHOST_DESKTOP_ACCESSIBILITY");
	return v && !strcmp(v, "on");
}

// An entry started over the session bus (DBusActivatable=true: Text Editor,
// Files) gets its window request as a message that is still on its way when
// the plain launch call returns, and the bus drops it when its sender is
// gone before the application is up: the application starts and no window
// opens. So the launcher stays until the request is answered, or for WAIT
// seconds. Nothing waits on the launcher itself (the compositor spawns it
// and moves on), and an entry started as a command answers at once.
#define WAIT 20

struct waiting {
	GMainLoop *loop;
	bool ok, folder;
};

static void answered(GObject *source, GAsyncResult *result, gpointer data) {
	struct waiting *w = data;
	w->ok = w->folder ? g_app_info_launch_default_for_uri_finish(result, NULL) :
		g_app_info_launch_uris_finish(G_APP_INFO(source), result, NULL);
	g_main_loop_quit(w->loop);
}

static gboolean waited(gpointer data) {
	g_main_loop_quit(data);
	return G_SOURCE_REMOVE;
}

// `app` with `uris` (none for a plain start), or with no `app` the default
// application for the one address in `folder`.
static bool launch(GAppInfo *app, GList *uris, const char *folder) {
	struct waiting w = {g_main_loop_new(NULL, false), false, !app};
	if (app) g_app_info_launch_uris_async(app, uris, NULL, NULL, answered, &w);
	else g_app_info_launch_default_for_uri_async(folder, NULL, NULL, answered, &w);
	g_timeout_add_seconds(WAIT, waited, w.loop);
	g_main_loop_run(w.loop);
	return w.ok;
}

// The installed session (install/launch.py) starts the browsers and Electron
// apps it knows through its wrapper, which adds the Wayland switches: a
// system entry is shadowed by one whose command begins with the wrapper, and
// a person's own entry gets a second one under "ghost-wayland-<id>". A lab
// session has neither, and everything below is then as it was.
#define WAYLAND_ENTRY "ghost-wayland-"

static bool wrapper(const char *exe) {
	char *name = g_path_get_basename(exe);
	bool yes = !strcmp(name, "ghost-ozone");
	g_free(name);
	return yes;
}

// Whether an entry's command begins with the wrapper. The entry's own
// "executable" is its first word with any quotes still on it, so the
// command is parsed as it will be run.
static bool wrapped(GAppInfo *app) {
	const char *line = g_app_info_get_commandline(app);
	char **args = NULL;
	if (!line || !g_shell_parse_argv(line, NULL, &args, NULL)) return false;
	bool yes = args[0] && wrapper(args[0]);
	g_strfreev(args);
	return yes;
}

// An entry by its id, the session's Wayland one first when there is one.
static GDesktopAppInfo *entry(const char *id) {
	char *wayland = g_strconcat(WAYLAND_ENTRY, id, NULL);
	GDesktopAppInfo *app = g_desktop_app_info_new(wayland);
	g_free(wayland);
	return app ? app : g_desktop_app_info_new(id);
}

// The default browser by its executable. Inside the installed session the
// wrapper is on the PATH, and a browser whose entry the session did not
// wrap is started through it all the same.
static void open_chromium(const char *exe, bool window, const char *uri) {
	const char *argv[9];
	int n = 0;
	char *ozone = g_find_program_in_path("ghost-ozone");
	if (ozone) argv[n++] = ozone;
	argv[n++] = exe;
	argv[n++] = "--no-first-run";
	argv[n++] = "--no-default-browser-check";
	argv[n++] = "--disable-search-engine-choice-screen";
	if (accessible()) argv[n++] = "--force-renderer-accessibility";
	if (window) argv[n++] = "--new-window";
	argv[n++] = uri;
	argv[n] = NULL;
	execvp(argv[0], (char **)argv);
}

// A Chromium-family browser's own desktop entry, started as the entry says
// (an `env` prefix and its settings, the entry's own switches) with the
// first-run switches added after the browser and the address in place of
// its URI field code, or after the rest when it has none (no address: the
// field codes are dropped, for a plain start). The session's wrapper before
// the browser is kept where it is. Never through a shell; the entry was
// found by its id, never given as a path. Returns only when the entry is
// not such a browser.
static void open_entry_chromium(GDesktopAppInfo *app, const char *uri, bool first_run,
		bool window) {
	const char *line = g_app_info_get_commandline(G_APP_INFO(app));
	char **args = NULL;
	if (!line || !g_shell_parse_argv(line, NULL, &args, NULL)) return;
	int at = args[0] && wrapper(args[0]) ? 1 : 0;
	if (args[at] && !strcmp(g_path_get_basename(args[at]), "env")) {
		for (++at; args[at] && (args[at][0] == '-' || strchr(args[at], '=')); ++at) {}
	}
	if (!args[at] || !chromium(args[at])) {
		g_strfreev(args);
		return;
	}
	GPtrArray *out = g_ptr_array_new();
	bool placed = false;
	for (int i = 0; args[i]; ++i) {
		const char *a = args[i];
		if (a[0] == '%' && a[1] && !a[2]) {
			// %u and %U take the address; every other field code is dropped.
			if ((a[1] == 'u' || a[1] == 'U') && !placed && uri) {
				g_ptr_array_add(out, (gpointer)uri);
				placed = true;
			}
			continue;
		}
		g_ptr_array_add(out, (gpointer)a);
		if (i == at) {
			if (first_run) {
				g_ptr_array_add(out, "--no-first-run");
				g_ptr_array_add(out, "--no-default-browser-check");
				g_ptr_array_add(out, "--disable-search-engine-choice-screen");
			}
			if (accessible()) g_ptr_array_add(out, "--force-renderer-accessibility");
			if (window) g_ptr_array_add(out, "--new-window");
		}
	}
	if (!placed && uri) g_ptr_array_add(out, (gpointer)uri);
	g_ptr_array_add(out, NULL);
	execvp(out->pdata[0], (char **)out->pdata);
	g_ptr_array_free(out, true);
	g_strfreev(args);
}

int main(int argc, char **argv) {
	char value[4001] = {0};
	if (argc != 2 || !fread(value, 1, 4000, stdin)) return 1;
	close(STDIN_FILENO);
	int kind = argv[1][0] - '0';
	if (kind == APPLICATION) {
		if (strchr(value, '/') || !g_str_has_suffix(value, ".desktop")) return 1;
		GDesktopAppInfo *app = entry(value);
		if (!app) return 1;
		// Only to add the accessibility switch: off, an entry starts as before,
		// and on it gets that one switch and nothing else.
		if (accessible()) open_entry_chromium(app, NULL, false, false);
		return !launch(G_APP_INFO(app), NULL, NULL);
	}
	if (kind == APP_URI) {
		char *uri = strchr(value, '\n');
		if (!uri) return 1;
		*uri++ = 0;
		if (strchr(value, '/') || !g_str_has_suffix(value, ".desktop")) return 1;
		GUri *parsed = g_uri_parse(uri, G_URI_FLAGS_NONE, NULL);
		if (!parsed || !g_uri_get_host(parsed) || !*g_uri_get_host(parsed) ||
				g_uri_get_userinfo(parsed) || (strcmp(g_uri_get_scheme(parsed), "https") &&
				strcmp(g_uri_get_scheme(parsed), "http"))) return 1;
		GDesktopAppInfo *app = entry(value);
		if (!app) return 1;
		// The person's browser by its own entry: a Chromium-family one is
		// started directly so it can skip its first-run window.
		open_entry_chromium(app, uri, true, false);
		GList *one = g_list_prepend(NULL, uri);
		return !launch(G_APP_INFO(app), one, NULL);
	}
	if (kind == LOCAL_FILE) {
		// A regular file in its default application, or a folder in the
		// file manager ("open my downloads folder").
		if (!g_path_is_absolute(value) ||
				!g_file_test(value, G_FILE_TEST_IS_REGULAR | G_FILE_TEST_IS_DIR)) return 1;
		char *uri = g_filename_to_uri(value, NULL, NULL);
		return !uri || !launch(NULL, NULL, uri);
	}
	GUri *uri = g_uri_parse(value, G_URI_FLAGS_NONE, NULL);
	if (!uri || !g_uri_get_host(uri) || !*g_uri_get_host(uri) || g_uri_get_userinfo(uri) ||
			(strcmp(g_uri_get_scheme(uri), "https") && strcmp(g_uri_get_scheme(uri), "http"))) return 1;
	GAppInfo *app = g_app_info_get_default_for_uri_scheme(g_uri_get_scheme(uri));
	if (!app) return 1;
	if (g_app_info_get_id(app)) {
		char *id = g_strconcat(WAYLAND_ENTRY, g_app_info_get_id(app), NULL);
		GDesktopAppInfo *wayland = g_desktop_app_info_new(id);
		g_free(id);
		if (wayland) app = G_APP_INFO(wayland);
	}
	// The session's wrapped entry: the browser is the word after the wrapper.
	if (G_IS_DESKTOP_APP_INFO(app) && wrapped(app)) {
		open_entry_chromium(G_DESKTOP_APP_INFO(app), value, true, kind == URL_WINDOW);
	}
	const char *exe = g_app_info_get_executable(app);
	if (!exe) return 1;
	char *name = g_path_get_basename(exe);
	if (!strcmp(name, "firefox")) {
		execlp(exe, exe, kind == URL_TAB ? "--new-tab" : "--new-window", value, NULL);
	} else if (chromium(exe)) {
		open_chromium(exe, kind == URL_WINDOW, value);
	}
	// Any other default browser opens the address its own way.
	GList *one = g_list_prepend(NULL, (gpointer)value);
	return !launch(app, one, NULL);
}
