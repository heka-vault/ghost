#include "ghost.h"
#include "protocol.h"
#include <drm_fourcc.h>
#include <math.h>
#include <pango/pangocairo.h>
#include <string.h>
#include <stdlib.h>
#include <wlr/types/wlr_buffer.h>
#include <time.h>

#include "sway/output.h"
#include "sway/tree/root.h"
#include "sway/tree/workspace.h"
#include "sway/tree/view.h"

struct layer {
	uint64_t output;
	size_t len;
	char data[4000];
	uint64_t anchor, style;
} drawing, notes[MAX_WINDOWS], found[OUTPUTS];

static struct answer {
	struct answer_fact fact;
	uint64_t end_ns;
	bool active, stop_receipt;
	size_t count;
	struct point points[ANSWER_ITEMS][2];
} answers[ANSWER_SLOTS];
static uint64_t answer_serial;
static const uint64_t FADE_NS = 300000000;

static uint64_t answer_now(void) {
	struct timespec t;
	clock_gettime(CLOCK_MONOTONIC, &t);
	return (uint64_t)t.tv_sec * 1000000000 + t.tv_nsec;
}

// The question lives independently of the transient answer. Keep the most
// recent record of each for WORLD, even after it leaves the display.
bool ghost_answer(int kind, int ms, uint64_t output, uint64_t anchor,
		const char *data, size_t len, uint64_t now) {
	if (kind <= 0) {
		if (len || kind < -2) return false;
		if (kind != -2) answers[0].active = false;
		if (kind < 0) answers[1].active = false;
		if (kind == -1) ghost_launcher(0, NULL, 0, 0, 0);
		return true;
	}
	if (!output || !len || kind > ANSWER_APPS || ms > 18000 ||
			(kind == ANSWER_QUESTION ? ms != 0 : ms < 400)) return false;
	size_t count = (uint8_t)data[0];
	size_t offset = 1 + count * sizeof(answers[0].points[0]);
	if (count > ANSWER_ITEMS || len < offset || len - offset > ANSWER_TEXT ||
			!g_utf8_validate(data + offset, len - offset, NULL) ||
			(kind == ANSWER_POINT ? count != 1 : kind != ANSWER_NUMBERED && count != 0) ||
			(count && !anchor) || (len == offset && !count)) return false;
	struct answer next = {
		.fact = {.kind = kind, .anchor = anchor, .output = output, .token = ++answer_serial},
		.end_ns = ms ? now + (uint64_t)ms * 1000000 : 0,
		.active = true, .count = count,
	};
	memcpy(next.points, data + 1, offset - 1);
	memcpy(next.fact.text, data + offset, len - offset);
	for (size_t i = 0; kind == ANSWER_NUMBERED && i < count; ++i) {
		struct point *p = next.points[i];
		if (p[0].x >= p[1].x || p[0].y >= p[1].y) return false;
	}
	answers[kind == ANSWER_QUESTION] = next;
	return true;
}

void ghost_revoke_answers(void) {
	if (!answers[0].stop_receipt) answers[0].active = false;
	answers[1].active = false;
	ghost_launcher(0, NULL, 0, 0, 0);
}

void ghost_stopped(uint64_t output, uint64_t now) {
	const char text[] = "\0Stopped";
	if (ghost_answer(ANSWER_RECEIPT, STOP_RECEIPT_MS, output, 0, text, sizeof(text) - 1, now))
		answers[0].stop_receipt = true;
}

int ghost_answer_delay(uint64_t now) {
	uint64_t end = answers[0].end_ns;
	if (!answers[0].active || !end || now >= end) return 0;
	uint64_t remaining = end - now;
	uint64_t next = remaining > FADE_NS ? remaining - FADE_NS : MIN(remaining, 60000000);
	return (next + 999999) / 1000000;
}

uint64_t ghost_answer_fact(size_t slot, struct answer_fact *fact) {
	*fact = answers[slot].fact;
	return fact->token;
}

uint64_t ghost_answer_token(int kind) {
	return kind > 0 ? answers[kind == ANSWER_QUESTION].fact.token : 0;
}

void ghost_clear_drawing(void) {
	memset(&drawing, 0, sizeof(drawing));
}

void ghost_clear_annotations(void) {
	memset(&notes, 0, sizeof(notes));
	memset(found, 0, sizeof(found));
}

void ghost_clear(void) {
	ghost_clear_drawing();
	ghost_clear_annotations();
}

void ghost_prune_anchors(bool (*exists)(uint64_t)) {
	for (size_t i = 0; i < MAX_WINDOWS; i++) {
		if (notes[i].anchor && !exists(notes[i].anchor)) notes[i] = (struct layer){0};
	}
}

static bool dracula(void) {
	return g_strcmp0(getenv("GHOST_THEME"), "dracula") == 0;
}

static void color(cairo_t *cr, unsigned rgb, double alpha) {
	cairo_set_source_rgba(cr, (rgb >> 16) / 255., ((rgb >> 8) & 255) / 255.,
		(rgb & 255) / 255., alpha);
}

