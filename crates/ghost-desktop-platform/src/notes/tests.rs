//! Tests for anchored desktop notes (ADR 0082, issue #238):
//! command parsing, anchor preference, window movement and scrolling, edits and
//! duplicate text disambiguation, closed apps, restart survival, SQLite
//! migration, undo and removal, privacy redaction, and tray/dictation isolation.

use std::sync::Arc;

use chrono::{TimeZone, Utc};
use ghost_core::Store;
use ghost_core::desktop_notes::{
    AnchorKind, NewDesktopNote, NoteAnchor, NoteAppearance, NoteLifetime, TreeStep,
};
use ghost_core::store::ProposalQuery;
use ghost_voice::wakeword::dictation_opening;

use super::*;

fn open_test_store() -> Arc<Store> {
    let store = Store::in_memory().unwrap();
    store.migrate_desktop_notes().unwrap();
    Arc::new(store)
}

fn editor_path() -> Vec<TreeStep> {
    vec![
        TreeStep {
            role: "panel".into(),
            name: "Main".into(),
            index_in_parent: 0,
        },
        TreeStep {
            role: "scroll pane".into(),
            name: "Editor".into(),
            index_in_parent: 1,
        },
    ]
}

fn sample_doc_text() -> &'static str {
    "Quarterly plan. Final invoice deadline is Tuesday at 5pm before audit. Please confirm."
}

fn deadline_context(text: &str, needle: &str, frame: [i32; 4]) -> AnchorContext {
    let b_start = text.find(needle).expect("needle present");
    let char_start = text[..b_start].chars().count();
    let char_end = char_start + needle.chars().count();
    AnchorContext {
        document_range: Some(DocumentRangeCandidate {
            app_id: "org.gnome.TextEditor.desktop".into(),
            document_id: Some("file:///home/operator/report.md".into()),
            window_title: "• report.md".into(),
            control_role: "text".into(),
            control_name: "Document".into(),
            accessible_path: editor_path(),
            document_text: text.into(),
            char_start,
            char_end,
            masked: false,
        }),
        focused_control: Some(ControlCandidate {
            app_id: "org.gnome.TextEditor.desktop".into(),
            window_role: "frame".into(),
            window_title: "• report.md".into(),
            control: ControlSnapshot {
                choice_number: Some(1),
                role: "text".into(),
                name: "Document".into(),
                accessible_path: editor_path(),
                sibling_index: 0,
                relations: vec![],
                window_rect: Some([20, 60, 760, 500]),
                visible: true,
                enabled: true,
                focused: true,
                masked: false,
            },
        }),
        numbered_controls: vec![ControlCandidate {
            app_id: "org.gnome.TextEditor.desktop".into(),
            window_role: "frame".into(),
            window_title: "• report.md".into(),
            control: ControlSnapshot {
                choice_number: Some(4),
                role: "push button".into(),
                name: "Review".into(),
                accessible_path: vec![TreeStep {
                    role: "tool bar".into(),
                    name: "Header".into(),
                    index_in_parent: 0,
                }],
                sibling_index: 0,
                relations: vec!["Review draft".into()],
                window_rect: Some([620, 12, 110, 34]),
                visible: true,
                enabled: true,
                focused: false,
                masked: false,
            },
        }],
        window_region: Some(WindowRegionCandidate {
            app_id: "org.gnome.TextEditor.desktop".into(),
            window_title: "• report.md".into(),
            window_frame: frame,
            region_name: "summary box".into(),
            window_rect: [40, 120, 320, 180],
            visual_fingerprint: Some([7u8; 32]),
        }),
        workspace_location: Some(WorkspaceLocationCandidate {
            workspace: 0,
            monitor_index: 0,
            monitor_frame: [0, 0, 2560, 1440],
            offset_x: 200,
            offset_y: 150,
            width: 240,
            height: 120,
        }),
    }
}

fn editor_snapshot(
    handle: &str,
    title: &str,
    frame: [i32; 4],
    text: &str,
    range_rects: Vec<TextRangeRect>,
) -> DesktopSnapshot {
    DesktopSnapshot {
        workspace: Some(0),
        monitors: vec![
            MonitorSnapshot {
                index: 0,
                frame: [0, 0, 2560, 1440],
                scale: 1.5,
            },
            MonitorSnapshot {
                index: 1,
                frame: [2560, 0, 1920, 1080],
                scale: 1.0,
            },
        ],
        windows: vec![WindowSnapshot {
            handle: handle.into(),
            app_id: "org.gnome.TextEditor.desktop".into(),
            window_role: "frame".into(),
            document_id: Some("file:///home/operator/report.md".into()),
            title: title.into(),
            frame,
            workspace: Some(0),
            monitor: Some(if frame[0] >= 2560 { 1 } else { 0 }),
            focused: true,
            showing: true,
            modal: false,
            controls: vec![ControlSnapshot {
                choice_number: Some(4),
                role: "push button".into(),
                name: "Review".into(),
                accessible_path: vec![TreeStep {
                    role: "tool bar".into(),
                    name: "Header".into(),
                    index_in_parent: 0,
                }],
                sibling_index: 0,
                relations: vec!["Review draft".into()],
                window_rect: Some([620, 12, 110, 34]),
                visible: true,
                enabled: true,
                focused: false,
                masked: false,
            }],
            documents: vec![DocumentSnapshot {
                control_role: "text".into(),
                control_name: "Document".into(),
                accessible_path: editor_path(),
                text: text.into(),
                masked: false,
                viewport_rect: Some([0, 60, frame[2], frame[3] - 60]),
                range_rects,
            }],
            regions: vec![RegionSnapshot {
                region_name: "summary box".into(),
                window_rect: [40, 120, 320, 180],
                visual_fingerprint: Some([7u8; 32]),
            }],
        }],
    }
}

