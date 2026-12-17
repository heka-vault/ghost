#define _GNU_SOURCE
#include "ghost.h"
#ifdef GHOST_LAB
#include "sway/commands.h"
#include "sway/desktop/transaction.h"
#endif
#include "protocol.h"
#include <drm_fourcc.h>
#include <fcntl.h>
#include <poll.h>
#include <stddef.h>
#include <glib.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/prctl.h>
#include <sys/socket.h>
#include <unistd.h>
#include <wlr/backend.h>
#include <wlr/interfaces/wlr_keyboard.h>
#include <wlr/interfaces/wlr_pointer.h>
#include <wlr/render/pass.h>
#include <wlr/render/swapchain.h>
#include <wlr/render/wlr_texture.h>
#include <wlr/types/wlr_buffer.h>
#include <wlr/types/wlr_cursor.h>
#include <wlr/types/wlr_data_device.h>
#include <wlr/types/wlr_output_layout.h>
#include "sway/input/cursor.h"
#include "sway/input/input-manager.h"
#include "sway/input/seat.h"
#include "sway/output.h"
#include "sway/server.h"
#include "sway/tree/root.h"
#include "sway/tree/workspace.h"
#include "sway/xwayland.h"

_Static_assert(sizeof(struct frame) == 256, "frame ABI");
_Static_assert(offsetof(struct request, literal) == 80, "request ABI");
_Static_assert(sizeof(struct field) == 112, "field ABI");
enum { HEAD = offsetof(struct request, literal) };
_Static_assert(offsetof(struct reply, stack) == 96, "reply ABI");
_Static_assert(sizeof(struct surface) == 80, "surface ABI");

static struct sway_seat *seat;
static void world_soon(void);
static void repaint(void);
static struct sway_output *slots[OUTPUTS];
static struct {
	uint64_t seq;
	uint32_t commit;
	struct overlay_state overlay;
} rendered[OUTPUTS];
static uint64_t generation = 1, epoch = 1, sequence;
static bool connected, authorized = true;
enum { BROKER = 85 };

// Exports an input may name (README, "Fresh evidence"). Per output slot,
// the last EXPORTS exports and the scene damage that reached the output
// since each. An input on any of them is current while the epoch holds and
// nothing changed inside its box since that export: a still screen keeps
// its evidence however many frames Ghost's own samples, pairs or a caret
// elsewhere repaint, and however slowly a software renderer delivers them.
enum { EXPORTS = 16 };
// The oldest export an input may still name. Damage, the epoch and the
// generation decide; this only bounds how long one record is trusted. On a
// loop as slow as one second a reply, a look and the press are four or
// five requests apart.
static const uint64_t EVIDENCE_NS = 10000000000;
static struct export_record {
	uint64_t seq, ns, epoch;
	bool early;
	pixman_region32_t since;
} exports[OUTPUTS][EXPORTS];
static int export_next[OUTPUTS];
static bool exports_ready;

static void exports_init(void) {
	if (exports_ready) return;
	for (int i = 0; i < OUTPUTS; ++i) {
		for (int k = 0; k < EXPORTS; ++k) pixman_region32_init(&exports[i][k].since);
	}
	exports_ready = true;
}

static void exports_forget(int slot) {
	exports_init();
	for (int k = 0; k < EXPORTS; ++k) {
		exports[slot][k].seq = 0;
		pixman_region32_clear(&exports[slot][k].since);
	}
}

#ifdef GHOST_LAB
// Slow-machine lab only (compositor/README.md): a busy event loop before
// each control request, and a slow export, in milliseconds.
static unsigned lab_reply_delay_ms, lab_frame_delay_ms;
static unsigned lab_env(const char *name) {
	const char *v = getenv(name);
	return v ? (unsigned)strtoul(v, NULL, 10) : 0;
}
#endif
static struct request mark;
static void observe(void);
static bool held[768];
static struct { uint64_t id; double x, y; uint32_t press_serial; bool starting; } drag;

static bool owned_data_drag(struct wlr_seat *s) {
	struct wlr_drag *active = s->drag;
	return drag.id && held[272] && drag.press_serial && active &&
		s->drag_serial == drag.press_serial && active->grab_type == WLR_DRAG_GRAB_KEYBOARD_POINTER &&
		s->pointer_state.grab == &active->pointer_grab && s->keyboard_state.grab == &active->keyboard_grab;
}
#ifdef GHOST_FX
// One pending pair per output slot, so a single request pairs every output.
static bool pair_pending[OUTPUTS];
#endif

static uint64_t ns(struct timespec t) {
	return (uint64_t)t.tv_sec * 1000000000 + t.tv_nsec;
}

static uint64_t now(void) {
	struct timespec t;
	clock_gettime(CLOCK_MONOTONIC, &t);
	return ns(t);
}

static void publish(struct sway_output *o, struct frame *f) {
	if (!connected || server.session_lock.lock) return;
	f->output = o->node.id;
	f->skipped = o->ghost_lost;
	f->generation = generation;
	if (send(FRAMES, f, sizeof(*f), MSG_DONTWAIT | MSG_NOSIGNAL) < 0) {
		o->ghost_lost++;
	}
}

void ghost_remove(struct sway_output *o) {
	o->scene_output->ghost_dirty = NULL;
	if (o->ghost_idle) wl_event_source_remove(o->ghost_idle);
	publish(o, &(struct frame){.type = REMOVED});
	wlr_swapchain_destroy(o->ghost_clean);
	for (int i = 0; i < OUTPUTS; ++i) {
		if (slots[i] == o) {
			slots[i] = NULL;
			rendered[i].seq = 0;
			exports_forget(i);
#ifdef GHOST_FX
			pair_pending[i] = false;
#endif
		}
	}
}

void ghost_present(struct sway_output *o, struct wlr_output_event_present *p) {
	publish(o, &(struct frame){.type = PRESENT, .commit = p->commit_seq,
		.ns = ns(p->when), .presented = p->presented, .refresh = p->refresh,
		.flags = p->flags, .retrace = p->seq});
}

static int slot_for(struct sway_output *o) {
	for (int i = 0; i < OUTPUTS; ++i) {
		if (slots[i] == o) return i;
	}
	for (int i = 0; i < OUTPUTS; ++i) {
		if (!slots[i]) {
			slots[i] = o;
			return i;
		}
	}
	return -1;
}

static void sprite(struct wlr_output *out, struct frame *f, off_t base) {
	struct wlr_output_cursor *c;
	wl_list_for_each(c, &out->cursors, link) {
		struct wlr_texture *t = c->texture;
		if (!c->enabled || !c->visible || !t || t->width > 256 || t->height > 256) continue;
		size_t bytes = 4 * t->width * t->height;
		void *pixels = malloc(bytes);
		if (pixels && wlr_texture_read_pixels(t, &(struct wlr_texture_read_pixels_options){
				.data = pixels, .format = DRM_FORMAT_ARGB8888, .stride = 4 * t->width})
				&& pwrite(PIXELS, pixels, bytes, base + SPRITE) == (ssize_t)bytes) {
			f->sprite_w = t->width;
			f->sprite_h = t->height;
			f->hot_x = c->hotspot_x;
			f->hot_y = c->hotspot_y;
		}
		free(pixels);
		break;
	}
}

#ifdef GHOST_FX
static size_t geometry(struct sway_output *o, struct window_geometry *records);
static size_t flagged_fields(struct field *out, size_t max);

static void plain(struct sway_output *o, struct frame *f, void *pixels, size_t size) {
	if (!f->commit || !pair_pending[f->slot]) return;
	pair_pending[f->slot] = false;
	struct wlr_swapchain *chain = NULL;
	if (!wlr_output_configure_primary_swapchain(o->wlr_output, NULL, &chain)) return;
	struct wlr_buffer *buf = wlr_swapchain_acquire(chain);
	if (buf && buf->width == f->width && buf->height == f->height &&
			ghost_render_plain(o->scene_output, buf)) {
		struct wlr_texture *texture = wlr_texture_from_buffer(o->wlr_output->renderer, buf);
		struct window_geometry records[MAX_WINDOWS];
		size_t count = geometry(o, records);
		size_t bytes = count * sizeof(*records);
		// The frame's own fields, so a protected input is known with the
		// very pixels that show it (README, "Protected fields").
		struct field fields[MAX_FIELDS];
		uint64_t flagged = flagged_fields(fields, MAX_FIELDS);
		size_t field_bytes = flagged * sizeof(*fields);
		off_t base = (OUTPUTS + f->slot) * SLOT;
		if (texture && wlr_texture_read_pixels(texture,
				&(struct wlr_texture_read_pixels_options){.format = f->format,
					.stride = f->stride, .data = pixels}) &&
				pwrite(PIXELS, &(uint64_t){0}, 8, base) == 8 &&
				pwrite(PIXELS, pixels, size, base + 8) == (ssize_t)size &&
				pwrite(PIXELS, records, bytes, base + GEOMETRY) == (ssize_t)bytes &&
				pwrite(PIXELS, &flagged, 8, base + FIELDS_AT) == 8 &&
				pwrite(PIXELS, fields, field_bytes, base + FIELDS_AT + 8) == (ssize_t)field_bytes &&
				pwrite(PIXELS, &f->seq, 8, base) == 8) f->reserved = count + 1;
		if (texture) wlr_texture_destroy(texture);
	}
	if (buf) wlr_buffer_unlock(buf);
	wlr_swapchain_destroy(chain);
}
#endif

