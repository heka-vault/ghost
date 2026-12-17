#pragma once
#include <stdbool.h>
struct sway_output;
struct wlr_output_state;
struct wlr_output_event_present;
void ghost_prepare(void);
void ghost_init(void);
bool ghost_render(struct sway_output *, struct wlr_output_state *);
void ghost_remove(struct sway_output *);
void ghost_present(struct sway_output *, struct wlr_output_event_present *);
void ghost_finish(void);
#include <stddef.h>
#include <stdint.h>
struct wlr_buffer;
void ghost_clear(void);
void ghost_clear_drawing(void);
void ghost_clear_annotations(void);
void ghost_revoke_answers(void);
void ghost_stopped(uint64_t, uint64_t);
void ghost_prune_anchors(bool (*)(uint64_t));
bool ghost_draw(uint64_t, const char *, size_t, int, int);
struct overlay_state;
bool ghost_paint(struct sway_output *, struct wlr_buffer *, struct overlay_state *);
struct wlr_scene_output;
void ghost_dirty(struct wlr_scene_output *);
bool ghost_anchor(uint64_t, int, const char *, size_t, int, int);
bool ghost_launcher(uint64_t, const char *, size_t, int, int);
void ghost_found_clear(uint64_t);
#include <pixman.h>
bool ghost_found_damaged(uint64_t, pixman_region32_t *, int, int);
uint64_t ghost_visible_state(void);
bool ghost_find(uint64_t, const char *, size_t, int64_t, int, int);
void *ghost_list(uint64_t, size_t *, uint64_t *);
struct answer_fact;
struct wlr_box;
bool ghost_answer(int, int, uint64_t, uint64_t, const char *, size_t, uint64_t);
int ghost_answer_delay(uint64_t);
uint64_t ghost_answer_fact(size_t, struct answer_fact *);
uint64_t ghost_answer_token(int);
bool ghost_answer_area(struct sway_output *, uint64_t, struct wlr_box *,
	struct wlr_box *, struct wlr_box *);
struct wlr_texture;
bool ghost_overlay(struct sway_output *, struct wlr_texture **, struct overlay_state *);
