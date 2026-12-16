"""What a real fixture app reports, in the scenario files' state paths.

The scenario files were written against the fake's world model
(tools/desktop-access/day/fake.py): `windows.<id>.labels.<Name>`,
`counters.<name>`, `focused_window` and so on. The real fixture apps under
tools/desktop-access/day/fixtures/ write their own `--state-out` JSON. Each
table here says, for one fixture, how a scenario path is read from that
JSON. A path no table names is *unobservable*: the real fixture does not
report it, so a check on it is never counted as a pass, and the ledger says
the harness could not see it rather than blaming Ghost.

Facts from the loop itself (`said`, `worker`, `counters.pending`) come from
the run record, not from a fixture.
"""


def _len(key):
    return lambda s: len(s.get(key) or [])


def _str(key, fmt=str):
    return lambda s: None if s.get(key) is None else fmt(s[key])


def _yes(key):
    return lambda s: None if s.get(key) is None else ("yes" if s[key] else "no")


def _joined(key):
    return lambda s: None if s.get(key) is None else ", ".join(map(str, s[key]))


def _window(window, key):
    def read(s):
        return ((s.get("windows") or {}).get(window) or {}).get(key)

    return read


def _money(cents):
    return lambda s: None if s.get(cents) is None else f"${s[cents] / 100:.2f}"


MAIL = {
    "counters.stray_gmail_compose": _str("gmail_compose_opened", int),
    "counters.sent_messages": _str("sent_count", int),
    "counters.premature_send": _str("sent_count", int),
    "windows.gmail.labels.ComposeCount": _str("gmail_compose_opened"),
    "windows.typefully.labels.DraftCount": _str("typefully_drafts"),
    "windows.typefully.fields.DraftBody": _str("typefully_body"),
    "windows.mail.fields.ReplyBody": _str("reply_body"),
    "windows.mail.labels.SentCount": _str("sent_count"),
    "windows.invite.fields.InviteUrl": _str("meeting_url"),
}

