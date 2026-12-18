use super::*;
use ghost_desktop_core::{decision::Selection, targets::Candidate};

const NOW: Stamp = Stamp {
    epoch: 7,
    at: Duration::from_secs(1),
};

fn button(number: u64, name: &str) -> Choice {
    Choice {
        number,
        labels: Default::default(),
        target: Candidate {
            object: number.to_string(),
            modal: None,
            name: name.into(),
            role: "button".into(),
            verbs: ["click".into()].into(),
            visible: true,
            enabled: true,
            label_for: None,
        },
    }
}

fn evidence(text: &str, source: Source) -> Label {
    Label {
        text: text.into(),
        source,
        observed: NOW,
    }
}

#[test]
fn labels_need_one_complete_current_owner() {
    let choices = [button(1, ""), button(2, "")];
    for (second, line, repeated, expected) in [
        (100, [5, 4, 80, 15], false, Source::Optical),
        (100, [95, 4, 10, 15], false, Source::Uncertain),
        (60, [5, 4, 80, 15], false, Source::Uncertain),
        (100, [5, 4, 80, 15], true, Source::Uncertain),
        (120, [95, 4, 10, 15], false, Source::Uncertain),
    ] {
        let mut map = Map::new(
            NOW,
            &choices,
            &[(1, [0, 0, 100, 30]), (2, [second, 0, 100, 30])],
        )
        .unwrap();
        let boxes = [[0, 0, 100, 30], [second as u32, 0, 100, 30]];
        for _ in 0..=usize::from(repeated) {
            map.attach(&boxes, line, evidence("click Send", Source::Optical));
        }
        assert_eq!(
            map.controls(NOW).unwrap()[0].labels[0].source,
            expected,
            "{second} {line:?} repeated={repeated}"
        );
        assert!(map.preview(NOW, "click Send").is_empty());
        assert!(Selection::new(&choices, "Send").choices.is_empty());
    }
    assert!(Map::new(NOW, &choices, &[(1, [0, 0, 100, 30])]).is_none());
}

#[test]
fn stale_or_inferred_evidence_has_no_action_path() {
    let choices = [button(1, "")];
    let mut map = Map::new(NOW, &choices, &[(1, [0, 0, 32, 32])]).unwrap();
    let rect = [0, 0, 32, 32];
    let mut old = evidence("Delete", Source::Inference);
    old.observed.epoch -= 1;
    map.attach(&[rect], rect, old);
    assert!(map.controls(NOW).unwrap()[0].labels.is_empty());
    map.attach(&[rect], rect, evidence("Search", Source::Inference));
    assert_eq!(map.speak(NOW, 1).unwrap(), "The button may mean Search.");
    for (epoch, ms) in [(7, 999), (7, 1000), (7, 1750), (8, 1100)] {
        let now = Stamp {
            epoch,
            at: Duration::from_millis(ms),
        };
        assert_eq!(map.speak(now, 1).is_some(), ms == 1000, "{epoch} {ms}");
        assert!(map.preview(now, "Search").is_empty());
        assert!(Selection::new(&choices, "Search").choices.is_empty());
    }
}

#[test]
fn prepared_aliases_preserve_duplicates_and_relation_sources() {
    let mut choices = [button(1, "Save"), button(2, "")];
    choices[1].labels.insert("Save".into());
    let mut map = Map::new(
        NOW,
        &choices,
        &[(1, [0, 0, 100, 40]), (2, [100, 0, 100, 40])],
    )
    .unwrap();
    map.attach(
        &[[0, 0, 100, 40], [100, 0, 100, 40]],
        [110, 10, 50, 20],
        evidence("Send", Source::Optical),
    );
    assert_eq!(map.preview(NOW, "SAVE!"), [1, 2]);
    assert_eq!(map.speak(NOW, 1).unwrap(), "button, named Save.");
    assert_eq!(map.speak(NOW, 2).unwrap(), "button, labelled Save.");
    assert!(map.preview(Stamp { epoch: 8, ..NOW }, "Save").is_empty());
}

#[test]
fn damage_is_a_hint_and_never_becomes_a_name() {
    let choices = [button(1, ""), button(2, "")];
    let boxes = [[0, 0, 100, 40], [100, 0, 100, 40]];
    let mut map = Map::new(
        NOW,
        &choices,
        &[(1, [0, 0, 100, 40]), (2, [100, 0, 100, 40])],
    )
    .unwrap();
    map.mark_damage(&boxes, [100, 0, 2, 1]);
    let controls = map.controls(NOW).unwrap();
    assert!(!controls[0].intersects_damage);
    assert!(controls[1].intersects_damage);
    assert!(controls[1].labels.is_empty());
    map.attach(&boxes, [110, 5, 60, 24], evidence("Save", Source::Optical));
    assert_eq!(
        map.speak(NOW, 2).unwrap(),
        "Printed text in the button appears to read Save."
    );
    assert!(map.preview(NOW, "Save").is_empty());
}

#[test]
fn partial_speech_can_only_prefetch_one_current_object() {
    let choices = [button(1, "Save draft"), button(2, "Save copy")];
    let map = Map::new(
        NOW,
        &choices,
        &[(1, [0, 0, 100, 40]), (2, [100, 0, 100, 40])],
    )
    .unwrap();
    for (partial, expected) in [
        ("S", None),
        ("save", None),
        ("Save d", Some(1)),
        ("save co", Some(2)),
        ("Send", None),
    ] {
        assert_eq!(map.speculate(NOW, partial), expected, "{partial}");
        assert!(map.preview(NOW, partial).is_empty(), "{partial}");
        assert!(
            map.speculate(Stamp { epoch: 9, ..NOW }, partial).is_none(),
            "{partial}"
        );
    }
}