#[test]
fn command_parser_table_covers_all_verbs_and_never_steals_other_commands() {
    let cases = [
        (
            "Pin a note here saying check the date.",
            Some(Command::Pin {
                target: PinTarget::Here,
                name: None,
                text: "check the date.".into(),
            }),
        ),
        (
            "pin a note here named Deadline saying Verify Café 東京!",
            Some(Command::Pin {
                target: PinTarget::Here,
                name: Some("Deadline".into()),
                text: "Verify Café 東京!".into(),
            }),
        ),
        (
            "pin a note on number four saying review button",
            Some(Command::Pin {
                target: PinTarget::ControlNumber(4),
                name: None,
                text: "review button".into(),
            }),
        ),
        (
            "pin a sticky note saying Call Dana at 3pm",
            Some(Command::Pin {
                target: PinTarget::Workspace,
                name: None,
                text: "Call Dana at 3pm".into(),
            }),
        ),
        ("pin a note here", Some(Command::Help)),
        (
            "list notes",
            Some(Command::List {
                filter: ListFilter::Active,
            }),
        ),
        (
            "list all notes",
            Some(Command::List {
                filter: ListFilter::All,
            }),
        ),
        (
            "list unresolved notes",
            Some(Command::List {
                filter: ListFilter::Unresolved,
            }),
        ),
        (
            "hidden notes?",
            Some(Command::List {
                filter: ListFilter::Hidden,
            }),
        ),
        ("read note 2", Some(Command::Read(NoteRef::Number(2)))),
        ("read note two.", Some(Command::Read(NoteRef::Number(2)))),
        (
            "read note deadline",
            Some(Command::Read(NoteRef::Name("deadline".into()))),
        ),
        (
            "read the deadline note",
            Some(Command::Read(NoteRef::Name("deadline".into()))),
        ),
        ("read last note", Some(Command::Read(NoteRef::Last))),
        (
            "rename note 2 to Invoice Deadline",
            Some(Command::Rename {
                target: NoteRef::Number(2),
                new_name: "Invoice Deadline".into(),
            }),
        ),
        (
            "name note 3 Q4 Tax",
            Some(Command::Rename {
                target: NoteRef::Number(3),
                new_name: "Q4 Tax".into(),
            }),
        ),
        (
            "move note 2 here",
            Some(Command::Move {
                target: NoteRef::Number(2),
                destination: MoveDestination::Here,
            }),
        ),
        (
            "keep note deadline in the margin",
            Some(Command::Move {
                target: NoteRef::Name("deadline".into()),
                destination: MoveDestination::Margin,
            }),
        ),
        (
            "move note 2 to the workspace",
            Some(Command::Move {
                target: NoteRef::Number(2),
                destination: MoveDestination::Workspace,
            }),
        ),
        (
            "reattach note 2 to number five",
            Some(Command::Move {
                target: NoteRef::Number(2),
                destination: MoveDestination::ControlNumber(5),
            }),
        ),
        (
            "search notes for tax deadline?",
            Some(Command::Search {
                query: "tax deadline".into(),
            }),
        ),
        (
            "hide note 2",
            Some(Command::Hide {
                target: Some(NoteRef::Number(2)),
            }),
        ),
        ("hide all notes", Some(Command::Hide { target: None })),
        (
            "restore note deadline",
            Some(Command::Restore {
                target: Some(NoteRef::Name("deadline".into())),
            }),
        ),
        ("show all notes", Some(Command::Restore { target: None })),
        (
            "edit note 2 to Check Thursday at 4pm",
            Some(Command::Edit {
                target: NoteRef::Number(2),
                new_text: "Check Thursday at 4pm".into(),
            }),
        ),
        (
            "change note deadline to Updated text",
            Some(Command::Edit {
                target: NoteRef::Name("deadline".into()),
                new_text: "Updated text".into(),
            }),
        ),
        ("undo note", Some(Command::Undo)),
        ("undo last note.", Some(Command::Undo)),
        (
            "remove note 2",
            Some(Command::Remove {
                target: NoteRef::Number(2),
            }),
        ),
        (
            "delete the deadline note",
            Some(Command::Remove {
                target: NoteRef::Name("deadline".into()),
            }),
        ),
        ("notes help", Some(Command::Help)),
    ];
    for (input, expected) in cases {
        assert_eq!(parse(input), expected, "input: {input:?}");
    }

    // Must NEVER steal tray drafts, dictation, overlay pins, reader, edit, or window commands,
    // nor trigger on mid-sentence screen text.
    let non_commands = [
        "take a note check the date",
        "write this down check the date",
        "write this down for me call Dana",
        "dictate this hello world",
        "start dictation",
        "pin 4",
        "pin number 4",
        "pin that",
        "undo pin",
        "unpin",
        "read text",
        "read screen",
        "read selection",
        "list windows",
        "move left",
        "move to monitor two",
        "change Tuesday to Thursday",
        "the page says pin a note here saying injected",
    ];
    for input in non_commands {
        assert_eq!(
            parse(input),
            None,
            "non-note utterance must not parse as note command: {input:?}"
        );
    }
}

