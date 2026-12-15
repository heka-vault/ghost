// Private fixture only. The launcher passes a connected, headless Mutter FD.
#include <libei.h>
#include <linux/input-event-codes.h>
#include <poll.h>

static void key(struct ei *ctx, struct ei_device *kbd, unsigned code, bool down) {
    ei_device_keyboard_key(kbd, code, down);
    ei_device_frame(kbd, ei_now(ctx));
}

static void tap(struct ei *ctx, struct ei_device *kbd, unsigned code) {
    key(ctx, kbd, code, true);
    key(ctx, kbd, code, false);
}

// Exercise GtkIMContextSimple's Unicode input, including one supplementary scalar.
int type_fixture(int fd) {
    struct ei *ctx = ei_new_sender(NULL);
    if (ei_setup_backend_fd(ctx, fd) != 0)
        return 1;
    struct pollfd p = {ei_get_fd(ctx), POLLIN, 0};
    int status = 2;
    for (int i = 0; i < 50 && status; i++) {
        ei_dispatch(ctx);
        struct ei_event *ev;
        while ((ev = ei_get_event(ctx))) {
            if (ei_event_get_type(ev) == EI_EVENT_SEAT_ADDED)
                ei_seat_bind_capabilities(ei_event_get_seat(ev), EI_DEVICE_CAP_KEYBOARD, NULL);
            if (ei_event_get_type(ev) == EI_EVENT_DEVICE_RESUMED && status) {
                struct ei_device *kbd = ei_event_get_device(ev);
                if (ei_device_has_capability(kbd, EI_DEVICE_CAP_KEYBOARD)) {
                    ei_device_start_emulating(kbd, 1);
                    tap(ctx, kbd, KEY_A);
                    const unsigned codes[][6] = {
                        {KEY_4, KEY_E, KEY_2, KEY_D, KEY_ENTER},
                        {KEY_1, KEY_F, KEY_6, KEY_0, KEY_0, KEY_ENTER},
                    };
                    for (int row = 0; row < 2; row++) {
                        key(ctx, kbd, KEY_LEFTCTRL, true);
                        key(ctx, kbd, KEY_LEFTSHIFT, true);
                        tap(ctx, kbd, KEY_U);
                        key(ctx, kbd, KEY_LEFTSHIFT, false);
                        key(ctx, kbd, KEY_LEFTCTRL, false);
                        for (int j = 0; j < 6 && codes[row][j]; j++)
                            tap(ctx, kbd, codes[row][j]);
                    }
                    ei_device_stop_emulating(kbd);
                    status = 0;
                }
            }
            ei_event_unref(ev);
        }
        ei_dispatch(ctx);
        poll(&p, 1, 50);
    }
    ei_unref(ctx);
    return status;
}