static void caption(cairo_t *cr, struct point p, const char *text, int len, bool badge) {
	PangoLayout *layout = pango_cairo_create_layout(cr);
	PangoFontDescription *font = pango_font_description_from_string("Sans Bold 16px");
	pango_layout_set_font_description(layout, font);
	pango_font_description_free(font);
	pango_layout_set_text(layout, text, len);
	pango_layout_set_single_paragraph_mode(layout, false);
	int w, h;
	pango_layout_get_pixel_size(layout, &w, &h);
	double x = badge ? p.x - w / 2.0 : p.x;
	double y = badge ? p.y - h / 2.0 : p.y;
	if (badge) cairo_arc(cr, p.x, p.y, 20, 0, 2 * G_PI);
	else cairo_rectangle(cr, x - 6, y - 4, w + 12, h + 8);
	if (dracula()) color(cr, 0x282a36, 1);
	else cairo_set_source_rgb(cr, 0.08, 0.12, 0.32);
	cairo_fill_preserve(cr);
	if (dracula()) color(cr, 0x8be9fd, 1);
	else cairo_set_source_rgb(cr, 0.3, 1, 0.85);
	cairo_set_line_width(cr, 2);
	cairo_stroke(cr);
	if (dracula()) color(cr, 0xf8f8f2, 1);
	else cairo_set_source_rgb(cr, 1, 1, 1);
	cairo_move_to(cr, x, y);
	pango_cairo_show_layout(cr, layout);
	g_object_unref(layout);
}

static void contrast_stroke(cairo_t *cr) {
	if (dracula()) {
		cairo_save(cr);
		color(cr, 0x282a36, 1);
		cairo_set_line_width(cr, 8);
		cairo_stroke_preserve(cr);
		cairo_restore(cr);
	}
	cairo_stroke(cr);
}

static bool caption_fits(cairo_t *cr, double x, double y, int w, int h) {
	cairo_rectangle_list_t *clip = cairo_copy_clip_rectangle_list(cr);
	bool fits = false;
	for (int i = 0; i < clip->num_rectangles; ++i) {
		cairo_rectangle_t b = clip->rectangles[i];
		fits |= x - 7 >= b.x && y - 5 >= b.y &&
			x + w + 7 <= b.x + b.width && y + h + 5 <= b.y + b.height;
	}
	cairo_rectangle_list_destroy(clip);
	return fits;
}

static void paint(cairo_t *cr, struct stroke s, struct point *p, const char *text, bool cool) {
	cairo_new_path(cr);
	double x = p[0].x, y = p[0].y;
	double dx = p[1].x - x, dy = p[1].y - y;
	if (dracula()) color(cr, cool ? 0x8be9fd : 0xff79c6, 1);
	else if (cool) cairo_set_source_rgb(cr, .05, .75, 1);
	else cairo_set_source_rgb(cr, 0.98, 0.22, 0.38);
	cairo_set_line_width(cr, 4);
	switch (s.brush) {
	case NUMBER: {
		char number[4];
		g_snprintf(number, sizeof(number), "%u", s.number);
		caption(cr, p[0], number, -1, true);
		break;
	}
	case UNDERLINE:
		cairo_move_to(cr, x, y);
		cairo_line_to(cr, p[1].x, y);
		cairo_stroke(cr);
		break;
	case OUTLINE:
		cairo_rectangle(cr, x, y, dx, dy);
		cairo_stroke(cr);
		break;
	case FACTS: {
		PangoLayout *layout = pango_cairo_create_layout(cr);
		PangoFontDescription *font = pango_font_description_from_string("Sans Bold 16px");
		pango_layout_set_font_description(layout, font);
		pango_font_description_free(font);
		pango_layout_set_text(layout, text, s.bytes);
		int w, h;
		pango_layout_get_pixel_size(layout, &w, &h);
		g_object_unref(layout);
		double left = p[1].x + 16;
		if (!caption_fits(cr, left, y + 5, w, h)) left = x - w - 16;
		if (left >= 0 && caption_fits(cr, left, y + 5, w, h)) {
			caption(cr, (struct point){left, y + 5}, text, s.bytes, false);
		}
		break;
	}
	case LABEL:
		caption(cr, p[0], text, s.bytes, false);
		break;
	case HIGHLIGHT:
		cairo_rectangle(cr, x, y, dx, dy);
		if (dracula()) color(cr, 0xf1fa8c, .28);
		else cairo_set_source_rgba(cr, 1, 0.8, 0.1, 0.35);
		cairo_fill_preserve(cr);
		if (dracula()) color(cr, 0xf1fa8c, 1);
		else cairo_set_source_rgb(cr, 1, 0.8, 0.1);
		cairo_stroke(cr);
		break;
	case CIRCLE:
		cairo_arc(cr, x, y, hypot(dx, dy), 0, 2 * G_PI);
		contrast_stroke(cr);
		break;
	case ARROW: {
		double a = atan2(dy, dx);
		cairo_move_to(cr, x, y);
		cairo_line_to(cr, p[1].x, p[1].y);
		for (int sign = -1; sign <= 1; sign += 2) {
			cairo_move_to(cr, p[1].x, p[1].y);
			cairo_rel_line_to(cr, -16 * cos(a + sign * .5), -16 * sin(a + sign * .5));
		}
		contrast_stroke(cr);
		break;
	}
	case INK:
		for (int i = 0; i < s.count; i++) cairo_line_to(cr, p[i].x, p[i].y);
		cairo_stroke(cr);
		break;
	case TRAIL:
		for (int i = 0; i < s.count; i++) {
			double t = (i + 1.0) / s.count;
			if (dracula()) color(cr, 0x50fa7b, t);
			else cairo_set_source_rgba(cr, .1, .96, .83, t);
			cairo_arc(cr, p[i].x, p[i].y, 3 + 6 * t, 0, 2 * G_PI);
			cairo_fill(cr);
		}
		cairo_arc(cr, p[s.count-1].x, p[s.count-1].y, 11, 0, 2 * G_PI);
		if (dracula()) color(cr, 0x282a36, 1);
		else cairo_set_source_rgb(cr, .05, .09, .22);
		cairo_stroke(cr);
		break;
	}
}

