// The desktop as Ghost's model holds it (README, "Live desktop model").
// Included by ghost.c after the window and field walks, on Sway's loop.
//
// The compositor pushes a WORLD notice on the frame line whenever the
// windows, their titles, places and stacking, the outputs, focus or the
// focused field's state change, and answers WORLD (31) with all of it.
// WORLD needs no export: it is information, never a binding. Every input
// still names a checked export as before.

_Static_assert(sizeof(struct world_head) == 64, "world head ABI");
_Static_assert(sizeof(struct world_output) == 128, "world output ABI");

static struct {
	struct world_head head;
	struct world_output outputs[OUTPUTS];
	struct window_info windows[MAX_WINDOWS];
	// The process of each window record (zero for an output record), after
	// the windows in WORLD's tail: whose home a title's "~" means.
	uint64_t pids[MAX_WINDOWS];
	size_t n_answers;
	struct answer_fact answers[ANSWER_SLOTS];
} world;
static uint64_t world_serial, world_digest;
static struct wl_event_source *world_idle, *world_timer, *answer_timer;

static uint64_t fnv(uint64_t h, const void *data, size_t n) {
	const unsigned char *p = data;
	for (size_t i = 0; i < n; ++i) {
		h ^= p[i];
		h *= 1099511628211ull;
	}
	return h;
}

// Fill `world` from the live scene. Pointers are not kept past this turn.
static void world_build(void) {
	struct wlr_seat *s = seat->wlr_seat;
	struct wlr_surface *focus = s->keyboard_state.focused_surface;
	uint64_t keyboard = identity(focus);
	memset(&world, 0, sizeof(world));
	world.head.keyboard = keyboard;
	world.head.windows = collect(world.windows, keyboard);
	for (size_t i = 0; i < world.head.windows && i < MAX_WINDOWS; ++i) {
		uint64_t id = world.windows[i].id;
		struct sway_container *c = id ? root_find_container(by_id, &id) : NULL;
		world.pids[i] = c && c->view && c->view->pid > 0 ? (uint64_t)c->view->pid : 0;
	}
	size_t n = 0;
	for (int i = 0; i < OUTPUTS; ++i) {
		struct sway_output *o = slots[i];
		if (!o || !o->enabled) continue;
		struct sway_workspace *ws = o->current.active_workspace;
		struct sway_container *full = root->fullscreen_global ?:
			(ws ? ws->current.fullscreen : NULL);
		struct wlr_box area = work_area(o);
		struct world_output *w = &world.outputs[n++];
		*w = (struct world_output){.id = o->node.id, .x = o->lx, .y = o->ly,
			.width = o->width, .height = o->height,
			.scale_milli = (int64_t)(o->wlr_output->scale * 1000),
			.transform = o->wlr_output->transform,
			.work = {area.x, area.y, area.width, area.height},
			.fullscreen = full && full->view && full->view->surface ?
				identity(full->view->surface) : 0};
		copy_name(w->name, sizeof(w->name), o->wlr_output->name);
	}
	world.head.outputs = n;
	struct sway_workspace *ws = seat_get_focused_workspace(seat);
	world.head.focused_output = ws && ws->output ? ws->output->node.id : 0;
	world.head.visible = ghost_visible_state();
	for (size_t a = 0; a < ANSWER_SLOTS; ++a) {
		struct answer_fact *fact = &world.answers[world.n_answers];
		uint64_t serial = ghost_answer_fact(a, fact);
		if (!serial) continue;
		world.n_answers++;
		for (int i = 0; i < OUTPUTS; ++i) {
			struct sway_output *o = slots[i];
			struct answer_ink *ink = &rendered[i].overlay.answers[a];
			if (!o || !o->enabled || rendered[i].commit != o->wlr_output->commit_seq ||
					ink->serial != serial) continue;
			fact->showing = 1;
			fact->output = o->node.id;
			memcpy(fact->ink, ink->box, sizeof(fact->ink));
			break;
		}
	}
	// The focused field's flags exactly as FIELDS reports them.
	if (keyboard) {
		static struct field all[128];
		size_t count = walk_fields(all, 128, false);
		for (size_t i = 0; i < count; ++i) {
			if (all[i].surface == keyboard) {
				world.head.field = keyboard;
				world.head.field_flags |= all[i].flags;
			}
		}
	}
}

// Recompute; when anything changed, a new serial and one notice. A notice
// the frame line could not take is sent again on the next check.
static void world_update(void) {
	if (!seat || server.session_lock.lock) return;
	world_build();
	uint64_t h = 14695981039346656037ull;
	h = fnv(h, &world.head, sizeof(world.head));
	h = fnv(h, world.outputs, world.head.outputs * sizeof(*world.outputs));
	size_t listed = world.head.windows > MAX_WINDOWS ? MAX_WINDOWS : world.head.windows;
	h = fnv(h, world.windows, listed * sizeof(*world.windows));
	h = fnv(h, world.pids, listed * sizeof(*world.pids));
	h = fnv(h, world.answers, world.n_answers * sizeof(*world.answers));
	if (h == world_digest) {
		world.head.serial = world_serial;
		return;
	}
	world.head.serial = world_serial + 1;
	if (!connected) return;
	struct frame f = {.type = WORLD_CHANGED, .seq = world_serial + 1, .epoch = epoch,
		.generation = generation, .ns = now()};
	if (send(FRAMES, &f, sizeof(f), MSG_DONTWAIT | MSG_NOSIGNAL) == sizeof(f)) {
		world_serial++;
		world_digest = h;
	}
}

static void world_check(void *data) {
	world_idle = NULL;
	world_update();
}

// After the current event: the scene is consistent again by then.
static void world_soon(void) {
	if (!world_idle && seat) {
		world_idle = wl_event_loop_add_idle(server.wl_event_loop, world_check, NULL);
	}
}

// Titles and app ids change without a signal Ghost listens to.
static int world_tick(void *data) {
	world_soon();
	wl_event_source_timer_update(world_timer, 250);
	return 0;
}

static void answer_schedule(void) {
	wl_event_source_timer_update(answer_timer, ghost_answer_delay(now()));
}

static int answer_tick(void *data) {
	repaint();
	answer_schedule();
	return 0;
}

static void world_start(void) {
	world_timer = wl_event_loop_add_timer(server.wl_event_loop, world_tick, NULL);
	answer_timer = wl_event_loop_add_timer(server.wl_event_loop, answer_tick, NULL);
	if (!world_timer || !answer_timer) abort();
	wl_event_source_timer_update(world_timer, 250);
}

// WORLD's reply tail: the head, the outputs, then the windows.
static struct iovec world_reply(void) {
	world_update();
	static unsigned char tail[sizeof(world)];
	size_t at = 0;
	memcpy(tail, &world.head, sizeof(world.head));
	at += sizeof(world.head);
	memcpy(tail + at, world.outputs, world.head.outputs * sizeof(*world.outputs));
	at += world.head.outputs * sizeof(*world.outputs);
	size_t listed = world.head.windows > MAX_WINDOWS ? MAX_WINDOWS : world.head.windows;
	memcpy(tail + at, world.windows, listed * sizeof(*world.windows));
	at += listed * sizeof(*world.windows);
	memcpy(tail + at, world.pids, listed * sizeof(*world.pids));
	at += listed * sizeof(*world.pids);
	memcpy(tail + at, world.answers, world.n_answers * sizeof(*world.answers));
	at += world.n_answers * sizeof(*world.answers);
	return (struct iovec){tail, at};
}
