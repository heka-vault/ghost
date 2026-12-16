// Single-seat disposable fixtures only. Ignore all surrounding text.
#include "im.h"
#include <string.h>

typedef struct zwp_input_method_v2 IM;
static struct wl_display *display;
static struct wl_seat *seat;
static struct zwp_input_method_manager_v2 *manager;
static IM *im;
static int active, pending, unavailable;
static uint32_t serial;

static void global(void *ctx, struct wl_registry *r, uint32_t id, const char *name, uint32_t v) {
    if (!strcmp(name, wl_seat_interface.name))
        seat = wl_registry_bind(r, id, &wl_seat_interface, 1);
    if (!strcmp(name, zwp_input_method_manager_v2_interface.name))
        manager = wl_registry_bind(r, id, &zwp_input_method_manager_v2_interface, 1);
}

static void removed(void *ctx, struct wl_registry *r, uint32_t id) {}
static void enable(void *ctx, IM *m) { pending = 1; }
static void disable(void *ctx, IM *m) { pending = 0; }
static void text(void *ctx, IM *m, const char *s, uint32_t a, uint32_t b) {}
static void cause(void *ctx, IM *m, uint32_t why) {}
static void content(void *ctx, IM *m, uint32_t hint, uint32_t purpose) {}
static void done(void *ctx, IM *m) { active = pending; serial++; }
static void lost(void *ctx, IM *m) { unavailable = 1; }

int setup(void) {
    static const struct wl_registry_listener registry = {global, removed};
    static const struct zwp_input_method_v2_listener events = {
        enable, disable, text, cause, content, done, lost
    };
    display = wl_display_connect(NULL);
    if (!display) return 0;
    wl_registry_add_listener(wl_display_get_registry(display), &registry, NULL);
    if (wl_display_roundtrip(display) < 0 || !seat || !manager) return 0;
    im = zwp_input_method_manager_v2_get_input_method(manager, seat);
    zwp_input_method_v2_add_listener(im, &events, NULL);
    return wl_display_roundtrip(display) >= 0 && !unavailable;
}

int literal(const char *s) {
    if (wl_display_roundtrip(display) < 0 || !active || unavailable) return 0;
    zwp_input_method_v2_commit_string(im, s);
    zwp_input_method_v2_commit(im, serial);
    return wl_display_roundtrip(display) >= 0 ? 1 : -1;
}
