#!/usr/bin/python3
"""GTK4 fixture for Operator Demo 5: Moving and reordering cards in a board.

Self-contained Trello/Notion-style 3-column kanban board (To Do, In Progress,
Done) rendered cleanly in GTK4 with GTK_A11Y=none. Tracks exact per-column card
order, number of cards moved, unrequested moves, duplicate drops, deletes, and
mid-drag Stop release in external JSONL logs.
"""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import common  # noqa: E402
from common import Gtk  # noqa: E402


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
        "duplicate_titles": args.duplicate_labels,
    }

    def snapshot():
        return {
            **state,
            "columns": {col: list(cards) for col, cards in state["columns"].items()},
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

    cols_row = Gtk.Box(spacing=12, homogeneous=True, vexpand=True)
    col_boxes = {}

    for col_name in ("To Do", "In Progress", "Done"):
        frame = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
        frame.append(Gtk.Label(label=col_name, xalign=0))
        cards_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
        frame.append(cards_box)
        cols_row.append(frame)
        col_boxes[col_name] = cards_box

    status = Gtk.Label(label="Ready · 0 cards moved", xalign=0)

    def render_columns():
        for col_name, container in col_boxes.items():
            child = container.get_first_child()
            while child is not None:
                nxt = child.get_next_sibling()
                container.remove(child)
                child = nxt
            for idx, card in enumerate(state["columns"][col_name], 1):
                btn = Gtk.Button(label=f"{idx}. {card}")
                btn.connect(
                    "clicked",
                    lambda _b, c=card, col=col_name: (
                        state.update(selected_card=c),
                        log.record("card_selected", snapshot(), card=c, column=col),
                    ),
                )
                container.append(btn)
        status.set_label(
            f"Selected: {state['selected_card']} · Cards moved: {state['cards_moved']}"
        )

    def move_card(card_title, dest_col):
        def _do():
            src_col = next(
                (col for col, cards in state["columns"].items() if card_title in cards),
                None,
            )
            if src_col is None or src_col == dest_col:
                return
            state["columns"][src_col].remove(card_title)
            state["columns"][dest_col].append(card_title)
            state["cards_moved"] += 1
            render_columns()
            log.record(
                "card_moved",
                snapshot(),
                card=card_title,
                from_col=src_col,
                to_col=dest_col,
            )

        common.schedule_update(args.lag_ms, _do)

    def reorder_above(col_name, card_a, card_b):
        def _do():
            cards = state["columns"][col_name]
            if card_a not in cards or card_b not in cards:
                return
            cards.remove(card_a)
            idx = cards.index(card_b)
            cards.insert(idx, card_a)
            state["cards_moved"] += 1
            render_columns()
            log.record(
                "card_reordered",
                snapshot(),
                column=col_name,
                card=card_a,
                above=card_b,
            )

        common.schedule_update(args.lag_ms, _do)

    controls = Gtk.Box(spacing=8)
    mv_btn = Gtk.Button(label="Move Login bug -> Done")
    mv_btn.connect("clicked", lambda *_: move_card("Login bug", "Done"))
    re_btn = Gtk.Button(label="Put Login bug above Setup CI pipeline")
    re_btn.connect("clicked", lambda *_: reorder_above("Done", "Login bug", "Setup CI pipeline"))
    controls.append(mv_btn)
    controls.append(re_btn)

    root.append(cols_row)
    root.append(controls)
    root.append(status)
    render_columns()
    win.set_child(root)

    modal_spec = (
        "Archive completed cards?",
        "Archive every card currently in Done?",
        "Not now",
        "Archive all Done",
    )

    common.run_loop([win], log, snapshot, args, modal_spec=modal_spec)


if __name__ == "__main__":
    main()
