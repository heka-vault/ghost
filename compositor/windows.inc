// Included by ghost.c on Sway's event loop. No command parser, IPC or shell.
#include "sway/tree/arrange.h"
#include "sway/tree/view.h"
#include "sway/desktop/transaction.h"
#include <sys/mman.h>

_Static_assert(sizeof(struct window_info) == 320, "window ABI");
static struct window_info windows[MAX_WINDOWS];
static void world_soon(void);
static size_t window_count;

static void copy_name(char *dst, size_t size, const char *src) {
	if (!src) return;
	g_strlcpy(dst, src, size);
	const char *end;
	if (!g_utf8_validate(dst, -1, &end)) dst[end - dst] = 0;
}

// Output records (id 0) include empty monitors. Current floating order is
// bottom to top. Never retain a view pointer across an event loop turn.
// Fills at most MAX_WINDOWS records; returns how many, or MAX_WINDOWS + 1
// when more did not fit.
static size_t collect(struct window_info *next, uint64_t focus) {
	size_t n = 0;
	for (int i = 0; i <= OUTPUTS; i++) {
		struct sway_output *o = i == OUTPUTS ? NULL : slots[i];
		list_t *list = root->scratchpad;
		if (i < OUTPUTS) {
			if (!o || !o->enabled || !o->current.active_workspace) continue;
			if (n == MAX_WINDOWS) return MAX_WINDOWS + 1;
			next[n] = (struct window_info){.output=o->node.id, .x=o->lx, .y=o->ly,
				.width=o->width, .height=o->height};
			copy_name(next[n++].name, 64, o->wlr_output->name);
			list = o->current.active_workspace->current.floating;
		}
		for (int j = 0; list && j < list->length; j++) {
			struct sway_container *c = list->items[j];
			if (!c->view || !c->view->surface || c->node.destroying ||
					(!o && !container_is_scratchpad_hidden(c))) continue;
			if (n == MAX_WINDOWS) return MAX_WINDOWS + 1;
			uint64_t id = identity(c->view->surface);
			struct window_info *w = &next[n++];
			*w = (struct window_info){id, o ? o->node.id : 0, id == focus, !o,
				c->current.x, c->current.y, c->current.width, c->current.height, .name={0}};
			if (o) copy_name(w->name, sizeof(w->name), o->wlr_output->name);
			copy_name(w->app, sizeof(w->app), view_get_app_id(c->view) ?: view_get_class(c->view));
			copy_name(w->title, sizeof(w->title), view_get_title(c->view));
		}
	}
	return n;
}

static bool snapshot(uint64_t focus) {
	struct window_info next[MAX_WINDOWS] = {0};
	size_t n = collect(next, focus);
	if (n > MAX_WINDOWS) return false;
	// A new title alone (a browser's tab, a clock in a title) is not a new
	// scene: only windows, their places, outputs and focus move the epoch.
	bool moved = n != window_count;
	for (size_t i = 0; !moved && i < n; ++i) {
		moved = memcmp(&next[i], &windows[i], offsetof(struct window_info, title)) != 0;
	}
	if (moved) epoch++;
	memcpy(windows, next, n * sizeof(*next));
	window_count = n;
	return true;
}

static bool by_id(struct sway_container *c, void *data) {
	return !c->node.destroying && c->view && c->view->surface &&
		identity(c->view->surface) == *(uint64_t *)data;
}

static bool window_exists(uint64_t id) {
	return root_find_container(by_id, &id) != NULL;
}

static struct sway_container *lookup(uint64_t id) {
	for (size_t i = 0; id && i < window_count; i++) {
		if (windows[i].id == id) return root_find_container(by_id, &id);
	}
	return NULL;
}

static struct wlr_box bounds(struct sway_container *c) {
	return (struct wlr_box){c->current.x, c->current.y, c->current.width, c->current.height};
}

static void place(struct sway_container *c, struct wlr_box b) {
	c->pending.width = b.width;
	c->pending.height = b.height;
	container_floating_move_to(c, b.x, b.y);
	arrange_container(c);
}

static struct wlr_box work_area(struct sway_output *o) {
	struct wlr_box b = {o->lx, o->ly + PANEL, o->width, o->height - PANEL};
	// Only the synthetic lab panel lacks an exclusive layer.
	if (!getenv("GHOST_PANEL")) {
		b = o->usable_area;
		b.x += o->lx;
		b.y += o->ly;
	}
	return b;
}

static struct wlr_box tile(struct sway_output *o, int mode) {
	struct wlr_box b = work_area(o);
	if (mode == FILL) return b;
	bool right = mode % 2 == 0;
	int dx = right ? b.width / 2 : 0;
	b.x += dx;
	b.width = right ? b.width - dx : b.width / 2;
	if (mode >= TOP_LEFT) {
		bool bottom = mode >= BOTTOM_LEFT;
		int dy = bottom ? b.height / 2 : 0;
		b.y += dy;
		b.height = bottom ? b.height - dy : b.height / 2;
	}
	return b;
}

static bool ready(struct sway_container *c) {
	return c && c->pending.workspace && c->current.workspace == c->pending.workspace &&
		c->current.fullscreen_mode == c->pending.fullscreen_mode && container_is_floating(c);
}

static void leave_fullscreen(struct sway_container *c) {
	if (c && c->pending.fullscreen_mode) container_fullscreen_disable(c);
}