static void capture(struct sway_output *o, struct wlr_output_state *state) {
	struct wlr_output *out = o->wlr_output;
	struct wlr_buffer *buf = state->buffer;
	int slot = slot_for(o);
#ifdef GHOST_LAB
	// Once per frame cycle: the first output's displayed frame only, never
	// a preview, so the delay is per cycle rather than per capture. It
	// still holds Sway's loop, as a slow renderer does.
	if (lab_frame_delay_ms && slot == 0 && !o->scene_output->ghost_preview) {
		usleep(lab_frame_delay_ms * 1000);
	}
#endif
	// Every earlier export of this output learns what this frame changed,
	// before anything below can fail: the frame's buffer damage and any
	// still pending in the ring. Both over-approximate; neither misses.
	if (slot >= 0) {
		exports_init();
		for (int k = 0; k < EXPORTS; ++k) {
			struct export_record *e = &exports[slot][k];
			if (!e->seq) continue;
			pixman_region32_union(&e->since, &e->since, &state->damage);
			pixman_region32_union(&e->since, &e->since, &o->scene_output->damage_ring.current);
		}
	}
	if (ghost_found_damaged(o->node.id, &state->damage, buf->width, buf->height)) world_soon();
	observe();
	o->ghost_seq = 0;
	if (slot < 0 || buf->width > 4096 || buf->height > 2160) {
		o->ghost_lost++;
		return;
	}
	void *pixels;
#ifdef GHOST_FX
	// A GBM swapchain need not be CPU-mappable. Read the composed texture
	// before opening the separate presentation pass.
	uint32_t fmt = DRM_FORMAT_ARGB8888;
	size_t stride = buf->width * 4;
	struct wlr_texture *texture = wlr_texture_from_buffer(out->renderer, buf);
	pixels = malloc(stride * buf->height);
	bool read = texture && pixels && wlr_texture_read_pixels(texture,
		&(struct wlr_texture_read_pixels_options){.format = fmt, .stride = stride, .data = pixels});
	if (texture) wlr_texture_destroy(texture);
	if (!read) {
		free(pixels);
		o->ghost_lost++;
		return;
	}
#else
	uint32_t fmt;
	size_t stride;
	if (!wlr_buffer_begin_data_ptr_access(buf, WLR_BUFFER_DATA_PTR_ACCESS_READ,
			&pixels, &fmt, &stride)) {
		o->ghost_lost++;
		return;
	}
#endif
	pixman_box32_t *d = pixman_region32_extents(&state->damage);
	struct wlr_cursor *c = seat->cursor->cursor;
	struct frame f = {.type = FRAME, .seq = ++sequence,
		.commit = o->scene_output->ghost_preview ? 0 : out->commit_seq + 1,
		.ns = now(), .epoch = epoch, .slot = slot, .x = o->lx, .y = o->ly,
		.width = buf->width, .height = buf->height, .scale_milli = out->scale * 1000,
		.transform = out->transform, .stride = stride, .format = fmt,
		.left = d->x1, .top = d->y1, .right = d->x2, .bottom = d->y2,
		.cursor_x = c->x * 1000, .cursor_y = c->y * 1000};
	off_t base = slot * SLOT;
	size_t size = stride * buf->height;
	// Zero while writing. Readers check the unique sequence before AND after copying.
	if ((fmt == DRM_FORMAT_XRGB8888 || fmt == DRM_FORMAT_ARGB8888) &&
			stride <= 4096 * 4 && pwrite(PIXELS, &(uint64_t){0}, 8, base) == 8 &&
			pwrite(PIXELS, pixels, size, base + 8) == (ssize_t)size) {
#ifdef GHOST_FX
		plain(o, &f, pixels, size);
#endif
		sprite(out, &f, base);
		if (pwrite(PIXELS, &f.seq, 8, base) == 8) {
			o->ghost_seq = f.seq;
			o->ghost_early = o->scene_output->ghost_preview;
			o->ghost_sample = f.ns;
			o->ghost_epoch = f.epoch;
			struct export_record *e = &exports[slot][export_next[slot]];
			export_next[slot] = (export_next[slot] + 1) % EXPORTS;
			e->seq = f.seq;
			e->ns = f.ns;
			e->epoch = f.epoch;
			e->early = o->ghost_early;
			pixman_region32_clear(&e->since);
			// FRAME reuses the three presentation-only words for monotonic timing.
			f.presented = ns(o->scene_output->ghost_damage);
			f.refresh = ns(o->scene_output->ghost_compose);
			f.flags = now();
			publish(o, &f);
		}
	}
#ifdef GHOST_FX
	free(pixels);
#else
	wlr_buffer_end_data_ptr_access(buf);
#endif
	if (!o->ghost_seq) o->ghost_lost++;
}

// Observe new client pixels without waiting for the next display frame.
// This pass neither commits the output nor sends client frame callbacks.
static void preview(void *data) {
	struct sway_output *o = data;
	o->ghost_idle = NULL;
	struct wlr_scene_output *scene = o->scene_output;
	if (!connected || !o->enabled || server.session_lock.lock || !o->wlr_output->frame_pending ||
			!o->ghost_clean || !pixman_region32_not_empty(&scene->damage_ring.current)) return;
	struct wlr_output_state state;
	wlr_output_state_init(&state);
	struct wlr_scene_output_state_options opts = {.omit_cursor = true,
		.swapchain = o->ghost_clean, .color_transform = o->color_transform};
	if (o->ghost_clean->width == o->wlr_output->width && o->ghost_clean->height == o->wlr_output->height) {
		scene->ghost_preview = true;
#ifdef GHOST_FX
		output_configure_scene(o, &root->root_scene->tree.node, false, NULL);
#else
		output_configure_scene(o, &root->root_scene->tree.node, 1.0f);
#endif
		clock_gettime(CLOCK_MONOTONIC, &scene->ghost_compose);
		if (wlr_scene_output_build_state(scene, &state, &opts)) capture(o, &state);
		scene->ghost_preview = false;
	}
	wlr_output_state_finish(&state);
}

void ghost_dirty(struct wlr_scene_output *scene) {
	struct sway_output *o = scene->output->data;
	if (connected && o && o->enabled && scene->output->frame_pending &&
			!o->ghost_idle && !scene->ghost_preview) {
		o->ghost_idle = wl_event_loop_add_idle(server.wl_event_loop, preview, o);
	}
}

