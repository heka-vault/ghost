use super::*;

const TURN: Context = Context {
    session: 1,
    turn: 3,
    mode: Mode::Desktop,
    epoch: 2,
    revision: 4,
};
const DRAFT: Control<'static> = Control {
    id: 1,
    role: "button",
    labels: &["Review draft"],
    bounds: [10, 20, 30, 40],
    activatable: true,
    observer: Observer::Receipt(3),
};
const GRAPH: Control<'static> = Control {
    id: 2,
    labels: &["Review graph"],
    bounds: [50, 20, 30, 40],
    ..DRAFT
};

#[test]
fn strict_deadlines_and_supersession() {
    for (question, limit) in [
        (Question::Endpoint, 35),
        (Question::Targets, 25),
        (Question::Repair, 40),
        (Question::Resolver, 5),
    ] {
        let job = Job::new(TURN, 100, 400, question);
        for (now, ok) in [
            (99, false),
            (99 + limit, true),
            (100 + limit, false),
            (101 + limit, false),
        ] {
            assert_eq!(job.accepts(TURN, now, false), ok, "{question:?} {now}");
        }
        assert!(!job.accepts(TURN, 101, true), "{question:?}");
        assert!(
            !Job::new(TURN, 399, 400, question).accepts(TURN, 400, false),
            "{question:?}"
        );
        for changed in [
            Context {
                revision: 5,
                ..TURN
            },
            Context { epoch: 4, ..TURN },
            Context { turn: 4, ..TURN },
            Context { session: 2, ..TURN },
            Context {
                mode: Mode::Literal,
                ..TURN
            },
        ] {
            assert!(!job.accepts(changed, 101, false), "{changed:?}");
        }
    }
}

#[test]
fn only_stable_closed_commands_shorten_silence() {
    let scan = Scan {
        at: 0,
        controls: &[DRAFT, GRAPH],
    };
    for (words, expected) in [
        ("click Review draft", End::Done),
        ("show choices", End::Done),
        ("click Save", End::Unknown),
        ("click Save as", End::Continuing),
        ("click Save, no, Save as", End::Continuing),
        ("click Save don't", End::Continuing),
        ("click Review draft,", End::Continuing),
        ("click", End::Continuing),
        ("write this click Save", End::Unknown),
    ] {
        assert_eq!(
            endpoint(Mode::Desktop, 30, words, words, &scan, 30),
            expected,
            "{words}"
        );
        assert_eq!(
            endpoint(Mode::Desktop, 30, "", words, &scan, 30).timer_ms(),
            200,
            "{words}"
        );
        assert_eq!(
            endpoint(Mode::Desktop, 35, words, words, &scan, 35),
            End::Unknown,
            "{words}"
        );
    }
}

#[test]
fn repairs_never_reuse_the_abandoned_slot() {
    assert_eq!(
        replacement_for_offer("click Save, no, Save as").as_deref(),
        Some("save as")
    );
    assert_eq!(replacement_for_offer("click Save, no"), None);
    let scan = Scan {
        at: 0,
        controls: &[DRAFT, GRAPH],
    };
    for (words, kind) in [
        (
            "click Review draft, no, Review graph",
            Repair::ReplaceTarget,
        ),
        ("click Review draft, no", Repair::Ambiguous),
        ("click Review draft, cancel", Repair::Cancel),
        ("click No changes", Repair::Ambiguous),
        ("click “no”", Repair::Ambiguous),
        ("click Review draft no graph no draft", Repair::Ambiguous),
    ] {
        assert_eq!(repair(words), kind, "{words}");
        assert!(
            prepare(TURN, 0, "click review", &scan, 60)
                .confirm(TURN, 0, words, &scan)
                .is_none(),
            "{words}"
        );
    }
}