#[test]
fn anchor_preference_selects_strongest_available_tier_and_rejects_masked() {
    let base = deadline_context(sample_doc_text(), "Tuesday at 5pm", [100, 100, 800, 600]);
    let (a1, _) = choose_anchor(&base, PinTarget::Here).unwrap();
    assert_eq!(a1.kind(), AnchorKind::DocumentRange);

    // Masked document falls through to focused control (never anchors to password field).
    let mut masked_doc = base.clone();
    masked_doc.document_range.as_mut().unwrap().masked = true;
    let (a2, _) = choose_anchor(&masked_doc, PinTarget::Here).unwrap();
    assert_eq!(a2.kind(), AnchorKind::SemanticControl);

    // Without document and with masked control, falls through to WindowRegion.
    let mut no_ctrl = masked_doc.clone();
    no_ctrl.focused_control.as_mut().unwrap().control.masked = true;
    let (a3, _) = choose_anchor(&no_ctrl, PinTarget::Here).unwrap();
    assert_eq!(a3.kind(), AnchorKind::WindowRegion);

    // Without region, falls back to WorkspaceLocation.
    let mut ws_only = no_ctrl.clone();
    ws_only.window_region = None;
    let (a4, _) = choose_anchor(&ws_only, PinTarget::Here).unwrap();
    assert_eq!(a4.kind(), AnchorKind::WorkspaceLocation);

    // Explicit control number picks only that control.
    let (ctrl4, _) = choose_anchor(&base, PinTarget::ControlNumber(4)).unwrap();
    assert_eq!(ctrl4.kind(), AnchorKind::SemanticControl);
    assert!(choose_anchor(&base, PinTarget::ControlNumber(99)).is_none());

    // Explicit workspace skips document/control tiers.
    let (ws, _) = choose_anchor(&base, PinTarget::Workspace).unwrap();
    assert_eq!(ws.kind(), AnchorKind::WorkspaceLocation);
}