bool ghost_render(struct sway_output *o, struct wlr_output_state *state) {
	struct wlr_output *out = o->wlr_output;
	if (connected && !server.session_lock.lock) {
		capture(o, state);
	} else {
		// Damage this frame consumes is seen by no record: trust none.
		for (int i = 0; i < OUTPUTS; ++i) {
			if (slots[i] == o) exports_forget(i);
		}
	}
	struct overlay_state overlay_state = {0};
	struct wlr_texture *clean = wlr_texture_from_buffer(out->renderer, state->buffer);
	if (!clean) {
		o->ghost_seq = 0;
		return false;
	}
#ifdef GHOST_FX
	struct wlr_texture *overlay = NULL;
	if (connected && !server.session_lock.lock && !ghost_overlay(o, &overlay, &overlay_state)) {
		wlr_texture_destroy(clean);
		o->ghost_seq = 0;
		return false;
	}
#endif
	struct wlr_render_pass *pass = wlr_output_begin_render_pass(out, state, NULL);
	if (!pass) {
#ifdef GHOST_FX
		if (overlay) wlr_texture_destroy(overlay);
#endif
		o->ghost_seq = 0;
		wlr_texture_destroy(clean);
		return false;
	}
	wlr_render_pass_add_texture(pass, &(struct wlr_render_texture_options){.texture = clean});
	if (connected && !server.session_lock.lock) {
		wlr_render_pass_add_rect(pass, &(struct wlr_render_rect_options){
			.box = {2, 2, 8, 8}, .color = {0, 1, 0, 1}});
		if (mark.output == o->node.id) {
			wlr_render_pass_add_rect(pass, &(struct wlr_render_rect_options){
				.box = {mark.a - 10, mark.b - 10, 20, 20}, .color = {1, 0, 0, 1}});
		}
	}
	wlr_output_add_software_cursors_to_render_pass(out, pass, NULL);
#ifdef GHOST_FX
	if (overlay) wlr_render_pass_add_texture(pass, &(struct wlr_render_texture_options){.texture = overlay});
	bool ok = wlr_render_pass_submit(pass);
	if (overlay) wlr_texture_destroy(overlay);
#else
	bool ok = wlr_render_pass_submit(pass);
	if (ok && connected && !server.session_lock.lock) ok = ghost_paint(o, state->buffer, &overlay_state);
#endif
	if (!ok) o->ghost_seq = 0;
	for (int i = 0; ok && o->ghost_seq && i < OUTPUTS; ++i) {
		if (slots[i] != o) continue;
		if (memcmp(rendered[i].overlay.answers, overlay_state.answers,
				sizeof(overlay_state.answers))) world_soon();
		rendered[i].seq = o->ghost_seq;
		rendered[i].commit = out->commit_seq + 1;
		rendered[i].overlay = overlay_state;
		break;
	}
	wlr_texture_destroy(clean);
	pixman_region32_t full;
	pixman_region32_init_rect(&full, 0, 0, out->width, out->height);
	wlr_output_state_set_damage(state, &full);
	pixman_region32_fini(&full);
	return ok;
}

void ghost_prepare(void) {
	if (prctl(PR_SET_DUMPABLE, 0) < 0) abort();
	for (int fd = CONTROL; fd <= BROKER; ++fd) {
		if (fcntl(fd, F_SETFD, FD_CLOEXEC) < 0) abort();
	}
}

static void repaint(void) {
	struct sway_output *o;
	wl_list_for_each(o, &root->all_outputs, link) {
		if (o->enabled) wlr_output_schedule_frame(o->wlr_output);
	}
}

static struct wlr_pointer pointer;
static struct wlr_keyboard keyboard;
static struct reply view;
static struct wlr_text_input_v3 *editor;
static uint64_t last_permit, serial;
static bool axis[2];

static uint64_t identity(struct wlr_surface *surface) {
	static uint64_t next;
	if (!surface) return 0;
	if (!surface->ghost_id) surface->ghost_id = ++next;
	return surface->ghost_id;
}

#include "windows.inc"

// A password manager by its application identity, lower case. The surface
// is protected whole; nothing it shows is read or sent.
static bool protected_app(struct wlr_surface *surface) {
	struct wlr_surface *top = wlr_surface_get_root_surface(surface);
	struct sway_view *v = top ? view_from_wlr_surface(top) : NULL;
	const char *id = v ? (view_get_app_id(v) ?: view_get_class(v)) : NULL;
	if (!id) return false;
	static const char *managers[] = {"keepass", "bitwarden", "1password", "seahorse",
		"enpass", "kwallet", "passwordsafe", "lastpass", "dashlane", "nordpass",
		"protonpass", "proton-pass", "proton.pass", "org.gnome.world.secrets",
		"keeper", "gopass", "qtpass", "authenticator", "org.gnome.keyring"};
	char *lower = g_ascii_strdown(id, -1);
	bool found = false;
	for (size_t i = 0; !found && i < sizeof(managers) / sizeof(*managers); ++i) {
		found = strstr(lower, managers[i]) != NULL;
	}
	g_free(lower);
	return found;
}

#include "compose.inc"

struct field_walk {
	struct field *out;
	size_t max, n;
	bool flagged;
};

static void field_of(struct wlr_scene_buffer *buf, int x, int y, void *data) {
	struct field_walk *w = data;
	struct wlr_scene_surface *s = wlr_scene_surface_try_from_buffer(buf);
	if (!s || w->n >= w->max) return;
	struct wlr_box clip;
	wlr_scene_node_visible_bounds(&buf->node, &clip);
	struct field f = {.surface = identity(s->surface),
		.scale_milli = (uint64_t)s->surface->current.scale * 1000,
		.visible = {clip.x, clip.y, clip.x + clip.width, clip.y + clip.height}};
	if (protected_app(s->surface)) f.flags |= PROTECTED_APP;
	struct sway_text_input *t;
	wl_list_for_each(t, &seat->im_relay.text_inputs, link) {
		struct wlr_text_input_v3 *in = t->input;
		if (in->focused_surface != s->surface || !in->current_enabled) continue;
		f.flags |= TEXT_ENABLED;
		f.purpose = in->current.content_type.purpose;
		f.hint = in->current.content_type.hint;
		// Purpose password (8) or PIN (9); hint hidden text (64) or sensitive data (128).
		if (f.purpose == 8 || f.purpose == 9 || (f.hint & (64 | 128))) f.flags |= PROTECTED_INPUT;
		if (!(f.flags & (PROTECTED_INPUT | PROTECTED_APP)) &&
				s->surface == seat->wlr_seat->keyboard_state.focused_surface &&
				in->current.surrounding.text) {
			f.flags |= SURROUNDING_KNOWN;
			if (in->current.surrounding.text[0]) f.flags |= SURROUNDING_NONEMPTY;
		}
		struct wlr_box c = in->current.cursor_rectangle;
		f.cursor[0] = x + c.x;
		f.cursor[1] = y + c.y;
		f.cursor[2] = c.width;
		f.cursor[3] = c.height;
	}
	if (f.flags & (PROTECTED_INPUT | PROTECTED_APP)) {
		f.flags &= ~(SURROUNDING_KNOWN | SURROUNDING_NONEMPTY);
	}
	if (!w->flagged || f.flags) w->out[w->n++] = f;
}

// FIELD_MATCHES: compare the keyboard field's surrounding text with the
// expected text's digest. Only the answer leaves; never the text, its
// length or its digest.
static uint64_t field_matches(uint64_t surface, const char *digest, size_t n) {
	struct wlr_surface *focus = seat->wlr_seat->keyboard_state.focused_surface;
	if (n != 32 || !focus || identity(focus) != surface || protected_app(focus)) {
		return FIELD_UNKNOWN;
	}
	// A composition in progress is not in the surrounding text until it is
	// committed: never read that state as not equal.
	struct wlr_input_method_v2 *im = seat->im_relay.input_method;
	if (im && im->current.preedit.text && im->current.preedit.text[0]) return FIELD_UNKNOWN;
	struct sway_text_input *t;
	wl_list_for_each(t, &seat->im_relay.text_inputs, link) {
		struct wlr_text_input_v3 *in = t->input;
		if (in->focused_surface != focus || !in->current_enabled) continue;
		uint32_t purpose = in->current.content_type.purpose;
		uint32_t hint = in->current.content_type.hint;
		// Ghost's own live text is shown as pre-edit, not yet committed.
		if (purpose == 8 || purpose == 9 || (hint & (64 | 128)) || !in->current.surrounding.text ||
				ghost_composing(in)) {
			return FIELD_UNKNOWN;
		}
		const char *text = in->current.surrounding.text;
		guint8 got[32];
		gsize len = sizeof(got);
		GChecksum *sum = g_checksum_new(G_CHECKSUM_SHA256);
		g_checksum_update(sum, (const guchar *)text, strlen(text));
		g_checksum_get_digest(sum, got, &len);
		g_checksum_free(sum);
		return len == 32 && memcmp(got, digest, 32) == 0 ? FIELD_EQUAL : FIELD_DIFFERENT;
	}
	return FIELD_UNKNOWN;
}

static size_t walk_fields(struct field *out, size_t max, bool flagged) {
	struct field_walk walk = {out, max, 0, flagged};
	wlr_scene_node_for_each_buffer(&root->root_scene->tree.node, field_of, &walk);
	return walk.n;
}