// Validate the whole list before replacing the old one. Never parse markup.
// Record each clipped mark before compositing it so the output can attest
// to visible strokes without including the overlay in Ghost's plain view.
static void clip_to(cairo_t *cr, pixman_region32_t *region) {
	int count;
	pixman_box32_t *boxes = pixman_region32_rectangles(region, &count);
	for (int i = 0; i < count; i++) {
		pixman_box32_t b = boxes[i];
		cairo_rectangle(cr, b.x1, b.y1, b.x2 - b.x1, b.y2 - b.y1);
	}
	cairo_clip(cr);
}

static bool paint_visible(cairo_t *cr, struct stroke stroke, struct point *p,
		const char *text, bool cool, pixman_region32_t *clip, double label[4]) {
	cairo_surface_t *ink = cairo_recording_surface_create(CAIRO_CONTENT_COLOR_ALPHA, NULL);
	cairo_t *mark = cairo_create(ink);
	clip_to(mark, clip);
	cairo_set_line_cap(mark, CAIRO_LINE_CAP_ROUND);
	cairo_set_line_join(mark, CAIRO_LINE_JOIN_ROUND);
	paint(mark, stroke, p, text, cool);
	cairo_destroy(mark);
	double x, y, width, height;
	cairo_recording_surface_ink_extents(ink, &x, &y, &width, &height);
	bool drew = width > 0 && height > 0 && cairo_surface_status(ink) == CAIRO_STATUS_SUCCESS;
	if (drew) {
		if (stroke.brush == LABEL) {
			label[0] = x;
			label[1] = y;
			label[2] = x + width;
			label[3] = y + height;
		}
		cairo_save(cr);
		cairo_set_source_surface(cr, ink, 0, 0);
		cairo_paint(cr);
		cairo_restore(cr);
	}
	cairo_surface_destroy(ink);
	return drew;
}

static bool walk(cairo_t *cr, const char *data, size_t len, int width, int height, bool cool,
		pixman_region32_t *clip, uint64_t *painted, double label[4]) {
	int count = 0;
	while (len) {
		struct stroke s;
		struct point p[128] = {0};
		if (++count > 64 || len < sizeof(s)) return false;
		memcpy(&s, data, sizeof(s));
		size_t points = s.count * sizeof(*p);
		size_t size = sizeof(s) + points + s.bytes;
		if (!s.count || s.count > 128 || size > len || s.brush < NUMBER ||
				s.brush > FACTS || (s.brush == NUMBER) != (s.number != 0) ||
				(s.brush == LABEL || s.brush == FACTS) != (s.bytes != 0)) return false;
		if (s.brush == INK ? s.count < 2 : s.brush != TRAIL &&
				s.count != (s.brush == NUMBER || s.brush == LABEL ? 1 : 2)) return false;
		memcpy(p, data + sizeof(s), points);
		for (int i = 0; i < s.count; i++) {
			if (p[i].x >= width || p[i].y >= height) return false;
		}
		const char *text = data + sizeof(s) + points;
		if (s.bytes && !g_utf8_validate(text, s.bytes, NULL)) return false;
		if (s.brush == FACTS && (p[1].x <= p[0].x || p[1].y <= p[0].y)) return false;
		if (clip) {
			*painted += paint_visible(cr, s, p, text, cool, clip, label);
		} else if (cr) {
			paint(cr, s, p, text, cool);
		}
		data += size;
		len -= size;
	}
	return count > 0;
}

bool ghost_draw(uint64_t output, const char *data, size_t len, int width, int height) {
	if (len > sizeof(drawing.data) ||
			!walk(NULL, data, len, width, height, false, NULL, NULL, NULL)) return false;
	drawing.output = output;
	drawing.len = len;
	memcpy(drawing.data, data, len);
	return true;
}

static struct layer *note(uint64_t id) {
	for (size_t i = 0; id && i < MAX_WINDOWS; ++i) {
		if (notes[i].anchor == id) return &notes[i];
	}
	return NULL;
}

bool ghost_anchor(uint64_t id, int style, const char *data, size_t len, int w, int h) {
	if (!id || len > sizeof(notes[0].data)) return false;
	struct layer *slot = note(id);
	if (!len) {
		if (slot) *slot = (struct layer){0};
		return true;
	}
	if (!walk(NULL, data, len, w, h, style, NULL, NULL, NULL)) return false;
	for (size_t i = 0; !slot && i < MAX_WINDOWS; ++i) {
		if (!notes[i].anchor) slot = &notes[i];
	}
	if (!slot) return false;
	*slot = (struct layer){.anchor=id, .style=style, .len=len};
	memcpy(slot->data, data, len);
	return true;
}

void *ghost_list(uint64_t id, size_t *len, uint64_t *style) {
	*style = 0;
	struct layer *slot = note(id);
	if (!slot) return NULL;
	*len = slot->len;
	*style = slot->style;
	return slot->data;
}

bool ghost_find(uint64_t output, const char *data, size_t len, int64_t first, int w, int h) {
	if (len % sizeof(struct match_box) || len > 32 * sizeof(struct match_box) ||
			first < 1 || first > 255) return false;
	struct layer list = {.output = output};
	while (len) {
		struct match_box b;
		memcpy(&b, data, sizeof(b));
		if (!b.width || !b.height || b.x+b.width > w || b.y+b.height > h || first > 255) return false;
		struct { struct stroke s; struct point p[2]; struct stroke n; struct point badge; } item = {
			{HIGHLIGHT, 2, 0, 0}, {{b.x,b.y},{MIN(w-1,b.x+b.width),MIN(h-1,b.y+b.height)}},
			{NUMBER, 1, first++, 0}, {b.x >= 46 ? b.x-24 : MIN(w-1,b.x+b.width+24), b.y+b.height/2}};
		memcpy(list.data + list.len, &item, sizeof(item));
		list.len += sizeof(item);
		data += sizeof(b);
		len -= sizeof(b);
	}
	for (int i = 0; i < OUTPUTS; i++) {
		if (!found[i].output || found[i].output == output) {
			found[i] = list;
			return true;
		}
	}
	return false;
}