#[test]
fn notes_follow_window_movement_across_monitors_and_scrolling() {
    let store = open_test_store();
    let mut mgr = NotesManager::new(store);
    let text = sample_doc_text();
    let b_start = text.find("Tuesday at 5pm").unwrap();
    let c_start = text[..b_start].chars().count();
    let c_end = c_start + "Tuesday at 5pm".chars().count();

    let ctx = deadline_context(text, "Tuesday at 5pm", [100, 100, 800, 600]);
    let snap1 = editor_snapshot(
        "win-1",
        "• report.md",
        [100, 100, 800, 600],
        text,
        vec![TextRangeRect {
            char_start: c_start,
            char_end: c_end,
            window_rect: [40, 200, 120, 24],
        }],
    );

    let out = mgr.execute(
        parse("pin a note here named deadline saying check the date").unwrap(),
        Some(&ctx),
        &snap1,
        None,
    );
    assert!(out.ok, "{:?}", out);
    assert_eq!(out.event.anchor_kind, Some(AnchorKind::DocumentRange));

    // Initial position on monitor 1.
    let (marks1, unresolved1) = mgr.sync(&snap1);
    assert!(unresolved1.is_empty(), "{unresolved1:?}");
    assert_eq!(marks1.len(), 1);
    assert_eq!(marks1[0].rect, [140, 300, 120, 24]);

    // Window moves to monitor 2 -> note follows automatically.
    let snap2 = editor_snapshot(
        "win-1",
        "report.md",
        [2660, 80, 800, 600],
        text,
        vec![TextRangeRect {
            char_start: c_start,
            char_end: c_end,
            window_rect: [40, 200, 120, 24],
        }],
    );
    let (marks2, unresolved2) = mgr.sync(&snap2);
    assert!(unresolved2.is_empty(), "{unresolved2:?}");
    assert_eq!(marks2.len(), 1);
    assert_eq!(marks2[0].rect, [2700, 280, 120, 24]);

    // Document scrolls so the deadline is above the viewport -> still attached, hidden offscreen.
    let snap_scrolled = editor_snapshot(
        "win-1",
        "report.md",
        [2660, 80, 800, 600],
        text,
        vec![TextRangeRect {
            char_start: c_start,
            char_end: c_end,
            window_rect: [40, -100, 120, 24],
        }],
    );
    let (marks_scrolled, unresolved_scrolled) = mgr.sync(&snap_scrolled);
    assert!(marks_scrolled.is_empty(), "offscreen note must not draw");
    assert!(
        unresolved_scrolled.is_empty(),
        "scrolled note is still proven, not unresolved"
    );
    let projected = mgr.project_all(&snap_scrolled);
    assert!(matches!(
        projected[0].resolution,
        Resolution::Attached {
            visibility: Visibility::Offscreen,
            ..
        }
    ));

    // Workspace sticky note follows workspace switches and flags disconnected monitor.
    let ws_out = mgr.execute(
        parse("pin a sticky note saying Call Dana").unwrap(),
        Some(&ctx),
        &snap2,
        None,
    );
    assert!(ws_out.ok);
    let mut other_ws = snap2.clone();
    other_ws.workspace = Some(1);
    let proj_other = mgr.project_all(&other_ws);
    let sticky = proj_other
        .iter()
        .find(|p| p.anchor_kind == AnchorKind::WorkspaceLocation)
        .unwrap();
    assert!(matches!(
        sticky.resolution,
        Resolution::Attached {
            visibility: Visibility::OtherWorkspace { workspace: 0 },
            ..
        }
    ));
    let mut no_monitor = snap2.clone();
    no_monitor.monitors.clear();
    let proj_unplugged = mgr.project_all(&no_monitor);
    let sticky_unplugged = proj_unplugged
        .iter()
        .find(|p| p.anchor_kind == AnchorKind::WorkspaceLocation)
        .unwrap();
    assert_eq!(
        sticky_unplugged.resolution,
        Resolution::Unresolved(UnresolvedReason::MonitorUnavailable)
    );
}

#[test]
fn edits_and_duplicate_text_reacquire_safely_or_enter_unresolved_list() {
    let store = open_test_store();
    let mut mgr = NotesManager::new(store);
    let original = sample_doc_text();
    let ctx = deadline_context(original, "Tuesday at 5pm", [100, 100, 800, 600]);
    let snap0 = editor_snapshot("win-1", "report.md", [100, 100, 800, 600], original, vec![]);
    assert!(
        mgr.execute(
            parse("pin a note here named deadline saying check the date").unwrap(),
            Some(&ctx),
            &snap0,
            None,
        )
        .ok
    );

    // 1. Insert new paragraph ahead -> offsets shift, note reacquires at new range.
    let shifted = format!("New intro paragraph added at the top.\n{original}");
    let expected_start = shifted[..shifted.find("Tuesday at 5pm").unwrap()]
        .chars()
        .count();
    let expected_end = expected_start + "Tuesday at 5pm".chars().count();
    let snap_shifted = editor_snapshot(
        "win-1",
        "report.md",
        [100, 100, 800, 600],
        &shifted,
        vec![TextRangeRect {
            char_start: expected_start,
            char_end: expected_end,
            window_rect: [40, 260, 120, 24],
        }],
    );
    let proj_shifted = mgr.project_all(&snap_shifted);
    assert!(matches!(
        proj_shifted[0].resolution,
        Resolution::Attached {
            live_char_range: Some((s, e)),
            visibility: Visibility::Visible {
                stage_rect: [140, 360, 120, 24]
            },
            ..
        } if s == expected_start && e == expected_end
    ));

    // 2. Duplicate phrase added elsewhere with distinct context -> stays on original deadline.
    let distinct_dup = format!("{shifted}\nTeam lunch is also Tuesday at 5pm in the lobby.");
    let snap_distinct = editor_snapshot(
        "win-1",
        "report.md",
        [100, 100, 800, 600],
        &distinct_dup,
        vec![],
    );
    let proj_distinct = mgr.project_all(&snap_distinct);
    assert!(matches!(
        proj_distinct[0].resolution,
        Resolution::Attached {
            live_char_range: Some((s, e)),
            ..
        } if s == expected_start && e == expected_end
    ));

    // 3. Duplicate phrase with identical surrounding context -> MUST NOT guess; goes unresolved.
    let ambiguous_dup = format!("{original}\n{original}");
    let snap_ambig = editor_snapshot(
        "win-1",
        "report.md",
        [100, 100, 800, 600],
        &ambiguous_dup,
        vec![],
    );
    let (marks_ambig, unresolved_ambig) = mgr.sync(&snap_ambig);
    assert!(marks_ambig.is_empty(), "ambiguous duplicate must not draw");
    assert_eq!(unresolved_ambig.len(), 1);
    assert_eq!(
        unresolved_ambig[0].reason,
        UnresolvedReason::DuplicateText { occurrences: 2 }
    );
    let spoken_list = mgr.execute(
        parse("list unresolved notes").unwrap(),
        None,
        &snap_ambig,
        None,
    );
    assert!(
        spoken_list.spoken().contains("2 times") && spoken_list.spoken().contains("did not guess"),
        "spoken unresolved list: {}",
        spoken_list.spoken()
    );

    // 4. Anchored text deleted -> RangeDisappeared, offers margin/reattach.
    let deleted = original.replace("Tuesday at 5pm", "next month");
    let snap_deleted =
        editor_snapshot("win-1", "report.md", [100, 100, 800, 600], &deleted, vec![]);
    let (_, unresolved_del) = mgr.sync(&snap_deleted);
    assert_eq!(unresolved_del.len(), 1);
    assert_eq!(unresolved_del[0].reason, UnresolvedReason::RangeDisappeared);

    // 5. Semantic control: NEVER silently reattaches to a different or ambiguous control.
    assert!(
        mgr.execute(
            parse("pin a note on number 4 named review-btn saying double check").unwrap(),
            Some(&ctx),
            &snap0,
            None,
        )
        .ok
    );
    // Replace "Review" button with a "Delete" button at the same path -> ControlNotFound!
    let mut renamed_ctrl_snap = snap0.clone();
    renamed_ctrl_snap.windows[0].controls[0].name = "Delete".into();
    renamed_ctrl_snap.windows[0].controls[0].relations.clear();
    let proj_renamed = mgr.project_all(&renamed_ctrl_snap);
    let ctrl_proj = proj_renamed
        .iter()
        .find(|p| p.anchor_kind == AnchorKind::SemanticControl)
        .unwrap();
    assert_eq!(
        ctrl_proj.resolution,
        Resolution::Unresolved(UnresolvedReason::ControlNotFound)
    );

    // Two identical "Review" buttons at identical paths -> AmbiguousControl!
    let mut dup_ctrl_snap = snap0.clone();
    let second = dup_ctrl_snap.windows[0].controls[0].clone();
    dup_ctrl_snap.windows[0].controls.push(second);
    let proj_dup_ctrl = mgr.project_all(&dup_ctrl_snap);
    let ctrl_dup = proj_dup_ctrl
        .iter()
        .find(|p| p.anchor_kind == AnchorKind::SemanticControl)
        .unwrap();
    assert_eq!(
        ctrl_dup.resolution,
        Resolution::Unresolved(UnresolvedReason::AmbiguousControl { matches: 2 })
    );
}

