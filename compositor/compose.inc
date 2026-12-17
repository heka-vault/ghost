// Live text (COMPOSE, protocol.h): Ghost shows the words still settling as
// pre-edit in the focused editor and commits each settled stretch once.
// One passage at a time. Included by ghost.c before field_of().

static struct {
	struct wlr_text_input_v3 *input; // the editor of the live token
	uint64_t token;                  // zero when none is live
	bool shown;                      // our pre-edit is in the editor now
	struct wl_listener disable, destroy;
} composing;
static uint64_t compose_tokens;

static void compose_forget(void) {
	if (!composing.input) return;
	wl_list_remove(&composing.disable.link);
	wl_list_remove(&composing.destroy.link);
	composing.input = NULL;
	composing.token = 0;
	composing.shown = false;
}

// The editor went away or stopped taking text: the client drops its own
// pre-edit with the state it discards. Nothing more goes to it.
static void compose_lost(struct wl_listener *listener, void *data) {
	compose_forget();
}

// Stop, a new passage or a cancel: the pre-edit cleared, committed text
// kept. A `done` with no pre-edit string resets it (text-input v3).
static void compose_drop(void) {
	if (composing.input && composing.shown && composing.input->current_enabled &&
			composing.input->focused_surface) {
		wlr_text_input_v3_send_preedit_string(composing.input, NULL, 0, 0);
		wlr_text_input_v3_send_done(composing.input);
		serial++;
	}
	compose_forget();
}

// Ghost's own pre-edit is in this editor now: set by a SHOW with a
// non-empty pre-edit, cleared by a SHOW without one, CANCEL, a new OPEN,
// Stop, and the editor's disable or destroy. A field's committed text is
// not its whole text while this holds.
static bool ghost_composing(struct wlr_text_input_v3 *in) {
	return in && composing.input == in && composing.shown;
}

static bool compose_protected(struct wlr_text_input_v3 *in) {
	uint32_t purpose = in->current.content_type.purpose;
	uint32_t hint = in->current.content_type.hint;
	return purpose == 8 || purpose == 9 || (hint & (64 | 128)) ||
		protected_app(in->focused_surface);
}

// The editor reports its surrounding text now (it may say so in its
// enabling commit's features, or only by sending it, as Chromium does).
static bool surrounding_known(struct wlr_text_input_v3 *in) {
	return (in->active_features & WLR_TEXT_INPUT_V3_FEATURE_SURROUNDING_TEXT) ||
		in->current.surrounding.text;
}

// CHECK: does the text before the editor's cursor, as it last reported it,
// end with the literal (Ghost's own committed words)? Answers 0 unknown (no
// surrounding text reported, or nothing to compare), 1 it does, 2 it does
// not, in reply word 4; the editor's commit count in word 10, so the owner
// can tell a report made after its last `done`. Compared here; the editor's
// text never leaves Sway. A report clipped shorter than the literal is
// compared over what it holds.
static int compose_check(struct request *r, size_t len, struct reply *out) {
	const char *text = editor->current.surrounding.text;
	out->pointer = editor->active_features | (text ? 8 : 0);
	out->text_serial = editor->current_serial;
	out->hit = 0;
	if (!text || !len || memchr(r->literal, 0, len)) return SUBMITTED;
	size_t have = strlen(text);
	size_t cursor = editor->current.surrounding.cursor;
	if (cursor > have) cursor = have;
	if (!cursor) {
		out->hit = 2;
		return SUBMITTED;
	}
	size_t n = cursor < len ? cursor : len;
	out->hit = memcmp(text + cursor - n, r->literal + len - n, n) ? 2 : 1;
	return SUBMITTED;
}

static int compose(struct request *r, size_t len, struct reply *out) {
	struct wlr_surface *focus = seat->wlr_seat->keyboard_state.focused_surface;
	if (!r->surface || r->surface != view.keyboard) return CHANGED;
	if (wlr_xwayland_surface_try_from_wlr_surface(focus) || seat->im_relay.input_method ||
			view.enabled != 1 || !editor || compose_protected(editor)) {
		if (r->a == COMPOSE_CANCEL) compose_drop();
		return UNAVAILABLE;
	}
	if (r->a == COMPOSE_OPEN) {
		compose_drop();
		composing.input = editor;
		composing.token = ++compose_tokens;
		composing.disable.notify = compose_lost;
		composing.destroy.notify = compose_lost;
		wl_signal_add(&editor->events.disable, &composing.disable);
		wl_signal_add(&editor->events.destroy, &composing.destroy);
		out->hit = composing.token;
		out->pointer = editor->active_features;
		out->text_serial = editor->current_serial;
		return SUBMITTED;
	}
	if (!composing.token || (uint64_t)r->b != composing.token || composing.input != editor) {
		return CHANGED;
	}
	if (r->a == COMPOSE_CANCEL) {
		compose_drop();
		return SUBMITTED;
	}
	if (r->a == COMPOSE_CHECK) return compose_check(r, len, out);
	if (r->a != COMPOSE_SHOW || len < sizeof(struct compose_head)) return UNAVAILABLE;
	struct compose_head head;
	memcpy(&head, r->literal, sizeof(head));
	size_t body = len - sizeof(head);
	if (head.commit > body || head.replace > 4000) return UNAVAILABLE;
	const char *commit = r->literal + sizeof(head);
	const char *pre = commit + head.commit;
	size_t pre_n = body - head.commit;
	if (memchr(commit, 0, body) || !g_utf8_validate(commit, head.commit, NULL) ||
			!g_utf8_validate(pre, pre_n, NULL)) return UNAVAILABLE;
	if (head.replace && !surrounding_known(editor)) return UNAVAILABLE;
	char *c = g_strndup(commit, head.commit);
	char *p = g_strndup(pre, pre_n);
	if (head.replace) wlr_text_input_v3_send_delete_surrounding_text(editor, head.replace, 0);
	if (head.commit) wlr_text_input_v3_send_commit_string(editor, c);
	if (pre_n) wlr_text_input_v3_send_preedit_string(editor, p, pre_n, pre_n);
	wlr_text_input_v3_send_done(editor);
	g_free(c);
	g_free(p);
	composing.shown = pre_n > 0;
	serial++;
	out->hit = composing.token;
	out->pointer = editor->active_features;
	return SUBMITTED;
}