#[test]
fn a_hint_has_no_dispatch_or_mode_authority() {
    let scan = Scan {
        at: 0,
        controls: &[DRAFT, GRAPH],
    };
    for mode in [Mode::Desktop, Mode::Literal, Mode::Other] {
        let ctx = Context { mode, ..TURN };
        let hints = prepare(ctx, 0, "click review", &scan, 60);
        assert_eq!(
            hints.hints().len(),
            if mode == Mode::Desktop { 2 } else { 0 },
            "{mode:?}"
        );
        assert_eq!(hints.context.mode, mode);
        assert!(
            hints
                .confirm(ctx, 0, "write this click Review draft", &scan)
                .is_none()
        );
        assert!(
            prepare(TURN, 0, "click review", &scan, 60)
                .confirm(ctx, 0, "", &scan)
                .is_none()
        );
        if mode != Mode::Desktop {
            assert!(
                prepare(ctx, 0, "click review", &scan, 60)
                    .confirm(ctx, 0, "click review draft", &scan)
                    .is_none()
            );
            assert_eq!(endpoint(mode, 30, "help", "help", &scan, 30), End::Unknown);
        }
    }
}

#[test]
fn require_fresh_unique_unchanged_evidence() {
    let scan = Scan {
        at: 10,
        controls: &[DRAFT, GRAPH],
    };
    let warm = || prepare(TURN, 11, "click revue draft", &scan, 60);
    for (case, controls) in [
        ("duplicate", [DRAFT, Control { id: 3, ..DRAFT }]),
        (
            "swap",
            [
                Control {
                    bounds: GRAPH.bounds,
                    ..DRAFT
                },
                Control {
                    bounds: DRAFT.bounds,
                    ..GRAPH
                },
            ],
        ),
        (
            "observer",
            [
                Control {
                    observer: Observer::Checked(false),
                    ..DRAFT
                },
                GRAPH,
            ],
        ),
        (
            "disabled",
            [
                Control {
                    activatable: false,
                    ..DRAFT
                },
                GRAPH,
            ],
        ),
        (
            "role",
            [
                Control {
                    role: "text",
                    ..DRAFT
                },
                GRAPH,
            ],
        ),
        ("invalid id", [DRAFT, Control { id: 1, ..GRAPH }]),
    ] {
        assert!(
            warm()
                .confirm(
                    TURN,
                    12,
                    "click review draft",
                    &Scan {
                        at: 12,
                        controls: &controls
                    }
                )
                .is_none(),
            "{case}"
        );
    }
    for (at, now, ok) in [
        (10, 12, false),
        (12, 12, true),
        (759, 759, true),
        (760, 760, false),
    ] {
        assert_eq!(
            warm()
                .confirm(
                    TURN,
                    now,
                    "click review draft",
                    &Scan {
                        at,
                        controls: scan.controls
                    }
                )
                .is_some(),
            ok,
            "{at} {now}"
        );
    }
}

#[test]
fn routing_preserves_duplicates_and_budget() {
    for (mode, kind, expected) in [
        (Mode::Literal, Repair::KeepFirst, Route::Abstain),
        (Mode::Desktop, Repair::ReplaceTarget, Route::Menu),
        (Mode::Desktop, Repair::Cancel, Route::Abstain),
    ] {
        assert_eq!(
            route(mode, kind, 1, Quality::Reliable, 50, 70),
            expected,
            "{mode:?} {kind:?}"
        );
    }
    for (count, quality, margin, left, expected) in [
        (1, Quality::Reliable, 0, 1, Route::Exact),
        (2, Quality::Reliable, 90, 70, Route::Menu),
        (0, Quality::Reliable, 15, 20, Route::LocalChooser),
        (0, Quality::Reliable, 15, 19, Route::Menu),
        (1, Quality::Weak, 80, 40, Route::Menu),
        (0, Quality::Missing, 0, 50, Route::Abstain),
        (1, Quality::Reliable, 0, 0, Route::Abstain),
    ] {
        assert_eq!(
            route(
                Mode::Desktop,
                Repair::KeepFirst,
                count,
                quality,
                margin,
                left
            ),
            expected,
            "{count} {quality:?} {margin} {left}"
        );
    }
}
