#pragma once
#include <stddef.h>
#include <stdint.h>

// Native little-endian 64-bit words. See README.md for lifetimes and units.
enum { CONTROL = 80, FRAMES, STOP, PIXELS };
// Any eventfd value revokes input. A spoken Stop also requests its
// compositor-owned receipt, even when ordinary cancellations coalesce.
#define SPOKEN_STOP (UINT64_C(1) << 32)
enum { STOP_RECEIPT_MS = 1200 };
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
// Protocol v2. `surface` binds the input to the surface the request resolved
// to: the keyboard destination for KEY, TAP and TEXT, the surface under the
// pointer for BUTTON, CLICK, WHEEL and AXIS (zero is refused for those), the
// surface at the destination for an optional MOVE check. `box` (x, y, width,
// height in buffer pixels of the output) is the target: a press needs the
// pointer inside it, and only damage inside it refuses the input.
struct request {
	uint64_t op, output, seq, epoch, generation, permit;
	int64_t a, b;
	uint64_t surface;
	uint16_t box[4];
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
// FIELDS answers one record per surface in INSPECT's order (bottom to top).
enum { FIELDS = 26 };
// WORK_AREA returns the i64 x, y, width, height in global logical units and
// the u64 identity of the fullscreen surface (zero if none). Same guard as WINDOWS.
enum { WORK_AREA = 27 };
// HIDE_DRAWING hides the transient drawing. MARKS_CLEAR consumes a permit.
// OVERLAY_RENDER reads the annotation layers and rendered strokes for a
// window on the exact output frame. With request b=1, reply words 4/5/6/10
// (hit/keyboard/pointer/text_serial in INSPECT) are the last painted LABEL's
// x/y/width/height in output buffer pixels; zero size means no visible LABEL.
// The two payload words stay layers and painted stroke count.
enum { HIDE_DRAWING = 28, MARKS_CLEAR, OVERLAY_RENDER };
// Field flags: an enabled text input on this surface; its content type is
// protected (password or PIN purpose, hidden or sensitive hint); the surface
// belongs to a password manager by application identity.
// For an unprotected enabled editor, SURROUNDING_KNOWN means the client
// supplies surrounding text; SURROUNDING_NONEMPTY means that snapshot
// contains at least one byte. No surrounding text or length leaves Sway.
enum { TEXT_ENABLED = 1, PROTECTED_INPUT = 2, PROTECTED_APP = 4,
	SURROUNDING_KNOWN = 8, SURROUNDING_NONEMPTY = 16 };
struct field {
	uint64_t surface, flags, purpose, hint, scale_milli, reserved;
	int64_t visible[4]; // left, top, right, bottom, global logical
	int64_t cursor[4];  // x, y, width, height, global logical; zero without an editor
};
enum placement { LEFT_HALF = 1, RIGHT_HALF, TOP_LEFT, TOP_RIGHT, BOTTOM_LEFT,
	BOTTOM_RIGHT, FILL, SEND_TO, SWAP, FRONT, MINIMIZE, RESTORE, CLOSE_VIEW, PAIR,
	FULLSCREEN_ON, FULLSCREEN_OFF };
// APP_URI opens an http(s) address in a named desktop entry: the literal is
// the desktop id, a newline, then the address (the person's browser role).
enum launch { APPLICATION = 1, URL_WINDOW, URL_TAB, LOCAL_FILE, APP_URI };
enum drag_phase { PRESS = 1, GLIDE, DROP };
enum { PANEL = 28, MAX_WINDOWS = 64 };
struct window_info {
	uint64_t id, output, focused, minimized;
	int64_t x, y, width, height;
	char name[64], app[64], title[128];
};
struct match_box { uint16_t x, y, width, height; };
struct overlay_ink { uint64_t anchor, count; uint32_t label[4]; };
enum { ANSWER_SLOTS = 2, ANSWER_TEXT = 3000, ANSWER_ITEMS = 32 };
struct answer_ink { uint64_t serial; uint32_t box[4]; };
struct overlay_state {
	uint64_t layers;
	size_t n_ink;
	struct overlay_ink ink[MAX_WINDOWS];
	struct answer_ink answers[ANSWER_SLOTS];
};

// PAIRED schedules one committed frame with a second, plain slot, on the
// named output, or on every output when output is zero (one request, the
// next frame of each). FRAME word 31 is one plus the number of geometry
// records, zero if absent. The plain slot also carries the frame's fields:
// a count word at FIELDS_AT, then that many field records (flagged surfaces
// only), written under the same sequence as the pixels.
enum { PAIRED = 25, GEOMETRY = SPRITE + 256 * 256 * 4 };
struct window_geometry {
	uint64_t id;
	int64_t x, y, width, height, radius, left, top, right, bottom;
};
enum { FIELDS_AT = GEOMETRY + MAX_WINDOWS * 80, MAX_FIELDS = 64 };
_Static_assert(FIELDS_AT == GEOMETRY + MAX_WINDOWS * sizeof(struct window_geometry), "fields follow geometry");
_Static_assert(FIELDS_AT + 8 + MAX_FIELDS * sizeof(struct field) <= SLOT, "fields fit");

// WORLD (31) answers the live desktop with no export guard: information for
// Ghost's model, never a binding for input. Reply tail: one world_head,
// `outputs` world_output records, then `windows` window_info records in
// WINDOWS' order (an output record, its windows bottom to top; minimized
// windows last with output zero), then one u64 process id per window
// record (zero for an output record). `windows` is MAX_WINDOWS + 1 when more
// did not fit; the records are then the first MAX_WINDOWS. The frame line
// carries a 256-byte WORLD_CHANGED notice (type 4, seq = the new serial)
// whenever any of it changes.
enum { WORLD = 31, WORLD_CHANGED = 4 };
struct world_head {
	uint64_t serial;
	uint64_t keyboard;       // keyboard destination surface, zero if none
	uint64_t field;          // that surface when it has a text input
	uint64_t field_flags;    // its FIELDS flags (TEXT_ENABLED, PROTECTED_*)
	uint64_t outputs, windows;
	uint64_t focused_output; // the focused workspace's output
	// What the person sees of Ghost's own lists: bits 0-15 the find
	// highlights on screen, 16-31 the application list's rows (zero when
	// hidden), 32-47 its page, 48-63 its pages.
	uint64_t visible;
};
struct world_output {
	uint64_t id;
	int64_t x, y, width, height, scale_milli, transform;
	int64_t work[4];         // usable area, global logical x, y, width, height
	uint64_t fullscreen;     // surface in the full-screen layer, zero if none
	char name[32];
};

// LAUNCHER (32) shows the application list on the output named in the
// header, or the focused one when it is zero: a = page, b = pages, the
// literal is the names in number order, one per line ending '\n', a
// leading 0x01 marking a running application. An empty literal hides it.
// Drawn over every window; never in the plain view; no input, no permit.
enum { LAUNCHER = 32 };

// CHORD (33): one named shortcut to the keyboard destination `surface`, as
// one operation: the modifiers in `b` (1 Ctrl, 2 Shift, 4 Alt, 8 Super)
// pressed, the key `a` (a Linux key code) tapped, the modifiers released,
// all in one turn of the loop, so Ghost never leaves one held. Bound like
// KEY: refused unless `surface` is the keyboard destination and visible.
// Like WINDOW it may name a WORLD answer's epoch with no export (sequence
// zero) but must name the destination's output.
enum { CHORD = 33 };

// FIELD_MATCHES (34): whether the keyboard destination's text field holds
// exactly some text, without the text leaving Sway. `surface` names the
// field Ghost typed into; the literal is the 32-byte SHA-256 of the
// expected text in UTF-8. Reply `hit` (`count` stays zero): 0 unknown (not the keyboard
// destination, no enabled text input, protected purpose, hint or
// application, a composition in progress (Ghost's COMPOSE pre-edit or an input
// method's),
// or the client sends no surrounding text), 1 equal, 2 not
// equal. Bounded by text-input-v3: a client reports at most 4000 bytes
// around the cursor, so a longer document compares unequal, never equal
// by mistake. No guard, no permit: information only, like WORLD.
enum { FIELD_MATCHES = 34, FIELD_UNKNOWN = 0, FIELD_EQUAL = 1, FIELD_DIFFERENT = 2 };
// ANSWER (37) changes presentation only. a is the kind, or 0 to retire
// transient feedback, -1 to dismiss all answers and the launcher, or -2
// to resolve the question. b is the duration in milliseconds (0 for a
// question). The payload is a u8 count, that many pairs of surface-local
// logical points, then literal UTF-8. A show returns its token in reply
// word 10. WORLD appends up to two answer facts with those same tokens.
enum { ANSWER = 37 };
enum answer_kind { ANSWER_NOTE = 1, ANSWER_QUESTION, ANSWER_TEXT_CARD,
	ANSWER_RECEIPT, ANSWER_POINT, ANSWER_NUMBERED, ANSWER_APPS };
struct answer_fact {
	uint64_t kind, anchor, output, showing;
	uint32_t ink[4];
	char text[3008];
	uint64_t token;
};
_Static_assert(sizeof(struct answer_fact) == 3064, "answer fact ABI");
// COMPOSE (35): live text in the keyboard destination's text input, shown
// the way an input method shows what it is composing (text-input v3
// pre-edit) and committed once. Bound like TEXT: `surface` must be the
// keyboard destination; never a protected field, never an X client (no
// pre-edit there: UNAVAILABLE, and the owner commits settled text with
// TEXT instead). Like CHORD it needs no export: sequence zero, the
// generation of a WORLD answer; the epoch is not checked, since the field
// token binds it more tightly. `a` is the action:
//   OPEN   answers a new token for the focused editor in reply word 4
//          (hit), its active text-input features in word 6 (pointer: 1
//          surrounding text, 2 content type, 4 cursor rectangle) and its
//          serial in word 10 (text_serial). Any earlier pre-edit is cleared.
//   SHOW   `b` the token. Literal: a compose_head, `commit` bytes to commit,
//          then the pre-edit (the rest; empty clears it), cursor at its end.
//          `replace` bytes before the cursor are deleted first, only where
//          the editor reports surrounding text (else UNAVAILABLE, nothing
//          sent). Some editors ignore the deletion (Chrome): the owner
//          checks with CHECK before committing anything after one. One
//          `done`: deletion, commit and pre-edit land together.
//   CANCEL `b` the token: the pre-edit cleared, committed text kept.
//   CHECK  `b` the token. Literal: the text Ghost expects just before the
//          cursor. Reply word 4: 0 unknown (the editor reports no
//          surrounding text), 1 the editor's last report ends with it, 2 it
//          does not; word 6 the features, plus 8 when surrounding text was
//          reported; word 10 the editor's commit count. Compared in Sway;
//          no text leaves it. Takes a permit, sends nothing to the editor.
// A token dies when its editor is disabled or destroyed or another editor
// takes the keyboard (CHANGED, nothing sent). Stop clears the pre-edit
// before anything else.
enum { COMPOSE = 35 };
enum compose_action { COMPOSE_OPEN = 1, COMPOSE_SHOW, COMPOSE_CANCEL, COMPOSE_CHECK };
struct compose_head { uint32_t replace, commit; };
