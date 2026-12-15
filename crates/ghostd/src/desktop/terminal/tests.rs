use super::*;

const PROMPT: State = State::Prompt(Prompt {
    enrollment: 1,
    generation: 2,
});

struct Fake {
    state: State,
    writes: usize,
    delivery: Delivery,
}

impl Shell for Fake {
    fn state(&mut self) -> State {
        self.state
    }

    fn apply(&mut self, expected: State, _: Mutation<'_>, _: &dyn Fn() -> bool) -> Delivery {
        assert!(expected == self.state);
        self.writes += 1;
        self.delivery
    }

    fn last_output(&mut self) -> Option<String> {
        Some("run it\x1b\n".into())
    }
}

#[test]
fn parse_keeps_payload_and_separates_run() {
    for (input, expected) in [
        (
            "Type command printf 'AbC?'",
            Some(Command::Draft("printf 'AbC?'".into())),
        ),
        ("type command run it", Some(Command::Draft("run it".into()))),
        (
            "type command echo hi\n",
            Some(Command::Draft("echo hi\n".into())),
        ),
        ("Run it!", Some(Command::Run)),
        ("run it again", None),
        ("read the last output", Some(Command::LastOutput)),
        ("clear the line", Some(Command::Clear)),
        ("interrupt terminal", Some(Command::Interrupt)),
        ("what is running", Some(Command::Running)),
        ("spell command", Some(Command::Spell)),
        ("read command exactly", Some(Command::ReadBack)),
    ] {
        assert_eq!(parse(input), expected, "{input:?}");
    }
}

#[test]
fn invalid_drafts_never_write_or_replace_the_previous_draft() {
    let mut session = Session::default();
    let mut shell = Fake {
        state: PROMPT,
        writes: 0,
        delivery: Delivery::Observed,
    };
    let stage = |session: &mut Session, shell: &mut Fake, line: &str| {
        session.handle(Some(shell), Command::Draft(line.into()), &|| false)
    };
    assert_eq!(
        stage(&mut session, &mut shell, "echo Safe"),
        Outcome::Drafted
    );
    for line in [
        "echo\nnext",
        "echo\rnext",
        "echo\u{85}next",
        "echo\u{2028}next",
        "\x1b[201~",
        "echo\t",
        "  ",
    ] {
        assert_eq!(
            stage(&mut session, &mut shell, line),
            Outcome::SingleLineOnly,
            "{line:?}"
        );
    }
    assert_eq!(shell.writes, 1);
    assert_eq!(
        session.handle(None, Command::ReadBack, &|| false),
        Outcome::Text("echo Safe".into())
    );
}

#[test]
fn changed_prompt_and_foreground_block_run() {
    for state in [
        State::Prompt(Prompt {
            enrollment: 1,
            generation: 3,
        }),
        State::Prompt(Prompt {
            enrollment: 2,
            generation: 2,
        }),
        State::Foreground {
            enrollment: 1,
            group: 3,
        },
        State::Unknown,
    ] {
        let mut session = Session::default();
        let mut shell = Fake {
            state: PROMPT,
            writes: 0,
            delivery: Delivery::Observed,
        };
        assert_eq!(
            session.handle(Some(&mut shell), Command::Draft("echo ok".into()), &|| {
                false
            }),
            Outcome::Drafted
        );
        shell.state = state;
        assert_eq!(
            session.handle(Some(&mut shell), Command::Run, &|| false),
            Outcome::Changed
        );
        assert_eq!(shell.writes, 1);
    }
}

#[test]
fn cancelled_or_uncertain_delivery_cannot_repeat() {
    let mut session = Session::default();
    let mut shell = Fake {
        state: PROMPT,
        writes: 0,
        delivery: Delivery::Observed,
    };
    assert_eq!(
        session.handle(
            Some(&mut shell),
            Command::Draft("echo Safe".into()),
            &|| true
        ),
        Outcome::Cancelled
    );
    assert_eq!(shell.writes, 0);
    assert_eq!(
        session.handle(
            Some(&mut shell),
            Command::Draft("echo Safe".into()),
            &|| false
        ),
        Outcome::Drafted
    );
    shell.delivery = Delivery::Uncertain;
    for attempt in 0..2 {
        assert_eq!(
            session.handle(Some(&mut shell), Command::Run, &|| false),
            Outcome::Uncertain,
            "attempt {attempt}"
        );
    }
    assert_eq!(shell.writes, 2);
    assert_eq!(
        session.handle(None, Command::ReadBack, &|| false),
        Outcome::Text("echo Safe".into())
    );
    assert_eq!(
        session.handle(Some(&mut shell), Command::LastOutput, &|| false),
        Outcome::Text("run it\n".into())
    );
}
