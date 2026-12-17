// Disposable session launcher. Never parse a shell command or a desktop
// file supplied as a path. A spawned process is not proof of a new window.
#include <gio/gdesktopappinfo.h>
#include <stdbool.h>
#include <stdio.h>
#include <unistd.h>
#include "protocol.h"

int main(int argc, char **argv) {
	char value[4001] = {0};
	if (argc != 2 || !fread(value, 1, 4000, stdin)) return 1;
	close(STDIN_FILENO);
	int kind = argv[1][0] - '0';
	if (kind == APPLICATION) {
		if (strchr(value, '/') || !g_str_has_suffix(value, ".desktop")) return 1;
		GDesktopAppInfo *app = g_desktop_app_info_new(value);
		return !app || !g_app_info_launch(G_APP_INFO(app), NULL, NULL, NULL);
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
		GDesktopAppInfo *app = g_desktop_app_info_new(value);
		if (!app) return 1;
		GList *one = g_list_prepend(NULL, uri);
		bool ok = g_app_info_launch_uris(G_APP_INFO(app), one, NULL, NULL);
		g_list_free(one);
		return !ok;
	}
	if (kind == LOCAL_FILE) {
		// A regular file in its default application, or a folder in the
		// file manager ("open my downloads folder").
		if (!g_path_is_absolute(value) ||
				!g_file_test(value, G_FILE_TEST_IS_REGULAR | G_FILE_TEST_IS_DIR)) return 1;
		char *uri = g_filename_to_uri(value, NULL, NULL);
		return !uri || !g_app_info_launch_default_for_uri(uri, NULL, NULL);
	}
	GUri *uri = g_uri_parse(value, G_URI_FLAGS_NONE, NULL);
	if (!uri || !g_uri_get_host(uri) || !*g_uri_get_host(uri) || g_uri_get_userinfo(uri) ||
			(strcmp(g_uri_get_scheme(uri), "https") && strcmp(g_uri_get_scheme(uri), "http"))) return 1;
	GAppInfo *app = g_app_info_get_default_for_uri_scheme(g_uri_get_scheme(uri));
	if (!app) return 1;
	const char *exe = g_app_info_get_executable(app);
	if (!exe) return 1;
	char *name = g_path_get_basename(exe);
	if (!strcmp(name, "firefox")) {
		execlp(exe, exe, kind == URL_TAB ? "--new-tab" : "--new-window", value, NULL);
	} else if (!strcmp(name, "chromium") || !strcmp(name, "google-chrome") ||
			!strcmp(name, "google-chrome-stable")) {
		if (kind == URL_WINDOW) execlp(exe, exe, "--new-window", value, NULL);
		else execlp(exe, exe, value, NULL);
	}
	// Any other default browser opens the address its own way.
	GList *one = g_list_prepend(NULL, (gpointer)value);
	bool ok = g_app_info_launch_uris(app, one, NULL, NULL);
	g_list_free(one);
	return !ok;
}