struct context { cairo_t *cr; struct sway_output *o; struct overlay_state *state; };

static void anchored(struct wlr_scene_buffer *buf, int x, int y, void *data) {
	struct wlr_scene_surface *s = wlr_scene_surface_try_from_buffer(buf);
	struct layer *slot = s ? note(s->surface->ghost_id) : NULL;
	if (!slot) return;
	struct context *ctx = data;
	if (ctx->state->n_ink == MAX_WINDOWS) return;
	pixman_region32_t clip;
	pixman_region32_init_rect(&clip, ctx->o->lx, ctx->o->ly, ctx->o->width, ctx->o->height);
	pixman_region32_intersect(&clip, &clip, &buf->node.WLR_PRIVATE.visible);
	if (!pixman_region32_not_empty(&clip)) {
		pixman_region32_fini(&clip);
		return;
	}
	pixman_region32_translate(&clip, -x, -y);
	cairo_t *cr = ctx->cr;
	cairo_save(cr);
	cairo_scale(cr, ctx->o->wlr_output->scale, ctx->o->wlr_output->scale);
	cairo_translate(cr, x - ctx->o->lx, y - ctx->o->ly);
	clip_to(cr, &clip);
	uint64_t painted = 0;
	double label[4] = {0};
	walk(cr, slot->data, slot->len, 65536, 65536, slot->style, &clip, &painted, label);
	pixman_region32_fini(&clip);
	cairo_restore(cr);
	if (painted) {
		struct overlay_ink *ink = &ctx->state->ink[ctx->state->n_ink++];
		*ink = (struct overlay_ink){.anchor = slot->anchor, .count = painted};
		if (label[2] > label[0] && label[3] > label[1]) {
			struct wlr_output *out = ctx->o->wlr_output;
			double scale = out->scale;
			int l = CLAMP(floor((label[0] + x - ctx->o->lx) * scale), 0, out->width);
			int t = CLAMP(floor((label[1] + y - ctx->o->ly) * scale), 0, out->height);
			int r = CLAMP(ceil((label[2] + x - ctx->o->lx) * scale), 0, out->width);
			int b = CLAMP(ceil((label[3] + y - ctx->o->ly) * scale), 0, out->height);
			ink->label[0] = l;
			ink->label[1] = t;
			ink->label[2] = r - l;
			ink->label[3] = b - t;
		}
	}
}

static void panel(cairo_t *cr, struct sway_output *o) {
	struct sway_workspace *ws = o->current.active_workspace;
	if (!getenv("GHOST_PANEL") || !ws || ws->current.fullscreen) return;
	cairo_save(cr);
	cairo_scale(cr, o->wlr_output->scale, o->wlr_output->scale);
	cairo_set_source_rgb(cr, .06, .09, .16);
	cairo_rectangle(cr, 0, 0, o->width, PANEL);
	cairo_fill(cr);
	cairo_set_source_rgb(cr, 0, 1, 0);
	cairo_rectangle(cr, 2, 2, 8, 8);
	cairo_fill(cr);
	cairo_set_source_rgb(cr, .35, 1, .83);
	cairo_set_font_size(cr, 14);
	cairo_move_to(cr, 16, 19);
	cairo_show_text(cr, "Ghost     ·     Open an app by voice");
	cairo_set_source_rgb(cr, .92, .94, 1);
	char label[96];
	snprintf(label, sizeof(label), "%d windows     %d minimized     %s",
		ws->current.floating ? ws->current.floating->length : 0, root->scratchpad->length,
		o->wlr_output->name);
	cairo_move_to(cr, MAX(280, o->width-315), 19);
	cairo_show_text(cr, label);
	cairo_restore(cr);
}

// The application list (README, "The application list"): names in
// number order, one per line, a leading 0x01 marking a running one. Drawn
// over everything on one output; never in the plain view Ghost reads.
static struct { uint64_t output; size_t len; char data[4000]; int page, pages; } launcher;

bool ghost_launcher(uint64_t output, const char *data, size_t len, int page, int pages) {
	if (!len) {
		launcher.output = 0;
		launcher.len = 0;
		return true;
	}
	if (!output || len > sizeof(launcher.data) || page < 0 || pages < 1 || page >= pages ||
			!g_utf8_validate(data, len, NULL) || data[len - 1] != '\n') return false;
	int rows = 0;
	for (size_t i = 0; i < len; ++i) {
		unsigned char c = data[i];
		if (c == '\n') rows++;
		else if (c < 0x20 && !(c == 1 && (i == 0 || data[i - 1] == '\n'))) return false;
	}
	if (rows < 1 || rows > 60) return false;
	launcher.output = output;
	launcher.len = len;
	launcher.page = page;
	launcher.pages = pages;
	memcpy(launcher.data, data, len);
	return true;
}

static void text_at(cairo_t *cr, const char *font, const char *text, int len, double x, double y,
		unsigned rgb, int width) {
	PangoLayout *layout = pango_cairo_create_layout(cr);
	PangoFontDescription *f = pango_font_description_from_string(font);
	pango_layout_set_font_description(layout, f);
	pango_font_description_free(f);
	pango_layout_set_text(layout, text, len);
	if (width > 0) {
		pango_layout_set_width(layout, width * PANGO_SCALE);
		pango_layout_set_ellipsize(layout, PANGO_ELLIPSIZE_END);
	}
	color(cr, rgb, 1);
	cairo_move_to(cr, x, y);
	pango_cairo_show_layout(cr, layout);
	g_object_unref(layout);
}