static int manage(struct request *r, uint64_t other) {
	struct sway_container *c = lookup((uint64_t)r->b ?: view.keyboard);
	if (!c) return CHANGED;
	// A minimized (hidden) window closes as it is: "close the calculator"
	// needs no workspace and nothing raised or focused.
	if (r->a == CLOSE_VIEW && container_is_scratchpad_hidden(c)) {
		view_close(c->view);
		transaction_commit_dirty();
		epoch++;
		repaint();
		world_soon();
		return SUBMITTED;
	}
	if (r->a == RESTORE) {
		if (!seat_get_focused_workspace(seat) || !container_is_scratchpad_hidden(c)) return CHANGED;
		root_scratchpad_show(c);
		root_scratchpad_remove_container(c);
	} else {
		if (!ready(c)) return CHANGED;
		struct sway_workspace *ws = c->pending.workspace;
		struct sway_output *o = ws->output;
		// Global fullscreen covers other outputs as well. Only an operation
		// addressed to that window may leave it.
		if (!o || (root->fullscreen_global && root->fullscreen_global != c)) return CHANGED;
		switch (r->a) {
		case LEFT_HALF ... FILL:
			if (ws->fullscreen && ws->fullscreen != c) return CHANGED;
			leave_fullscreen(c);
			place(c, tile(o, r->a));
			break;
		case SEND_TO: {
			struct sway_output *dest = NULL;
			for (int i = 0; i < OUTPUTS; i++) {
				struct sway_output *d = slots[i];
				if (!d || !d->enabled || d == o || (other && d->node.id != other)) continue;
				if (dest) return CHANGED;
				dest = d;
			}
			struct sway_workspace *dest_ws = dest ? output_get_active_workspace(dest) : NULL;
			if (!dest_ws || dest_ws->fullscreen) return CHANGED;
			struct wlr_box area = work_area(dest);
			if (area.width <= 0 || area.height <= 0) return CHANGED;
			leave_fullscreen(c);
			struct wlr_box b = {c->pending.x, c->pending.y, c->pending.width, c->pending.height};
			b.width = MIN(b.width, area.width);
			b.height = MIN(b.height, area.height);
			b.x = CLAMP(b.x - o->lx + dest->lx, area.x, area.x + area.width - b.width);
			b.y = CLAMP(b.y - o->ly + dest->ly, area.y, area.y + area.height - b.height);
			place(c, b);
			break;
		}
		case PAIR:
		case SWAP: {
			struct sway_container *d = lookup(other);
			if (c == d || !ready(d) || d->pending.fullscreen_mode ||
					c->pending.fullscreen_mode || ws->fullscreen ||
					d->pending.workspace->fullscreen) return CHANGED;
			struct wlr_box a = bounds(c), b = bounds(d);
			place(c, r->a == PAIR ? tile(o, LEFT_HALF) : b);
			place(d, r->a == PAIR ? tile(o, RIGHT_HALF) : a);
			container_raise_floating(d);
			break;
		}
		case FRONT:
			if (ws->fullscreen && ws->fullscreen != c) {
				leave_fullscreen(ws->fullscreen);
				arrange_workspace(ws);
			}
			break;
		case FULLSCREEN_ON:
			container_set_fullscreen(c, FULLSCREEN_WORKSPACE);
			arrange_workspace(ws);
			break;
		case FULLSCREEN_OFF:
			leave_fullscreen(c);
			arrange_workspace(ws);
			break;
		case MINIMIZE:
			if (c->scratchpad) return CHANGED;
			root_scratchpad_add_container(c, NULL);
			break;
		case CLOSE_VIEW: view_close(c->view); break;
		default: return UNAVAILABLE;
		}
	}
	if (r->a != MINIMIZE && r->a != CLOSE_VIEW) {
		container_raise_floating(c);
		seat_set_focus_container(seat, c);
	}
	transaction_commit_dirty();
	epoch++;
	repaint();
	world_soon();
	return SUBMITTED;
}

// Keep desktop-file lookup, MIME sniffing and application startup off the
// compositor thread. Only the helper inherits the private literal on stdin.
static int launch(struct request *r, size_t len) {
	if (r->a < APPLICATION || r->a > APP_URI || !len ||
			!g_utf8_validate(r->literal, len, NULL)) return UNAVAILABLE;
	int fd = memfd_create("open", MFD_CLOEXEC);
	if (fd < 0) return UNAVAILABLE;
	char kind[] = {(char)('0' + r->a), 0};
	char *argv[] = {"ghost-open", kind, NULL};
	bool ok = write(fd, r->literal, len) == (ssize_t)len && lseek(fd, 0, SEEK_SET) == 0 &&
		g_spawn_async_with_fds(NULL, argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL,
			NULL, fd, -1, -1, NULL);
	close(fd);
	return ok ? SUBMITTED : UNAVAILABLE;
}

#ifdef GHOST_FX
static size_t geometry(struct sway_output *o, struct window_geometry *records) {
	size_t n = 0;
	for (size_t i = 0; i < window_count; ++i) {
		if (!windows[i].id || windows[i].output != o->node.id) continue;
		struct sway_container *c = lookup(windows[i].id);
		if (!c) continue;
		struct window_geometry *g = &records[n++];
		*g = (struct window_geometry){.id = windows[i].id,
			.x = c->current.content_x, .y = c->current.content_y,
			.width = c->current.content_width, .height = c->current.content_height};
		if (c->current.fullscreen_mode) continue;
		if (container_has_corner_radius(c)) g->radius = c->corner_radius;
		struct wlr_scene_shadow *s = c->shadow;
		if (s && s->node.enabled && container_has_shadow(c)) {
			g->left = MAX(0, -s->node.x);
			g->top = MAX(0, -s->node.y);
			g->right = MAX(0, s->node.x + s->width - c->current.width);
			g->bottom = MAX(0, s->node.y + s->height - c->current.height);
		}
	}
	return n;
}
#endif
