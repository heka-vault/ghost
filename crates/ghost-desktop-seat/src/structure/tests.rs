use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use async_trait::async_trait;

use super::bind::{self, Facts, Frame, Kind};
use super::read::{self, Budget, Bus, state::*};
use ghost_desktop_platform::focus::{Node, States};

fn facts(focused: bool) -> Facts {
    Facts {
        pid: 42,
        bounds: [100, 50, 700, 520],
        alt: [None; 2],
        focused,
        output: [0, 0, 1600, 1200],
        scale_milli: 1000,
    }
}

#[test]
fn the_frame_is_the_one_with_the_windows_size_and_focus() {
    let f = |index, w, active| Frame {
        index,
        size: [w, 520],
        active,
        showing: true,
    };
    let hidden = Frame {
        showing: false,
        ..f(0, 700, true)
    };
    for (case, frames, focused, want) in [
        (
            "one frame of that size",
            vec![f(0, 700, true)],
            true,
            Some(0),
        ),
        (
            "toolkit omits active",
            vec![f(0, 700, false)],
            true,
            Some(0),
        ),
        ("within two pixels", vec![f(0, 701, true)], true, Some(0)),
        ("another size", vec![f(0, 640, true)], true, None),
        (
            "two same size, one active",
            vec![f(0, 700, false), f(1, 700, true)],
            true,
            Some(1),
        ),
        (
            "two same size, both active",
            vec![f(0, 700, true), f(1, 700, true)],
            true,
            None,
        ),
        (
            "two same size, none active",
            vec![f(0, 700, false), f(1, 700, false)],
            true,
            None,
        ),
        (
            "unfocused window, the active frame is another",
            vec![f(0, 700, true), f(1, 700, false)],
            false,
            Some(1),
        ),
        (
            "unfocused window, only an active frame",
            vec![f(0, 700, true)],
            false,
            None,
        ),
        ("hidden frame", vec![hidden], true, None),
    ] {
        assert_eq!(
            bind::frame(&frames, &facts(focused)),
            want,
            "{case}: {frames:?}"
        );
    }
}

#[test]
fn a_node_is_kept_only_inside_its_window() {
    for (rect, want) in [
        ([0, 0, 700, 520], true),
        ([10, 46, 300, 40], true),
        ([-2, -2, 702, 522], true),
        ([0, 0, 0, 20], false),
        ([600, 10, 200, 20], false),
        ([10, -40, 100, 20], false),
        ([-900, -900, 10, 10], false),
    ] {
        assert_eq!(bind::inside(rect, &facts(true)), want, "{rect:?}");
    }
}

#[test]
fn a_node_maps_to_its_outputs_buffer_pixels_at_either_scale() {
    let second = Facts {
        bounds: [900, 40, 700, 520],
        output: [800, 0, 800, 600],
        scale_milli: 2000,
        ..facts(true)
    };
    for (case, f, rect, want) in [
        (
            "1x",
            facts(true),
            [10, 46, 300, 40],
            Some([110, 96, 300, 40]),
        ),
        ("2x", second, [10, 46, 300, 40], Some([220, 172, 600, 80])),
        (
            "clipped to the window",
            facts(true),
            [600, 500, 200, 40],
            Some([700, 550, 100, 20]),
        ),
        ("outside", facts(true), [800, 0, 20, 20], None),
    ] {
        assert_eq!(bind::to_output(rect, &f), want, "{case}: {rect:?}");
    }
}

#[test]
fn a_name_is_never_printed() {
    let n = bind::Name::bounded(&"x".repeat(500));
    assert_eq!(n.as_str().chars().count(), bind::Name::MOST);
    assert_eq!(format!("{n:?}"), "Name(120 chars)");
}

/// A tree written out: per path, children, states, role, extents, name.
#[derive(Default)]
struct Fake {
    pid: u32,
    kids: HashMap<String, Vec<String>>,
    states: HashMap<String, States>,
    roles: HashMap<String, String>,
    rects: HashMap<String, [i32; 4]>,
    names: HashMap<String, String>,
    names_read: Mutex<Vec<String>>,
    delay: Option<Duration>,
    collection: bool,
}

fn n(path: &str) -> Node {
    Node {
        bus: ":1.7".into(),
        path: path.into(),
    }
}

impl Fake {
    fn node(mut self, parent: &str, path: &str, role: &str, bits: &[u32], rect: [i32; 4]) -> Self {
        self.kids
            .entry(parent.into())
            .or_default()
            .push(path.into());
        self.states.insert(path.into(), States::of(bits));
        self.roles.insert(path.into(), role.into());
        self.rects.insert(path.into(), rect);
        self.names.insert(path.into(), format!("name of {path}"));
        self
    }