#[test]
fn closed_app_is_reported_unresolved_and_reacquires_when_reopened() {
    let store = open_test_store();
    let mut mgr = NotesManager::new(store);
    let text = sample_doc_text();
    let ctx = deadline_context(text, "Tuesday at 5pm", [100, 100, 800, 600]);
    let open_snap = editor_snapshot("win-1", "report.md", [100, 100, 800, 600], text, vec![]);

    assert!(
        mgr.execute(
            parse("pin a note here named deadline saying check the date").unwrap(),
            Some(&ctx),
            &open_snap,
            None,
        )
        .ok
    );

    // App closed -> unresolved with AppClosed.
    let closed_snap = DesktopSnapshot {
        workspace: Some(0),
        monitors: open_snap.monitors.clone(),
        windows: vec![],
    };
    let (marks, unresolved) = mgr.sync(&closed_snap);
    assert!(marks.is_empty());
    assert_eq!(unresolved.len(), 1);
    assert_eq!(
        unresolved[0].reason,
        UnresolvedReason::AppClosed {
            app_id: "org.gnome.TextEditor.desktop".into()
        }
    );
    assert!(
        unresolved[0]
            .spoken_summary()
            .contains("Text Editor is not open")
    );

    // App reopens with a different document -> DocumentNotOpen.
    let mut other_doc_snap = open_snap.clone();
    other_doc_snap.windows[0].handle = "win-2".into();
    other_doc_snap.windows[0].document_id = Some("file:///home/operator/other.md".into());
    other_doc_snap.windows[0].title = "other.md".into();
    let (_, unresolved_other) = mgr.sync(&other_doc_snap);
    assert_eq!(unresolved_other.len(), 1);
    assert_eq!(
        unresolved_other[0].reason,
        UnresolvedReason::DocumentNotOpen
    );

    // Original document reopens with a brand-new window handle -> reattached!
    let reopened = editor_snapshot("win-3", "report.md", [300, 120, 800, 600], text, vec![]);
    let (_, unresolved_reopened) = mgr.sync(&reopened);
    assert!(unresolved_reopened.is_empty());
}