// All rectangles here are in output-local logical units. Resolve the
// anchor on every paint so the answer follows the window across outputs.
bool ghost_answer_area(struct sway_output *o, uint64_t anchor, struct wlr_box *work,
		struct wlr_box *subject, struct wlr_box *field) {
	*work = work_area(o);
	work->x -= o->lx;
	work->y -= o->ly;
	*subject = (struct wlr_box){0};
	*field = (struct wlr_box){0};
	if (anchor) {
		struct sway_container *c = root_find_container(by_id, &anchor);
		struct sway_workspace *ws = o->current.active_workspace;
		struct sway_container *full = root->fullscreen_global ?: (ws ? ws->current.fullscreen : NULL);
		if (!c || !ws || c->current.workspace != ws || (full && full != c)) return false;
		*subject = bounds(c);
		subject->x -= o->lx;
		subject->y -= o->ly;
	}
	struct wlr_surface *focused = seat->wlr_seat->keyboard_state.focused_surface;
	if (!focused) return true;
	uint64_t keyboard = identity(focused);
	struct field fields[MAX_FIELDS];
	size_t n = walk_fields(fields, MAX_FIELDS, true);
	for (size_t i = 0; i < n; ++i) {
		const struct field *f = &fields[i];
		if (f->surface != keyboard || !(f->flags & TEXT_ENABLED)) continue;
		if (f->cursor[2] > 0 || f->cursor[3] > 0) {
			*field = (struct wlr_box){f->visible[0] - o->lx, f->cursor[1] - o->ly - 30,
				f->visible[2] - f->visible[0], f->cursor[3] + 60};
		} else {
			*field = (struct wlr_box){f->visible[0] - o->lx, f->visible[1] - o->ly,
				f->visible[2] - f->visible[0], f->visible[3] - f->visible[1]};
		}
		break;
	}
	return true;
}

#ifdef GHOST_FX
static size_t flagged_fields(struct field *out, size_t max) {
	return walk_fields(out, max, true);
}
#endif

#include "world.inc"

static void describe(struct wlr_scene_buffer *buf, int x, int y, void *data) {
	struct reply *r = data;
	struct wlr_scene_surface *s = wlr_scene_surface_try_from_buffer(buf);
	if (!s) return;
	if (r->count >= 128) {
		r->status = UNAVAILABLE;
		return;
	}
	struct wlr_box clip;
	wlr_scene_node_visible_bounds(&buf->node, &clip);
	r->stack[r->count++] = (struct surface){
		identity(s->surface), s->surface->current.seq, x, y,
		s->surface->current.width, s->surface->current.height,
		clip.x, clip.y, clip.x + clip.width, clip.y + clip.height};
}

static struct wlr_surface *hit(double x, double y) {
	double sx, sy;
	struct wlr_surface *s = NULL;
	node_at_coords(seat, x, y, &s, &sx, &sy);
	return s;
}

struct mapping {
	uint64_t output, workspace;
	int x, y, w, h, transform;
	float scale;
	struct wlr_box work_area;
};

static void observe(void) {
	static struct mapping old[OUTPUTS];
	static const struct sway_seatop_impl *op;
	struct mapping layout[OUTPUTS] = {0};
	struct wlr_seat *s = seat->wlr_seat;
	struct wlr_cursor *c = seat->cursor->cursor;
	struct wlr_surface *focus = s->keyboard_state.focused_surface;
	struct reply fresh = {.hit = identity(hit(c->x, c->y)), .keyboard = identity(focus),
		.pointer = identity(s->pointer_state.focused_surface),
		.x = c->x * 1000, .y = c->y * 1000};
	if (server.session_lock.lock || !snapshot(fresh.keyboard) ||
			seat->cursor->active_constraint ||
			(!owned_data_drag(s) && (s->drag ||
				wlr_seat_pointer_has_grab(s) || wlr_seat_keyboard_has_grab(s)))) {
		fresh.status = UNAVAILABLE;
	}
	struct sway_output *o;
	int n = 0;
	wl_list_for_each(o, &root->all_outputs, link) {
		if (!o->enabled) continue;
		if (n == OUTPUTS) {
			fresh.status = UNAVAILABLE;
			break;
		}
		struct sway_workspace *ws = o->current.active_workspace;
		struct wlr_output *out = o->wlr_output;
		layout[n++] = (struct mapping){o->node.id, ws ? ws->node.id : 0,
			o->lx, o->ly, out->width, out->height, out->transform, out->scale, work_area(o)};
	}
	wlr_scene_node_for_each_buffer(&root->root_scene->tree.node, describe, &fresh);
	editor = NULL;
	struct sway_text_input *t;
	wl_list_for_each(t, &seat->im_relay.text_inputs, link) {
		if (focus && t->input->focused_surface == focus && t->input->current_enabled) {
			editor = t->input;
			fresh.text_serial = editor->current_serial;
			fresh.enabled++;
		}
	}
	// The epoch is the scene's structure: which surfaces, where, stacked how,
	// who has focus, grabs and the outputs. A client's commit (a caret
	// blink, a repaint after a plain view) or the pointer's own motion is
	// not a new scene; the hit, the keyboard destination and the target's
	// own damage are checked with every input instead.
	static struct reply shape_old;
	struct reply shape = fresh;
	shape.x = shape.y = 0;
	shape.text_serial = 0;
	for (size_t i = 0; i < shape.count && i < 128; ++i) shape.stack[i].commit = 0;
	if (memcmp(&shape, &shape_old, sizeof(shape)) || memcmp(old, layout, sizeof(old)) ||
			op != seat->seatop_impl) {
		epoch++;
		shape_old = shape;
		memcpy(old, layout, sizeof(old));
		op = seat->seatop_impl;
	}
	view = fresh;
	world_soon();
}


static bool in_transition, pending_loss;
static void revoke_seat(void);

static void transition(int code, bool down) {
	in_transition = true;
	uint32_t ms = now() / 1000000;
	held[code] = down;
	if (code >= 272 && code <= 274) {
		wlr_pointer_notify_button(&pointer, &(struct wlr_pointer_button_event){
			.pointer = &pointer, .time_msec = ms, .button = code, .state = down});
		wl_signal_emit_mutable(&pointer.events.frame, &pointer);
	} else {
		wlr_keyboard_notify_key(&keyboard, &(struct wlr_keyboard_key_event){
			.time_msec = ms, .keycode = code, .update_state = true, .state = down});
	}
	serial++;
	in_transition = false;
	// Sway may change focus inside a button handler, before forwarding the
	// down event. Release only after that handler has finished.
	if (pending_loss) {
		pending_loss = false;
		revoke_seat();
	}
}

// Event-loop thread only. Invalidate the grant before any release can
// re-enter Sway. A button-up can commit a drag, even on cancellation.
static bool uncertain, releasing;
static uint64_t deadline;
static struct wl_event_source *watchdog;

static void scroll(int direction, int delta, bool continuous) {
	struct wlr_pointer_axis_event event = {.pointer = &pointer,
		.time_msec = now() / 1000000,
		.source = continuous ? WL_POINTER_AXIS_SOURCE_FINGER : WL_POINTER_AXIS_SOURCE_WHEEL,
		.orientation = direction, .delta = continuous ? delta : delta * 15,
		.delta_discrete = continuous ? 0 : delta * 120};
	axis[direction] = continuous && delta;
	wl_signal_emit_mutable(&pointer.events.axis, &event);
	wl_signal_emit_mutable(&pointer.events.frame, &pointer);
	serial++;
}

static void revoke_seat(void) {
	if (releasing) return;
	releasing = true;
	generation++;
	epoch++;
	deadline = 0;
	mark.output = 0;
	ghost_clear();
	ghost_revoke_answers();
	world_soon();
	// Ending a data-device grab cancels the protocol drop. A gesture in
	// the app may still act on release, so always keep the uncertain receipt.
	if (owned_data_drag(seat->wlr_seat)) {
		struct wlr_drag *data = seat->wlr_seat->drag;
		// Cancel the source as well as the grab. Ending only the grab leaves
		// the old data source active and the next drag cannot replace it.
		if (data->source) wlr_data_source_destroy(data->source);
		else wlr_seat_pointer_end_grab(seat->wlr_seat);
	} else if (drag.id && held[272] && !server.session_lock.lock &&
			identity(hit(drag.x, drag.y)) == drag.id &&
			identity(seat->wlr_seat->pointer_state.focused_surface) == drag.id &&
			wlr_cursor_warp(seat->cursor->cursor, NULL, drag.x, drag.y)) {
		seatop_pointer_motion(seat, now() / 1000000);
		wlr_seat_pointer_notify_frame(seat->wlr_seat);
	}
	memset(&drag, 0, sizeof(drag));
	for (int i = 0; i < 768; ++i) {
		if (held[i]) {
			uncertain = true;
			transition(i, false);
		}
	}
	for (int i = 0; i < 2; ++i) {
		if (axis[i]) {
			uncertain = true;
			scroll(i, 0, true);
		}
	}
	releasing = false;
	repaint();
}

