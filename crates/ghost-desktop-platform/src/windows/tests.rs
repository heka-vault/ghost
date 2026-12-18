use super::*;
use serde_json::json;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

type Calls = Arc<Mutex<Vec<String>>>;

struct Fake {
    views: Mutex<VecDeque<Snapshot>>,
    accepted: Option<bool>,
    calls: Calls,
}

#[async_trait]
impl Shell for Fake {
    async fn read(&self) -> Option<Snapshot> {
        self.views.lock().unwrap().pop_front()
    }

    async fn request(&self, revision: &str, request: &Request<'_>) -> Option<bool> {
        assert!(!revision.is_empty());
        self.calls.lock().unwrap().push(match request {
            Request::Focus(place) => format!("focus {}", place.handle),
            Request::Open(id) => format!("open {id}"),
            Request::Move(i) => format!("move {i}"),
            Request::Tile(_, _) => "tile".into(),
        });
        self.accepted
    }
}

fn fake(views: Vec<Snapshot>, accepted: Option<bool>) -> (Navigator, Calls) {
    let calls = Calls::default();
    let shell = Fake {
        views: Mutex::new(views.into()),
        accepted,
        calls: calls.clone(),
    };
    (
        Navigator {
            shell: Box::new(shell),
            view: None,
            history: Vec::new(),
        },
        calls,
    )
}

fn view(focused: &str, generation: u64) -> Snapshot {
    let places = ["a", "b"].map(|id| {
        json!({
            "handle": id, "target": id, "app_id": "editor.desktop", "workspace": 0,
            "focused": id == focused, "dialog": false
        })
    });
    serde_json::from_value(json!({
        "version": 1, "session": "one", "revision": generation.to_string(),
        "workspace": 0, "workspace_generation": 0, "display_generation": 0,
        "focus_generation": generation, "windows": places,
        "focus": {"handle": focused, "frame": [1,2,640,480], "monitor": 0,
            "fullscreen": false, "showing": true},
        "work_area": [-1023,30,1023,738],
        "monitors": [{"frame": [-1023,0,1023,768], "scale": 1.5},
            {"frame": [0,0,1280,720], "scale": 1.0}]
    }))
    .unwrap()
}

#[tokio::test(start_paused = true)]
async fn identical_windows_use_handles_and_back_returns_to_the_live_dialog() {
    let mut b = view("b", 2);
    b.windows[0].dialog = true;
    b.windows[0].target = Some("dialog".into());
    let mut dialog = view("a", 3);
    dialog.windows[0].dialog = true;
    dialog.windows[0].target = Some("dialog".into());
    dialog.focus.as_mut().unwrap().handle = "dialog".into();
    let (mut nav, calls) = fake(vec![view("a", 1), view("a", 1), b, dialog], Some(true));
    nav.observe().await.unwrap();
    assert_eq!(
        nav.perform(Command::Open("editor.desktop".into()))
            .await
            .unwrap_err(),
        Failure::Ambiguous
    );
    nav.perform(Command::Other).await.unwrap();
    assert_eq!(nav.previous().unwrap().target.as_deref(), Some("dialog"));
    let back = nav.perform(Command::Back).await.unwrap();
    assert_eq!(back.focus.as_ref().unwrap().handle, "dialog");
    assert!(nav.previous().is_none());
    assert_eq!(
        nav.perform(Command::Tile(Side::Left)).await.unwrap_err(),
        Failure::Refused
    );
    assert_eq!(*calls.lock().unwrap(), ["focus b", "focus a"]);
}

#[tokio::test]
async fn missing_helper_and_session_or_version_changes_retire_history() {
    for fault in ["missing", "session", "version"] {
        let mut views = vec![view("a", 1), view("b", 2)];
        if fault != "missing" {
            let mut changed = view("b", 2);
            if fault == "session" {
                changed.session = "two".into();
            } else {
                changed.version = 2;
            }
            views.push(changed);
        }
        let (mut nav, _) = fake(views, None);
        nav.observe().await.unwrap();
        nav.observe().await.unwrap();
        assert!(nav.previous().is_some(), "{fault}");
        assert_eq!(nav.observe().await.is_ok(), fault == "session", "{fault}");
        assert!(nav.previous().is_none(), "{fault}");
    }
}

#[tokio::test(start_paused = true)]
async fn refusal_and_unverified_activation_offer_recovery_without_replay() {
    for (accepted, expected) in [
        (Some(false), Failure::Refused),
        (Some(true), Failure::Uncertain),
        (None, Failure::Uncertain),
    ] {
        let (mut nav, calls) = fake(vec![view("a", 1), view("a", 1)], accepted);
        nav.observe().await.unwrap();
        let error = nav.perform(Command::Focus("b".into())).await.unwrap_err();
        assert_eq!(error, expected, "{accepted:?}");
        assert!(error.spoken().contains("Ask"), "{accepted:?}");
        assert_eq!(*calls.lock().unwrap(), ["focus b"], "{accepted:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn open_waits_for_a_new_focused_window_with_the_requested_desktop_id() {
    let mut opened = view("b", 2);
    opened.windows[1].handle = "new".into();
    opened.windows[1].target = Some("new".into());
    opened.windows[1].app_id = Some("test.desktop".into());
    opened.focus.as_mut().unwrap().handle = "new".into();
    let (mut nav, calls) = fake(vec![view("a", 1), view("b", 2), opened], Some(true));
    nav.observe().await.unwrap();
    for id in ["/tmp/test.desktop", "test.desktop; bad", "sh -c command"] {
        assert_eq!(
            nav.perform(Command::Open(id.into())).await.unwrap_err(),
            Failure::Refused,
            "{id}"
        );
    }
    let after = nav
        .perform(Command::Open("test.desktop".into()))
        .await
        .unwrap();
    assert_eq!(after.current().unwrap().handle, "new");
    assert_eq!(*calls.lock().unwrap(), ["open test.desktop"]);
}

#[tokio::test(start_paused = true)]
async fn layout_needs_the_exact_frame_and_original_output_generation() {
    let mut tiled = view("a", 1);
    tiled.focus.as_mut().unwrap().frame = Some([-512, 30, 512, 738]);
    let mut replaced = view("a", 1);
    replaced.display_generation += 1;
    replaced.focus.as_mut().unwrap().monitor = Some(1);
    let (mut nav, calls) = fake(
        vec![view("a", 1), view("a", 1), tiled, replaced],
        Some(true),
    );
    nav.observe().await.unwrap();
    let after = nav.perform(Command::Tile(Side::Right)).await.unwrap();
    assert_eq!(
        after.focus.as_ref().unwrap().frame,
        Some([-512, 30, 512, 738])
    );
    assert_eq!(
        nav.perform(Command::Move(2)).await.unwrap_err(),
        Failure::Changed
    );
    assert_eq!(
        nav.perform(Command::Move(1)).await.unwrap_err(),
        Failure::Uncertain
    );
    assert_eq!(*calls.lock().unwrap(), ["tile", "move 1"]);
}
