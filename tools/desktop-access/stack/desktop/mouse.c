// Send input to the headless parent. The nested seat sees normal window events.
#include "../pointer.c"

void pos(int x, int y) {
    zwlr_virtual_pointer_v1_motion_absolute(pointer, 0, x, y, 1280, 720);
    zwlr_virtual_pointer_v1_frame(pointer);
    wl_display_roundtrip(display);
}

void btn(int code, int down) {
    zwlr_virtual_pointer_v1_button(pointer, 0, code, down);
    zwlr_virtual_pointer_v1_frame(pointer);
    wl_display_roundtrip(display);
}

void key(int code, int down) {
    zwp_virtual_keyboard_v1_key(keyboard, 0, code, down);
    wl_display_roundtrip(display);
}
