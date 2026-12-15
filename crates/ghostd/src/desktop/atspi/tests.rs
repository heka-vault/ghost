use std::collections::HashMap;

use async_trait::async_trait;

use super::{state::*, *};

fn node(path: &str) -> Node {
    Node {
        bus: ":1.7".into(),
        path: path.into(),
    }
}

#[derive(Default)]
struct Desktop {
    kids: HashMap<String, Vec<Node>>,
    states: HashMap<String, States>,
}

impl Desktop {
    fn add(&mut self, parent: &str, path: &str, bits: &[u32]) {
        self.kids.entry(parent.into()).or_default().push(node(path));
        self.set(path, bits);
    }

    fn set(&mut self, path: &str, bits: &[u32]) {
        self.states.insert(
            path.into(),
            States(States::of(&[VISIBLE, SHOWING, SENSITIVE]).0 | States::of(bits).0),
        );
    }

    fn editor() -> Self {
        let mut desk = Self::default();
        desk.add(ROOT, "/app", &[]);
        desk.add("/app", "/editor", &[ACTIVE]);
        desk.add("/editor", "/save", &[FOCUSED]);
        desk.add("/editor", "/status", &[]);
        desk
    }

    async fn scan(&self) -> Result<Scope, Failure> {
        tree::scan(self, &Identity::Desktop, Budget::default()).await
    }
}

#[async_trait]
impl Tree for Desktop {
    async fn children(&self, node: &Node) -> Option<Vec<Node>> {
        Some(self.kids.get(&node.path).cloned().unwrap_or_default())
    }
    async fn states(&self, node: &Node) -> Option<States> {
        self.states.get(&node.path).copied()
    }
    async fn interfaces(&self, _: &Node) -> Option<Vec<String>> {
        unreachable!("determine scope before reading controls")
    }
}

#[tokio::test]
async fn no_partial_or_ambiguous_foreground() {
    for (change, failure) in [
        ("inactive", Failure::NoWindow),
        ("two windows", Failure::NoWindow),
        ("no focus", Failure::NoFocus),
        ("two focused", Failure::NoFocus),
        ("disappeared", Failure::Changed),
        ("cycle", Failure::Changed),
        ("other application", Failure::Changed),
        ("blocked parent", Failure::Modal),
        ("too many nodes", Failure::Limit),
        ("too many children", Failure::Limit),
    ] {
        let mut desk = Desktop::editor();
        let mut budget = Budget::default();
        match change {
            "inactive" => desk.set("/editor", &[]),
            "two windows" => desk.add("/app", "/other", &[ACTIVE]),
            "no focus" => desk.set("/save", &[]),
            "two focused" => desk.set("/status", &[FOCUSED]),
            "disappeared" => {
                desk.states.remove("/save");
            }
            "cycle" => desk.add("/status", "/editor", &[ACTIVE]),
            "other application" => desk.kids.get_mut("/editor").unwrap()[0].bus = ":1.8".into(),
            "blocked parent" => desk.add("/app", "/dialog", &[MODAL]),
            "too many nodes" => budget.nodes = 2,
            "too many children" => budget.children = 1,
            _ => unreachable!(),
        }
        assert_eq!(
            tree::scan(&desk, &Identity::Desktop, budget).await.err(),
            Some(failure),
            "{change}"
        );
    }
}

#[tokio::test]
async fn only_the_dialog_owns_choices_even_if_the_editor_has_a_save_button() {
    for parent in ["/app", "/editor"] {
        let mut desk = Desktop::editor();
        if parent == "/app" {
            desk.set("/editor", &[]);
        }
        desk.add(parent, "/dialog", &[ACTIVE, MODAL]);
        desk.add("/dialog", "/dialog/save", &[FOCUSED]);
        let scope = desk.scan().await.unwrap();
        assert_eq!(scope.modal, Some(node("/dialog")), "{parent}");
        assert_eq!(scope.focus, Some(node("/dialog/save")), "{parent}");
        let paths: Vec<_> = scope.entries.iter().map(|e| e.node.path.as_str()).collect();
        assert_eq!(paths, ["/dialog", "/dialog/save"], "{parent}");
    }
}

#[tokio::test]
async fn hidden_and_virtual_descendants_cannot_supply_focus() {
    for state in [
        States::of(&[VISIBLE]),
        States::of(&[SHOWING]),
        States::of(&[VISIBLE, SHOWING, MANAGES_DESCENDANTS]),
        States::of(&[VISIBLE, SHOWING, DEFUNCT]),
    ] {
        let mut desk = Desktop::editor();
        desk.set("/save", &[]);
        desk.states.insert("/status".into(), state);
        desk.add("/status", "/hidden", &[FOCUSED]);
        assert_eq!(desk.scan().await.err(), Some(Failure::NoFocus), "{state:?}");
    }
}

#[tokio::test]
async fn only_the_explicit_test_app_may_lack_active_and_focused() {
    let mut desk = Desktop::editor();
    desk.set("/editor", &[]);
    desk.set("/save", &[]);
    assert_eq!(desk.scan().await.err(), Some(Failure::NoWindow));
    for (bus, allowed) in [(":1.7", true), (":1.8", false)] {
        let result = tree::scan(&desk, &Identity::Fixture(bus.into()), Budget::default()).await;
        assert_eq!(result.is_ok(), allowed, "{bus}");
    }
}

async fn snapshot() -> Snapshot {
    let scope = Desktop::editor().scan().await.unwrap();
    let candidates = scope
        .entries
        .iter()
        .zip([("frame", "Draft"), ("button", "Save"), ("label", "Waiting")])
        .map(|(e, (role, name))| Candidate {
            object: id(&e.node),
            role: role.into(),
            name: name.into(),
            enabled: true,
            visible: true,
            label_for: None,
            modal: None,
            verbs: Default::default(),
        })
        .collect();
    Snapshot {
        scope,
        candidates,
        epoch: 1,
    }
}

#[tokio::test]
async fn a_return_to_the_same_focus_after_an_event_still_retires_the_target() {
    let old = snapshot().await;
    let mut new = snapshot().await;
    assert!(old.same_context(&new));
    new.scope.focus = Some(node("/other"));
    assert!(!old.same_context(&new));
    new.scope.focus = old.scope.focus.clone();
    new.epoch += 2;
    assert!(!old.same_context(&new));
}

#[tokio::test]
async fn ack_and_unrelated_changes_are_not_the_requested_effect() {
    let old = snapshot().await;
    let target = &old.candidates[1];
    let mut after = snapshot().await;
    let expected = ("Waiting".to_owned(), "Saved".to_owned());
    assert!(!old.effect(&after, target, None));
    after.candidates[2].name = "Saved".into();
    assert!(!old.effect(&after, target, None));
    assert!(old.effect(&after, target, Some(&expected)));
    after.candidates[2].object = "another label".into();
    assert!(!old.effect(&after, target, Some(&expected)));
    after.scope.entries[1].states = States::of(&[CHECKED]);
    assert!(old.effect(&after, target, None));
    after.scope.window.bus = ":1.8".into();
    assert!(!old.effect(&after, target, None));
}
