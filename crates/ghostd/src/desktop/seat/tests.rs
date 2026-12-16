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
