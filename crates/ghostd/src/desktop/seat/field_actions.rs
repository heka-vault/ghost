//! Focus the place to type (`seat::Request::FocusField`) when a window
//! holds no focused field: the window brought forward, its one editable
//! area chosen from pixels (`vision::field`), pressed once like any click,
//! and Verified only when the compositor's model shows a text field taking
//! the keyboard in that window. Nothing is typed here.
use super::*;

use crate::desktop::vision::field::{self, Boxed};
use crate::desktop::world::Desktop;
use seat::WindowTarget;

/// How long the field may take to report itself after the press.
const FOCUSED: Duration = Duration::from_millis(400);
/// How long the client may take to draw its cursor after the pointer rests.
const HOVER_CURSOR: Duration = Duration::from_millis(400);
/// Candidates hovered at most; one of them is pressed at most.
const HOVERS: usize = 4;

fn field_in(d: &Desktop, id: u64) -> bool {
    d.field.is_some_and(|f| f.window == Some(id))
}

/// A place to type that another source offers for a window (the
/// accessibility tree, when the operator turned it on): its bounds in global
/// logical pixels and its name, if it has one. Only a candidate: it is
/// pressed like a pixel candidate and proved by the model the same way.
#[derive(Clone, Debug, PartialEq)]
pub struct OfferedArea {
    pub bounds: [i32; 4],
    pub words: String,
}

impl Desk {
    pub(super) async fn focus_field(
        &mut self,
        target: WindowTarget,
        near: Option<String>,
        exclude: Vec<seat::ControlEvidence>,
    ) -> Done {
        // With the session's accessibility switch on, the window's editable
        // areas from the tree, read beside the pixel work (desktop::structure).
        let offered = self.structural_offers(&target).await;
        self.focus_field_among(target, near, offered, &exclude)
            .await
    }

