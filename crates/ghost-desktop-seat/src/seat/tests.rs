use super::*;

#[test]
fn spoken_seat_operations() {
    let cases: &[(&str, Option<Task>)] = &[
        (
            "tile this to the left half",
            Some(Task::Window(Placement::Left)),
        ),
        (
            "Tile this to the left half.",
            Some(Task::Window(Placement::Left)),
        ),
        (
            "move this to the other monitor",
            Some(Task::Window(Placement::OtherMonitor)),
        ),
        (
            "tile this to the left half of the screen",
            Some(Task::Window(Placement::Left)),
        ),
        (
            "move this window to the right side",
            Some(Task::Window(Placement::Right)),
        ),
        (
            "snap it to the top left corner",
            Some(Task::Window(Placement::TopLeft)),
        ),
        ("maximize this", Some(Task::Window(Placement::Full))),
        ("move this to the kitchen", None),
        ("move the meeting to friday", None),
        (
            "find all the comments that mention ghost",
            Some(Task::Find("ghost".into())),
        ),
        ("find ghost", Some(Task::Find("ghost".into()))),
        (
            "find all the messages mentioning release notes",
            Some(Task::Find("release notes".into())),
        ),
        (
            "open the calculator",
            Some(Task::Launch("calculator".into())),
        ),
        (
            "Open the Calculator app.",
            Some(Task::Launch("calculator".into())),
        ),
        ("launch files", Some(Task::Launch("files".into()))),
        ("click save draft", None),
        ("Send it.", Some(Task::Send)),
        ("open the sidebar", Some(Task::Click("sidebar".into()))),
        (
            "switch to the thread about release notes",
            Some(Task::Click("release notes".into())),
        ),
        ("open", None),
    ];
    for (said, expected) in cases {
        assert_eq!(&parse(said), expected, "said {said:?}");
    }
}

#[test]
fn literal_keeps_text_and_turns_only_a_final_spoken_mark_into_its_character() {
    for (said, expected) in [
        (
            "I'm trying this by voice smiley face",
            Some("I'm trying this by voice 🙂"),
        ),
        (
            "I'm trying this by voice, smiley face.",
            Some("I'm trying this by voice 🙂"),
        ),
        (
            "I'm trying this by voice 🙂",
            Some("I'm trying this by voice 🙂"),
        ),
        ("the smiley face icon", Some("the smiley face icon")),
        ("line one\nline two", None),
        ("", None),
    ] {
        assert_eq!(
            literal(said).map(|t| t.0.to_string()).as_deref(),
            expected,
            "said {said:?}"
        );
    }
    assert_eq!(
        format!("{:?}", literal("private words").unwrap()),
        "TypedText(13 bytes)"
    );
}

fn window<'a>(id: u64, app_id: &'a str, title: &'a str, x: i32) -> Candidate<'a> {
    Candidate {
        id,
        app_id,
        title,
        bounds: [x, 40, 380, 500],
    }
}

#[test]
fn a_destination_is_split_off_the_end_of_typed_text() {
    for (text, expected) in [
        (
            "a launch note in the typeflea draft.",
            Some(("a launch note", "typeflea draft")),
        ),
        ("hello in the terminal", Some(("hello", "terminal"))),
        (
            "see you there into the one on the left",
            Some(("see you there", "one on the left")),
        ),
        ("in the draft", None),
        ("nothing to split here", None),
        (
            "meet me in the kitchen at noon tomorrow after the long meeting",
            None,
        ),
        (
            "hello in the document on the left",
            Some(("hello", "document on the left")),
        ),
    ] {
        let got = split_destination(text);
        assert_eq!(
            got.as_ref().map(|(a, b)| (a.as_str(), b.as_str())),
            expected,
            "{text:?}"
        );
    }
}

#[test]
fn literal_dictation_never_carries_a_destination() {
    let text = TypedText("meet me in the kitchen".into());
    for (heard, into) in [
        ("Write this: meet me in the kitchen", None),
        ("Write meet me in the kitchen", Some("kitchen")),
    ] {
        let Request::Type(sent, got) = typed_request(&text, heard) else {
            panic!("{heard}");
        };
        assert_eq!(sent.0, text.0, "the whole text goes to the worker: {heard}");
        assert_eq!(got.as_deref(), into, "{heard}");
    }
}

#[test]
fn destinations_resolve_to_one_window_or_none() {
    let gmail = window(1, "chromium", "Inbox - Gmail", 0);
    let typefully = window(2, "chromium", "Typefully - Drafts", 400);
    let foot = window(3, "foot", "~/projects", 800);
    let all = [gmail, typefully, foot];
    for (phrase, expected) in [
        ("typeflea draft", Resolved::Window(2)),
        ("Typefully draft", Resolved::Window(2)),
        ("gmail reply", Resolved::Window(1)),
        ("terminal", Resolved::Window(3)),
        ("one on the left", Resolved::Window(1)),
        ("one on the right", Resolved::Window(3)),
        ("notion draft", Resolved::Missing { named: true }),
        ("kitchen", Resolved::Missing { named: false }),
    ] {
        assert_eq!(resolve(phrase, &all), expected, "{phrase:?}");
    }
}

#[test]
fn identical_windows_are_never_guessed_between() {
    let a = window(1, "drafts", "Draft", 0);
    let b = window(2, "drafts", "Draft", 400);
    assert_eq!(resolve("drafts draft", &[a, b]), Resolved::Several(2));
    let a = window(1, "drafts", "Draft", 0);
    let b = window(2, "drafts", "Draft", 0);
    assert_eq!(resolve("one on the left", &[a, b]), Resolved::Several(2));
}

#[test]
fn refusal_reasons_use_the_persons_words() {
    for (reason, line) in [
        (
            Reason::NoWindow("typeflea draft".into()),
            "I don't see typeflea draft open, so I didn't type anything.",
        ),
        (
            Reason::Protected,
            "That's a password field. I won't type into it.",
        ),
    ] {
        assert_eq!(reason.spoken(), line);
    }
}