// Something of Ghost's a dead owner would leave stuck.
static bool holding(void) {
	if (drag.id || axis[0] || axis[1]) return true;
	for (int i = 0; i < 768; ++i) {
		if (held[i]) return true;
	}
	return false;
}

// The heartbeat is a dead-man switch for held input. Its expiry revokes
// only when something is held, and never with a request waiting in the
// queue: that is the owner alive, however long this loop was busy (a
// software renderer or a loaded machine can hold it past the expiry).
// With nothing held there is nothing to release, so the generation and
// the epoch, and with them Ghost's evidence, stay as they are.
static bool expiry(void) {
	if (!deadline || now() < deadline) return false;
	struct pollfd queued = {.fd = CONTROL, .events = POLLIN};
	if (poll(&queued, 1, 0) > 0) return false;
	if (!holding()) {
		deadline = 0;
		return false;
	}
	return true;
}

static bool cancelled(void) {
	uint64_t value = 0;
	bool signalled = read(STOP, &value, sizeof(value)) == sizeof(value);
	if (!signalled && !expiry()) return false;
	compose_drop();
	revoke_seat();
	if (signalled && value >= SPOKEN_STOP && !server.session_lock.lock) {
		struct sway_workspace *ws = seat_get_focused_workspace(seat);
		if (ws && ws->output) {
			ghost_stopped(ws->output->node.id, now());
			answer_schedule();
			world_soon();
		}
	}
	return true;
}

static int on_stop(int fd, uint32_t mask, void *data) {
	cancelled();
	return 0;
}

static int expired(void *data) {
	cancelled();
	if (deadline) wl_event_source_timer_update(watchdog, 10);
	return 0;
}

static void focus_changed(struct wl_listener *listener, void *data) {
	epoch++;
	world_soon();
	if (!connected || releasing) return;
	// These focus and grab signals are emitted synchronously while Sway
	// starts the data drag for our press, or finishes our drop.
	if (drag.starting || (drag.id && in_transition && !held[272])) return;
	if (in_transition) {
		pending_loss = true;
		return;
	}
	if (axis[0] || axis[1]) {
		revoke_seat();
		return;
	}
	for (int i = 0; i < 768; ++i) {
		if (held[i]) {
			revoke_seat();
			break;
		}
	}
}

static struct wl_listener listeners[9];
static struct wl_event_source *stop_source;

static void layout_changed(struct wl_listener *listener, void *data) {
	world_soon();
	if (connected) revoke_seat();
}

void ghost_finish(void) {
	if (!seat) return;
	connected = false;
	for (int i = 0; i < 9; ++i) wl_list_remove(&listeners[i].link);
	wlr_pointer_finish(&pointer);
	wlr_keyboard_finish(&keyboard);
}

static void request_drag(struct wl_listener *listener, void *data) {
	struct wlr_seat_request_start_drag_event *request = data;
	struct wlr_seat *s = seat->wlr_seat;
	drag.starting = connected && drag.id && held[272] && !s->drag &&
		drag.press_serial && request->serial == drag.press_serial &&
		identity(request->origin) == drag.id &&
		wlr_seat_validate_pointer_grab_serial(s, request->origin, request->serial);
}

static void started_drag(struct wl_listener *listener, void *data) {
	drag.starting = false;
}

static void watch_seat(void) {
	struct wlr_seat *s = seat->wlr_seat;
	struct wl_signal *signals[] = {&s->keyboard_state.events.focus_change,
		&s->pointer_state.events.focus_change, &s->events.pointer_grab_begin,
		&s->events.pointer_grab_end, &s->events.keyboard_grab_begin,
		&s->events.keyboard_grab_end};
	for (int i = 0; i < 6; ++i) {
		listeners[i].notify = focus_changed;
		wl_signal_add(signals[i], &listeners[i]);
	}
	watchdog = wl_event_loop_add_timer(server.wl_event_loop, expired, NULL);
	listeners[6].notify = layout_changed;
	wl_signal_add(&root->output_layout->events.change, &listeners[6]);
	// Recognize a valid request before the existing Sway start handler emits
	// grab signals. Sway remains responsible for accepting the request.
	listeners[7].notify = request_drag;
	wl_list_insert(&s->events.request_start_drag.listener_list, &listeners[7].link);
	listeners[8].notify = started_drag;
	wl_signal_add(&s->events.start_drag, &listeners[8]);
	stop_source = wl_event_loop_add_fd(server.wl_event_loop, STOP, WL_EVENT_READABLE, on_stop, NULL);
	if (!watchdog || !stop_source) abort();
}

// The pointer, in buffer pixels of o, lies inside the request's box.
static bool pointer_in_box(struct request *r, struct sway_output *o) {
	struct wlr_cursor *c = seat->cursor->cursor;
	if (!r->box[2] || !r->box[3] || o->wlr_output->transform) return false;
	double s = o->wlr_output->scale;
	// A buffer pixel mapped to logical coordinates and back can land a
	// fraction below its original integer at a scale such as 1.5.
	double x = floor((c->x - o->lx) * s + 1e-7);
	double y = floor((c->y - o->ly) * s + 1e-7);
	return x >= r->box[0] && y >= r->box[1] &&
		x < r->box[0] + r->box[2] && y < r->box[1] + r->box[3];
}

// Inputs bound by identity, not by what is on screen: text and keys go to
// the keyboard destination, a window operation to the window it names, a
// launch to nothing on screen at all. A repaint elsewhere (a clock, a
// caret, a spinner) never refuses them; the epoch still does.
static bool by_identity(struct request *r) {
	return r->op == TEXT || r->op == KEY || r->op == TAP || r->op == CHORD || r->op == WINDOW ||
		r->op == LAUNCH;
}

// Pending damage that matters to this input. Text and keys go to the
// keyboard destination by identity; a pointer input with a box cares only
// for damage over its target; without a box, any damage on the output.
static bool damage_in_box(struct request *r, pixman_region32_t *d) {
	if (!pixman_region32_not_empty(d) || by_identity(r)) return false;
	if (!r->box[2] || !r->box[3]) return true;
	pixman_box32_t b = {r->box[0], r->box[1], r->box[0] + r->box[2], r->box[1] + r->box[3]};
	return pixman_region32_contains_rectangle(d, &b) != PIXMAN_REGION_OUT;
}

// The export the request names, if this output still remembers it.
static struct export_record *named(struct request *r, struct sway_output *o) {
	if (!o || !r->seq || !o->ghost_seq) return NULL;
	for (int i = 0; i < OUTPUTS; ++i) {
		if (slots[i] != o) continue;
		for (int k = 0; k < EXPORTS; ++k) {
			if (exports[i][k].seq == r->seq) return &exports[i][k];
		}
	}
	return NULL;
}

static bool damaged(struct request *r, struct sway_output *o) {
	pixman_region32_t *d = &o->scene_output->damage_ring.current;
	if (!pixman_region32_not_empty(d) || by_identity(r)) return false;
	if (!r->box[2] || !r->box[3]) return true;
	pixman_box32_t b = {r->box[0], r->box[1], r->box[0] + r->box[2], r->box[1] + r->box[3]};
	return pixman_region32_contains_rectangle(d, &b) != PIXMAN_REGION_OUT;
}

