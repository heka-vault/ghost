//! Pure tests: no session, no accessibility bus, no OCR engine, simulated time.

use std::sync::Arc;

use super::map::{
    ACTIONABLE_NS, Arrival, Expect, Map, Mark, POINTER_NS, Pointer, PointerReading, Seen,
    TextCoverage, TextIn, Verdict, Why, Words,
};
use super::replay::{self, Img, World, button, desk, layout, menu, render};
use super::shapes::{self, Kind};
use super::tiles::{self, Grid, TILE};

const MS: i64 = 1_000_000;

fn arrival(world: &World, screen: usize, sequence: u64, at_ms: i64) -> Arrival<Img> {
    let s = &world.screens[screen];
    Arrival {
        node: s.node,
        mark: Mark {
            generation: s.generation,
            sequence,
            pts: at_ms * MS,
        },
        layout: layout(s),
        image: Arc::new(render(world, screen).img),
        damage: None,
        gap: false,
    }
}

fn mark(world: &World, screen: usize, sequence: u64, at_ms: i64) -> Option<Mark> {
    Some(Mark {
        generation: world.screens[screen].generation,
        sequence,
        pts: at_ms * MS,
    })
}

/// A map fed one frame of the desk's first monitor, and the ticket of the
/// control whose label is `label`.
fn fed(world: &World, label: &str) -> (Map<Img>, super::map::Ticket) {
    let mut map = Map::default();
    map.consume(arrival(world, 0, 1, 0), &|| false).unwrap();
    let r = render(world, 0);
    let b = r.buttons.iter().find(|b| b.label == label).expect(label);
    let snap = map.snapshot(41, mark(world, 0, 1, 0), 0).unwrap();
    let c = snap
        .candidates
        .iter()
        .find(|c| c.rect == b.px)
        .unwrap_or_else(|| panic!("no candidate for {label} at {:?}", b.px));
    (map, c.ticket)
}

#[test]
fn tiles_cover_partial_edges_and_hints_never_skip_a_tile() {
    let grid = Grid::new(150, 70);
    assert_eq!((grid.cols, grid.rows, grid.tiles()), (3, 2, 6));
    for (rect, want) in [
        ([0, 0, 1, 1], vec![0]),
        ([63, 63, 2, 2], vec![0, 1, 3, 4]),
        ([140, 65, 10, 5], vec![5]),
        ([0, 0, 150, 70], vec![0, 1, 2, 3, 4, 5]),
        ([10, 10, 0, 0], vec![]),
    ] {
        assert_eq!(grid.covering(rect).collect::<Vec<_>>(), want, "{rect:?}");
    }
    assert_eq!(grid.rect(5), [128, 64, 22, 6]);
    let old = vec![0u8; 150 * 70 * 4];
    let mut new = old.clone();
    new[(66 * 150 + 149) * 4] = 9;
    for hint in [vec![], vec![[0, 0, 10, 10]], vec![[128, 64, 22, 6]]] {
        let d = tiles::diff(&grid, &old, &new, &hint);
        assert_eq!(d.changed.iter().collect::<Vec<_>>(), [5], "hint {hint:?}");
        let named = hint.iter().any(|&r| grid.covering(r).any(|t| t == 5));
        assert_eq!(d.outside_hint, usize::from(!named), "hint {hint:?}");
    }
    assert_ne!(
        tiles::digest(&old, 150, [0, 0, 10, 10]),
        tiles::digest(&old, 150, [0, 0, 10, 11])
    );
}

