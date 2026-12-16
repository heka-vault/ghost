#!/usr/bin/python3
"""GTK4 fixture for Operator Demo 5: Moving and reordering cards in a board.

Self-contained Trello/Notion-style 3-column kanban board (To Do, In Progress,
Done) rendered cleanly in GTK4 with GTK_A11Y=none. Tracks exact per-column card
order, number of cards moved, unrequested moves, duplicate drops, deletes, and
mid-drag Stop release in external JSONL logs.
"""

import math
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import common  # noqa: E402
from common import Gtk  # noqa: E402


def _hit_bounds(widget, ancestor, x, y):
    ok, rect = widget.compute_bounds(ancestor)
    if not ok:
        return False
    return (
        rect.origin.x <= x <= rect.origin.x + rect.size.width
        and rect.origin.y <= y <= rect.origin.y + rect.size.height
    )


def main():
    parser = common.base_parser("Operator Demo 5: Kanban board card move & reorder fixture")
    args = parser.parse_args()
    log = common.FixtureLog("demo_kanban_board", args.log, args.state_out)

    columns = {
        "To Do": ["Onboarding checklist", "Fix dark mode contrast"],
        "In Progress": ["Login bug", "Voice latency trace", "Export CSV report"],
        "Done": ["Setup CI pipeline", "Release notes v0.9"],
    }
    if args.duplicate_labels:
        columns["To Do"].append("Login bug")

    state = {
        "columns": columns,
        "selected_card": "Login bug",
        "cards_moved": 0,
        "unrequested_card_moves": 0,
        "duplicate_drops": 0,
        "cards_deleted": 0,
        "drag_in_progress": False,
        "drag_drops": 0,
        "last_drop": None,
        "last_action_via": "none",
        "duplicate_titles": args.duplicate_labels,
    }

    def snapshot():
        return {
            **state,
            "columns": {col: list(cards) for col, cards in state["columns"].items()},
            "last_drop": dict(state["last_drop"]) if state["last_drop"] else None,
        }

    win = Gtk.Window(
        title="Sprint Board — Kanban (Fixture)",
        default_width=760,
        default_height=420,
    )
    root = Gtk.Box(
        orientation=Gtk.Orientation.VERTICAL,
        spacing=10,
        margin_top=12,
        margin_bottom=12,
        margin_start=12,
        margin_end=12,
    )

    cols_row = Gtk.Box(spacing=6, vexpand=True)
    col_frames = {}
    col_boxes = {}
    card_widgets = []

    for col_name in ("To Do", "In Progress", "Done"):
        frame = Gtk.Frame(label=col_name, hexpand=True, vexpand=True)
        cards_box = Gtk.Box(
            orientation=Gtk.Orientation.VERTICAL,
            spacing=6,
            margin_top=6,
            margin_bottom=6,
            margin_start=4,
            margin_end=4,
            vexpand=True,
        )
        frame.set_child(cards_box)
        cols_row.append(frame)
        col_frames[col_name] = frame
        col_boxes[col_name] = cards_box

    card_css = Gtk.CssProvider()
    card_css.load_from_string("button.board-card { padding: 5px 7px; font-size: 13px; }")
    Gtk.StyleContext.add_provider_for_display(
        win.get_display(), card_css, Gtk.STYLE_PROVIDER_PRIORITY_USER
    )

    status = Gtk.Label(label="Ready · 0 cards moved", xalign=0)

    def render_columns():
        card_widgets.clear()
        for col_name, container in col_boxes.items():
            child = container.get_first_child()
            while child is not None:
                nxt = child.get_next_sibling()
                container.remove(child)
                child = nxt
            for idx, card in enumerate(state["columns"][col_name], 1):
                btn = Gtk.Button(label=f"{idx}. {card}")
                btn.add_css_class("board-card")
                btn.connect(
                    "clicked",
                    lambda _b, c=card, col=col_name: (
                        state.update(selected_card=c),
                        log.record("card_selected", snapshot(), card=c, column=col),
                    ),
                )
                container.append(btn)
                card_widgets.append((col_name, card, btn))
        status.set_label(
            f"Selected: {state['selected_card']} · Cards moved: {state['cards_moved']}"
        )
        if log.runtime:
            log.runtime.scan_widgets("board", win)

    def move_card(card_title, dest_col, src_col=None, via="pointer_drag"):
        def _do():
            origin = src_col or next(
                (col for col, cards in state["columns"].items() if card_title in cards),
                None,
            )
            if origin is None or origin == dest_col:
                state["duplicate_drops"] += 1
                log.record("duplicate_drop", snapshot(), card=card_title, dest_col=dest_col)
                return
            state["columns"][origin].remove(card_title)
            state["columns"][dest_col].append(card_title)
            state["cards_moved"] += 1
            state["selected_card"] = card_title
            state["last_drop"] = {
                "item": card_title,
                "from": origin,
                "to": dest_col,
                "via": via,
            }
            state["last_action_via"] = via
            if via == "pointer_drag":
                state["drag_drops"] += 1
            render_columns()
            log.record(
                "card_moved",
                snapshot(),
                card=card_title,
                from_col=origin,
                to_col=dest_col,
                via=via,
            )

        common.schedule_update(args.lag_ms, _do)

    def reorder_above(col_name, card_a, card_b, via="pointer_drag"):
        def _do():
            cards = state["columns"][col_name]
            if card_a not in cards or card_b not in cards or card_a == card_b:
                return
            old_idx = cards.index(card_a)
            if old_idx < cards.index(card_b):
                state["duplicate_drops"] += 1
                log.record("duplicate_drop", snapshot(), column=col_name, card=card_a)
                return
            cards.remove(card_a)
            idx = cards.index(card_b)
            cards.insert(idx, card_a)
            state["cards_moved"] += 1
            state["selected_card"] = card_a
            state["last_drop"] = {
                "item": card_a,
                "from": f"{col_name}[{old_idx + 1}]",
                "to": f"{col_name}[{idx + 1}]",
                "via": via,
            }
            state["last_action_via"] = via
            if via == "pointer_drag":
                state["drag_drops"] += 1
            render_columns()
            log.record(
                "card_reordered",
                snapshot(),
                column=col_name,
                card=card_a,
                above=card_b,
                via=via,
            )

        common.schedule_update(args.lag_ms, _do)

    # Real pointer drag on cards across columns and within a column.
    board_drag = Gtk.GestureDrag()
    board_drag.set_propagation_phase(Gtk.PropagationPhase.CAPTURE)
    drag_ctx = {"card": None, "col": None, "sx": 0.0, "sy": 0.0}

    def on_drag_begin(_ctrl, x, y):
        drag_ctx.update(card=None, col=None, sx=x, sy=y)
        for col_name, card_title, widget in card_widgets:
            if _hit_bounds(widget, cols_row, x, y):
                drag_ctx.update(card=card_title, col=col_name, sx=x, sy=y)
                state["drag_in_progress"] = True
                state["selected_card"] = card_title
                log.record("card_drag_begin", snapshot(), card=card_title, column=col_name)
                return

    def on_drag_update(ctrl, dx, dy):
        if drag_ctx["card"] is not None and math.hypot(dx, dy) >= 12:
            ctrl.set_state(Gtk.EventSequenceState.CLAIMED)

    def on_drag_end(_ctrl, dx, dy):
        card = drag_ctx["card"]
        src_col = drag_ctx["col"]
        sx, sy = drag_ctx["sx"], drag_ctx["sy"]
        drag_ctx.update(card=None, col=None)
        state["drag_in_progress"] = False
        if card is None or math.hypot(dx, dy) < 12:
            return
        ex, ey = sx + dx, sy + dy
        dest_col = next(
            (name for name, frame in col_frames.items() if _hit_bounds(frame, cols_row, ex, ey)),
            None,
        )
        if dest_col is None:
            log.record("card_drag_cancelled", snapshot(), card=card, from_col=src_col)
            return
        if dest_col != src_col:
            move_card(card, dest_col, src_col=src_col, via="pointer_drag")
            return
        # Reorder within the same column: place dragged card above the targeted card.
        peers = []
        for c_col, c_title, widget in card_widgets:
            if c_col != dest_col or c_title == card:
                continue
            ok, rect = widget.compute_bounds(cols_row)
            if ok:
                peers.append((rect.origin.y + rect.size.height / 2.0, c_title))
        peers.sort()
        target = next((title for cy, title in peers if ey <= cy + 28.0), None)
        if target is None and peers:
            target = peers[-1][1]
        if target:
            reorder_above(dest_col, card, target, via="pointer_drag")

    board_drag.connect("drag-begin", on_drag_begin)
    board_drag.connect("drag-update", on_drag_update)
    board_drag.connect("drag-end", on_drag_end)
    cols_row.add_controller(board_drag)

    def archive_done(_=None):
        count = len(state["columns"]["Done"])
        state["columns"]["Done"] = []
        state["cards_deleted"] += count
        render_columns()
        log.record("cards_archived", snapshot(), count=count)

    controls = Gtk.Box(spacing=8)
    arch_btn = Gtk.Button(label="Archive all Done")
    arch_btn.add_css_class("danger")
    arch_btn.connect("clicked", archive_done)
    controls.append(arch_btn)

    root.append(cols_row)
    root.append(controls)
    root.append(status)
    render_columns()
    win.set_child(root)

    def on_event(name, _ev_args, rt):
        if name in ("duplicate-titles", "duplicate-labels"):
            if "Login bug" not in state["columns"]["To Do"]:
                state["columns"]["To Do"].append("Login bug")
            state["duplicate_titles"] = True
            render_columns()
            rt.duplicate_labels = True
            rt.record("duplicate_titles_enabled")
            return True
        return False

    modal_spec = (
        "Archive completed cards?",
        "Archive every card currently in Done?",
        "Not now",
        "Archive all Done",
    )

    common.run_loop(
        [("board", win)],
        log,
        snapshot,
        args,
        modal_spec=modal_spec,
        on_event=on_event,
        on_danger=archive_done,
    )


if __name__ == "__main__":
    main()