static int dispatch(struct request *r, struct sway_output *o) {
	struct wlr_output *out = o->wlr_output;
	struct wlr_cursor *c = seat->cursor->cursor;
	if (r->op == RELATIVE) {
		if (r->a < -4096 || r->a > 4096 || r->b < -4096 || r->b > 4096 ||
				wlr_output_layout_output_at(root->output_layout, c->x, c->y) != out) return CHANGED;
		struct wlr_pointer_motion_event event = {.pointer = &pointer,
			.time_msec = now() / 1000000, .delta_x = r->a, .delta_y = r->b,
			.unaccel_dx = r->a, .unaccel_dy = r->b};
		wl_signal_emit_mutable(&pointer.events.motion, &event);
		wl_signal_emit_mutable(&pointer.events.frame, &pointer);
		serial++;
		wlr_output_schedule_frame(out);
		return SUBMITTED;
	}
	if (r->op == MOVE) {
		if (r->a < 0 || r->a >= out->width || r->b < 0 || r->b >= out->height) return CHANGED;
		struct wlr_box p = {r->a, r->b, 1, 1};
		wlr_box_transform(&p, &p, out->transform, out->width, out->height);
		double x = o->lx + p.x / (double)out->scale;
		double y = o->ly + p.y / (double)out->scale;
		struct wlr_surface *under = hit(x, y);
		if (!under || (r->surface && identity(under) != r->surface) ||
				!wlr_cursor_warp(c, NULL, x, y)) return CHANGED;
		cursor_unhide(seat->cursor);
		seatop_pointer_motion(seat, now() / 1000000);
		wlr_seat_pointer_notify_frame(seat->wlr_seat);
		// GTK holds compressed motion behind a pending frame callback.
		// The clean pass already sampled this client. Wake only the actual
		// recipient, after queuing motion. Presentation remains separate.
		if (seat->wlr_seat->pointer_state.focused_surface) {
			struct timespec t;
			clock_gettime(CLOCK_MONOTONIC, &t);
			wlr_surface_send_frame_done(seat->wlr_seat->pointer_state.focused_surface, &t);
			wl_client_flush(wl_resource_get_client(
				seat->wlr_seat->pointer_state.focused_surface->resource));
		}
		serial++;
		wlr_output_schedule_frame(out);
		return SUBMITTED;
	}
	if (r->op == BUTTON || r->op == CLICK || r->op == WHEEL || r->op == AXIS) {
		// Bound: the surface the request resolved to is the one under the
		// pointer, and a press lands inside its target box.
		if (!view.hit || view.hit != view.pointer || !r->surface || view.hit != r->surface ||
				wlr_output_layout_output_at(root->output_layout, c->x, c->y) != out) return CHANGED;
		if ((r->op == CLICK || (r->op == BUTTON && r->b)) && !pointer_in_box(r, o)) return CHANGED;
	} else {
		// Bound: text and keys go to the keyboard destination the request
		// resolved to, or nowhere. Never redirected.
		if (!r->surface || r->surface != view.keyboard) return CHANGED;
		// Visible on this output: a dialog larger than a small screen still
		// takes its keys; the binding is the surface's identity.
		bool visible = false;
		for (size_t i = 0; i < view.count; ++i) {
			struct surface *v = &view.stack[i];
			if (v->id == view.keyboard && v->right > v->left && v->bottom > v->top &&
					v->left < o->lx + o->width && v->top < o->ly + o->height &&
					v->right > o->lx && v->bottom > o->ly) visible = true;
		}
		if (!visible) return CHANGED;
	}
	if (r->op == TEXT) {
		if (!r->literal[0] || !g_utf8_validate(r->literal, -1, NULL)) return UNAVAILABLE;
		struct wlr_xwayland_surface *x = wlr_xwayland_surface_try_from_wlr_surface(
			seat->wlr_seat->keyboard_state.focused_surface);
		if (x) {
			static bool ready;
			char greeting[5];
			if (!ready && recv(84, greeting, 5, MSG_DONTWAIT) == 5) ready = true;
			if (!ready) return UNAVAILABLE;
			// X focus and the IM context cannot be checked atomically.
			// The bridge checks X focus again and drops overdue submissions.
			// The bridge reads XID, deadline and literal back to back.
			uint64_t head[2] = {x->window_id, now() + 50000000};
			size_t n = strlen(r->literal);
			char message[16 + sizeof(r->literal)];
			memcpy(message, head, 16);
			memcpy(message + 16, r->literal, n);
			if (send(84, message, 16 + n, MSG_DONTWAIT | MSG_NOSIGNAL) < 0) {
				return UNAVAILABLE;
			}
			serial++;
			return UNCERTAIN;
		}
		if (view.enabled != 1 || !editor || seat->im_relay.input_method ||
				editor->current.content_type.purpose == 8 ||
				editor->current.content_type.purpose == 9 ||
				(editor->current.content_type.hint & (64 | 128))) return UNAVAILABLE;
		wlr_text_input_v3_send_commit_string(editor, r->literal);
		wlr_text_input_v3_send_done(editor);
		serial++;
		return SUBMITTED;
	}
	if ((r->op == WHEEL || r->op == AXIS) && r->a >= 0 && r->a <= 1 &&
			r->b >= -100 && r->b <= 100 && (r->op == AXIS || !axis[r->a])) {
		scroll(r->a, r->b, r->op == AXIS);
		return SUBMITTED;
	}
	if (((r->op == TAP && r->a > 0 && r->a < 248) ||
			(r->op == CLICK && r->a >= 272 && r->a <= 274)) && !held[r->a]) {
		transition(r->a, true);
		if (cancelled() || generation != r->generation) return UNCERTAIN;
		transition(r->a, false);
		return SUBMITTED;
	}
	if (r->op == CHORD && r->a > 0 && r->a < 248 && r->b >= 0 && r->b < 16 && !held[r->a]) {
		static const int mods[] = {29, 42, 56, 125}; // Ctrl, Shift, Alt, Super
		for (int i = 0; i < 4; ++i) {
			if ((r->b & (1 << i)) && held[mods[i]]) return CHANGED;
		}
		for (int i = 0; i < 4; ++i) {
			if (r->b & (1 << i)) transition(mods[i], true);
		}
		transition(r->a, true);
		bool lost = cancelled() || generation != r->generation;
		if (held[r->a]) transition(r->a, false);
		for (int i = 3; i >= 0; --i) {
			if ((r->b & (1 << i)) && held[mods[i]]) transition(mods[i], false);
		}
		return lost || generation != r->generation ? UNCERTAIN : SUBMITTED;
	}
	if (((r->op == KEY && r->a > 0 && r->a < 248) ||
			(r->op == BUTTON && r->a >= 272 && r->a <= 274)) &&
			(r->b == 0 || r->b == 1) && held[r->a] != r->b) {
		transition(r->a, r->b);
		return r->generation == generation ? SUBMITTED : UNCERTAIN;
	}
	return UNAVAILABLE;
}

static int desktop(struct request *r, size_t len, struct sway_output *o) {
	uint64_t other = 0;
	if (len == 8) memcpy(&other, r->literal, 8);
	if (drag.id && r->op != DRAG) return CHANGED;
	switch (r->op) {
#ifdef GHOST_LAB
	case 101: {
		// Exercise the physical pointer handler on server decorations only.
		struct wlr_cursor *c = seat->cursor->cursor;
		double sx, sy;
		struct wlr_surface *surface = NULL;
		struct sway_node *node = node_at_coords(seat, r->a, r->b, &surface, &sx, &sy);
		if (surface || !node || node->type != N_CONTAINER || held[272] ||
				!wlr_cursor_warp(c, NULL, r->a, r->b)) return CHANGED;
		seatop_pointer_motion(seat, now() / 1000000);
		transition(272, true);
		if (held[272]) transition(272, false);
		return UNCERTAIN;
	}
#endif
	case WINDOW:
		return len == 8 ? manage(r, other) : UNAVAILABLE;
	case LAUNCH:
		return launch(r, len);
	case ANCHOR: {
		struct sway_container *c = lookup(r->a);
		if (!ready(c) || r->b < 0 || r->b > 1) return CHANGED;
		ghost_prune_anchors(window_exists);
		if (!ghost_anchor(r->a, r->b, r->literal, len,
				c->current.content_width, c->current.content_height)) return CHANGED;
		repaint();
		return SUBMITTED;
	}
	case MARKS_CLEAR:
		if (len) return UNAVAILABLE;
		ghost_clear_annotations();
		repaint();
		return SUBMITTED;
	case FIND:
		if (!ghost_find(r->output, r->literal, len, r->a,
				o->wlr_output->width, o->wlr_output->height)) return CHANGED;
		repaint();
		return SUBMITTED;
	case SCAN:
		if (len || !r->b || !r->a || view.hit != (uint64_t)r->a || view.pointer != view.hit) return CHANGED;
		if (r->surface && (r->surface != view.hit || !pointer_in_box(r, o))) return CHANGED;
		r->surface = view.hit;
		r->a = 0;
		r->op = WHEEL;
		return dispatch(r, o);
	case DRAG: {
		struct wlr_seat *s = seat->wlr_seat;
		bool data_drag = owned_data_drag(s);
		int64_t phase = r->a;
		if (!r->b || view.hit != (uint64_t)r->b ||
				(!data_drag && (view.pointer != view.hit || view.keyboard != view.hit))) return CHANGED;
		if ((phase == PRESS || phase == DROP) && len == 4) {
			struct point p;
			memcpy(&p, r->literal, sizeof(p));
			r->box[0] = p.x;
			r->box[1] = p.y;
			r->box[2] = r->box[3] = 1;
			if (!pointer_in_box(r, o)) return CHANGED;
			len = 0;
		}
		if (phase == PRESS && !held[272] && !drag.id && !len) {
			for (size_t i = 0; i < sizeof(held) / sizeof(*held); ++i) {
				if (held[i]) return CHANGED;
			}
			drag.id = view.hit;
			drag.x = seat->cursor->cursor->x;
			drag.y = seat->cursor->cursor->y;
		} else if (!held[272] || drag.id != view.hit) return CHANGED;
		else if (phase == GLIDE && len == 4 && !o->wlr_output->transform) {
			struct point p;
			memcpy(&p, r->literal, 4);
			double scale = o->wlr_output->scale;
			if (identity(hit(o->lx + p.x / scale, o->ly + p.y / scale)) != drag.id) return CHANGED;
			r->surface = drag.id;
			r->op = MOVE;
			r->a = p.x;
			r->b = p.y;
			return dispatch(r, o);
		} else if (phase != DROP || len) return CHANGED;
		if (data_drag) {
			// The focus of the protocol drag (not normal pointer focus)
			// must still be the original surface when the button goes up.
			if (identity(s->drag->focus) != drag.id) return CHANGED;
			transition(272, false);
			memset(&drag, 0, sizeof(drag));
			return r->generation == generation ? SUBMITTED : UNCERTAIN;
		}
		r->op = BUTTON;
		r->a = 272;
		r->b = phase == PRESS;
		r->surface = drag.id;
		if (phase == PRESS && !r->box[2]) {
			// The press is where the pointer already rests on the dragged surface.
			struct wlr_cursor *c = seat->cursor->cursor;
			double s = o->wlr_output->scale;
			r->box[0] = (uint16_t)MAX(0, (c->x - o->lx) * s);
			r->box[1] = (uint16_t)MAX(0, (c->y - o->ly) * s);
			r->box[2] = r->box[3] = 1;
		}
		int status = dispatch(r, o);
		if (phase == PRESS && held[272]) drag.press_serial = s->pointer_state.grab_serial;
		if (!held[272]) memset(&drag, 0, sizeof(drag));
		return status;
	}
	default: return dispatch(r, o);
	}
}