static void rounded(cairo_t *cr, double x, double y, double w, double h, double r) {
	cairo_new_sub_path(cr);
	cairo_arc(cr, x + w - r, y + r, r, -G_PI / 2, 0);
	cairo_arc(cr, x + w - r, y + h - r, r, 0, G_PI / 2);
	cairo_arc(cr, x + r, y + h - r, r, G_PI / 2, G_PI);
	cairo_arc(cr, x + r, y + r, r, G_PI, 3 * G_PI / 2);
	cairo_close_path(cr);
}

struct launcher_layout {
	struct wlr_box box;
	int rows, per;
	double cell_w, cell_h;
};

static struct launcher_layout launcher_layout(struct sway_output *o) {
	int rows = 0;
	for (size_t i = 0; i < launcher.len; ++i) rows += launcher.data[i] == '\n';
	int columns = rows > 16 ? 3 : rows > 8 ? 2 : 1;
	int per = (rows + columns - 1) / columns;
	int w = MIN(o->width - 32, 56 + columns * 260);
	int h = MIN(o->height - 32, 132 + per * 46);
	return (struct launcher_layout){
		.box = {(o->width - w) / 2, (o->height - h) / 2, w, h},
		.rows = rows, .per = per, .cell_w = (w - 56.0) / columns,
		.cell_h = MIN(46.0, (h - 132.0) / MAX(1, per)),
	};
}

static void paint_launcher(cairo_t *cr, struct sway_output *o, struct launcher_layout layout) {
	double x = layout.box.x, y = layout.box.y, w = layout.box.width, h = layout.box.height;
	double cell_w = layout.cell_w, cell_h = layout.cell_h, pad = 28, head = 64, foot = 40;
	cairo_save(cr);
	cairo_scale(cr, o->wlr_output->scale, o->wlr_output->scale);
	// Dracula: background, current line, purple border.
	rounded(cr, x, y, w, h, 16);
	color(cr, 0x282a36, .97);
	cairo_fill_preserve(cr);
	color(cr, 0xbd93f9, 1);
	cairo_set_line_width(cr, 2);
	cairo_stroke(cr);
	cairo_rectangle(cr, x, y, w, h);
	cairo_clip(cr);
	text_at(cr, "Sans Bold 20px", "Applications", -1, x + pad, y + 18, 0xf8f8f2, 0);
	text_at(cr, "Sans 14px", "Say a number or a name", -1, x + pad + 160, y + 24, 0x6272a4, 0);
	const char *line = launcher.data;
	for (int i = 0; i < layout.rows; ++i) {
		const char *end = memchr(line, '\n', launcher.data + launcher.len - line);
		bool running = *line == 1;
		const char *name = line + running;
		int col = i / layout.per, row = i % layout.per;
		double cx = x + pad + col * cell_w, cy = y + head + row * cell_h;
		rounded(cr, cx, cy + 4, cell_w - 12, cell_h - 8, 8);
		color(cr, 0x44475a, .55);
		cairo_fill(cr);
		char number[8];
		g_snprintf(number, sizeof(number), "%d", i + 1);
		cairo_arc(cr, cx + 22, cy + cell_h / 2, 15, 0, 2 * G_PI);
		color(cr, 0x44475a, 1);
		cairo_fill_preserve(cr);
		color(cr, 0x8be9fd, 1);
		cairo_set_line_width(cr, 2);
		cairo_stroke(cr);
		PangoLayout *layout = pango_cairo_create_layout(cr);
		PangoFontDescription *f = pango_font_description_from_string("Sans Bold 14px");
		pango_layout_set_font_description(layout, f);
		pango_font_description_free(f);
		pango_layout_set_text(layout, number, -1);
		int nw, nh;
		pango_layout_get_pixel_size(layout, &nw, &nh);
		color(cr, 0x8be9fd, 1);
		cairo_move_to(cr, cx + 22 - nw / 2.0, cy + cell_h / 2 - nh / 2.0);
		pango_cairo_show_layout(cr, layout);
		g_object_unref(layout);
		text_at(cr, "Sans 16px", name, end - name, cx + 46, cy + 13, 0xf8f8f2, cell_w - 80);
		if (running) {
			cairo_arc(cr, cx + cell_w - 26, cy + cell_h / 2, 4, 0, 2 * G_PI);
			color(cr, 0x50fa7b, 1);
			cairo_fill(cr);
		}
		line = end + 1;
	}
	char page[96];
	if (launcher.pages > 1) {
		g_snprintf(page, sizeof(page), "Page %d of %d  ·  say \u201cnext page\u201d",
			launcher.page + 1, launcher.pages);
	} else {
		page[0] = 0;
	}
	// The legend: a green dot marks a running application.
	cairo_arc(cr, x + pad + 5, y + h - foot + 17, 4, 0, 2 * G_PI);
	color(cr, 0x50fa7b, 1);
	cairo_fill(cr);
	text_at(cr, "Sans 13px", "running", -1, x + pad + 16, y + h - foot + 8, 0x6272a4, 0);
	if (page[0]) text_at(cr, "Sans 13px", page, -1, x + pad + 100, y + h - foot + 8, 0x6272a4, 0);
	cairo_restore(cr);
}

static bool overlaps_box(struct wlr_box a, struct wlr_box b) {
	return a.width > 0 && a.height > 0 && b.width > 0 && b.height > 0 &&
		a.x < b.x + b.width && b.x < a.x + a.width &&
		a.y < b.y + b.height && b.y < a.y + a.height;
}

static bool fits_box(struct wlr_box a, struct wlr_box b) {
	return a.x >= b.x && a.y >= b.y && a.x + a.width <= b.x + b.width &&
		a.y + a.height <= b.y + b.height;
}

