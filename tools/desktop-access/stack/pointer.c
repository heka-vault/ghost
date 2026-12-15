#define _GNU_SOURCE
#include <stdlib.h>
#include <sys/mman.h>
#include <unistd.h>
#include <xkbcommon/xkbcommon.h>
#include "keyboard.h"
static struct wl_seat *seat;
static struct zwp_virtual_keyboard_manager_v1 *manager;
static struct zwp_virtual_keyboard_v1 *keyboard;
// Keep a virtual pointer alive so GTK can bind wl_pointer on an otherwise empty seat.
#include <assert.h>
#include <string.h>
#include "pointer.h"

static struct zwlr_virtual_pointer_v1 *pointer;
static struct wl_display *display;

static void bind_global(void *unused, struct wl_registry *reg, uint32_t id,
                        const char *name, uint32_t version) {
    if (!strcmp(name, wl_seat_interface.name))
        seat = wl_registry_bind(reg, id, &wl_seat_interface, 1);
    if (!strcmp(name, zwp_virtual_keyboard_manager_v1_interface.name))
        manager = wl_registry_bind(reg, id, &zwp_virtual_keyboard_manager_v1_interface, 1);
    if (!strcmp(name, zwlr_virtual_pointer_manager_v1_interface.name)) {
        struct zwlr_virtual_pointer_manager_v1 *manager =
            wl_registry_bind(reg, id, &zwlr_virtual_pointer_manager_v1_interface, 1);
        pointer = zwlr_virtual_pointer_manager_v1_create_virtual_pointer(manager, NULL);
    }
}

static void removed(void *unused, struct wl_registry *reg, uint32_t id) {}

void setup(void) {
    static const struct wl_registry_listener listener = {bind_global, removed};
    display = wl_display_connect(NULL);
    assert(display);
    wl_registry_add_listener(wl_display_get_registry(display), &listener, NULL);
    wl_display_roundtrip(display);
    assert(pointer);
    assert(manager && seat);
    keyboard = zwp_virtual_keyboard_manager_v1_create_virtual_keyboard(manager, seat);
    struct xkb_context *ctx = xkb_context_new(0);
    struct xkb_keymap *map = xkb_keymap_new_from_names(ctx, NULL, 0);
    char *layout = xkb_keymap_get_as_string(map, XKB_KEYMAP_FORMAT_TEXT_V1);
    int fd = memfd_create("layout", MFD_CLOEXEC);
    size_t size = strlen(layout) + 1;
    assert(write(fd, layout, size) == (ssize_t)size);
    zwp_virtual_keyboard_v1_keymap(keyboard, WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1, fd, size);
    close(fd);
    free(layout);
    xkb_keymap_unref(map);
    xkb_context_unref(ctx);
    wl_display_roundtrip(display);
}

void move(int x, int y) {
    zwlr_virtual_pointer_v1_motion_absolute(pointer, 0, x, y, 1600, 600);
    zwlr_virtual_pointer_v1_frame(pointer);
    wl_display_flush(display);
}

void button(int down) {
    zwlr_virtual_pointer_v1_button(pointer, 0, 272, down);
    zwlr_virtual_pointer_v1_frame(pointer);
    wl_display_flush(display);
}

void paste(void) {
    zwp_virtual_keyboard_v1_modifiers(keyboard, 4, 0, 0, 0);
    zwp_virtual_keyboard_v1_key(keyboard, 0, 47, 1);
    zwp_virtual_keyboard_v1_key(keyboard, 0, 47, 0);
    zwp_virtual_keyboard_v1_modifiers(keyboard, 0, 0, 0, 0);
    wl_display_flush(display);
}

// Return the seat to its persistent US map after a transient wtype keyboard.
void restore(void) {
    zwp_virtual_keyboard_v1_key(keyboard, 0, 42, 1);
    zwp_virtual_keyboard_v1_key(keyboard, 0, 42, 0);
    wl_display_roundtrip(display);
}
