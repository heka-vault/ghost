// Headless Sway 1.11 only. Interpose at the renderer/seat boundary.
#define _GNU_SOURCE
#define WLR_USE_UNSTABLE
#include <dlfcn.h>
#include <stdio.h>
#include <assert.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include <wlr/types/wlr_buffer.h>
#include <wlr/types/wlr_cursor.h>
#include <wlr/types/wlr_output.h>
#include <wlr/types/wlr_seat.h>

static struct wlr_seat *seat;
static struct wlr_cursor *cursor;

struct wlr_seat *wlr_seat_create(struct wl_display *display, const char *name) {
    typeof(&wlr_seat_create) create = dlsym(RTLD_NEXT, "wlr_seat_create");
    return seat = create(display, name);
}

struct wlr_cursor *wlr_cursor_create(void) {
    typeof(&wlr_cursor_create) create = dlsym(RTLD_NEXT, "wlr_cursor_create");
    return cursor = create();
}

bool wlr_output_commit_state(struct wlr_output *output,
                             const struct wlr_output_state *state) {
    typeof(&wlr_output_commit_state) commit = dlsym(RTLD_NEXT, "wlr_output_commit_state");
    static int last = -1;
    void *data;
    uint32_t format;
    size_t stride;
    if (access("armed", F_OK) == 0 && seat && cursor && seat->pointer_state.focused_surface &&
        getenv("WLR_BACKENDS") && !strcmp(getenv("WLR_BACKENDS"), "headless") &&
        !strcmp(output->name, "HEADLESS-1") && state->buffer &&
        state->buffer->width == 800 && state->buffer->height == 600 &&
        wlr_buffer_begin_data_ptr_access(state->buffer, WLR_BUFFER_DATA_PTR_ACCESS_READ | WLR_BUFFER_DATA_PTR_ACCESS_WRITE,
                                         &data, &format, &stride)) {
        // Fixture pixman XRGB8888. Green distinguishes marker from red overlay test.
        int value = ((unsigned char *)data)[300 * stride + 400 * 4 + 1];
        // Paint only after sampling. The fixture damages the full marker each turn.
        if (access("paint", F_OK) == 0) {
            fprintf(stderr, "clean %d\n", value);
            for (int y = 290; y < 310; ++y) {
                uint32_t *row = (uint32_t *)((char *)data + y * stride);
                for (int x = 390; x < 410; ++x) row[x] = 0xffff0000;
            }
        }
        wlr_buffer_end_data_ptr_access(state->buffer);
        if ((value == 0 || value == 255) && last != value) {
            struct timespec now;
            clock_gettime(CLOCK_MONOTONIC, &now);
            long ns = now.tv_sec * 1000000000L + now.tv_nsec;
            last = value;
            int x = value ? 600 : 200;
            if (wlr_cursor_warp(cursor, NULL, x, 300)) {
                assert(cursor->x == x && cursor->y == 300);
                // Identity mapping only for the origin fullscreen fixture.
                wlr_seat_pointer_notify_motion(seat, ns / 1000000, x, 300);
                wlr_seat_pointer_notify_frame(seat);
                fprintf(stderr, "match %ld %d\n", ns, x);
            }
        }
    }
    return commit(output, state);
}
