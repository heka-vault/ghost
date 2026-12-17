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
fn native_exports_survive_slow_delivery_but_remain_bound_to_the_scene() {
    let world = desk();
    for (native, late_ms, generation, usable) in [
        (false, 1100, 0, Err(Why::Quiet)),
        (true, 1100, 0, Ok(())),
        (true, 10001, 0, Err(Why::Quiet)),
        (true, 1100, 1, Err(Why::Epoch)),
    ] {
        let mut map = if native {
            Map::for_seat()
        } else {
            Map::default()
        };
        let arrival = arrival(&world, 0, 1, 0);
        let node = arrival.node;
        let mut newest = arrival.mark;
        map.consume(arrival, &|| false).unwrap();
        newest.generation += generation;
        let snapshot = map.snapshot(node, Some(newest), late_ms * MS).unwrap();
        assert_eq!(
            snapshot.usable, usable,
            "native={native} delay={late_ms} generation={generation}"
        );
    }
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
fn controls_inside_windows_stacked_with_an_offset_are_still_shapes() {
    // Two pale windows on a dark desk, the second offset from the first, so
    // their outline together is no box; a bordered button on the front one.
    let (w, h) = (400u32, 300u32);
    fn fill(px: &mut [u8], w: u32, [x, y, fw, fh]: [u32; 4], v: u8) {
        for row in y..y + fh {
            for col in x..x + fw {
                let i = ((row * w + col) * 4) as usize;
                px[i..i + 3].fill(v);
            }
        }
    }
    let button = [100, 140, 120, 44];
    for (name, back) in [("stacked", Some([40, 40, 250, 180])), ("alone", None)] {
        let mut px = vec![0u8; (w * h * 4) as usize];
        if let Some(back) = back {
            fill(&mut px, w, back, 225);
        }
        fill(&mut px, w, [60, 60, 250, 180], 225);
        fill(&mut px, w, button, 60);
        fill(&mut px, w, [102, 142, 116, 40], 240);
        for i in 0..5 {
            fill(&mut px, w, [120 + i * 14, 156, 8, 12 + (i % 2)], 30);
        }
        let bg = shapes::background(&px, w, h);
        let found = shapes::detect(&px, w, h, [0, 0, w, h], bg).unwrap();
        assert!(
            found.iter().any(|s| s.rect == button),
            "{name}: no shape at {button:?} in {:?}",
            found.iter().map(|s| (s.kind, s.rect)).collect::<Vec<_>>()
        );
        // Found once: a second copy would make the control its own twin.
        for s in &found {
            let same = found
                .iter()
                .filter(|o| o.kind == s.kind && o.rect == s.rect)
                .count();
            assert_eq!(
                same, 1,
                "{name}: {:?} {:?} found {same} times",
                s.kind, s.rect
            );
        }
    }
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
fn a_text_area_and_the_button_touching_it_are_two_controls() {
    // A text area and the button touching it (ns-m1's reply and "Send
    // Reply") are one component. Found as one box, the page read the reply
    // and missed the button's words, and the box was not read on its own
    // (a read line lies in it), so "Send Reply" was never a control. Each
    // is a control of its own, and the button is read on its own.
    let world = desk();
    let s = &world.screens[0];
    let mut img = render(&world, 0).img;
    let w = img.width;
    let mut paint = |[x, y, cw, ch]: [u32; 4], c: u8| {
        for py in y..y + ch {
            for px in x..x + cw {
                let i = ((py * w + px) * 4) as usize;
                img.px[i..i + 4].copy_from_slice(&[c, c, c, 255]);
            }
        }
    };
    // The text area: a one-pixel dark outline around white, two lines of
    // ink inside. The button touches its right edge: a grey fill, outlined.
    let (area, button) = ([600, 500, 180, 37], [780, 521, 83, 21]);
    paint(area, 20);
    paint([601, 501, 178, 35], 255);
    let read = [604, 506, 112, 12];
    paint(read, 0);
    paint([604, 521, 69, 11], 0);
    paint(button, 118);
    paint([781, 522, 81, 19], 239);
    paint([790, 527, 60, 10], 0);
    let mut map: Map<Img> = Map::default();
    map.consume(
        Arrival {
            node: s.node,
            mark: Mark {
                generation: s.generation,
                sequence: 1,
                pts: 0,
            },
            layout: layout(s),
            image: Arc::new(img),
            damage: None,
            gap: false,
        },
        &|| false,
    )
    .unwrap();
    let first = map.consumed(41).unwrap();
    let boxes = map.boxes(41);
    assert!(
        boxes.contains(&button) && boxes.contains(&area),
        "the area {area:?} and the button {button:?} apart: {boxes:?}"
    );
    let crops = map.unread(41, first, &[read, [604, 521, 69, 11]]);
    let [x, y, cw, ch] = button;
    assert!(
        crops.contains(&[x + 3, y + 3, cw - 6, ch - 6]),
        "the button {button:?} is read on its own: {crops:?}"
    );
    assert!(
        !crops.iter().any(|c| tiles::overlaps(*c, read)),
        "the read line {read:?} is not read again: {crops:?}"
    );
}

#[test]
fn an_unchanged_screen_sampled_again_keeps_its_words_and_is_judged_by_arrival() {
    // Capture hands the same pixel storage back for an unchanged sample
    // (its stamp stays the first sample's). The map judges freshness by
    // the arrival, never the stamp: the second sample renews the evidence,
    // the words read from the first stay on unchanged pixels, and a newer
    // arrival not yet consumed is a refusal, not an old answer.
    let world = desk();
    let s = &world.screens[0];
    let image = Arc::new(render(&world, 0).img);
    let at = |sequence: u64, ms: i64| Arrival {
        node: s.node,
        mark: Mark {
            generation: s.generation,
            sequence,
            pts: ms * MS,
        },
        layout: layout(s),
        image: image.clone(),
        damage: None,
        gap: false,
    };
    let r = render(&world, 0);
    let mut map: Map<Img> = Map::default();
    map.consume(at(1, 0), &|| false).unwrap();
    let first = map.consumed(41).unwrap();
    // Each button's own label line, where the shape finder put it.
    let shown = map.snapshot(41, Some(first), 0).unwrap();
    let label_px: Vec<[u32; 4]> = r
        .buttons
        .iter()
        .map(|b| {
            shown
                .candidates
                .iter()
                .find(|c| c.rect == b.px)
                .and_then(|c| c.label)
                .unwrap_or_else(|| panic!("{} has a label line", b.label))
        })
        .collect();
    let lines = || {
        r.buttons
            .iter()
            .zip(&label_px)
            .map(|(b, px)| TextIn {
                rect: *px,
                words: Words(b.label.clone()),
                confidence: 95.0,
            })
            .collect::<Vec<_>>()
    };
    let whole = map.bounds(41).unwrap();
    map.attach_text(41, first, whole, lines());
    // 150 ms later, past the 100 ms a frame is actionable for.
    let late = 150;
    let stale = map.snapshot(41, Some(first), late * MS).unwrap();
    assert_eq!(stale.usable, Err(Why::Quiet), "no renewal yet");
    map.consume(at(2, late), &|| false).unwrap();
    let second = map.consumed(41).unwrap();
    let snap = map.snapshot(41, Some(second), late * MS).unwrap();
    assert_eq!(snap.usable, Ok(()), "renewed by the unchanged sample");
    // Nothing changed, so the words read from the first sample are current
    // for the second without another read.
    assert_eq!(snap.coverage.text, TextCoverage::Current);
    let named = |s: &super::map::Snapshot| {
        s.candidates
            .iter()
            .filter_map(|c| c.words.as_ref().map(|w| w.0.clone()))
            .collect::<Vec<_>>()
    };
    for b in &r.buttons {
        assert!(named(&snap).contains(&b.label), "{} kept", b.label);
    }
    // Every control holds a read line, so none is read again on its own.
    let (read, unread) = (
        map.unread(41, second, &label_px),
        map.unread(41, second, &[]),
    );
    for b in &r.buttons {
        let [x, y, w, h] = b.px;
        let inside = [x + 3, y + 3, w - 6, h - 6];
        assert!(!read.contains(&inside), "{} read already", b.label);
        assert!(unread.contains(&inside), "{} unread", b.label);
    }
    // Loose captions no line was read for are read too, padded, never cut.
    let loose = r
        .texts
        .iter()
        .filter(|t| !r.buttons.iter().any(|b| tiles::contains(b.px, t.px)));
    let mut captions = 0;
    for t in loose {
        captions += 1;
        let [x, y, w, h] = t.px;
        let padded = [x - 4, y - 4, w + 8, h + 8];
        assert!(unread.contains(&padded), "{} unread at {padded:?}", t.text);
    }
    assert!(captions > 0, "the desk has loose captions");
    // A newer sample capture accepted but the map has not consumed.
    let newer = Mark {
        sequence: 3,
        pts: (late + 16) * MS,
        ..second
    };
    let behind = map.snapshot(41, Some(newer), (late + 16) * MS).unwrap();
    assert_eq!(behind.usable, Err(Why::Behind));
    assert!(behind.candidates.is_empty());
}

#[test]
fn the_page_mark_says_whether_text_drawn_since_a_request_was_read() {
    // A Look accepts partial text only once a whole page at least as new as
    // the screen at the request has been read: a second button drawn just
    // before "click Next month" must be in the view, or there is no view.
    let mut world = desk();
    let mut map: Map<Img> = Map::default();
    let generation = world.screens[0].generation;
    let page = |map: &Map<Img>, sequence: u64, ms: i64| {
        let latest = Mark {
            generation,
            sequence,
            pts: ms * MS,
        };
        let snap = map.snapshot(41, Some(latest), ms * MS).unwrap();
        (snap.coverage.text, snap.coverage.page.map(|p| p.sequence))
    };
    map.consume(arrival(&world, 0, 1, 0), &|| false).unwrap();
    let whole = map.bounds(41).unwrap();
    assert_eq!(
        page(&map, 1, 0),
        (TextCoverage::None, None),
        "nothing read yet"
    );
    let first = map.consumed(41).unwrap();
    map.attach_text(41, first, whole, vec![]);
    assert_eq!(page(&map, 1, 0), (TextCoverage::Current, Some(1)));
    // The screen changes (a caption is redrawn) and nothing has read it.
    world.captions[1].text = "Draft saved later".into();
    map.consume(arrival(&world, 0, 2, 20), &|| false).unwrap();
    let (_, read) = page(&map, 2, 20);
    assert_eq!(
        read,
        Some(1),
        "the newest page read is still the first frame"
    );
    // A read made from the changed frame catches up.
    let second = map.consumed(41).unwrap();
    map.attach_text(41, second, whole, vec![]);
    assert_eq!(page(&map, 2, 20).1, Some(2));
    // An identical later sample carries the read forward.
    map.consume(arrival(&world, 0, 3, 40), &|| false).unwrap();
    assert_eq!(page(&map, 3, 40).1, Some(3));
    // A read of an older frame never moves the mark back.
    map.attach_text(41, first, whole, vec![]);
    assert_eq!(page(&map, 3, 40).1, Some(3));
}

#[test]
fn words_on_either_side_of_a_control_edge_never_join() {
    use crate::desktop::perception::{Line, Word};
    let word = |text: &str, x: u32| Word {
        text: text.into(),
        rect: [x, 98, 60, 17],
        confidence: 95.0,
    };
    let line = |words: Vec<Word>| Line {
        rect: [154, 98, 460, 17],
        confidence: 95.0,
        words,
    };
    let december = [316, 82, 139, 49];
    let next = [463, 82, 154, 49];
    for (name, words, boxes, want) in [
        (
            "a title beside two buttons",
            vec![
                word("December", 154),
                word("2026", 220),
                word("December", 336),
                word("Next", 483),
                word("month", 540),
            ],
            vec![december, next],
            vec!["December 2026", "December", "Next month"],
        ),
        (
            "no boxes, one line",
            vec![word("Dec", 154), word("02", 220)],
            vec![],
            vec!["Dec 02"],
        ),
        (
            "a box inside a box: the smallest holds the word",
            vec![word("Next", 483), word("month", 540)],
            vec![[440, 60, 200, 100], next],
            vec!["Next month"],
        ),
    ] {
        let got: Vec<String> = super::at_edges(&line(words), &boxes)
            .iter()
            .map(|l| {
                l.words
                    .iter()
                    .map(|w| w.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect();
        assert_eq!(got, want, "{name}");
    }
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