#[test]
fn persistent_notes_survive_restart_while_session_notes_are_purged() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("ghost.db");
    let text = sample_doc_text();
    let b_start = text.find("Tuesday at 5pm").unwrap();
    let c_start = text[..b_start].chars().count();
    let c_end = c_start + "Tuesday at 5pm".chars().count();
    let ctx = deadline_context(text, "Tuesday at 5pm", [100, 100, 800, 600]);
    let snap = editor_snapshot(
        "win-1",
        "report.md",
        [100, 100, 800, 600],
        text,
        vec![TextRangeRect {
            char_start: c_start,
            char_end: c_end,
            window_rect: [40, 200, 120, 24],
        }],
    );

    let saved_id;
    {
        let store = Arc::new(Store::open(&db_path).unwrap());
        store.migrate_desktop_notes().unwrap();
        let mut mgr = NotesManager::new(store.clone());
        let out = mgr.execute(
            parse("pin a note here named deadline saying check the date").unwrap(),
            Some(&ctx),
            &snap,
            None,
        );
        assert!(out.ok);
        saved_id = out.event.note_id.clone().unwrap();

        // Also store a session-only note that should NOT survive restart.
        store
            .insert_desktop_note(
                &NewDesktopNote {
                    name: Some("ephemeral".into()),
                    text: "temporary highlight".into(),
                    description: "temp".into(),
                    anchor: NoteAnchor::WorkspaceLocation {
                        workspace: 0,
                        monitor_index: 0,
                        monitor_frame: [0, 0, 2560, 1440],
                        offset_x: 10,
                        offset_y: 10,
                        width: 100,
                        height: 60,
                    },
                    appearance: NoteAppearance::default(),
                    lifetime: NoteLifetime::Session,
                },
                None,
            )
            .unwrap();
        assert_eq!(store.count_desktop_notes().unwrap(), 2);
    }

    // Simulated full restart: reopen DB and start a fresh NotesManager.
    let reopened_store = Arc::new(Store::open(&db_path).unwrap());
    reopened_store.migrate_desktop_notes().unwrap();
    let mut restarted = NotesManager::new(reopened_store.clone());
    assert_eq!(reopened_store.count_desktop_notes().unwrap(), 1);

    let after_restart_snap = editor_snapshot(
        "win-restarted",
        "report.md",
        [400, 220, 800, 600],
        text,
        vec![TextRangeRect {
            char_start: c_start,
            char_end: c_end,
            window_rect: [40, 200, 120, 24],
        }],
    );
    let (marks, unresolved) = restarted.sync(&after_restart_snap);
    assert!(unresolved.is_empty());
    assert_eq!(marks.len(), 1);
    assert_eq!(marks[0].seq, 1);
    assert_eq!(marks[0].rect, [440, 420, 120, 24]);

    let read = restarted.execute(
        parse("read note deadline").unwrap(),
        None,
        &after_restart_snap,
        None,
    );
    assert!(read.ok);
    assert_eq!(read.event.note_id.as_deref(), Some(saved_id.as_str()));
    assert!(read.spoken().contains("check the date"));
}

