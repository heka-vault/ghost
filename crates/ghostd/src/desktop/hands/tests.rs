use super::*;
use crate::desktop::perception::Word;

fn line(words: &[(&str, [u32; 4])]) -> Line {
    Line {
        words: words
            .iter()
            .map(|&(text, rect)| Word {
                text: text.into(),
                rect,
                confidence: 90.0,
            })
            .collect(),
        rect: [0; 4],
        confidence: 90.0,
    }
}

#[test]
fn a_label_matches_whole_consecutive_words_only() {
    let screen = [
        line(&[
            ("Save", [10, 10, 40, 20]),
            ("draft", [55, 10, 45, 20]),
            ("Send", [200, 10, 40, 20]),
        ]),
        line(&[("Review", [10, 50, 60, 20]), ("draft.", [75, 50, 45, 20])]),
        line(&[("Saved", [10, 90, 50, 20])]),
    ];
    for (label, expected) in [
        ("Save draft", vec![[10, 10, 90, 20]]),
        ("save DRAFT", vec![[10, 10, 90, 20]]),
        ("Send", vec![[200, 10, 40, 20]]),
        ("draft", vec![[55, 10, 45, 20], [75, 50, 45, 20]]),
        ("Save", vec![[10, 10, 40, 20]]),
        ("Sav", vec![]),
        ("draft Send", vec![[55, 10, 185, 20]]),
        ("Save Send", vec![]),
        ("", vec![]),
        ("...", vec![]),
    ] {
        assert_eq!(find(&screen, label), expected, "{label:?}");
    }
}

#[test]
fn the_caret_is_placed_only_at_one_clear_word_edge() {
    // "Note: hello" with "Note:" at 10..60 and "hello" at 72..122.
    let row = [line(&[
        ("Note:", [10, 5, 50, 20]),
        ("hello", [72, 5, 50, 20]),
    ])];
    for (caret, expected) in [
        (10, Some(0)),
        (8, Some(0)),
        (60, Some(5)),
        (72, Some(6)),
        (122, Some(11)),
        (125, Some(11)),
        (35, None),  // inside a word
        (66, None),  // in the gap, at no edge
        (140, None), // past the last word: trailing spaces are unknown
        (0, None),   // far before the first word
    ] {
        assert_eq!(
            read_row(&row, caret).map(|(_, at)| at),
            expected,
            "caret at {caret}"
        );
    }
    assert_eq!(read_row(&row, 122).unwrap().0, "Note: hello");
    // Two edges in reach of the caret disagree: no answer.
    let tight = [line(&[("a", [10, 5, 10, 20]), ("b", [24, 5, 10, 20])])];
    assert_eq!(read_row(&tight, 22), None);
    assert_eq!(read_row(&[], 10), None, "no words is never an empty field");
}

#[test]
fn only_a_declared_plain_public_field_takes_screen_typing() {
    for (purpose, hints, plain) in [
        (Some(0), Some(0), true),
        (Some(6), Some(1), true),      // email, spellcheck
        (Some(8), Some(0), false),     // password
        (Some(9), Some(0), false),     // PIN
        (Some(10), Some(0), false),    // terminal
        (Some(0), Some(2048), false),  // private
        (Some(0), Some(4096), false),  // hidden text
        (Some(0), Some(16384), false), // multiline
        (None, Some(0), false),
        (Some(0), None, false),
    ] {
        assert_eq!(
            TextInput { purpose, hints }.plain(),
            plain,
            "{purpose:?} {hints:?}"
        );
    }
}

#[test]
fn spoken_click_results_never_repeat_more_than_the_label() {
    let long = "x".repeat(200);
    for seen in [
        Seen::Clicked { changed: true },
        Seen::Clicked { changed: false },
        Seen::NotFound,
        Seen::Ambiguous(3),
        Seen::Unavailable,
        Seen::Changed,
        Seen::Duplicate,
        Seen::Uncertain,
    ] {
        let line = seen.spoken(&long);
        assert!(line.len() < 160, "{seen:?}: {line}");
    }
}

#[tokio::test]
async fn without_a_grant_nothing_is_sent_and_stop_still_answers() {
    let (_slot, live) = slot();
    let mut hands = Hands::new(live);
    assert!(!hands.ready());
    assert_eq!(
        hands
            .pointer(1, pointer::Command::Click(pointer::Button::Left))
            .await,
        Err(Failure::Unavailable)
    );
    assert_eq!(
        hands.pointer(1, pointer::Command::Grid).await,
        Err(Failure::Duplicate),
        "a consumed id stays consumed"
    );
    assert!(matches!(
        hands.pointer(2, pointer::Command::Cancel).await,
        Ok(Event::Outcome(Outcome::Released))
    ));
    assert_eq!(
        hands.edit(edit::Command::Insert("hello".into())).await,
        EditOutcome::Blocked
    );
}
