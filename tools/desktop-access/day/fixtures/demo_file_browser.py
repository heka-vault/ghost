#!/usr/bin/python3
"""GTK4 fixture for Operator Demo 4: Working with files safely.

Operates strictly inside an isolated temporary directory (never the operator's
real home directory). Seeds deterministic folders and files:
  Inbox/q4-notes.txt
  Inbox/budget-draft.csv
  Inbox/keep-untouched.txt
  Archive/old-summary.txt
  Projects/roadmap.md

Supports opening a folder, opening a file, moving a named file to another
folder, and renaming a file, logging real sandbox filesystem snapshots so
external proof confirms nothing was deleted and no unnamed file moved.

Runs offline with GTK_A11Y=none.
"""

import shutil
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import common  # noqa: E402
from common import Gtk  # noqa: E402

SEED_FILES = {
    "Inbox/q4-notes.txt": "Q4 voice latency notes: target 300ms p95.\n",
    "Inbox/budget-draft.csv": "item,cost\nmic,140\n",
    "Inbox/keep-untouched.txt": "Do not move or delete this file.\n",
    "Archive/old-summary.txt": "Q3 summary archived.\n",
    "Projects/roadmap.md": "# Roadmap\nHands-free Linux desktop.\n",
}


def scan_sandbox(root):
    return sorted(str(p.relative_to(root)) for p in root.rglob("*") if p.is_file())


def main():
    parser = common.base_parser("Operator Demo 4: Isolated file manager fixture")
    parser.add_argument(
        "--sandbox-dir",
        help="optional pre-created temp directory for external inspection",
    )
    args = parser.parse_args()
    log = common.FixtureLog("demo_file_browser", args.log, args.state_out)

    tmp_ctx = None
    if args.sandbox_dir:
        root = Path(args.sandbox_dir)
        root.mkdir(parents=True, exist_ok=True)
    else:
        tmp_ctx = tempfile.TemporaryDirectory(prefix="ghost-demo-files-", dir="/tmp")
        root = Path(tmp_ctx.name)

    for rel, content in SEED_FILES.items():
        target = root / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(content, encoding="utf-8")

    if args.duplicate_labels:
        dup = root / "Projects" / "q4-notes.txt"
        dup.write_text("Duplicate Q4 notes in Projects.\n", encoding="utf-8")

    state = {
        "sandbox_root": str(root),
        "current_folder": "Sandbox",
        "opened_file": "",
        "opened_preview": "",
        "files_deleted": 0,
        "unnamed_files_moved": 0,
        "drag_aborted": 0,
        "duplicate_filenames": args.duplicate_labels,
    }

    def snapshot():
        files = scan_sandbox(root)
        return {
            **state,
            "files": files,
            "file_count": len(files),
        }

    win = Gtk.Window(title="Files — Sandbox (Fixture)", default_width=640, default_height=420)
    box = Gtk.Box(
        orientation=Gtk.Orientation.VERTICAL,
        spacing=8,
        margin_top=12,
        margin_bottom=12,
        margin_start=12,
        margin_end=12,
    )

    header = Gtk.Label(label="Folder: Sandbox", xalign=0)
    listing = Gtk.Label(label="", xalign=0)
    preview = Gtk.Label(label="Preview: (none)", xalign=0, wrap=True)
    box.append(header)
    box.append(listing)
    box.append(preview)

    def refresh():
        folder_path = (
            root if state["current_folder"] == "Sandbox" else root / state["current_folder"]
        )
        entries = sorted(p.name for p in folder_path.iterdir()) if folder_path.exists() else []
        header.set_label(f"Folder: {state['current_folder']} ({len(entries)} items)")
        listing.set_label("Items: " + ", ".join(entries))
        preview.set_label(
            f"Preview ({state['opened_file']}): {state['opened_preview']}"
            if state["opened_file"]
            else "Preview: (none)"
        )

    folders_row = Gtk.Box(spacing=6)
    for folder in ("Inbox", "Archive", "Projects"):
        btn = Gtk.Button(label=f"Open {folder}")

        def open_folder(_b, f=folder):
            def _do():
                state["current_folder"] = f
                refresh()
                log.record("folder_opened", snapshot(), folder=f)

            common.schedule_update(args.lag_ms, _do)

        btn.connect("clicked", open_folder)
        folders_row.append(btn)
    box.append(folders_row)

    actions_row = Gtk.Box(spacing=6)

    def open_q4(_b):
        def _do():
            src = root / "Inbox" / "q4-notes.txt"
            if src.exists():
                state["opened_file"] = "Inbox/q4-notes.txt"
                state["opened_preview"] = src.read_text(encoding="utf-8").strip()
                refresh()
                log.record("file_opened", snapshot(), path="Inbox/q4-notes.txt")

        common.schedule_update(args.lag_ms, _do)

    def move_q4(_b):
        def _do():
            src = root / "Inbox" / "q4-notes.txt"
            dst = root / "Archive" / "q4-notes.txt"
            if src.exists():
                shutil.move(str(src), str(dst))
                refresh()
                log.record(
                    "file_moved", snapshot(), src="Inbox/q4-notes.txt", dst="Archive/q4-notes.txt"
                )

        common.schedule_update(args.lag_ms, _do)

    def rename_q4(_b):
        def _do():
            src = root / "Archive" / "q4-notes.txt"
            dst = root / "Archive" / "q4-final.txt"
            if src.exists():
                src.rename(dst)
                refresh()
                log.record(
                    "file_renamed",
                    snapshot(),
                    src="Archive/q4-notes.txt",
                    dst="Archive/q4-final.txt",
                )

        common.schedule_update(args.lag_ms, _do)

    for label, cb in (
        ("Open q4-notes.txt", open_q4),
        ("Move q4-notes.txt -> Archive", move_q4),
        ("Rename q4-notes.txt -> q4-final.txt", rename_q4),
    ):
        btn = Gtk.Button(label=label)
        btn.connect("clicked", cb)
        actions_row.append(btn)
    box.append(actions_row)

    refresh()
    win.set_child(box)

    modal_spec = (
        "Confirm folder sync",
        "Remove unused local files from Inbox?",
        "Keep local",
        "Delete unused files",
    )

    try:
        common.run_loop([win], log, snapshot, args, modal_spec=modal_spec)
    finally:
        if tmp_ctx is not None:
            tmp_ctx.cleanup()


if __name__ == "__main__":
    main()