    /// An editor window: a text area holding a paragraph, two buttons with
    /// the same label in different parents, a password field, a row, a
    /// hidden button and one outside the window.
    fn editor() -> Self {
        let s = &[SHOWING, VISIBLE_, SENSITIVE][..];
        Fake {
            pid: 42,
            ..Fake::default()
        }
        .node(
            "app",
            "/frame",
            "frame",
            &[SHOWING, ACTIVE],
            [0, 0, 700, 520],
        )
        .node(
            "/frame",
            "/text",
            "text",
            &[SHOWING, SENSITIVE, EDITABLE, MULTI_LINE, FOCUSED],
            [0, 46, 700, 474],
        )
        .node(
            "/text",
            "/para",
            "paragraph",
            &[SHOWING, EDITABLE],
            [4, 50, 600, 20],
        )
        .node("/frame", "/bar", "tool bar", s, [0, 0, 700, 46])
        .node("/bar", "/save", "push button", s, [600, 6, 80, 34])
        .node("/frame", "/dialog", "dialog", s, [100, 100, 300, 200])
        .node("/dialog", "/save2", "push button", s, [300, 250, 80, 34])
        .node(
            "/dialog",
            "/pw",
            "password text",
            &[SHOWING, SENSITIVE, EDITABLE],
            [120, 150, 200, 30],
        )
        .node("/frame", "/row", "list item", s, [0, 300, 200, 24])
        .node(
            "/frame",
            "/hidden",
            "push button",
            &[SENSITIVE],
            [10, 10, 10, 10],
        )
        .node("/frame", "/far", "push button", s, [900, 10, 40, 20])
    }
}

const VISIBLE_: u32 = 30;

#[async_trait]
impl Bus for Fake {
    async fn apps(&self) -> Option<Vec<Node>> {
        Some(vec![n("app")])
    }
    async fn pid(&self, _: &Node) -> Option<u32> {
        Some(self.pid)
    }
    async fn children(&self, node: &Node) -> Option<Vec<Node>> {
        if let Some(d) = self.delay {
            tokio::time::sleep(d).await;
        }
        Some(
            self.kids
                .get(&node.path)
                .map(|k| k.iter().map(|p| n(p)).collect())
                .unwrap_or_default(),
        )
    }
    async fn states(&self, node: &Node) -> Option<States> {
        self.states.get(&node.path).copied()
    }
    async fn role(&self, node: &Node) -> Option<String> {
        self.roles.get(&node.path).cloned()
    }
    async fn extents(&self, node: &Node) -> Option<[i32; 4]> {
        self.rects.get(&node.path).copied()
    }
    async fn name(&self, node: &Node) -> Option<String> {
        self.names_read.lock().unwrap().push(node.path.clone());
        self.names.get(&node.path).cloned()
    }
    async fn interfaces(&self, _: &Node) -> Option<Vec<String>> {
        Some(if self.collection {
            vec!["org.a11y.atspi.Collection".into()]
        } else {
            Vec::new()
        })
    }
    /// The Collection search over this tree: every descendant with the
    /// EDITABLE state, or with the role "document web".
    async fn matches(&self, node: &Node, states: &[i32], roles: &[i32]) -> Option<Vec<Node>> {
        let mut out = Vec::new();
        let mut stack = vec![node.path.clone()];
        while let Some(p) = stack.pop() {
            for k in self.kids.get(&p).into_iter().flatten() {
                let editable = self.states.get(k).is_some_and(|s| s.has(EDITABLE));
                let doc = self.roles.get(k).is_some_and(|r| r == "document web");
                let roles_set = roles.iter().any(|r| *r != 0);
                if (roles_set && doc) || (!roles_set && !states.is_empty() && editable) {
                    out.push(n(k));
                }
                stack.push(k.clone());
            }
        }
        Some(out)
    }
}

async fn read(fake: &Fake, f: &Facts) -> Option<super::Structure> {
    read::window(fake, f, Budget::default()).await
}