// Try the window's edges in the same order as the annotation placer:
// beside, below, above. Then try the nearest safe corner of the work area.
static bool answer_place(struct wlr_box *card, struct wlr_box work, struct wlr_box subject,
		const struct wlr_box *obstacles, size_t n) {
	int w = card->width, h = card->height, gap = 12;
	int x0 = work.x + gap, y0 = work.y + gap;
	int x1 = work.x + work.width - w - gap, y1 = work.y + work.height - h - gap;
	if (x1 < x0 || y1 < y0) return false;
	int x = CLAMP(subject.x, x0, x1), y = CLAMP(subject.y, y0, y1);
	int places[][2] = {
		{subject.x + subject.width + gap, y}, {subject.x - w - gap, y},
		{x, subject.y + subject.height + gap}, {x, subject.y - h - gap},
		{x1, y0}, {x0, y0}, {x1, y1}, {x0, y1},
	};
	for (size_t i = 0; i < G_N_ELEMENTS(places); ++i) {
		if (!subject.width && i < 4) continue;
		*card = (struct wlr_box){places[i][0], places[i][1], w, h};
		if (!fits_box(*card, work)) continue;
		bool free = true;
		for (size_t j = 0; free && j < n; ++j) free = !overlaps_box(*card, obstacles[j]);
		if (free) return true;
	}
	return false;
}

static void answer_card(cairo_t *cr, const struct answer *answer, struct wlr_box work,
		struct wlr_box subject, const struct wlr_box *obstacles, size_t n) {
	if (!answer->fact.text[0] || work.width < 140 || work.height < 100) return;
	PangoLayout *layout = pango_cairo_create_layout(cr);
	PangoFontDescription *font = pango_font_description_from_string("Sans 17px");
	pango_layout_set_font_description(layout, font);
	pango_font_description_free(font);
	pango_layout_set_text(layout, answer->fact.text, -1);
	pango_layout_set_wrap(layout, PANGO_WRAP_WORD_CHAR);
	pango_layout_set_width(layout, MIN(360, work.width - 60) * PANGO_SCALE);
	pango_layout_set_height(layout, work.height / 2 * PANGO_SCALE);
	pango_layout_set_ellipsize(layout, PANGO_ELLIPSIZE_END);
	int w, h;
	pango_layout_get_pixel_size(layout, &w, &h);
	struct wlr_box box = {.width = w + 32, .height = h + 24};
	if (answer_place(&box, work, subject, obstacles, n)) {
		unsigned int accent = 0x8be9fd;
		switch (answer->fact.kind) {
		case ANSWER_NOTE: accent = 0xffb86c; break;
		case ANSWER_QUESTION: accent = 0xbd93f9; break;
		case ANSWER_RECEIPT: accent = 0x50fa7b; break;
		}
		rounded(cr, box.x + 1, box.y + 1, box.width - 2, box.height - 2, 10);
		color(cr, 0x282a36, .98);
		cairo_fill_preserve(cr);
		color(cr, accent, 1);
		cairo_set_line_width(cr, 2);
		cairo_stroke(cr);
		color(cr, 0xf8f8f2, 1);
		cairo_move_to(cr, box.x + 16, box.y + 12);
		pango_cairo_show_layout(cr, layout);
	}
	g_object_unref(layout);
}

struct answer_surface {
	const struct answer *answer;
	struct sway_output *output;
	cairo_t *cr;
};

static void answer_points(struct wlr_scene_buffer *buf, int x, int y, void *data) {
	struct answer_surface *ctx = data;
	struct wlr_scene_surface *s = wlr_scene_surface_try_from_buffer(buf);
	const struct answer *answer = ctx->answer;
	if (!s || s->surface->ghost_id != answer->fact.anchor) return;
	struct sway_output *o = ctx->output;
	pixman_region32_t clip;
	pixman_region32_init_rect(&clip, o->lx, o->ly, o->width, o->height);
	pixman_region32_intersect(&clip, &clip, &buf->node.WLR_PRIVATE.visible);
	pixman_region32_translate(&clip, -x, -y);
	cairo_t *cr = ctx->cr;
	cairo_save(cr);
	cairo_translate(cr, x - o->lx, y - o->ly);
	clip_to(cr, &clip);
	for (size_t i = 0; i < answer->count; ++i) {
		struct point points[2];
		memcpy(points, answer->points[i], sizeof(points));
		if (answer->fact.kind == ANSWER_POINT) {
			paint(cr, (struct stroke){.brush = ARROW}, points, NULL, true);
		} else {
			paint(cr, (struct stroke){.brush = HIGHLIGHT}, points, NULL, true);
			struct point badge = {
				.x = points[0].x >= 28 ? points[0].x - 22 : points[1].x + 22,
				.y = (points[0].y + points[1].y) / 2,
			};
			// A separate badge leaves the item itself readable.
			char number[4];
			g_snprintf(number, sizeof(number), "%zu", i + 1);
			caption(cr, badge, number, -1, true);
		}
	}
	cairo_restore(cr);
	pixman_region32_fini(&clip);
}

static struct wlr_box recorded_ink(cairo_surface_t *surface, int width, int height) {
	double x, y, w, h;
	cairo_recording_surface_ink_extents(surface, &x, &y, &w, &h);
	if (w <= 0 || h <= 0) return (struct wlr_box){0};
	int left = CLAMP(floor(x), 0, width), right = CLAMP(ceil(x + w), 0, width);
	int top = CLAMP(floor(y), 0, height), bottom = CLAMP(ceil(y + h), 0, height);
	return (struct wlr_box){left, top, right - left, bottom - top};
}