    /// [focus_field] with places another source offers: the pixel
    /// candidates are tried first, then these, two presses at most in all,
    /// and the proof is the model's alone.
    pub(super) async fn focus_field_among(
        &mut self,
        target: WindowTarget,
        near: Option<String>,
        offered: super::structure_offer::Offers,
        exclude: &[seat::ControlEvidence],
    ) -> Done {
        let began = now_ns();
        let name = near.clone().unwrap_or_default();
        let no_field = |times| Done {
            times,
            ..Done::because(Outcome::Refused, Reason::NoField(name.clone()))
        };
        let Some(mut before) = self.model_now() else {
            return Done::refused(Outcome::Unavailable);
        };
        let id = match key_actions::model_window(&target, &before) {
            Ok(id) => id,
            Err(reason) => return Done::because(Outcome::Refused, reason),
        };
        // Already there: a field of that window has the keyboard.
        if before.focused == Some(id) && field_in(&before, id) {
            return Done {
                times: Times {
                    permit_ns: began,
                    verified_ns: now_ns(),
                    ..Times::default()
                },
                proof: Some(crate::desktop::evidence::model::ModelProof::FieldFocused),
                ..Done::refused(Outcome::Verified)
            };
        }
        if before.focused != Some(id) {
            let raised = self.window_op(&before, id, WindowOp::Front, began).await;
            if raised.outcome != Outcome::Verified {
                debug(format_args!(
                    "field: window {id} could not be brought forward: {:?}",
                    raised.outcome
                ));
                return raised;
            }
            match self.model_now() {
                Some(now) if now.focused == Some(id) => before = now,
                _ => return Done::refused(Outcome::Changed),
            }
            if field_in(&before, id) {
                return Done {
                    times: raised.times,
                    proof: Some(crate::desktop::evidence::model::ModelProof::FieldFocused),
                    ..Done::refused(Outcome::Verified)
                };
            }
        }
        // The window as it is now, from the model (its rectangle and its
        // output), and the plain view's pixels there: no Look, which waits
        // for text and is not needed to find a box (a page that keeps
        // repainting may never give it a readable frame).
        let Some(now) = self.model_now() else {
            return Done::refused(Outcome::Unavailable);
        };
        let Some(win) = now.window(id).cloned() else {
            return Done::because(Outcome::Refused, Reason::WindowGone);
        };
        let node = win.output.and_then(|o| u32::try_from(o).ok()).unwrap_or(0);
        self.sample_on(Some(node));
        // A frame at least as new as the model read (the window raised).
        let fresh = self.settled(node, now.taken_ns).await.map(|(f, _)| f);
        let (Some(stamp), Some(frame)) = (
            self.capture.stamp(node),
            fresh.or_else(|| self.capture.observe(node).map(|o| o.frame)),
        ) else {
            debug(format_args!("field: no frame of output {node}"));
            return Done::refused(Outcome::Unavailable);
        };
        let Some(area) = super::buffer_rect(&stamp, win.bounds) else {
            return no_field(Times::default());
        };
        let snap = self.reader.snapshot(node);
        // Outlined boxes in the window's own pixels: an entry, a page's text
        // area with one light pixel of border, a button (ranked out by its
        // centred label). What the reader read inside each is its words.
        // Only text the reader read: a shape is not a label (a textarea's
        // resize grip, a scrollbar stub or a caret at its corner is part of
        // the area, not its words).
        let texts: Vec<([u32; 4], String)> = snap
            .as_ref()
            .map(|s| {
                s.readings
                    .iter()
                    .filter(|(r, w)| !w.0.trim().is_empty() && (r[2] >= 10 || r[3] >= 10))
                    .map(|(r, w)| (*r, w.0.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let inside = |b: [u32; 4]| {
            let within: Vec<&([u32; 4], String)> = texts
                .iter()
                .filter(|(r, _)| evidence::tiles::contains(b, *r) && *r != b)
                .collect();
            let label = within
                .iter()
                .map(|(r, _)| *r)
                .reduce(evidence::tiles::union);
            let words = within
                .iter()
                .map(|(_, w)| w.as_str())
                .filter(|w| !w.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            (label, words)
        };
        let [fw, _] = frame.size();
        let mut pixel_boxes: Vec<Boxed> = Vec::new();
        for (i, rect) in field::outlined(frame.pixels(), fw, area)
            .into_iter()
            .enumerate()
        {
            let (label, words) = inside(rect);
            pixel_boxes.push(Boxed {
                number: i as u64,
                rect,
                label,
                words,
            });
        }
        // The structural read started with this request: what has arrived
        // (nothing while the switch is off), and the tree's veto on a pixel
        // candidate it knows is a button.
        let structural = offered.collect().await;
        let offered_boxes: Vec<Boxed> = structural
            .areas
            .iter()
            .enumerate()
            .filter_map(|(i, o)| {
                Some(Boxed {
                    number: 1000 + i as u64,
                    rect: super::buffer_rect(&stamp, o.bounds)?,
                    label: None,
                    words: o.words.clone(),
                })
            })
            .collect();
        // The controls not to press, where they are now: re-mapped when the
        // window only moved; when it changed size Ghost can no longer say
        // where they are, so nothing is pressed.
        let mut excluded: Vec<[u32; 4]> = Vec::new();
        for e in exclude {
            let [ex, ey, ew, eh] = e.area;
            let [ax, ay, aw, ah] = area;
            if e.output != node || ew != aw || eh != ah {
                debug(format_args!(
                    "field: the window changed since its controls were read; nothing pressed"
                ));
                return Done::because(Outcome::Refused, Reason::StaleExclusions);
            }
            let [x, y, w, h] = e.rect;
            excluded.push([
                (x + ax).saturating_sub(ex),
                (y + ay).saturating_sub(ey),
                w,
                h,
            ]);
        }
        let browser = super::world_actions::browser_process(win.pid);
        let pixels = field::ranked_with(
            area,
            &pixel_boxes,
            near.as_deref(),
            usize::MAX,
            browser,
            &excluded,
        );
        let pixels: Vec<[u32; 4]> = pixels
            .iter()
            .filter_map(|n| pixel_boxes.iter().find(|b| b.number == *n))
            .map(|b| b.rect)
            .filter(|r| !structural.vetoes(&stamp, *r))
            .collect();
        // An offered area says it is editable (its source checked the
        // process and the geometry); it is ranked only among offered ones,
        // by size and the person's name for it.
        let offers: Vec<[u32; 4]> = field::ranked_offered(&offered_boxes, near.as_deref())
            .iter()
            .filter_map(|n| offered_boxes.iter().find(|b| b.number == *n))
            .map(|b| b.rect)
            .filter(|r| !excluded.iter().any(|e| super::overlaps(*e, *r)))
            .collect();
        // Points a hover may rest on outside a candidate: in no outlined box
        // and no excluded control.
        let occupied: Vec<[u32; 4]> = pixel_boxes
            .iter()
            .map(|b| b.rect)
            .chain(excluded.iter().copied())
            .collect();
        // The pixel candidates are final here, before any hover or press.
        let order = field::merge(&pixels, &offers, HOVERS);
        debug(format_args!(
            "field: window {id} area {area:?}: outlined {:?}, {} offered; hovering {:?}",
            pixel_boxes
                .iter()
                .map(|b| (b.rect, b.label))
                .collect::<Vec<_>>(),
            offered_boxes.len(),
            order
        ));
        // A place found by looking is a guess, and a guess must not be able
        // to activate anything: it is hovered first, with no button, and
        // pressed only when the client then draws the text cursor over it
        // (`hover_text`). One press at most: if it focuses no field, stop.
        for (tried, (rect, source)) in order.into_iter().enumerate() {
            if !self.hover_text(node, rect, area, &occupied).await {
                debug(format_args!(
                    "field: candidate {} is not a text area (no text cursor); not pressed",
                    tried + 1
                ));
                continue;
            }
            let mut stages = super::ClickStages::default();
            let mut done = self
                .press_rect(
                    node,
                    super::PressTarget { rect, label: None },
                    None,
                    &mut stages,
                    Times::default(),
                    Instant::now(),
                )
                .await;
            if matches!(
                done.outcome,
                Outcome::Changed | Outcome::Uncertain | Outcome::Unavailable
            ) {
                return done;
            }
            // Only the model proves it: a field of that window has the keyboard.
            let end = Instant::now() + self.patient(FOCUSED);
            loop {
                if let Some(now) = self.model_now()
                    && now.taken_ns > done.times.input_ns
                    && field_in(&now, id)
                {
                    debug(format_args!(
                        "field: candidate {} took the keyboard",
                        tried + 1
                    ));
                    done.outcome = Outcome::Verified;
                    done.proof = Some(crate::desktop::evidence::model::ModelProof::FieldFocused);
                    done.count = 1;
                    done.field_source = Some(source);
                    if let Some(surface) = now.field.map(|f| f.surface) {
                        self.focused_box = Some(super::FocusedBox {
                            node,
                            surface,
                            rect,
                        });
                    }
                    done.crops = None;
                    return done;
                }
                if Instant::now() >= end {
                    debug(format_args!(
                        "field: candidate {} showed the text cursor, was pressed and focused no field",
                        tried + 1
                    ));
                    return no_field(done.times);
                }
                sleep(Duration::from_millis(5)).await;
            }
        }
        no_field(Times::default())
    }

    /// Whether this client answers this hover with the text cursor, proved
    /// by a change the hover caused: the pointer first rests on a point just
    /// outside `rect` (inside the window, in no `occupied` box) until the
    /// drawn cursor there is not the text cursor, then moves to the middle
    /// of `rect`, and only a text cursor drawn after that second move
    /// counts. A text cursor already showing (left behind by another
    /// window's field) proves nothing: if the outside point never reads
    /// "not text", or the inside never turns to text, the answer is no.
    async fn hover_text(
        &mut self,
        node: u32,
        rect: [u32; 4],
        window: [u32; 4],
        occupied: &[[u32; 4]],
    ) -> bool {
        let [x, y, w, h] = rect;
        let inside = field::point(rect);
        let free = |[px, py]: [u32; 2]| {
            let [wx, wy, ww, wh] = window;
            px >= wx + 2
                && py >= wy + 2
                && px + 2 < wx + ww
                && py + 2 < wy + wh
                && !occupied.iter().any(|o @ [ox, oy, ow, oh]| {
                    // A box that holds the candidate (the window's body, a
                    // frame) is where "outside it" is: not occupied.
                    let holds = ox <= &x && oy <= &y && ox + ow >= x + w && oy + oh >= y + h;
                    *o != rect && !holds && px >= *ox && py >= *oy && px < ox + ow && py < oy + oh
                })
        };
        let outside = [
            [x.saturating_sub(8), y + h / 2],
            [x + w / 2, y.saturating_sub(8)],
            [x + w + 8, y + h / 2],
            [x + w / 2, y + h + 8],
        ]
        .into_iter()
        .find(|p| free(*p));
        let Some(outside) = outside else {
            debug(format_args!(
                "hover: no free point beside the candidate; not text"
            ));
            return false;
        };
        let began = now_ns();
        if self.cursor_after_move(node, outside, false).await.is_none() {
            debug(format_args!(
                "hover: the cursor never read 'not text' outside; not text"
            ));
            return false;
        }
        match self.cursor_after_move(node, inside, true).await {
            Some(ms) => {
                debug(format_args!(
                    "hover: text cursor {ms} ms after the pointer arrived ({} ms in all)",
                    (now_ns() - began) / 1_000_000
                ));
                true
            }
            None => {
                debug(format_args!("hover: no text cursor after the move"));
                false
            }
        }
    }

    /// Move the pointer to `pixel` with no button and wait (bounded) for a
    /// cursor drawn after that move, at that point, whose text-ness is
    /// `text`. Some(milliseconds after the move) when seen, None otherwise.
    async fn cursor_after_move(&mut self, node: u32, pixel: [u32; 2], text: bool) -> Option<u64> {
        let (stamp, receipt) = self.inspect(node).await?;
        let target = super::logical(&stamp, pixel);
        let expected = receipt
            .stack
            .iter()
            .rev()
            .find(|s| {
                super::contains(s.visible_extents, target) || super::contains(s.bounds, target)
            })
            .map(|s| s.id)?;
        let [px, py] = pixel;
        let bind =
            compositor::Bind::at(expected, [px.saturating_sub(1), py.saturating_sub(1), 3, 3]);
        self.submit(
            node,
            stamp.sample_ns.saturating_sub(1),
            |_| true,
            |c| c.move_to_bound(pixel, bind),
        )
        .await
        .ok()?;
        let moved = now_ns();
        let end = Instant::now() + self.patient(HOVER_CURSOR);
        loop {
            self.sample_on(Some(node));
            if let Some(c) = self.capture.cursor(node)
                && c.pts as u64 > moved
                && c.position.is_some_and(|[cx, cy]| {
                    (cx - px as i32).abs() <= 2 && (cy - py as i32).abs() <= 2
                })
                && c.text == text
            {
                return Some((now_ns().saturating_sub(moved)) / 1_000_000);
            }
            if Instant::now() >= end {
                return None;
            }
            sleep(Duration::from_millis(15)).await;
        }
    }

    /// FIELD_MATCHES on the keyboard field now: equal (`count` 1), equal
    /// after a refresh (`count` 3), not equal (`count` 2) or unknown
    /// (`count` 0). The text goes to the compositor only as its digest.
    ///
    /// Chrome reports a field's text from before the last commit applied
    /// (one edit behind) and sends nothing later; one more `done` that
    /// changes nothing (an empty pre-edit) makes it report again. So a first
    /// answer that is not equal is asked once more after that refresh,
    /// unless a passage of live text is open (it refreshes itself on
    /// Finish). Firefox never brings its report up to date after Ghost's
    /// commits: there the answer is unknown at once.
    pub(super) async fn field_holds(&mut self, text: &str) -> Done {
        use crate::desktop::compositor::FieldMatch;
        let began = now_ns();
        let Some(now) = self.model_now() else {
            return Done::refused(Outcome::Unavailable);
        };
        let Some(field) = now.field.filter(|f| !f.protected) else {
            return Done::refused(Outcome::Unverified);
        };
        let times = |verified| Times {
            evidence_ns: began,
            verified_ns: verified,
            ..Times::default()
        };
        let firefox = field
            .window
            .and_then(|w| now.window(w))
            .is_some_and(|w| process_named(w.pid, &["firefox", "firefox-bin"]));
        if firefox {
            debug(format_args!(
                "holds: Firefox's report is not current; unknown"
            ));
            return Done {
                times: times(now_ns()),
                ..Done::refused(Outcome::Unverified)
            };
        }
        let ask = |desk: &Self| lock(&desk.client).field_matches(field.surface, text);
        let mut answer = ask(self);
        let mut refreshed = false;
        if matches!(answer, Ok(FieldMatch::Different | FieldMatch::Unknown))
            && self.passage.is_none()
        {
            let surface = seat::FieldRef {
                surface: field.surface,
                protected: false,
            };
            let _ = self.compose(seat::Compose::Begin(surface)).await;
            let _ = self
                .compose(seat::Compose::Show {
                    replace: 0,
                    commit: seat::TypedText(String::new()),
                    provisional: seat::TypedText(String::new()),
                })
                .await;
            let end = Instant::now() + self.patient(Duration::from_millis(300));
            loop {
                sleep(Duration::from_millis(30)).await;
                answer = ask(self);
                if matches!(answer, Ok(FieldMatch::Equal)) || Instant::now() >= end {
                    break;
                }
            }
            let _ = self.compose(seat::Compose::Finish).await;
            refreshed = true;
        }
        match answer {
            Ok(FieldMatch::Equal) => Done {
                times: times(now_ns()),
                count: if refreshed { 3 } else { 1 },
                ..Done::refused(Outcome::Verified)
            },
            Ok(FieldMatch::Different) => Done {
                times: times(now_ns()),
                count: 2,
                ..Done::refused(Outcome::Unverified)
            },
            Ok(FieldMatch::Unknown) => Done {
                times: times(now_ns()),
                ..Done::refused(Outcome::Unverified)
            },
            Err(Failure::Uncertain) => uncertain(times(now_ns())),
            Err(_) => Done::refused(Outcome::Unavailable),
        }
    }
}

/// A process runs one of these programs, by its executable's name.
fn process_named(pid: u32, names: &[&str]) -> bool {
    pid != 0
        && std::fs::read_link(format!("/proc/{pid}/exe"))
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .is_some_and(|n| names.contains(&n.as_str()))
}