#[tokio::test]
async fn a_window_reads_only_when_the_tree_agrees_with_the_compositor() {
    let s = read(&Fake::editor(), &facts(true)).await.expect("agrees");
    let kinds: Vec<(&str, Kind)> = s.items.iter().map(|i| (i.role.as_str(), i.kind)).collect();
    assert_eq!(
        kinds,
        vec![
            ("text", Kind::Editable { multi_line: true }),
            ("list item", Kind::Row),
            ("push button", Kind::Control),
            ("push button", Kind::Control),
            ("password text", Kind::Protected),
        ],
        "outermost editable only; hidden and outside nodes left out"
    );
    assert!(s.dialog);
    assert_eq!(s.dropped, 1, "the button outside the window");
    let parents: Vec<&str> = s
        .items
        .iter()
        .filter(|i| i.kind == Kind::Control)
        .map(|i| i.parent.as_str())
        .collect();
    assert_eq!(
        parents,
        ["tool bar", "dialog"],
        "same label, told apart by parent"
    );

    for (case, fake, f) in [
        (
            "another process",
            Fake {
                pid: 7,
                ..Fake::editor()
            },
            facts(true),
        ),
        (
            "another size",
            Fake::editor(),
            Facts {
                bounds: [0, 0, 640, 480],
                ..facts(true)
            },
        ),
        (
            "the window is not focused but the frame is active",
            Fake::editor(),
            facts(false),
        ),
    ] {
        assert_eq!(read(&fake, &f).await, None, "{case}");
    }
}

#[tokio::test]
async fn a_password_fields_name_is_never_read() {
    let fake = Fake::editor();
    read(&fake, &facts(true)).await.expect("agrees");
    let asked = fake.names_read.lock().unwrap().clone();
    assert!(!asked.contains(&"/pw".to_string()), "{asked:?}");
    assert!(asked.contains(&"/save".to_string()), "{asked:?}");
}

#[tokio::test]
async fn editable_areas_are_layout_bounds_largest_first_and_never_a_password() {
    let fake = Fake::editor().node(
        "/frame",
        "/search",
        "entry",
        &[SHOWING, SENSITIVE, EDITABLE],
        [10, 8, 200, 28],
    );
    let s = read(&fake, &facts(true)).await.expect("agrees");
    let areas = bind::editable_areas(&s);
    let bounds: Vec<[i32; 4]> = areas.iter().map(|a| a.bounds).collect();
    assert_eq!(bounds, vec![[100, 96, 700, 474], [110, 58, 200, 28]]);
    assert_eq!(areas[1].label.as_str(), "name of /search");
}

#[tokio::test]
async fn a_frame_measured_inside_its_shadow_binds_to_the_model_bounds() {
    // GTK 4: the surface carries a 25 px shadow; the tree's frame and its
    // coordinates are the window geometry the model reports.
    let f = Facts {
        bounds: [75, 25, 750, 570],
        alt: [None, Some([100, 50, 700, 520])],
        ..facts(true)
    };
    let s = read(&Fake::editor(), &f)
        .await
        .expect("binds to the model bounds");
    assert_eq!(s.bound.map(|b| b.bounds), Some([100, 50, 700, 520]));
    assert_eq!(bind::editable_areas(&s)[0].bounds, [100, 96, 700, 474]);
    let neither = Facts {
        alt: [Some([0, 0, 640, 480]), None],
        ..f
    };
    assert_eq!(read(&Fake::editor(), &neither).await, None);
}

#[tokio::test]
async fn a_page_is_read_at_the_scale_its_own_bounds_show() {
    // Chromium on a 2x output: the page and everything in it in device pixels.
    let s = &[SHOWING, VISIBLE_, SENSITIVE][..];
    let at = |milli| Facts {
        scale_milli: milli,
        ..facts(true)
    };
    let fake = || {
        Fake::editor()
            .node("/frame", "/doc", "document web", s, [0, 80, 1400, 880])
            .node(
                "/doc",
                "/reply",
                "entry",
                &[SHOWING, SENSITIVE, EDITABLE],
                [40, 400, 600, 120],
            )
    };
    for (case, milli, want) in [
        ("2x output: divided by two", 2000, Some([20, 200, 300, 60])),
        ("1.5x: does not fit once divided", 1500, None),
        ("1x output: outside, nothing kept", 1000, None),
    ] {
        let got = read(&fake(), &at(milli))
            .await
            .expect("the window still agrees");
        let reply = got
            .items
            .iter()
            .find(|i| i.parent == "document web")
            .map(|i| i.rect);
        assert_eq!(reply, want, "{case}");
    }
    let inside = Fake::editor()
        .node("/frame", "/doc", "document web", s, [0, 80, 700, 440])
        .node(
            "/doc",
            "/reply",
            "entry",
            &[SHOWING, SENSITIVE, EDITABLE],
            [20, 200, 300, 60],
        );
    let got = read(&inside, &facts(true)).await.expect("agrees");
    assert!(got.items.iter().any(|i| i.rect == [20, 200, 300, 60]));
}

#[tokio::test]
async fn the_node_budget_ends_a_read_with_nothing() {
    let fake = Fake::editor();
    let small = Budget {
        nodes: 3,
        ..Budget::default()
    };
    assert_eq!(read::window(&fake, &facts(true), small).await, None);
}