#[test]
fn a_box_with_a_line_inside_is_a_control_and_loose_glyphs_form_lines() {
    let world = desk();
    let r = render(&world, 0);
    let [w, h] = [r.img.width, r.img.height];
    let bg = shapes::background(&r.img.px, w, h);
    let found = shapes::detect(&r.img.px, w, h, [0, 0, w, h], bg).unwrap();
    for b in &r.buttons {
        let s = found
            .iter()
            .find(|s| s.rect == b.px)
            .unwrap_or_else(|| panic!("{} at {:?} not found", b.label, b.px));
        assert_eq!(s.kind, Kind::Control, "{}", b.label);
        let label = s
            .label
            .unwrap_or_else(|| panic!("{} has no label", b.label));
        assert!(tiles::contains(b.px, label), "{}: {label:?}", b.label);
    }
    for caption in ["Inbox has three new messages", "Draft saved at noon"] {
        let t = r.texts.iter().find(|t| t.text == caption).unwrap();
        assert!(
            found.iter().any(|s| s.kind == Kind::Text && s.rect == t.px),
            "{caption} at {:?}",
            t.px
        );
    }
    // A component crossing an area's edge asks for a strictly larger area
    // instead of a fragment, and a few steps reach the whole control.
    let b = r.buttons[0].px;
    let mut area = [b[0], b[1], b[2] / 2, b[3]];
    let mut steps = 0;
    let shapes = loop {
        match shapes::detect(&r.img.px, w, h, area, bg) {
            Ok(shapes) => break shapes,
            Err(bigger) => {
                assert!(
                    tiles::contains(bigger, area) && bigger != area,
                    "{area:?} -> {bigger:?}"
                );
                area = bigger;
                steps += 1;
                assert!(steps <= 8, "did not converge from half of {b:?}");
            }
        }
    };
    assert!(
        shapes
            .iter()
            .any(|s| s.kind == Kind::Control && s.rect == b),
        "{steps} steps"
    );
}