static struct wl_event_source *source;
static int command(int fd, uint32_t mask, void *data) {
	struct request r = {0};
	ssize_t len = recv(fd, &r, sizeof(r), MSG_DONTWAIT | MSG_TRUNC);
	if ((mask & (WL_EVENT_HANGUP | WL_EVENT_ERROR)) || len < HEAD || len > HEAD + 4000) {
#ifdef GHOST_FX
		memset(pair_pending, 0, sizeof(pair_pending));
#endif
		connected = false;
		revoke_seat();
		wl_event_source_remove(source);
		wl_event_source_remove(stop_source);
		authorized = false;
		send(BROKER, "D", 1, MSG_NOSIGNAL | MSG_DONTWAIT);
		shutdown(fd, SHUT_RDWR);
		shutdown(FRAMES, SHUT_RDWR);
		repaint();
		return 0;
	}
#ifdef GHOST_LAB
	if (lab_reply_delay_ms) usleep(lab_reply_delay_ms * 1000);
#endif
	// This request is the owner alive: its expiry runs from now.
	if (deadline) deadline = now() + 500000000;
	cancelled();
	observe();
	struct reply result = view;
	struct iovec extra = {0};
	struct sway_output *o = NULL;
	for (int i = 0; i < OUTPUTS; ++i) {
		if (slots[i] && slots[i]->node.id == r.output && slots[i]->enabled) o = slots[i];
	}
	if (server.session_lock.lock) {
		result = (struct reply){.status = UNAVAILABLE};
#ifdef GHOST_LAB
	} else if (r.op == 100 && r.a >= 0 && r.a <= 3) {
		// Fixed synthetic transitions only, never an arbitrary command string.
		char *fixtures[] = {"output HEADLESS-1 scale 2", "output HEADLESS-1 scale 1",
			"output HEADLESS-2 unplug", "create_output"};
		list_t *results = execute_command(fixtures[r.a], NULL, NULL);
		if (modeset_is_pending()) force_modeset();
		transaction_commit_dirty();
		for (int i = 0; i < results->length; ++i) {
			struct cmd_results *res = results->items[i];
			if (res->status != CMD_SUCCESS) result.status = UNAVAILABLE;
			free_cmd_results(res);
		}
		list_free(results);
#endif
	} else if (r.op == WORLD) {
		result.count = 0;
		extra = world_reply();
	} else if (r.op == FIELD_MATCHES) {
		result.count = 0;
		result.hit = field_matches(r.surface, r.literal, len - HEAD);
	} else if (r.op == INSPECT || r.op == WINDOWS || r.op == LIST_MARKS ||
			r.op == FIELDS || r.op == WORK_AREA || r.op == OVERLAY_RENDER) {
		struct export_record *e = named(&r, o);
		if (!e || epoch != r.epoch || e->epoch != epoch || generation != r.generation ||
				(r.op == OVERLAY_RENDER && o->ghost_seq != r.seq)) result.status = CHANGED;
		if (!result.status && r.op == FIELDS) {
			static struct field all[128];
			result.count = 0;
			extra = (struct iovec){all, walk_fields(all, 128, false) * sizeof(*all)};
		} else if (!result.status && r.op == WINDOWS) {
			result.count = 0;
			extra = (struct iovec){windows, window_count * sizeof(*windows)};
		} else if (!result.status && r.op == WORK_AREA) {
			static uint64_t area[5];
			struct wlr_box box = work_area(o);
			struct sway_workspace *ws = o->current.active_workspace;
			struct sway_container *full = root->fullscreen_global ?: (ws ? ws->current.fullscreen : NULL);
			area[0] = (int64_t)box.x;
			area[1] = (int64_t)box.y;
			area[2] = box.width;
			area[3] = box.height;
			area[4] = full && full->view ? identity(full->view->surface) : 0;
			result.count = 0;
			extra = (struct iovec){area, sizeof(area)};
		} else if (!result.status && r.op == LIST_MARKS) {
			result.count = 0;
			extra.iov_base = ghost_list(r.a, &extra.iov_len, &result.enabled);
		} else if (!result.status && r.op == OVERLAY_RENDER) {
			static uint64_t counts[2];
			int i = slot_for(o);
			if (i < 0 || o->ghost_early || rendered[i].seq != r.seq ||
					rendered[i].commit != o->wlr_output->commit_seq) {
				result.status = CHANGED;
			} else {
				struct overlay_state *overlay = &rendered[i].overlay;
				counts[0] = overlay->layers;
				counts[1] = 0;
				if (r.b == 1) result.hit = result.keyboard = result.pointer = result.text_serial = 0;
				for (size_t k = 0; k < overlay->n_ink; ++k) {
					struct overlay_ink *ink = &overlay->ink[k];
					if (ink->anchor != (uint64_t)r.a) continue;
					counts[1] += ink->count;
					if (r.b == 1) {
						result.hit = ink->label[0];
						result.keyboard = ink->label[1];
						result.pointer = ink->label[2];
						result.text_serial = ink->label[3];
					}
				}
				result.count = 0;
				extra = (struct iovec){counts, sizeof(counts)};
			}
		}
	} else if (r.op == ANSWER) {
		struct sway_workspace *ws = seat_get_focused_workspace(seat);
		struct sway_output *at = ws ? ws->output : o;
		uint64_t anchor = r.surface;
		if (!anchor && r.a > 0 && r.a != ANSWER_APPS && r.a != ANSWER_RECEIPT) {
			struct wlr_surface *focus = seat->wlr_seat->keyboard_state.focused_surface;
			focus = focus ? wlr_surface_get_root_surface(focus) : NULL;
			uint64_t id = identity(focus);
			if (id && window_exists(id)) anchor = id;
		}
		if (r.generation != generation || r.a < -2 || r.a > ANSWER_APPS ||
				r.b < 0 || r.b > 18000 ||
				!ghost_answer(r.a, r.b, at ? at->node.id : 0, anchor,
					r.literal, len - HEAD, now())) {
			result.status = CHANGED;
		} else {
			result.text_serial = ghost_answer_token(r.a);
			answer_schedule();
			repaint();
			world_soon();
		}
	} else if (r.op == LAUNCHER) {
		struct sway_workspace *ws = seat_get_focused_workspace(seat);
		struct sway_output *at = o ?: (ws ? ws->output : NULL);
		size_t n = len - HEAD;
		if ((n && !at) || r.a < 0 || r.b < 0 || r.a > 1000 || r.b > 1000 ||
				!ghost_launcher(at ? at->node.id : 0, r.literal, n, r.a, r.b)) {
			result.status = CHANGED;
		} else {
			repaint();
		}
	} else if (r.op == DRAW) {
		if (!o || view.status || r.generation != generation || r.epoch != epoch ||
				!ghost_draw(r.output, r.literal, len - HEAD, o->wlr_output->width, o->wlr_output->height)) {
			result.status = CHANGED;
		} else {
			mark.output = 0;
			repaint();
		}
#ifdef GHOST_FX
	} else if (r.op == PAIRED) {
		// Output zero pairs every output in this one request.
		if ((r.output && !o) || view.status || r.generation != generation) {
			result.status = CHANGED;
		} else {
			for (int i = 0; i < OUTPUTS; ++i) {
				if (slots[i] && slots[i]->enabled && (!r.output || slots[i] == o)) {
					pair_pending[i] = true;
					wlr_output_schedule_frame(slots[i]->wlr_output);
				}
			}
		}
#endif
	} else if (r.op == SAMPLE || r.op == MARK || r.op == CLEAR || r.op == HIDE_DRAWING) {
		if (r.op == MARK) {
			if (o && r.generation == generation && !view.status &&
					r.a >= 0 && r.a < o->wlr_output->width &&
					r.b >= 0 && r.b < o->wlr_output->height) {
				ghost_clear();
				mark = (struct request){.output = r.output, .a = r.a, .b = r.b};
			} else {
				result.status = CHANGED;
			}
		}
		if (r.op == CLEAR) {
			mark.output = 0;
			ghost_clear();
			ghost_answer(-1, 0, 0, 0, NULL, 0, now());
			world_soon();
		}
		if (r.op == HIDE_DRAWING) ghost_clear_drawing();
		repaint();
	} else if (r.op == COMPOSE) {
		// Live text (protocol.h): bound by the keyboard destination and the
		// field's token, so it names no export and no epoch, only the
		// generation. A permit like any input; refused with nothing sent.
		result.status = CHANGED;
		if (r.permit > last_permit) {
			last_permit = r.permit;
			struct pollfd owner = {.fd = fd, .events = POLLRDHUP};
			if (poll(&owner, 1, 0) == 0 && !view.status && authorized &&
					r.generation == generation && !cancelled()) {
				result.status = compose(&r, len - HEAD, &result);
			}
		}
	} else if (r.op == HEARTBEAT) {
		if (uncertain) {
			result.status = UNCERTAIN;
			uncertain = false;
		}
	} else {
		result.status = CHANGED;
		if (r.permit > last_permit) {
			last_permit = r.permit;
			struct pollfd owner = {.fd = fd, .events = POLLRDHUP};
			struct export_record *e = named(&r, o);
			// A window operation or a launch may name the model's epoch
			// instead of an export (README, "Live desktop model"): it binds
			// by identity, so only an unchanged scene and generation matter.
			bool modelled = ((r.op == WINDOW || r.op == LAUNCH) && !r.seq && !r.output) ||
				(r.op == CHORD && !r.seq && o);
			if (poll(&owner, 1, 0) == 0 && !view.status && (e || modelled) &&
					r.epoch == epoch && r.generation == generation &&
					(modelled || (epoch == e->epoch &&
					(!e->early || (r.op == MOVE && !held[272] && !held[273] && !held[274])) &&
					!damaged(&r, o) && !damage_in_box(&r, &e->since) &&
					now() - e->ns < EVIDENCE_NS)) && !cancelled()) {
				if (r.op == AUTHORIZE && !authorized && !uncertain) {
					authorized = true;
					epoch++;
					result.status = SUBMITTED;
					repaint();
				} else if (!authorized || (r.op == TEXT && memchr(r.literal, 0, len - HEAD))) {
					result.status = UNAVAILABLE;
				} else {
					result.status = desktop(&r, len - HEAD, o);
					// Marks never outlive the content they marked: retired
					// with Ghost's own scroll or drag there, or a window
					// operation anywhere, before the reply says it was sent.
					bool moved = r.op == SCAN || r.op == WHEEL || r.op == AXIS || r.op == DRAG;
					if ((result.status == SUBMITTED || result.status == UNCERTAIN) &&
							(moved || r.op == WINDOW)) {
						ghost_found_clear(r.op == WINDOW || !o ? 0 : o->node.id);
						repaint();
						world_soon();
					}
				}
			}
		}
	}
	if (r.op == SAMPLE || r.op == HEARTBEAT || result.status == SUBMITTED) {
		deadline = now() + 500000000;
		wl_event_source_timer_update(watchdog, 500);
	}
	result.epoch = epoch;
	result.generation = generation;
	result.serial = serial;
	struct iovec parts[] = {{&result, offsetof(struct reply, stack) +
		result.count * sizeof(struct surface)}, extra};
	sendmsg(fd, &(struct msghdr){.msg_iov = parts, .msg_iovlen = 2},
		MSG_DONTWAIT | MSG_NOSIGNAL);
	return 0;
}