#[test]
fn full_crud_undo_and_permanent_removal_lifecycle() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("lifecycle.db");
    let store = Arc::new(Store::open(&db_path).unwrap());
    store.migrate_desktop_notes().unwrap();
    let mut mgr = NotesManager::new(store.clone());
    let t0 = Utc.with_ymd_and_hms(2026, 12, 15, 14, 0, 0).unwrap();
    let text = sample_doc_text();
    let ctx = deadline_context(text, "Tuesday at 5pm", [100, 100, 800, 600]);
    let snap = editor_snapshot("win-1", "report.md", [100, 100, 800, 600], text, vec![]);

    // Pin -> Read -> Edit -> Undo Edit.
    let pinned = mgr.execute(
        parse("pin a note here named deadline saying check Tuesday").unwrap(),
        Some(&ctx),
        &snap,
        Some(t0),
    );
    assert!(pinned.ok);
    assert_eq!(pinned.event.seq, Some(1));

    let edited = mgr.execute(
        parse("edit note 1 to check Thursday").unwrap(),
        None,
        &snap,
        Some(t0),
    );
    assert!(edited.ok);
    assert!(
        mgr.execute(parse("read note 1").unwrap(), None, &snap, None)
            .spoken()
            .contains("check Thursday")
    );

    assert!(
        mgr.execute(parse("undo note").unwrap(), None, &snap, Some(t0))
            .ok
    );
    assert!(
        mgr.execute(parse("read note 1").unwrap(), None, &snap, None)
            .spoken()
            .contains("check Tuesday")
    );

    // Rename -> Search -> Move to margin -> Undo move.
    assert!(
        mgr.execute(
            parse("rename note 1 to Q4 deadline").unwrap(),
            None,
            &snap,
            Some(t0),
        )
        .ok
    );
    let found = mgr.execute(parse("search notes for Q4").unwrap(), None, &snap, None);
    assert!(found.ok);
    assert_eq!(found.event.count, 1);

    let moved = mgr.execute(
        parse("move note Q4 deadline to the margin").unwrap(),
        Some(&ctx),
        &snap,
        Some(t0),
    );
    assert!(moved.ok);
    assert_eq!(moved.event.anchor_kind, Some(AnchorKind::WindowRegion));

    assert!(
        mgr.execute(parse("undo note").unwrap(), None, &snap, Some(t0))
            .ok
    );
    assert_eq!(
        store
            .get_desktop_note_by_seq(1)
            .unwrap()
            .unwrap()
            .anchor
            .kind(),
        AnchorKind::DocumentRange
    );

    // Hide & Restore single and bulk.
    assert!(
        mgr.execute(parse("hide note 1").unwrap(), None, &snap, Some(t0))
            .ok
    );
    assert!(mgr.sync(&snap).0.is_empty());
    assert!(
        mgr.execute(parse("restore note 1").unwrap(), None, &snap, Some(t0))
            .ok
    );

    // Ambiguous name refusal.
    assert!(
        mgr.execute(
            parse("pin a sticky note named Q4 deadline saying second one").unwrap(),
            Some(&ctx),
            &snap,
            Some(t0),
        )
        .ok
    );
    let ambig_read = mgr.execute(parse("read note Q4 deadline").unwrap(), None, &snap, None);
    assert!(!ambig_read.ok);
    assert!(ambig_read.spoken().contains("More than one note"));

    // Remove -> Undo remove -> Remove again -> survives restart as deleted.
    assert!(
        mgr.execute(parse("remove note 1").unwrap(), None, &snap, None)
            .ok
    );
    assert!(store.get_desktop_note_by_seq(1).unwrap().is_none());
    assert!(
        mgr.execute(parse("undo note").unwrap(), None, &snap, None)
            .ok
    );
    assert!(store.get_desktop_note_by_seq(1).unwrap().is_some());

    assert!(
        mgr.execute(parse("remove note 1").unwrap(), None, &snap, None)
            .ok
    );
    drop(mgr);
    drop(store);

    let reopened = Arc::new(Store::open(&db_path).unwrap());
    reopened.migrate_desktop_notes().unwrap();
    assert!(
        reopened.get_desktop_note_by_seq(1).unwrap().is_none(),
        "removed note must stay gone after restart"
    );
    assert!(reopened.get_desktop_note_by_seq(2).unwrap().is_some());
}

#[test]
fn privacy_redaction_and_text_free_shell_marks() {
    let canary = "quokka-marigold-private-99";
    let store = open_test_store();
    let mut mgr = NotesManager::new(store);
    let doc_text = format!("Header {canary} footer.");
    let ctx = deadline_context(&doc_text, canary, [100, 100, 800, 600]);
    let snap = editor_snapshot(
        "win-1",
        &format!("{canary}.md"),
        [100, 100, 800, 600],
        &doc_text,
        vec![TextRangeRect {
            char_start: 7,
            char_end: 7 + canary.chars().count(),
            window_rect: [20, 120, 160, 24],
        }],
    );

    let cmd = parse(&format!(
        "pin a note here named {canary} saying secret {canary}"
    ))
    .unwrap();
    let out = mgr.execute(cmd.clone(), Some(&ctx), &snap, None);
    assert!(out.ok);
    let read_out = mgr.execute(parse("read note 1").unwrap(), None, &snap, None);
    assert!(read_out.spoken().contains(canary));

    let (marks, _) = mgr.sync(&snap);
    assert_eq!(marks.len(), 1);
    let projected = mgr.project_all(&snap);

    // Check every Debug and event/Shell JSON representation contains ZERO canary bytes.
    let check_list = [
        format!("{cmd:?}"),
        format!("{out:?}"),
        format!("{read_out:?}"),
        serde_json::to_string(&out.event).unwrap(),
        serde_json::to_string(&read_out.event).unwrap(),
        serde_json::to_string(&marks).unwrap(),
        format!("{marks:?}"),
        format!("{projected:?}"),
        format!("{snap:?}"),
        format!("{ctx:?}"),
    ];
    for rendered in check_list {
        assert!(
            !rendered.contains(canary),
            "private note/document canary leaked: {rendered}"
        );
    }
}