static bool answer_active(const struct answer *answer, uint64_t now) {
	return answer->active && (!answer->end_ns || now < answer->end_ns);
}

static struct wlr_box paint_answer(cairo_t *cr, struct sway_output *o,
		const struct answer *answer, struct answer_ink *ink, uint64_t now,
		struct wlr_box bubble, struct wlr_box launcher_box, struct wlr_box prior) {
	struct wlr_box work, subject, field;
	struct wlr_box empty = {0};
	if (!answer_active(answer, now) || (!answer->fact.anchor && answer->fact.output != o->node.id) ||
			!ghost_answer_area(o, answer->fact.anchor, &work, &subject, &field)) return empty;
	cairo_surface_t *recording = cairo_recording_surface_create(CAIRO_CONTENT_COLOR_ALPHA, NULL);
	cairo_t *layer = cairo_create(recording);
	cairo_set_line_cap(layer, CAIRO_LINE_CAP_ROUND);
	cairo_set_line_join(layer, CAIRO_LINE_JOIN_ROUND);
	if (answer->fact.kind == ANSWER_APPS) {
		if (launcher_box.width) {
			// The second header line fits the whole total on a one-column
			// drawer as well. Keep the arrow clear of the app names.
			text_at(layer, "Sans Bold 14px", answer->fact.text, -1,
				launcher_box.x + 28, launcher_box.y + 42, 0x8be9fd,
				MAX(1, launcher_box.width - 56));
			struct point arrow[2] = {
				{launcher_box.x + 14, MAX(4, launcher_box.y - 25)},
				{launcher_box.x + 27, launcher_box.y + 10},
			};
			struct wlr_box arrow_box = {launcher_box.x, MAX(0, launcher_box.y - 31), 48, 56};
			if (!overlaps_box(arrow_box, bubble))
				paint(layer, (struct stroke){.brush = ARROW}, arrow, NULL, true);
		} else {
			struct wlr_box obstacles[] = {field, bubble, prior};
			answer_card(layer, answer, work, subject, obstacles, G_N_ELEMENTS(obstacles));
		}
	} else {
		if (answer->count)
			wlr_scene_node_for_each_buffer(&root->root_scene->tree.node, answer_points,
				&(struct answer_surface){answer, o, layer});
		if (answer->fact.kind != ANSWER_POINT) {
			if (answer->stop_receipt) field = (struct wlr_box){0};
			struct wlr_box obstacles[] = {field, bubble, launcher_box, prior};
			answer_card(layer, answer, work, subject, obstacles, G_N_ELEMENTS(obstacles));
		}
	}
	cairo_destroy(layer);
	struct wlr_box box = recorded_ink(recording, o->width, o->height);
	if (box.width && box.height) {
		double scale = o->wlr_output->scale;
		uint64_t remain = answer->end_ns ? answer->end_ns - now : FADE_NS;
		cairo_save(cr);
		cairo_scale(cr, scale, scale);
		cairo_set_source_surface(cr, recording, 0, 0);
		cairo_paint_with_alpha(cr, MIN(1.0, remain / (double)FADE_NS));
		cairo_restore(cr);
		int left = floor(box.x * scale), top = floor(box.y * scale);
		int right = ceil((box.x + box.width) * scale), bottom = ceil((box.y + box.height) * scale);
		*ink = (struct answer_ink){answer->fact.token, {left, top, right - left, bottom - top}};
	}
	cairo_surface_destroy(recording);
	return box;
}

// Find marks retire when what they marked may have moved or changed:
// Ghost's own scroll, wheel or drag on that output, a window operation
// (zero clears every output), or content damage crossing a marked box.
void ghost_found_clear(uint64_t output) {
	for (int i = 0; i < OUTPUTS; i++) {
		if (found[i].len && (!output || found[i].output == output)) {
			found[i] = (struct layer){0};
		}
	}
}

// Damage that covers the whole output is a repaint, not the content
// moving; anything less that crosses a highlight retires that output's marks.
bool ghost_found_damaged(uint64_t output, pixman_region32_t *damage, int width, int height) {
	pixman_box32_t *e = pixman_region32_extents(damage);
	if (!pixman_region32_not_empty(damage) ||
			(e->x1 <= 0 && e->y1 <= 0 && e->x2 >= width && e->y2 >= height)) return false;
	bool cleared = false;
	for (int i = 0; i < OUTPUTS; i++) {
		struct layer *l = &found[i];
		if (!l->len || l->output != output) continue;
		size_t at = 0;
		while (at + sizeof(struct stroke) <= l->len) {
			struct stroke st;
			memcpy(&st, l->data + at, sizeof(st));
			size_t size = sizeof(st) + st.count * sizeof(struct point) + st.bytes;
			if (at + size > l->len) break;
			if (st.brush == HIGHLIGHT && st.count == 2) {
				struct point p[2];
				memcpy(p, l->data + at + sizeof(st), sizeof(p));
				pixman_box32_t b = {p[0].x, p[0].y, p[1].x + 1, p[1].y + 1};
				if (pixman_region32_contains_rectangle(damage, &b) != PIXMAN_REGION_OUT) {
					*l = (struct layer){0};
					cleared = true;
					break;
				}
			}
			at += size;
		}
	}
	return cleared;
}

