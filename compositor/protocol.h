#pragma once
#include <stdint.h>

// Native little-endian 64-bit words. See README.md for lifetimes and units.
enum { CONTROL = 80, FRAMES, STOP, PIXELS };
enum { OUTPUTS = 4, SLOT = 36 * 1024 * 1024, SPRITE = 4096 * 2160 * 4 + 8 };
enum { FRAME = 1, PRESENT, REMOVED };
enum { SAMPLE = 1, MARK, MOVE, BUTTON, KEY, WHEEL, TEXT, HEARTBEAT, CLEAR, CLICK, TAP, RELATIVE, AXIS, INSPECT, DRAW, AUTHORIZE };
enum { SUBMITTED, CHANGED, UNAVAILABLE, UNCERTAIN };
struct frame {
	uint64_t type, output, seq, commit, ns, epoch, slot, skipped;
	int64_t x, y, width, height, scale_milli, transform, stride, format;
	int64_t left, top, right, bottom;
	int64_t cursor_x, cursor_y, hot_x, hot_y, sprite_w, sprite_h;
	uint64_t presented, refresh, flags, retrace, generation, reserved;
};
struct request {
	uint64_t op, output, seq, epoch, generation, permit;
	int64_t a, b;
	char literal[4001];
};
struct surface {
	uint64_t id, commit;
	int64_t x, y, width, height, left, top, right, bottom;
};
struct reply {
	uint64_t status, epoch, generation, serial, hit, keyboard, pointer, count;
	int64_t x, y;
	uint64_t text_serial, enabled;
	struct surface stack[128];
};

// DRAW replaces the complete display list. Each header precedes count
// buffer-space uint16_t x,y pairs and then bytes of literal UTF-8.
enum brush { NUMBER = 1, HIGHLIGHT, CIRCLE, ARROW, INK, LABEL, TRAIL, UNDERLINE, OUTLINE, FACTS };
struct stroke { uint8_t brush, count, number, bytes; };
struct point { uint16_t x, y; };

enum { WINDOWS = 17, WINDOW, LAUNCH, ANCHOR, LIST_MARKS, FIND, DRAG, SCAN };
enum placement { LEFT_HALF = 1, RIGHT_HALF, TOP_LEFT, TOP_RIGHT, BOTTOM_LEFT,
	BOTTOM_RIGHT, FILL, SEND_TO, SWAP, FRONT, MINIMIZE, RESTORE, CLOSE_VIEW, PAIR };
enum launch { APPLICATION = 1, URL_WINDOW, URL_TAB, LOCAL_FILE };
enum drag_phase { PRESS = 1, GLIDE, DROP };
enum { PANEL = 28, MAX_WINDOWS = 64 };
struct window_info {
	uint64_t id, output, focused, minimized;
	int64_t x, y, width, height;
	char name[64], app[64], title[128];
};
struct match_box { uint16_t x, y, width, height; };

// PAIRED schedules one committed frame with a second, plain slot.
// FRAME word 31 is one plus the number of geometry records, zero if absent.
enum { PAIRED = 25, GEOMETRY = SPRITE + 256 * 256 * 4 };
struct window_geometry {
	uint64_t id;
	int64_t x, y, width, height, radius, left, top, right, bottom;
};
_Static_assert(GEOMETRY + MAX_WINDOWS * sizeof(struct window_geometry) <= SLOT, "geometry fits");