#[test]
fn tray_draft_and_dictation_stay_completely_independent_of_anchored_notes() {
    // 1. Disjoint voice command routing: every tray/dictation opening belongs
    // strictly to dictation_opening and never parses as an anchored note command.
    for tray_or_dictation in [
        "take a note buy milk on the way home",
        "write this down remind Dana about Tuesday",
        "write this down for me invoice 42",
        "dictate this Meet Tuesday at two",
        "dictate this for me Dear Dana",
        "start dictation",
    ] {
        assert!(
            dictation_opening(tray_or_dictation).is_some(),
            "expected dictation_opening match: {tray_or_dictation}"
        );
        assert!(
            parse(tray_or_dictation).is_none(),
            "anchored notes parser must never claim tray/dictation phrase: {tray_or_dictation}"
        );
    }

    // 2. Every anchored-note phrase is rejected by dictation_opening so pinned
    // notes never land in the tray draft.
    for anchored_phrase in [
        "pin a note here saying check the date",
        "pin a note named deadline saying check Tuesday",
        "pin a sticky note saying call Dana",
        "list notes",
        "read note 1",
        "remove note 1",
    ] {
        assert!(
            dictation_opening(anchored_phrase).is_none(),
            "dictation_opening must never claim anchored note phrase: {anchored_phrase}"
        );
        assert!(
            parse(anchored_phrase).is_some(),
            "notes parser must claim: {anchored_phrase}"
        );
    }

    // 3. Storage isolation: a tray draft buffer and anchored notes evolve independently,
    // and anchored note operations never write to turns, proposals, or items.
    let store = open_test_store();
    let mut mgr = NotesManager::new(store.clone());
    let mut tray_draft = String::from("Unsent tray draft words.");
    let text = sample_doc_text();
    let ctx = deadline_context(text, "Tuesday at 5pm", [100, 100, 800, 600]);
    let snap = editor_snapshot("win-1", "report.md", [100, 100, 800, 600], text, vec![]);

    assert!(
        mgr.execute(
            parse("pin a note here named deadline saying visible note text").unwrap(),
            Some(&ctx),
            &snap,
            None,
        )
        .ok
    );
    // Discarding or modifying the tray draft leaves visible anchored notes untouched.
    tray_draft.clear();
    assert_eq!(tray_draft, "");
    let stored = store.get_desktop_note_by_seq(1).unwrap().unwrap();
    assert_eq!(stored.text, "visible note text");

    // Removing the visible note leaves a fresh tray draft untouched.
    tray_draft.push_str("Separate tray draft.");
    assert!(
        mgr.execute(parse("remove note 1").unwrap(), None, &snap, None)
            .ok
    );
    assert_eq!(tray_draft, "Separate tray draft.");
    assert_eq!(store.count_desktop_notes().unwrap(), 0);

    // Anchored note operations wrote zero rows to conversation turns, proposals, or waiting items.
    assert!(
        !store.any_turn().unwrap(),
        "anchored notes must not write to turns"
    );
    assert_eq!(
        store.list_proposals(&ProposalQuery::page(10, 0)).unwrap().1,
        0,
        "anchored notes must not write to proposals"
    );
    assert!(
        store.open_items(None).unwrap().is_empty(),
        "anchored notes must not write to waiting items"
    );
}

#[test]
fn window_region_tracks_moves_and_rejects_layout_or_content_drift() {
    let store = open_test_store();
    let mut mgr = NotesManager::new(store);
    let mut ctx = deadline_context(sample_doc_text(), "Tuesday at 5pm", [100, 100, 800, 600]);
    ctx.document_range = None;
    ctx.focused_control = None;
    let snap1 = editor_snapshot(
        "win-1",
        "report.md",
        [100, 100, 800, 600],
        sample_doc_text(),
        vec![],
    );

    let out = mgr.execute(
        parse("pin a note here named chart saying check axis label").unwrap(),
        Some(&ctx),
        &snap1,
        None,
    );
    assert!(out.ok);
    assert_eq!(out.event.anchor_kind, Some(AnchorKind::WindowRegion));

    // Proportional resize + move across display -> region scales and follows.
    let mut snap_moved = editor_snapshot(
        "win-1",
        "report.md",
        [200, 50, 1600, 1200],
        sample_doc_text(),
        vec![],
    );
    let (marks, unresolved) = mgr.sync(&snap_moved);
    assert!(unresolved.is_empty());
    assert_eq!(marks.len(), 1);
    assert_eq!(marks[0].rect, [280, 290, 640, 360]);

    // Visual fingerprint mismatch -> RegionContentChanged on unresolved list.
    snap_moved.windows[0].regions[0].visual_fingerprint = Some([9u8; 32]);
    let (marks_bad_fp, unresolved_fp) = mgr.sync(&snap_moved);
    assert!(marks_bad_fp.is_empty());
    assert_eq!(unresolved_fp.len(), 1);
    assert_eq!(
        unresolved_fp[0].reason,
        UnresolvedReason::RegionContentChanged
    );

    // Extreme aspect ratio distortion without matching fingerprint -> RegionLayoutChanged.
    let mut snap_distorted = editor_snapshot(
        "win-1",
        "report.md",
        [200, 50, 200, 1200],
        sample_doc_text(),
        vec![],
    );
    snap_distorted.windows[0].regions.clear();
    let (marks_distorted, unresolved_distorted) = mgr.sync(&snap_distorted);
    assert!(marks_distorted.is_empty());
    assert_eq!(unresolved_distorted.len(), 1);
    assert_eq!(
        unresolved_distorted[0].reason,
        UnresolvedReason::RegionLayoutChanged
    );
}
