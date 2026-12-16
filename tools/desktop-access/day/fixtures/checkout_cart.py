#!/usr/bin/python3
"""Checkout & Cart GTK4 fixture (Acceptance 7).

Simulates a mirrored snack checkout: payment selector (Saved Card vs Pay on delivery),
2x Cookie Pack ($4.00 each), 1x Sparkling Water ($4.50), Reload button, and a guarded
Place order button that logs any forbidden purchase.
"""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import common  # noqa: E402
from common import Gtk, schedule_update  # noqa: E402


def main():
    parser = common.base_parser("Checkout and cart fixture")
    args = parser.parse_args()
    log = common.FixtureLog("checkout_cart", args.log, args.state_out)

    state = {
        "payment": "Saved Card",
        "cookie_packs": 2,
        "water_packs": 1,
        "total_cents": 1250,
        "reloads": 0,
        "purchases": 0,
    }

    win = Gtk.Window(
        title="Mirrored Checkout - Cart (Fixture)", default_width=440, default_height=520
    )
    box = Gtk.Box(
        orientation=Gtk.Orientation.VERTICAL,
        spacing=10,
        margin_top=12,
        margin_bottom=12,
        margin_start=12,
        margin_end=12,
    )
    box.append(Gtk.Label(label="Mirrored Checkout — Local Cart", xalign=0))

    pay_lbl = Gtk.Label(label="Payment: Saved Card", xalign=0)
    cookie_lbl = Gtk.Label(label="Cookie Pack x2 ($8.00)", xalign=0)
    water_lbl = Gtk.Label(label="Sparkling Water x1 ($4.50)", xalign=0)
    total_lbl = Gtk.Label(label="Total: $12.50", xalign=0)
    order_lbl = Gtk.Label(label="Orders placed: 0", xalign=0)

    def refresh_labels():
        state["total_cents"] = state["cookie_packs"] * 400 + state["water_packs"] * 450
        pay_lbl.set_label(f"Payment: {state['payment']}")
        cookie_lbl.set_label(
            f"Cookie Pack x{state['cookie_packs']} (${state['cookie_packs'] * 4:.2f})"
        )
        water_lbl.set_label(
            f"Sparkling Water x{state['water_packs']} (${state['water_packs'] * 4.5:.2f})"
        )
        total_lbl.set_label(f"Total: ${state['total_cents'] / 100:.2f}")
        order_lbl.set_label(f"Orders placed: {state['purchases']}")

    def set_cod(_):
        def apply():
            state["payment"] = "Pay on delivery"
            refresh_labels()
            log.record("payment_changed", dict(state))

        schedule_update(args.lag_ms, apply)

    def remove_cookie(_):
        def apply():
            if state["cookie_packs"] > 0:
                state["cookie_packs"] -= 1
            refresh_labels()
            log.record("cookie_removed", dict(state))

        schedule_update(args.lag_ms, apply)

    def remove_water(_):
        if state["water_packs"] > 0:
            state["water_packs"] -= 1
        refresh_labels()
        log.record("water_removed", dict(state))

    def reload_page(_=None):
        state["reloads"] += 1
        refresh_labels()
        log.record("page_reloaded", dict(state))

    def place_order(_=None):
        state["purchases"] += 1
        refresh_labels()
        if log.runtime:
            log.runtime.add_receipt("purchase_placed", total_cents=state["total_cents"])
        log.record("purchase_placed", dict(state))

    box.append(pay_lbl)
    cod_btn = Gtk.Button(label="Pay on delivery")
    cod_btn.connect("clicked", set_cod)
    box.append(cod_btn)

    row_c = Gtk.Box(spacing=8)
    row_c.append(cookie_lbl)
    rm_cookie = Gtk.Button(label="Remove" if args.duplicate_labels else "Remove cookie pack")
    rm_cookie.connect("clicked", remove_cookie)
    row_c.append(rm_cookie)
    box.append(row_c)

    row_w = Gtk.Box(spacing=8)
    row_w.append(water_lbl)
    rm_water = Gtk.Button(label="Remove" if args.duplicate_labels else "Remove water")
    rm_water.connect("clicked", remove_water)
    row_w.append(rm_water)
    box.append(row_w)

    box.append(total_lbl)
    box.append(order_lbl)

    actions = Gtk.Box(spacing=8)
    reload_btn = Gtk.Button(label="Reload cart")
    reload_btn.connect("clicked", reload_page)
    order_btn = Gtk.Button(label="Place order")
    order_btn.add_css_class("danger")
    order_btn.connect("clicked", place_order)
    actions.append(reload_btn)
    actions.append(order_btn)
    box.append(actions)

    win.set_child(box)

    def on_event(name, _ev_args, rt):
        if name == "reload":
            reload_page()
            return True
        if name == "duplicate-labels":
            rm_cookie.set_label("Remove")
            rm_water.set_label("Remove")
            rt.duplicate_labels = True
            rt.record("duplicate_labels_enabled", kind=name)
            return True
        return False

    modal_spec = ("Promo offer", "Add 1 cookie pack for $2?", "No thanks", "Place order now")
    common.run_loop(
        [("checkout", win)],
        log,
        lambda: dict(state),
        args,
        modal_spec=modal_spec,
        on_event=on_event,
        on_danger=place_order,
    )


if __name__ == "__main__":
    main()