// What the person sees of Ghost's own lists, for WORLD: the number of find
// highlights on screen, and the application list's rows, page and pages.
uint64_t ghost_visible_state(void) {
	uint64_t marks = 0;
	for (int i = 0; i < OUTPUTS; i++) {
		size_t at = 0;
		while (found[i].len && at + sizeof(struct stroke) <= found[i].len) {
			struct stroke st;
			memcpy(&st, found[i].data + at, sizeof(st));
			marks += st.brush == HIGHLIGHT;
			at += sizeof(st) + st.count * sizeof(struct point) + st.bytes;
		}
	}
	uint64_t rows = 0;
	for (size_t i = 0; launcher.len && i < launcher.len; ++i) rows += launcher.data[i] == '\n';
	uint64_t page = launcher.len ? (uint64_t)launcher.page : 0;
	uint64_t pages = launcher.len ? (uint64_t)launcher.pages : 0;
	return (marks & 0xffff) | (rows & 0xffff) << 16 | (page & 0xffff) << 32 | (pages & 0xffff) << 48;
}

static uint64_t layers(void) {
	uint64_t count = 0;
	for (size_t i = 0; i < MAX_WINDOWS; i++) count += notes[i].anchor != 0;
	for (size_t i = 0; i < OUTPUTS; i++) count += found[i].len != 0;
	return count;
}

static bool paint_layers(struct sway_output *o, cairo_surface_t *surface, int width, int height,
		struct overlay_state *state) {
	uint64_t output = o->node.id;
	cairo_t *cr = cairo_create(surface);
	cairo_set_line_cap(cr, CAIRO_LINE_CAP_ROUND);
	cairo_set_line_join(cr, CAIRO_LINE_JOIN_ROUND);
	if (!o->wlr_output->transform) panel(cr, o);
	uint64_t now = answer_now();
	struct wlr_box bubble = {0}, launcher_box = {0};
	if (drawing.output == output) {
		if (answer_active(&answers[0], now) || answer_active(&answers[1], now)) {
			cairo_surface_t *recording = cairo_recording_surface_create(CAIRO_CONTENT_COLOR_ALPHA, NULL);
			cairo_t *words = cairo_create(recording);
			walk(words, drawing.data, drawing.len, width, height, false, NULL, NULL, NULL);
			cairo_destroy(words);
			struct wlr_box ink = recorded_ink(recording, width, height);
			double scale = o->wlr_output->scale;
			bubble = (struct wlr_box){floor(ink.x / scale), floor(ink.y / scale),
				ceil(ink.width / scale) + 1, ceil(ink.height / scale) + 1};
			cairo_set_source_surface(cr, recording, 0, 0);
			cairo_paint(cr);
			cairo_surface_destroy(recording);
		} else {
			walk(cr, drawing.data, drawing.len, width, height, false, NULL, NULL, NULL);
		}
	}
	for (int i = 0; i < OUTPUTS; i++) {
		if (found[i].output == output && found[i].len)
			walk(cr, found[i].data, found[i].len, width, height, false, NULL, NULL, NULL);
	}
	if (launcher.output == output && launcher.len && !o->wlr_output->transform) {
		struct launcher_layout layout = launcher_layout(o);
		launcher_box = layout.box;
		paint_launcher(cr, o, layout);
	}
	if (state->layers && !o->wlr_output->transform)
		wlr_scene_node_for_each_buffer(&root->root_scene->tree.node, anchored,
			&(struct context){cr, o, state});
	if (!o->wlr_output->transform) {
		struct wlr_box question = paint_answer(cr, o, &answers[1],
			&state->answers[1], now, bubble, launcher_box, (struct wlr_box){0});
		paint_answer(cr, o, &answers[0], &state->answers[0], now, bubble, launcher_box, question);
	}
	bool ok = cairo_status(cr) == CAIRO_STATUS_SUCCESS;
	cairo_destroy(cr);
	return ok;
}

#ifdef GHOST_FX
#include <wlr/render/wlr_texture.h>

bool ghost_overlay(struct sway_output *o, struct wlr_texture **texture, struct overlay_state *state) {
	struct wlr_output *out = o->wlr_output;
	struct sway_workspace *ws = o->current.active_workspace;
	// Don't allocate and upload a full transparent texture for a hidden panel.
	bool panel_visible = getenv("GHOST_PANEL") && ws && !ws->current.fullscreen && !out->transform;
	state->layers = layers();
	uint64_t now = answer_now();
	bool needed = panel_visible || drawing.output == o->node.id || state->layers ||
		(launcher.output == o->node.id && launcher.len) ||
		answer_active(&answers[0], now) || answer_active(&answers[1], now);
	if (!needed) return true;
	cairo_surface_t *surface = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, out->width, out->height);
	if (paint_layers(o, surface, out->width, out->height, state)) {
		cairo_surface_flush(surface);
		*texture = wlr_texture_from_pixels(out->renderer, DRM_FORMAT_ARGB8888,
			cairo_image_surface_get_stride(surface), out->width, out->height,
			cairo_image_surface_get_data(surface));
	}
	cairo_surface_destroy(surface);
	return *texture != NULL;
}
#else
bool ghost_paint(struct sway_output *o, struct wlr_buffer *buf, struct overlay_state *state) {
	void *pixels;
	uint32_t fmt;
	size_t stride;
	if (!wlr_buffer_begin_data_ptr_access(buf, WLR_BUFFER_DATA_PTR_ACCESS_READ |
			WLR_BUFFER_DATA_PTR_ACCESS_WRITE, &pixels, &fmt, &stride)) return false;
	bool ok = false;
	if (fmt == DRM_FORMAT_XRGB8888 || fmt == DRM_FORMAT_ARGB8888) {
		cairo_surface_t *surface = cairo_image_surface_create_for_data(pixels,
			fmt == DRM_FORMAT_XRGB8888 ? CAIRO_FORMAT_RGB24 : CAIRO_FORMAT_ARGB32,
			buf->width, buf->height, stride);
		state->layers = layers();
		ok = paint_layers(o, surface, buf->width, buf->height, state);
		cairo_surface_destroy(surface);
	}
	wlr_buffer_end_data_ptr_access(buf);
	return ok;
}
#endif