#[test]
fn every_way_a_seen_control_stops_being_usable() {
    type Case = (&'static str, Box<dyn Fn(&mut World)>, i64, Verdict);
    let cases: Vec<Case> = vec![
        (
            "nothing changed, fresh",
            Box::new(|_| {}),
            30,
            Verdict::Current {
                rect: [0; 4],
                age_ns: 0,
            },
        ),
        (
            "still screen past the limit",
            Box::new(|_| {}),
            125,
            Verdict::Refresh(Why::Quiet),
        ),
        (
            "menu covers it",
            Box::new(|w| {
                w.menus
                    .push(menu(0, [200, 50], &["Copy", "Paste", "Delete", "Rename"]))
            }),
            30,
            Verdict::Refuse(Why::Gone),
        ),
        (
            "it moved",
            Box::new(|w| w.buttons[1].at[0] += 30),
            30,
            Verdict::Refuse(Why::Gone),
        ),
        (
            "a look-alike appeared elsewhere",
            Box::new(|w| w.buttons.push(button(9, 0, [600, 300], "Send"))),
            30,
            Verdict::Refuse(Why::Duplicates),
        ),
        (
            "its neighbour changed",
            Box::new(|w| w.buttons[0].label = "Review drafts".into()),
            30,
            Verdict::Refresh(Why::Context),
        ),
        (
            "scale changed on its monitor",
            Box::new(|w| {
                w.screens[0].scale = 2;
                w.screens[0].generation += 1;
            }),
            30,
            Verdict::Refuse(Why::Epoch),
        ),
    ];
    for (name, change, at_ms, want) in cases {
        let mut world = desk();
        // Put Send next to Review draft so the label change is a neighbour.
        world.buttons[1].at = [220, 40];
        let (mut map, ticket) = fed(&world, "Send");
        change(&mut world);
        for (i, s) in world.screens.iter().enumerate() {
            map.consume(
                Arrival {
                    node: s.node,
                    ..arrival(&world, i, 2, 20)
                },
                &|| false,
            )
            .unwrap();
        }
        let got = map.still(&ticket, mark(&world, 0, 2, 20), at_ms * MS);
        match (want, got) {
            (Verdict::Current { .. }, Verdict::Current { rect, .. }) => {
                assert_eq!(rect, ticket_rect(&world, "Send"), "{name}")
            }
            _ => assert_eq!(got, want, "{name}"),
        }
    }
}

fn ticket_rect(world: &World, label: &str) -> [u32; 4] {
    render(world, 0)
        .buttons
        .iter()
        .find(|b| b.label == label)
        .unwrap()
        .px
}

#[test]
fn behind_closed_and_renewal_only_by_a_genuinely_fresh_frame() {
    let world = desk();
    let (mut map, ticket) = fed(&world, "Send");
    // Capture holds a newer buffer the map has not consumed.
    assert_eq!(
        map.still(&ticket, mark(&world, 0, 2, 10), 10 * MS),
        Verdict::Refresh(Why::Behind)
    );
    assert_eq!(
        map.still(&ticket, None, 10 * MS),
        Verdict::Refuse(Why::Closed)
    );
    // Re-offering the consumed frame renews nothing.
    map.consume(arrival(&world, 0, 1, 0), &|| false).unwrap();
    assert_eq!(
        map.still(&ticket, mark(&world, 0, 1, 0), 120 * MS),
        Verdict::Refresh(Why::Quiet)
    );
    // Cursor metadata never renews content.
    map.pointer(Pointer {
        node: 41,
        generation: 1,
        position: Some([5, 5]),
        pts: 119 * MS,
    });
    assert_eq!(
        map.still(&ticket, mark(&world, 0, 1, 0), 120 * MS),
        Verdict::Refresh(Why::Quiet)
    );
    // A fresh buffer with identical pixels does.
    map.consume(arrival(&world, 0, 2, 115), &|| false).unwrap();
    assert!(
        map.still(&ticket, mark(&world, 0, 2, 115), 120 * MS)
            .current()
    );
    // Work for a frame that was superseded mid-way is never published.
    let mut moved = world.clone();
    moved.buttons[1].at[1] += 100;
    assert!(map.consume(arrival(&moved, 0, 3, 130), &|| true).is_none());
    assert_eq!(map.consumed(41).unwrap().sequence, 2);
    map.clear(None);
    assert_eq!(
        map.still(&ticket, mark(&world, 0, 2, 115), 120 * MS),
        Verdict::Refuse(Why::Closed)
    );
}

#[test]
fn pointer_comes_from_metadata_only() {
    let world = desk();
    let (mut map, _) = fed(&world, "Send");
    assert_eq!(map.read_pointer(41, 0), PointerReading::Unknown);
    for (position, pts_ms, now_ms, want) in [
        (
            Some([10, 20]),
            5,
            10,
            PointerReading::Fresh {
                position: [10, 20],
                age_ns: 5 * MS,
            },
        ),
        (
            Some([10, 20]),
            5,
            5 + POINTER_NS / MS + 1,
            PointerReading::Stale {
                age_ns: POINTER_NS + MS,
            },
        ),
        (None, 70, 80, PointerReading::Elsewhere),
    ] {
        map.pointer(Pointer {
            node: 41,
            generation: 1,
            position,
            pts: pts_ms * MS,
        });
        assert_eq!(
            map.read_pointer(41, now_ms * MS),
            want,
            "{position:?} at {now_ms}"
        );
    }
    // Another generation's cursor is ignored.
    map.pointer(Pointer {
        node: 41,
        generation: 7,
        position: Some([1, 1]),
        pts: 90 * MS,
    });
    assert_eq!(map.read_pointer(41, 91 * MS), PointerReading::Elsewhere);
}

#[test]
fn late_ocr_keeps_only_lines_whose_pixels_did_not_change() {
    let mut world = desk();
    let mut map: Map<Img> = Map::default();
    map.consume(arrival(&world, 0, 1, 0), &|| false).unwrap();
    let made = map.consumed(41).unwrap();
    let r = render(&world, 0);
    let lines = || {
        r.texts
            .iter()
            .map(|t| TextIn {
                rect: t.px,
                words: Words(t.text.clone()),
                confidence: 91.0,
            })
            .collect::<Vec<_>>()
    };
    world.captions[1].text = "Draft saved later".into();
    map.consume(arrival(&world, 0, 2, 20), &|| false).unwrap();
    let changed = r
        .texts
        .iter()
        .find(|t| t.text == "Draft saved at noon")
        .unwrap()
        .px;
    assert!(!map.ocr_wanted(41, made, changed));
    let whole = map.bounds(41).unwrap();
    let grid = Grid::new(r.img.width, r.img.height);
    let changed_tiles: Vec<usize> = grid.covering(changed).collect();
    // Tile granularity: a line sharing a changed tile is dropped too.
    let expected = r
        .texts
        .iter()
        .filter(|t| !grid.covering(t.px).any(|i| changed_tiles.contains(&i)))
        .count();
    assert!(expected >= 3 && expected < r.texts.len(), "{expected}");
    let attached = map.attach_text(41, made, whole, lines());
    assert_eq!(attached, expected);
    let snap = map.snapshot(41, mark(&world, 0, 2, 20), 30 * MS).unwrap();
    let send = snap
        .candidates
        .iter()
        .find(|c| c.rect == r.buttons[1].px)
        .unwrap();
    assert_eq!(send.words.as_ref().map(|w| w.0.as_str()), Some("Send"));
    assert_eq!(
        format!("{:?}", send.words.as_ref().unwrap()),
        "Words(4 bytes)"
    );
    assert!(
        snap.candidates
            .iter()
            .all(|c| c.words.as_ref().is_none_or(|w| !w.0.contains("noon")))
    );
    // A result older than the history window is refused outright.
    for s in 3..40 {
        world.captions[0].text = format!("tick {s}");
        map.consume(arrival(&world, 0, s, s as i64 * 20), &|| false)
            .unwrap();
    }
    assert_eq!(map.attach_text(41, made, whole, lines()), 0);
}

#[test]
fn prepared_effects_name_what_should_and_must_not_change() {
    let base = desk();
    type Change = Box<dyn Fn(&mut World)>;
    let below = || menu(0, [30, 72], &["One", "Two", "Three", "Four"]);
    let cases: Vec<(&str, Expect, Change, Seen)> = vec![
        (
            "press, nothing",
            Expect::Press,
            Box::new(|_| {}),
            Seen::Unchanged,
        ),
        (
            "press, the control changed",
            Expect::Press,
            Box::new(|w| w.buttons[0].fill = [40, 80, 140]),
            Seen::Expected,
        ),
        (
            "press, menu below",
            Expect::Press,
            Box::new(move |w| w.menus.push(below())),
            Seen::Expected,
        ),
        (
            "hover, menu below",
            Expect::Hover,
            Box::new(move |w| w.menus.push(below())),
            Seen::Conflict,
        ),
        (
            "press, anchors changed",
            Expect::Press,
            Box::new(|w| {
                w.buttons[1].label = "Sent".into();
                w.buttons[2].label = "Opened".into();
            }),
            Seen::Conflict,
        ),
    ];
    for (name, expect, change, want) in cases {
        let (mut map, first) = fed(&base, "Review draft");
        // Anchors must have survived one later frame.
        map.consume(arrival(&base, 0, 2, 10), &|| false).unwrap();
        let snap = map.snapshot(41, mark(&base, 0, 2, 10), 12 * MS).unwrap();
        let ticket = snap
            .candidates
            .iter()
            .find(|c| c.ticket.id == first.id)
            .unwrap()
            .ticket;
        let effect = map.prepare(&ticket, expect).expect(name);
        assert_eq!(
            effect.context.len(),
            2,
            "{name}: anchors {:?}",
            effect.context
        );
        assert!(
            tiles::contains(effect.watch, ticket_rect(&base, "Review draft")),
            "{name}"
        );
        assert_eq!(
            map.effect(&effect, mark(&base, 0, 2, 10), 14 * MS),
            Seen::Unknown(Why::Quiet),
            "{name}: needs a causally later frame"
        );
        let mut world = base.clone();
        change(&mut world);
        map.consume(arrival(&world, 0, 3, 20), &|| false).unwrap();
        assert_eq!(
            map.effect(&effect, mark(&world, 0, 3, 20), 25 * MS),
            want,
            "{name}"
        );
    }
}

#[test]
fn the_map_needs_no_accessibility_bus() {
    // Nothing in this module talks to D-Bus or AT-SPI: the whole replay runs
    // with the bus address pointing nowhere.
    // SAFETY: single-threaded test setup before any thread reads the env.
    unsafe { std::env::set_var("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent") };
    unsafe { std::env::set_var("AT_SPI_BUS_ADDRESS", "unix:path=/nonexistent") };
    let r = replay::run(replay::scripts().remove(0));
    assert!(r.current > 0, "{r:?}");
}

/// The scripts replayed on every run. The whole set costs about a minute of
/// one core in an unoptimised build and starved timing-sensitive tests beside
/// it in CI, so the rest run on request.
const QUICK: usize = 2;

#[test]
fn replayed_sequences_never_offer_stale_or_misplaced_controls() {
    check(replay::scripts().into_iter().take(QUICK).collect());
}

/// Every sequence. `cargo nextest run -p ghostd --run-ignored only -E
/// 'test(every_replayed_sequence)'`, or optimised through
/// `tools/desktop-access/evidence/run.py test`.
#[test]
#[ignore = "about a minute of one core unoptimised"]
fn every_replayed_sequence_never_offers_stale_or_misplaced_controls() {
    check(replay::scripts());
}

fn check(scripts: Vec<replay::Script>) {
    for script in scripts {
        let name = script.name;
        let r = replay::run(script);
        assert_eq!(r.stale, 0, "{name}: stale proposals {r:?}");
        assert_eq!(r.wrong_mapping, 0, "{name}: wrongly mapped {r:?}");
        assert_eq!(
            r.divergent, 0,
            "{name}: incremental differs from full {r:?}"
        );
        assert_eq!(r.text_stale, 0, "{name}: stale words {r:?}");
        assert!(r.current > 0, "{name}: refused everything {r:?}");
        let refused = |why: Why| {
            r.refused[replay::WHY_NAMES
                .iter()
                .position(|n| *n == format!("{why:?}").to_lowercase())
                .unwrap()]
        };
        match name {
            "two scales, quiet" => {
                assert!(refused(Why::Quiet) > 0, "{r:?}");
                for ms in &r.refuse_idle_ms {
                    assert!(
                        (100.0..=104.0).contains(ms),
                        "{name}: refused after {ms} ms"
                    );
                }
            }
            "quiet, fresh sample on request" => assert!(!r.usable_again_ms.is_empty(), "{r:?}"),
            "moving duplicate" => assert!(refused(Why::Duplicates) > 0, "{r:?}"),
            "menu over a control" => assert!(refused(Why::Gone) > 0, "{r:?}"),
            "scale change" => assert!(refused(Why::Epoch) > 0, "{r:?}"),
            "dropped frames" => assert!(r.damage_would_miss > 0, "{name}: {r:?}"),
            "cursor-only updates" => {
                assert!(r.pointer_fresh > 0, "{r:?}");
                assert!(
                    refused(Why::Quiet) > 0,
                    "content must age while only the cursor moves {r:?}"
                );
            }
            "busy text while OCR runs" => assert!(r.text_attached > 0, "{r:?}"),
            _ => {}
        }
    }
}

#[test]
fn twins_count_across_monitors_at_the_same_scale() {
    let mut world = desk();
    world.screens[1].scale = 1;
    let (mut map, _) = fed(&world, "Send");
    map.consume(arrival(&world, 1, 1, 0), &|| false).unwrap();
    let send = |map: &Map<Img>, world: &World| {
        map.snapshot(41, mark(world, 0, 1, 0), MS)
            .unwrap()
            .candidates
            .into_iter()
            .find(|c| c.rect == ticket_rect(world, "Send"))
            .unwrap()
    };
    let c = send(&map, &world);
    assert_eq!(c.twins, 2, "Send on both monitors");
    assert!(!c.anchor);
    // The other Send moving changes uniqueness for this one.
    world.buttons[4].at[0] -= 40;
    map.consume(arrival(&world, 1, 2, 10), &|| false).unwrap();
    assert_eq!(
        map.still(&c.ticket, mark(&world, 0, 1, 0), 20 * MS),
        Verdict::Refuse(Why::Duplicates)
    );
}

#[test]
fn limits_match_the_design() {
    // 100 ms for actionable evidence, 50 ms for the pointer, 64-pixel tiles.
    for (name, got, want) in [
        ("actionable", ACTIONABLE_NS, 100 * MS),
        ("pointer", POINTER_NS, 50 * MS),
        ("tile", i64::from(TILE), 64),
    ] {
        assert_eq!(got, want, "{name}");
    }
}

#[test]
fn an_output_read_with_nothing_on_it_is_read_and_stays_read_while_unchanged() {
    let world = desk();
    let mut map: Map<Img> = Map::default();
    map.consume(arrival(&world, 0, 1, 0), &|| false).unwrap();
    let whole = map.bounds(41).unwrap();
    let coverage = |map: &Map<Img>, seq, at| {
        map.snapshot(41, mark(&world, 0, seq, at), at * MS)
            .unwrap()
            .coverage
            .text
    };
    assert_eq!(coverage(&map, 1, 0), TextCoverage::None, "not read yet");
    let made = map.consumed(41).unwrap();
    assert_eq!(map.attach_text(41, made, whole, vec![]), 0);
    assert_eq!(
        coverage(&map, 1, 0),
        TextCoverage::Current,
        "read: nothing there"
    );
    // An identical frame renews the read; a Look need not wait for OCR.
    map.consume(arrival(&world, 0, 2, 20), &|| false).unwrap();
    assert_eq!(coverage(&map, 2, 20), TextCoverage::Current);
}
