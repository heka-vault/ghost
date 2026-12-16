//! Failure, interruption, and recovery at the coordinator/seat boundary.
use super::tests::{Judge, Seat, heard};
use super::*;

fn look(stamp: u64, lines: &[&str]) -> Option<SeatReply> {
    let mut v = queue::tests::view(lines);
    v.view = stamp;
    v.frame_ns = stamp;
    v.ready_ns = stamp + 1;
    Some(SeatReply::Look(Some(v)))
}

fn done(outcome: Outcome) -> Option<SeatReply> {
    at(outcome, 10)
}

fn at(outcome: Outcome, stamp: u64) -> Option<SeatReply> {
    let mut d = Done::refused(outcome);
    d.times = seat::Times {
        evidence_ns: stamp,
        input_ns: stamp + 1,
        fresh_ns: stamp + 2,
        verified_ns: stamp + 3,
        ..Default::default()
    };
    Some(SeatReply::Done(d))
}

#[tokio::test(start_paused = true)]
async fn never_replay_a_write_or_trust_unverified_pixels() {
    for (outcome, stamp, line, ok) in [
        (Outcome::Verified, 14, "Saved: Bay-01", true),
        (Outcome::Verified, 8, "Saved: Bay-01", false),
        (Outcome::Verified, 14, "Unsaved", false),
        (Outcome::Uncertain, 14, "Saved: Bay-01", false),
        (Outcome::Unverified, 14, "Saved: Bay-01", false),
    ] {
        let mut seat = Seat::default();
        seat.script.extend([
            look(9, &["Save", "Unsaved"]),
            done(outcome),
            look(stamp, &[line]),
        ]);
        let mut desk = Desk::new(Some(Arc::new(Judge(Some(("ordinary", 0.99))))));
        let (_, traces) = desk.natural(&mut seat, &heard("Save here.")).await;
        let case = format!("{outcome:?}, {stamp}, {line}");
        assert_eq!(traces.len(), 1, "{case}");
        assert_eq!(traces[0].outcome == Some(Outcome::Verified), ok, "{case}");
        assert_eq!(traces[0].jev_effect_ns, 0, "{case}: no crop");
        assert_eq!(
            desk.saved.is_some(),
            ok || outcome == Outcome::Uncertain,
            "{case}"
        );
        assert_eq!(seat.presses.lock().unwrap().as_slice(), [(9, 1)], "{case}");
        if !ok {
            assert!(!traces[0].said.starts_with("Clicked"), "{case}");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_missing_crop_and_no_independent_receipt_stop_the_queue() {
    let mut seat = Seat::default();
    seat.script
        .extend([look(9, &["Review"]), done(Outcome::Verified)]);
    let mut desk = Desk::new(Some(Arc::new(Judge(Some(("ordinary", 0.99))))));
    let (reply, traces) = desk
        .natural(&mut seat, &heard("Click Review. Then click Review."))
        .await;
    assert_eq!(traces.len(), 1, "{}", reply.line);
    assert_eq!(traces[0].outcome, Some(Outcome::Unverified));
    assert_eq!(traces[0].jev_effect_ns, 0);
    assert_eq!(seat.presses.lock().unwrap().len(), 1);
    assert!(reply.line.contains("couldn't confirm"), "{}", reply.line);
}

#[tokio::test(start_paused = true)]
async fn reconnect_only_to_inspect_and_show_the_previous_receipt() {
    let mut seat = Seat::default();
    seat.script.extend([
        look(9, &["Save", "Unsaved"]),
        done(Outcome::Verified),
        look(14, &["Saved: Bay-01"]),
        None,
        look(15, &["Load", "Show Bay-01", "Save"]),
        look(16, &["Load", "Show Bay-01", "Save"]),
        at(Outcome::Verified, 17),
        look(20, &["Selected slot: Bay-01 · 40%"]),
    ]);
    let mut desk = Desk::new(Some(Arc::new(Judge(Some(("ordinary", 0.99))))));
    let _ = desk.natural(&mut seat, &heard("Save here.")).await;
    let (reply, _) = desk
        .natural(&mut seat, &heard("Show me that save again."))
        .await;
    assert!(reply.line.contains("Selected Bay-01"), "{}", reply.line);
    assert_eq!(seat.presses.lock().unwrap().as_slice(), [(9, 1), (16, 2)]);
    assert!(seat.script.is_empty());
}

#[tokio::test(start_paused = true)]
async fn paused_opening_and_stop_never_dispatch_an_app_or_a_held_press() {
    let mut seat = Seat::default();
    let mut desk = Desk::new(None);
    for words in [
        "Open a draft.",
        "Please open another clean draft ...",
        "Create a draft in",
    ] {
        let (reply, _) = desk.natural(&mut seat, &heard(words)).await;
        assert!(reply.line.contains("Which app"), "{words}: {}", reply.line);
        assert!(desk.draft_until.is_some(), "{words}");
        for interrupted in [false, true] {
            desk.held = Some((Task::Send, Instant::now() + HOLD, None));
            let reply = desk.stopped(&mut seat, &heard("Stop."), interrupted);
            assert!(
                reply.line.starts_with("Stopped."),
                "{words}: {}",
                reply.line
            );
            assert!(desk.held.is_none() && desk.draft_until.is_none(), "{words}");
        }
    }
    assert_eq!(seat.cancels, 6);
    assert!(seat.presses.lock().unwrap().is_empty());
    assert_eq!(seat.looks, 0);
}

#[tokio::test(start_paused = true)]
async fn lost_save_reply_reconnects_read_only_and_drops_quit() {
    for (stamp, line, seen) in [
        (12, "Saved: Bay-01", true),
        (8, "Saved: Bay-01", false),
        (12, "Unsaved", false),
    ] {
        let mut seat = Seat::default();
        seat.script.extend([
            look(9, &["Save", "Unsaved"]),
            None,
            None,
            look(stamp, &[line, "Quit to launcher"]),
        ]);
        let mut desk = Desk::new(Some(Arc::new(Judge(Some(("ordinary", 0.99))))));
        let (reply, traces) = desk
            .natural(&mut seat, &heard("Save here, quit to the launcher."))
            .await;
        let case = format!("{line}, {stamp}: {}", reply.line);
        assert_eq!(traces.len(), 1, "{case}");
        assert_eq!(traces[0].outcome, Some(Outcome::Unavailable), "{case}");
        assert_eq!(desk.saved.is_some(), seen, "{case}");
        assert_eq!(reply.line.contains("Bay-01"), seen, "{case}");
        assert_eq!(seat.presses.lock().unwrap().as_slice(), [(9, 1)], "{case}");
        assert!(seat.script.is_empty(), "{case}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_confirmed_press_still_needs_the_reviewed_receipt() {
    for (line, ok) in [("Status: Saved: Bay-01", true), ("Unsaved", false)] {
        let mut seat = Seat::default();
        seat.script.extend([
            look(9, &["Save", "Unsaved"]),
            done(Outcome::Verified),
            look(14, &[line]),
        ]);
        let mut desk = Desk::new(Some(Arc::new(Judge(Some(("send", 0.99))))));
        let _ = desk.natural(&mut seat, &heard("Save here.")).await;
        let (task, _, kept) = desk.held.take().unwrap_or_else(|| panic!("{line}"));
        desk.confirm(&task, kept);
        let (_, t) = desk.run(&mut seat, task, &heard("Yes.")).await;
        assert_eq!(t.outcome == Some(Outcome::Verified), ok, "{line}");
        assert_eq!(seat.presses.lock().unwrap().as_slice(), [(9, 1)], "{line}");
        assert!(seat.script.is_empty(), "{line}");
    }
}

/// demo-01 step 9, run 20261216T140432Z: "bring notes forward" was not
/// understood, and "close that one" then closed the browser.
#[tokio::test(start_paused = true)]
async fn that_one_is_refused_after_a_request_that_did_not_complete() {
    for words in ["Close that one.", "Make that one full screen."] {
        // The seat's script is empty: any request to it panics the test.
        let mut seat = Seat::default();
        let mut desk = Desk::new(Some(Arc::new(Judge(Some(("ordinary", 0.99))))));
        desk.reference_unsettled = true;
        let (reply, traces) = desk.natural(&mut seat, &heard(words)).await;
        assert!(
            reply.line.contains("Which window did you mean"),
            "{words}: {}",
            reply.line
        );
        assert_eq!(
            traces.last().and_then(|t| t.outcome),
            Some(Outcome::Refused),
            "{words}"
        );
        assert!(desk.reference_unsettled, "{words}");
    }
}