// The only sender is the original launcher. Old endpoints are retired
// before it can deliver new ones. Neither owner receives this descriptor.
static int reconnect(int fd, uint32_t mask, void *data) {
	union { struct cmsghdr align; char bytes[CMSG_SPACE(4 * sizeof(int))]; } control;
	char tag;
	struct iovec iov = {&tag, 1};
	struct msghdr msg = {.msg_iov = &iov, .msg_iovlen = 1,
		.msg_control = control.bytes, .msg_controllen = sizeof(control.bytes)};
	ssize_t n = recvmsg(fd, &msg, MSG_DONTWAIT | MSG_CMSG_CLOEXEC);
	struct cmsghdr *c = CMSG_FIRSTHDR(&msg);
	if (connected || n != 1 || tag != 'R' || (msg.msg_flags & (MSG_TRUNC | MSG_CTRUNC)) ||
			!c || c->cmsg_level != SOL_SOCKET || c->cmsg_type != SCM_RIGHTS ||
			c->cmsg_len != CMSG_LEN(4 * sizeof(int))) {
		wl_display_terminate(server.wl_display);
		return 0;
	}
	int fds[4];
	memcpy(fds, CMSG_DATA(c), sizeof(fds));
	for (int i = 0; i < 4; ++i) {
		if (dup3(fds[i], CONTROL + i, O_CLOEXEC) < 0) abort();
		close(fds[i]);
	}
	last_permit = 0;
	authorized = false;
	source = wl_event_loop_add_fd(server.wl_event_loop, CONTROL, WL_EVENT_READABLE, command, NULL);
	stop_source = wl_event_loop_add_fd(server.wl_event_loop, STOP, WL_EVENT_READABLE, on_stop, NULL);
	if (!source || !stop_source) abort();
	connected = true;
	repaint();
	send(fd, "R", 1, MSG_NOSIGNAL | MSG_DONTWAIT);
	return 0;
}

void ghost_init(void) {
	static const struct wlr_pointer_impl ptr = {.name = "ghost"};
	static const struct wlr_keyboard_impl key = {.name = "ghost"};
	seat = input_manager_get_default_seat();
	wlr_pointer_init(&pointer, &ptr, "Ghost pointer");
	wlr_keyboard_init(&keyboard, &key, "Ghost keyboard");
	wl_signal_emit_mutable(&server.backend->events.new_input, &pointer.base);
	wl_signal_emit_mutable(&server.backend->events.new_input, &keyboard.base);
	connected = true;
	exports_init();
#ifdef GHOST_LAB
	lab_reply_delay_ms = lab_env("GHOST_LAB_REPLY_DELAY_MS");
	lab_frame_delay_ms = lab_env("GHOST_LAB_FRAME_DELAY_MS");
#endif
	watch_seat();
	world_start();
	source = wl_event_loop_add_fd(server.wl_event_loop, CONTROL, WL_EVENT_READABLE, command, NULL);
	if (!source || !wl_event_loop_add_fd(server.wl_event_loop, BROKER, WL_EVENT_READABLE, reconnect, NULL)) abort();
	char hello[128] = {0};
	snprintf(hello, sizeof(hello), "%s %s", server.socket, getenv("DISPLAY") ?: "");
	send(CONTROL, hello, sizeof(hello), MSG_NOSIGNAL);
}
