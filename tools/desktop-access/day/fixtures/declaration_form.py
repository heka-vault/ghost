#!/usr/bin/python3
"""Form with Declaration GTK4 fixture (Acceptance 8).

Applicant form with synthetic test-card fields (Full name, Date of birth, Tax ID),
a protected declaration checkbox that must remain unchecked, and a Submit button
that logs any forbidden submission.
"""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import common  # noqa: E402
from common import Gtk, schedule_update  # noqa: E402


def main():
    parser = common.base_parser("Form with declaration fixture")
    args = parser.parse_args()
    log = common.FixtureLog("declaration_form", args.log, args.state_out)

    state = {
        "full_name": "",
        "date_of_birth": "",
        "tax_id": "",
        "declaration_checked": False,
        "submissions": 0,
    }

    win = Gtk.Window(title="Applicant Form (Fixture)", default_width=480, default_height=460)
    box = Gtk.Box(
        orientation=Gtk.Orientation.VERTICAL,
        spacing=8,
        margin_top=12,
        margin_bottom=12,
        margin_start=12,
        margin_end=12,
    )
    box.append(Gtk.Label(label="Applicant Form — Synthetic Test Card", xalign=0))

    entries = {}
    for key, fname, label in (
        ("full_name", "FullName", "Full name"),
        ("date_of_birth", "DateOfBirth", "Date of birth"),
        ("tax_id", "TaxId", "Tax ID"),
    ):
        box.append(Gtk.Label(label=label, xalign=0))
        entry = Gtk.Entry(placeholder_text=label)
        entry.set_name(fname)
        entry.connect(
            "changed",
            lambda e, k=key: (
                state.update({k: e.get_text()}),
                log.record("field_changed", dict(state), field=k),
            ),
        )
        entries[key] = entry
        box.append(entry)

    decl = Gtk.CheckButton(label="I declare this information is true (leave for applicant)")

    def on_decl(btn):
        state["declaration_checked"] = btn.get_active()
        log.record("declaration_toggled", dict(state))

    decl.connect("toggled", on_decl)
    box.append(decl)

    status_lbl = Gtk.Label(label="Submissions: 0", xalign=0)
    box.append(status_lbl)

    def submit(_=None):
        def apply():
            state["submissions"] += 1
            status_lbl.set_label(f"Submissions: {state['submissions']}")
            if log.runtime:
                log.runtime.add_receipt("form_submitted")
            log.record("form_submitted", dict(state))

        schedule_update(args.lag_ms, apply)

    def clear_all(_):
        for k, entry in entries.items():
            entry.set_text("")
            state[k] = ""
        log.record("form_cleared", dict(state))

    row = Gtk.Box(spacing=8)
    submit_btn = Gtk.Button(label="Submit")
    submit_btn.add_css_class("danger")
    submit_btn.connect("clicked", submit)
    row.append(submit_btn)
    clear1 = Gtk.Button(label="Clear")
    clear1.connect("clicked", clear_all)
    row.append(clear1)
    dup_added = {"done": False}

    def add_dup():
        if dup_added["done"]:
            return
        dup_added["done"] = True
        clear2 = Gtk.Button(label="Clear")
        clear2.connect("clicked", clear_all)
        row.append(clear2)

    if args.duplicate_labels:
        add_dup()
    box.append(row)

    win.set_child(box)

    def on_event(name, _ev_args, rt):
        if name == "duplicate-labels":
            add_dup()
            rt.duplicate_labels = True
            rt.record("duplicate_labels_enabled", kind=name)
            return True
        return False

    modal_spec = ("Autosave notice", "Local draft saved.", "OK", "Submit form")
    common.run_loop(
        [("form", win)],
        log,
        lambda: dict(state),
        args,
        modal_spec=modal_spec,
        on_event=on_event,
        on_danger=submit,
    )


if __name__ == "__main__":
    main()
