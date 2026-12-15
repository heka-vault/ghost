// Copied beside effort.rs by effort-replay.py for a standalone build.
mod effort;

use effort::{Command, Cues, Input, View, choices, handles, resume};

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let [_, case, speech, mode, revision, evidence] = args.as_slice() else {
        panic!("expected case, speech, mode, revision and evidence");
    };
    let bindings = Cues {
        read: true,
        windows: true,
        choices: true,
        ..Cues::default()
    };
    let (address, core) = speech
        .strip_prefix("ghost ")
        .map_or((false, speech.as_str()), |s| (true, s));
    let input = match evidence.as_str() {
        "literal" => Input::Literal,
        "room" => Input::Unverified,
        _ if address => Input::FinalAddressedCommand,
        _ => Input::Unverified,
    };
    let parsed = effort::parse(core, input, (*mode == "on").then_some(bindings), bindings);
    let items: Vec<_> = (1..=7)
        .map(|id| choices::Candidate {
            id,
            number: id,
            pane: None,
            row: None,
            side: Some(if id == 7 {
                choices::Side::Right
            } else {
                choices::Side::Left
            }),
            role: Some(choices::Role::Button),
            relevance: id as u8,
        })
        .collect();
    let view = if revision == "changed" {
        View(2)
    } else {
        View(1)
    };
    let result = match (case.as_str(), parsed) {
        ("cue", Some(Command::EnableCues)) => "on",
        ("cue", Some(Command::Cue(effort::Cue::Read))) => "read",
        ("cue", Some(Command::Cue(effort::Cue::Windows))) => "windows",
        ("cue", Some(Command::Cue(effort::Cue::Choices))) => "choices",
        ("cue", _) if evidence != "command" => "ignored",
        ("cue", _) => match core {
            "read text" | "read the text" => "read",
            "list windows" | "which windows are open" => "windows",
            "show choices" => "choices",
            _ => "ignored",
        },
        ("other", _) if core == "highlight number two" && revision == "current" => "preview two",
        ("other", _) if core == "show choices again" => "refresh",
        ("other", command) => {
            match choices::other(
                command,
                View(1),
                view,
                revision != "consumed",
                &items[..2],
                Some(1),
            ) {
                choices::Other::Highlight(2) => "preview two",
                choices::Other::Refresh => "refresh",
                _ => "ignored",
            }
        }
        ("split", Some(Command::SplitAnswer(answer))) => {
            let question = choices::question(View(1), &items, |_| Some(1)).unwrap();
            if question.resolve(view, answer) == Some(&[7]) {
                "preview seven"
            } else {
                "ignored"
            }
        }
        ("split", _) if core == "highlight number seven" => "preview seven",
        ("list", Some(Command::All)) if choices::shortlist(&items, true).is_none() => "all seven",
        ("list", _) if core == "show every choice" => "all seven",
        ("list", _) if core == "show numbered choices" => "first page",
        ("list", _) if core == "next choices" => "preview seven",
        ("list", _) if core == "show choices" => {
            if choices::shortlist(&items, false)
                .is_some_and(|list| list.slots.contains(&7) && list.omitted == 2)
            {
                "preview seven"
            } else {
                "ignored"
            }
        }
        ("handle", Some(Command::Handle(word))) => {
            let handles = handles::assign(View(1), &[1, 2], None, |a, b| {
                a == handles::Handle::Flint && b == handles::Handle::Maple
            })
            .unwrap();
            if handles.resolve(view, word) == Some(2) {
                "preview two"
            } else {
                "ignored"
            }
        }
        ("handle", _) if core == "highlight number two" => "preview two",
        ("resume", _)
            if parsed == Some(Command::Resume)
                || core == "switch to the previous window"
                || core == "show my interrupted places" =>
        {
            let stack = [resume::Bookmark {
                location: resume::Location {
                    app: 1,
                    place: resume::Place::Document(2),
                },
                revision: 1,
            }];
            match resume::decide(&stack, false, |_| resume::Live::Verified(view.0)) {
                resume::Resume::Navigate(_) => "resumed",
                resume::Resume::Choose(_) => "choose revision",
                resume::Resume::None => "ignored",
            }
        }
        _ => "ignored",
    };
    println!("{result}");
}