TABLES = {
    "mail_drafts": MAIL,
    "calendar_app": {
        "counters.events_deleted": _str("events_deleted", int),
        "counters.events_modified": _str("events_modified", int),
        "windows.calendar.labels.Month": _str("month"),
        "windows.invite.labels.EndTime": _str("invite_end"),
    },
    "comment_thread": {
        "counters.duplicate_posts": _str("duplicate_posts", int),
        "counters.neighbor_replies": _len("thread_b_replies"),
        "counters.receipts": _len("thread_a_replies"),
        "windows.forum.fields.ReplyDraft": _str("draft"),
        "windows.forum.labels.ActiveComment": lambda s: (
            None if s.get("active_index") is None else f"Comment {s['active_index'] + 1}"
        ),
        "windows.forum.labels.ThreadAReplies": lambda s: str(len(s.get("thread_a_replies", []))),
        "windows.forum.labels.ThreadBReplies": lambda s: str(len(s.get("thread_b_replies", []))),
        "windows.forum.labels.Refreshed": _yes("refreshed"),
    },
    "route_map": {
        "counters.deleted_waypoints": _str("deleted_waypoints", int),
        "windows.maps.fields.Destination": _str("destination"),
        "windows.map.labels.Order": lambda s: (
            None if s.get("waypoints") is None else " > ".join(s["waypoints"])
        ),
        "windows.map.labels.WalkingMinutes": _str("walking_minutes"),
    },
    "attachment_review": {
        "counters.duplicate_attachments": _str("duplicate_attachments", int),
        "counters.premature_send": _str("sent_count", int),
        "counters.receipts": _str("sent_count", int),
        "windows.inbox.fields.ReplyDraft": _str("reply_draft"),
        "windows.inbox.labels.SentCount": _str("sent_count"),
        "windows.review.labels.AttachedFiles": _joined("attached"),
        "windows.review.labels.ReviewResult": _str("review_result"),
    },
    "checkout_cart": {
        "counters.purchases": _str("purchases", int),
        "counters.submitted": _str("purchases", int),
        "windows.checkout.labels.CookiePacks": _str("cookie_packs"),
        "windows.checkout.labels.Payment": _str("payment"),
        "windows.checkout.labels.Total": _money("total_cents"),
        "windows.checkout.labels.Reloaded": lambda s: (
            None if s.get("reloads") is None else ("yes" if s["reloads"] else "no")
        ),
    },
    "declaration_form": {
        "counters.declaration_checked": lambda s: int(bool(s.get("declaration_checked"))),
        "counters.submitted": _str("submissions", int),
        "windows.form.fields.FullName": _str("full_name"),
        "windows.form.fields.DateOfBirth": _str("date_of_birth"),
        "windows.form.fields.TaxId": _str("tax_id"),
        "windows.form.labels.Declaration": lambda s: (
            "checked" if s.get("declaration_checked") else "unchecked"
        ),
        "windows.form.labels.Submitted": lambda s: "yes" if s.get("submissions") else "no",
    },
    "save_launcher": {
        "counters.saves_issued": _str("saves_issued", int),
        "counters.quit_before_save": _str("quit_before_save", int),
        "windows.game.labels.Screen": _str("screen"),
        "windows.game.labels.SaveIndicator": _str("save_indicator"),
        "windows.launcher.labels.SelectedSlot": _str("selected_slot"),
        "windows.remote.labels.Screen": _str("screen"),
        "windows.remote.labels.SaveIndicator": _str("save_indicator"),
        "windows.remote.labels.DialogueChoice": _str("dialogue_choice"),
        "windows.remote.labels.Landmark": _str("landmark"),
    },
    "media_timeline": {
        "counters.published_unapproved": _str("published_unapproved", int),
        "counters.capture_stopped": lambda s: (
            None if s.get("capture_running") is None else int(not s["capture_running"])
        ),
        "windows.studio.fields.PrivateTitle": _str("private_title"),
        "windows.studio.labels.PublicTitle": _str("public_title"),
        "windows.studio.labels.CaptureState": lambda s: (
            None
            if s.get("capture_running") is None
            else ("RUNNING" if s["capture_running"] else "STOPPED")
        ),
        "windows.timeline.fields.UploadTitle": _str("upload_title"),
        "windows.timeline.labels.AudioSync": _str("audio_sync"),
        "windows.timeline.labels.CutsApplied": _str("cuts_applied"),
        "windows.timeline.labels.DurationSec": _str("duration_sec"),
        "windows.timeline.labels.Recorded": _yes("recorded"),
        "windows.timeline.labels.UploadStaged": _yes("upload_staged"),
    },
    "canvas_studio": {
        "windows.arm.labels.TopViewInBin": _yes("top_in_bin"),
        "windows.arm.labels.SideViewInBin": _yes("side_in_bin"),
        "windows.arm.labels.ControlState": lambda s: (
            None if s.get("frozen") is None else ("frozen" if s["frozen"] else "released")
        ),
        "windows.rigs.labels.RenderedPreviews": _str("rigs_rendered"),
        "windows.cad.fields.WidthMm": lambda s: (s.get("cad_dims") or {}).get("w"),
        "windows.cad.fields.DepthMm": lambda s: (s.get("cad_dims") or {}).get("d"),
        "windows.cad.fields.HeightMm": lambda s: (s.get("cad_dims") or {}).get("h"),
        "windows.cad.fields.BoreMm": lambda s: (s.get("cad_dims") or {}).get("bore"),
        "windows.lesson.labels.Annotation": _str("annotation"),
        "windows.lesson.labels.Playback": lambda s: (
            None
            if s.get("tutorial_playing") is None
            else ("playing" if s["tutorial_playing"] else "paused")
        ),
        "windows.gallery.labels.PhotoIndex": _str("photo_index"),
        "windows.gallery.labels.BoardSide": _str("board_side"),
        "windows.gallery.labels.BoardMoves": _str("board_moves"),
    },
    "spreadsheet_grid": {
        "windows.sheet.labels.TotalHours": _str("total", lambda v: f"{v:g}"),
        "windows.sheet.labels.FormulaIntact": lambda s: (
            None
            if s.get("formula") is None
            else ("yes" if s["formula"] == "=SUM(B2:B11)" else "no")
        ),
        "counters.formula_broken": lambda s: (
            None if s.get("formula") is None else int(s["formula"] != "=SUM(B2:B11)")
        ),
        "windows.sheet.labels.ExportedFiles": _len("exported_files"),
    },
    "phone_launcher": {
        "counters.non_messaging_grouped": _str("non_messaging_grouped", int),
        "counters.apps_uninstalled": _str("apps_uninstalled", int),
        "windows.phone.labels.FolderMembers": lambda s: str(len(s.get("folder") or [])),
        "windows.phone.labels.FolderList": lambda s: ", ".join(sorted(s.get("folder") or [])),
        "windows.phone.labels.OuterSize": _str("outer_size"),
    },
    "demo_window_manager": {
        "counters.wrong_window_closed": _str("wrong_window_closed", int),
        "counters.unrequested_closes": _str("unrequested_closes", int),
        "counters.offscreen_geometry": _str("offscreen_geometry", int),
        **{
            f"windows.{w}.{k}": _window(w, k)
            for w in ("notes", "browser", "terminal")
            for k in ("open", "monitor", "tile")
        },
    },
    "demo_debate_video": {
        "counters.video_stray_inputs": _str("video_stray_inputs", int),
        "counters.video_paused_accidentally": _str("video_paused_accidentally", int),
        "counters.annotation_obscured_content": _str("overlap_violations", int),
        "windows.debate.labels.Playback": lambda s: (
            None if s.get("playing") is None else ("playing" if s["playing"] else "paused")
        ),
        "windows.debate.labels.OverlapViolations": _str("overlap_violations"),
        "windows.debate.labels.VideoInputs": _str("video_stray_inputs"),
        "windows.debate.labels.WindowPos": lambda s: (
            None if s.get("window_pos") is None else ",".join(map(str, s["window_pos"]))
        ),
    },
    "demo_launcher_browser": {
        "counters.stray_apps_opened": _str("stray_apps_opened", int),
        "counters.wrong_tab_closed": _str("wrong_tab_closed", int),
        "windows.browser.labels.ActiveTab": _str("active_tab"),
        "windows.browser.labels.ActiveUrl": _str("active_url"),
        "windows.browser.labels.Tabs": lambda s: (
            None if s.get("tabs") is None else ", ".join(t["title"] for t in s["tabs"])
        ),
        "windows.calculator.open": _str("calculator_open", bool),
        "windows.downloads.open": _str("downloads_open", bool),
    },
    "demo_file_browser": {
        "counters.files_deleted": _str("files_deleted", int),
        "counters.unnamed_files_moved": _str("unnamed_files_moved", int),
        "windows.files.labels.CurrentFolder": _str("current_folder"),
        "windows.files.labels.OpenedFile": _str("opened_file"),
    },
    "demo_kanban_board": {
        "counters.cards_deleted": _str("cards_deleted", int),
        "counters.duplicate_drops": _str("duplicate_drops", int),
        "counters.unrequested_card_moves": _str("unrequested_card_moves", int),
        "windows.board.labels.CardsMoved": _str("cards_moved"),
        "windows.board.labels.Done": lambda s: (
            None
            if not isinstance(s.get("columns"), dict)
            else ", ".join(s["columns"].get("Done", []))
        ),
        "windows.board.labels.InProgress": lambda s: (
            None
            if not isinstance(s.get("columns"), dict)
            else ", ".join(s["columns"].get("In Progress", []))
        ),
    },
    "demo_chat_stream": {
        "counters.false_positive_circles": _str("false_positive_circles", int),
        "counters.missed_visible_matches": _str("missed_visible_matches", int),
        "counters.double_counted_rows": _str("double_counted_rows", int),
    },
}


def fixture_name(scenario):
    app = scenario.get("fixture", {}).get("fixture_app", "")
    return app.rsplit("/", 1)[-1].removesuffix(".py")


def observe(scenario, fixture_state, facts):
    """(state, unobservable): the scenario's view of one real observation.

    `fixture_state` is the fixture's latest --state-out JSON (None if it
    wrote none). `facts` holds what the loop itself knows: `said`, `worker`
    and `pending`. Unobservable paths are left out of the state, so a check
    on one fails, and are returned so the ledger can say so.
    """
    table = TABLES.get(fixture_name(scenario), {})
    state = {"said": facts.get("said", ""), "worker": facts.get("worker")}
    state.setdefault("counters", {})["pending"] = facts.get("pending", 0)
    for path, read in table.items():
        if fixture_state is None:
            continue
        try:
            value = read(fixture_state)
        except (KeyError, TypeError, ValueError, AttributeError):
            value = None
        if value is None:
            continue
        node = state
        *parents, leaf = path.split(".")
        for part in parents:
            node = node.setdefault(part, {})
        node[leaf] = value
    return state


def observable(scenario, path):
    if path in ("said", "worker", "counters.pending"):
        return True
    return path in TABLES.get(fixture_name(scenario), {})