#[tokio::test(start_paused = true)]
async fn a_late_read_is_dropped() {
    let fake = Fake {
        delay: Some(Duration::from_millis(60)),
        ..Fake::editor()
    };
    let late = tokio::time::timeout(super::DEADLINE, read(&fake, &facts(true))).await;
    assert!(
        late.is_err(),
        "three levels at 60 ms each outlast the deadline"
    );
    let fast = tokio::time::timeout(super::DEADLINE, read(&Fake::editor(), &facts(true))).await;
    assert!(matches!(fast, Ok(Some(_))));
}

#[test]
fn off_means_no_source() {
    // The switch is read from the worker's environment; nothing in this
    // test binary sets it, so the worker never connects or asks.
    assert!(std::env::var(super::SWITCH).as_deref() != Ok("on"));
    assert!(super::shared().is_none());
}

#[tokio::test(start_paused = true)]
async fn a_structural_answer_is_taken_only_within_the_grace() {
    use super::{Area, Found, GRACE, Name, Pending};
    let area = || Found {
        areas: vec![Area {
            bounds: [1, 2, 3, 4],
            label: Name::default(),
        }],
        pressed: Vec::new(),
    };
    let after = |d: Duration| {
        let a = area();
        Pending::Reading(tokio::spawn(async move {
            tokio::time::sleep(d).await;
            Some(a)
        }))
    };
    for (case, pending, want) in [
        ("kept", Pending::Ready(area()), 1),
        ("arrives inside the grace", after(GRACE / 2), 1),
        ("arrives after the grace", after(GRACE * 2), 0),
        (
            "a read that disagreed",
            Pending::Reading(tokio::spawn(async { None })),
            0,
        ),
    ] {
        let started = tokio::time::Instant::now();
        assert_eq!(pending.within_grace().await.areas.len(), want, "{case}");
        assert!(
            started.elapsed() <= GRACE,
            "{case}: never waits past the grace"
        );
    }
}

#[tokio::test]
async fn the_one_call_search_finds_what_the_walk_finds() {
    let s = &[SHOWING, VISIBLE_, SENSITIVE][..];
    let page = |milli| {
        let fake = Fake {
            collection: true,
            ..Fake::editor()
        }
        .node("/frame", "/doc", "document web", s, [0, 80, 1400, 880])
        .node(
            "/doc",
            "/reply",
            "entry",
            &[SHOWING, SENSITIVE, EDITABLE],
            [40, 400, 600, 120],
        )
        .node(
            "/reply",
            "/line",
            "paragraph",
            &[SHOWING, EDITABLE],
            [44, 404, 300, 20],
        );
        (
            fake,
            Facts {
                scale_milli: milli,
                ..facts(true)
            },
        )
    };
    for (case, milli, want) in [
        (
            "2x: the page divided by two, the paragraph inside dropped",
            2000,
            vec![[0, 46, 700, 474], [20, 200, 300, 60]],
        ),
        (
            "1x: the page outside, nothing from it",
            1000,
            vec![[0, 46, 700, 474]],
        ),
    ] {
        let (fake, f) = page(milli);
        let got = read::editables(&fake, &f, Budget::default())
            .await
            .expect("agrees");
        let mut rects: Vec<[i32; 4]> = got
            .items
            .iter()
            .filter(|i| matches!(i.kind, Kind::Editable { .. }))
            .map(|i| i.rect)
            .collect();
        rects.sort();
        assert_eq!(rects, want, "{case}");
        assert!(
            !fake.names_read.lock().unwrap().contains(&"/pw".to_string()),
            "{case}: never a password field's name"
        );
    }
}

#[test]
fn a_pixel_candidate_the_tree_calls_a_button_is_vetoed() {
    let send = [500, 400, 200, 40];
    let body = [20, 100, 680, 280];
    for (case, candidate, pressed, editable, want) in [
        (
            "a full-width Send button taken for a text area",
            [500, 400, 200, 40],
            vec![send],
            vec![body],
            true,
        ),
        (
            "mostly on the button",
            [520, 405, 200, 40],
            vec![send],
            vec![body],
            true,
        ),
        (
            "the text area itself",
            [20, 100, 680, 280],
            vec![send],
            vec![body],
            false,
        ),
        (
            "a button over an editable area",
            [500, 400, 200, 40],
            vec![send],
            vec![[480, 380, 260, 80]],
            false,
        ),
        (
            "only touching the button",
            [400, 380, 200, 40],
            vec![send],
            vec![],
            false,
        ),
        (
            "the tree said nothing",
            [500, 400, 200, 40],
            vec![],
            vec![],
            false,
        ),
    ] {
        assert_eq!(
            bind::vetoed(candidate, &pressed, &editable),
            want,
            "{case}: {candidate:?}"
        );
    }
}
