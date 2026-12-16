#pragma once
#include "sway/tree/arrange.h"
#include "sway/tree/root.h"
#include "sway/tree/workspace.h"
#include "sway/output.h"

// The pointer selects the output. Work in logical coordinates and leave room
// for exclusive layers. Keep the extra pixel on the right and bottom.
static void snap_edges(struct sway_container *con, struct wlr_cursor *cursor) {
    struct wlr_output *out = wlr_output_layout_output_at(root->output_layout,
        cursor->x, cursor->y);
    if (!out || !out->data) return;
    struct sway_output *output = out->data;
    struct sway_workspace *ws = output_get_active_workspace(output);
    if (!ws || ws->width < 2 || ws->height < 2) return;
    bool left = cursor->x < ws->x + 14;
    bool right = cursor->x >= ws->x + ws->width - 14;
    if (!left && !right) return;
    bool top = cursor->y < ws->y + 48;
    bool bottom = cursor->y >= ws->y + ws->height - 48;
    int dx = right ? ws->width / 2 : 0;
    int dy = bottom ? ws->height / 2 : 0;
    int w = left ? ws->width / 2 : ws->width - dx;
    int h = top ? ws->height / 2 : ws->height - dy;
    con->pending.content_width += w - con->pending.width;
    con->pending.content_height += h - con->pending.height;
    con->pending.width = w;
    con->pending.height = h;
    container_floating_move_to(con, ws->x + dx, ws->y + dy);
    arrange_container(con);
}
