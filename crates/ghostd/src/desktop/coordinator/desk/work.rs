//! A task lives on this seat only. Source spans, screen values and queued
//! actions are deliberately neither Debug nor serializable. A receipt is
//! evidence for advancing the task, never a capability to replay input.
use super::super::skills::{Evidence, Operation};
use super::*;
use queue::Bound;
use std::collections::VecDeque;

#[derive(PartialEq, Eq)]
pub(super) enum Source {
    Speech,
    Demonstration,
    Pi(usize),
    Screen { window: u64, frame: u64 },
}

pub(super) struct Value {
    pub text: String,
    pub source: Source,
}

#[derive(Default)]
pub(super) struct Work {
    pub thread: Option<String>,
    pub pause_after: Option<usize>,
    pub blocked: Option<intent::dependency::Prerequisite>,
    /// A resumed edit needs the exact clean document, not only the app.
    pub paused_title: Option<[u8; 32]>,
    /// A save may have reached this document. A reformulation is not a
    /// reason to submit it a second time.
    pub unverified_save: Option<[u8; 32]>,
    pub result: Vec<&'static str>,
    pub limits: Vec<&'static str>,
    pub destination: Option<(u64, u64)>,
    pub content: Vec<Value>,
    pub remaining: VecDeque<(Bound, bool)>,
    pub receipts: Vec<Trace>,
}

impl Work {
    pub fn start(plan: intent::Plan) -> Self {
        let mut work = Self {
            result: plan.names,
            pause_after: plan.pause_after,
            limits: plan.limits,
            remaining: plan.steps.into(),
            ..Default::default()
        };
        for (step, _) in &work.remaining {
            let source = match &step.binding {
                Some(snapshot::Binding::Pi(n)) => Source::Pi(*n),
                Some(snapshot::Binding::Demo) => Source::Demonstration,
                Some(snapshot::Binding::Launch(snapshot::Launch::Open(world::Open {
                    target: world::OpenTarget::Search(_) | world::OpenTarget::Site(_),
                    ..
                }))) => Source::Speech,
                _ if step.op == Operation::Type && step.expect == Evidence::Literal => {
                    Source::Speech
                }
                _ => continue,
            };
            work.content.push(Value {
                source,
                text: step.target.clone(),
            });
        }
        work
    }

    pub fn observed(&self) -> Option<&str> {
        self.content.iter().rev().find_map(|v| match v.source {
            Source::Screen { window, frame } if frame != 0 && window != 0 => Some(v.text.as_str()),
            _ => None,
        })
    }

    pub fn verified(&self) -> bool {
        !self.result.is_empty()
            && self.remaining.is_empty()
            && self.receipts.last().is_some_and(Trace::completed)
    }

    pub fn bind(&mut self, desktop: &world::Desktop) -> bool {
        let Some(id) = desktop.focused else {
            return false;
        };
        let current = (desktop.generation, id);
        *self.destination.get_or_insert(current) == current
    }

    pub fn permits(&self, step: &Bound) -> bool {
        !matches!(
            step.op,
            Operation::Activate | Operation::Edit | Operation::Send | Operation::Window
        ) || !understand::forbidden(&step.label(), &self.limits)
            && !understand::forbidden(&step.destination, &self.limits)
    }

    pub async fn editor(&mut self, controls: &mut dyn Controls, step: &Bound) -> bool {
        if !matches!(
            step.binding,
            Some(snapshot::Binding::Pi(_) | snapshot::Binding::EditorText)
        ) {
            return true;
        }
        let Some(d) = intent::workspace::wait_for_role(controls, "editor").await else {
            return false;
        };
        if !self.bind(&d) {
            return false;
        }
        let source = match step.binding {
            Some(snapshot::Binding::Pi(n)) => Source::Pi(n),
            _ => Source::Speech,
        };
        self.content
            .iter()
            .any(|v| v.source == source && v.text == step.target)
            && field(controls, None)
                .await
                .is_ok_and(|field| field.is_some())
            && controls.world().is_some_and(|now| {
                self.bind(&now)
                    && (source == Source::Speech
                        || now.field.is_some_and(|f| f.nonempty != Some(true)))
            })
    }

    pub async fn check_document(&self, controls: &mut dyn Controls, trace: &mut Trace) {
        let Some((generation, window)) = self.destination else {
            return;
        };
        let Some(value) = self
            .content
            .iter()
            .find(|v| matches!(v.source, Source::Pi(_)))
        else {
            return;
        };
        if holds(controls, &value.text, (generation, window)).await {
            trace.effect = Some(true);
            trace.outcome = Some(Outcome::Verified);
            trace.said.clear();
            trace.verified_ns = now_ns();
        } else {
            trace.visible_delivery = false;
            trace.effect = Some(false);
            trace.outcome = Some(Outcome::Unverified);
            trace.said = "I entered the digits, but couldn't verify them in the document.".into();
        }
    }
}

/// The worker may acknowledge focus just before the coordinator receives
/// the corresponding model revision. Wait for that revision without
/// pressing a second time or accepting a different keyboard destination.
pub(super) async fn after_focus(
    controls: &mut dyn Controls,
    before: &world::Desktop,
    window: u64,
) -> Option<Arc<world::Desktop>> {
    let until = Instant::now() + Duration::from_millis(300);
    loop {
        let d = snapshot::get(controls).await?;
        if d.generation != before.generation
            || d.focused != before.focused && d.focused != Some(window)
            || d.field.is_some_and(|f| f.protected)
        {
            return None;
        }
        if d.focused == Some(window)
            && d.field
                .is_some_and(|f| f.window.or(d.focused) == Some(window))
        {
            return Some(d);
        }
        if Instant::now() >= until {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
}

/// Focus is a separate, journaled input. Recheck the original target after
/// the press. A failed focus never falls back to typing in another window.
pub(super) async fn field(
    controls: &mut dyn Controls,
    target: Option<&str>,
) -> Result<Option<(u64, seat::FieldRef)>, &'static str> {
    field_near(controls, target, None).await
}

const SENT: &str =
    "The sent count went up while I was finding the text box. I stopped without typing.";
const UNCONFIRMED: &str =
    "I couldn't confirm the draft was still unsent. I stopped without typing.";

/// Never infer a successful focus from an application's unrelated response.
/// In particular a button can send a draft and then return focus to its
/// editor. A missing or old reading cannot clear a previous receipt count.
fn check_focus(
    before: &View,
    after: &View,
    window: u64,
    input_ns: u64,
) -> Result<(), &'static str> {
    if after.frame_ns <= before.frame_ns.max(input_ns)
        || !after.windows.iter().any(|w| w.id == window && w.focused)
        || after.focused_field.is_some_and(|f| f.protected)
    {
        return Err(UNCONFIRMED);
    }
    match (proof::sent_count(before), proof::sent_count(after)) {
        (Some(n), Some(m)) if m > n => Err(SENT),
        (Some(n), Some(m)) if m == n => Ok(()),
        (Some(_), _) | (None, Some(1..)) => Err(UNCONFIRMED),
        _ => Ok(()),
    }
}

async fn field_view(controls: &mut dyn Controls, window: u64) -> Option<View> {
    match controls.seat(Request::LookWindow(window)).await {
        Some(SeatReply::Look(Some(v)))
            if v.frame_ns > 0
                && v.windows.iter().any(|w| w.id == window)
                && !v.focused_field.is_some_and(|f| f.protected) =>
        {
            Some(v)
        }
        _ => None,
    }
}

const NOT_PRESSED: &str = "I couldn't find the place to type. I didn't press anything.";

/// Unlike a consequence mentioned in a sentence, the whole caption
/// must describe a delivery. OCR may drop a placeholder's ellipsis, so
/// "Reply body" and "Invite URL" must also fail without punctuation.
fn delivery_caption(words: &str) -> bool {
    if words.trim_end().ends_with(['.', '…', ':']) {
        return false;
    }
    let line = normal(words);
    let mut words = line.split_whitespace();
    matches!(
        words.next(),
        Some("send" | "submit" | "post" | "publish" | "reply" | "forward" | "invite")
    ) && matches!(
        words.next(),
        None | Some(
            "now"
                | "all"
                | "reply"
                | "message"
                | "email"
                | "invite"
                | "invitation"
                | "form"
                | "comment"
                | "post"
                | "review"
                | "response"
                | "update"
        )
    ) && words.next().is_none()
}

/// Focus has no delivery authority, even if a later, separately verified
/// step will send. Keep the observed geometry so the worker can reject
/// stale exclusions instead of applying them to a different layout.
fn exclusions(view: &View, window: u64) -> Vec<seat::ControlEvidence> {
    view.controls
        .iter()
        .filter(|c| {
            c.boxed
                && c.window.is_none_or(|owner| owner == window)
                && view
                    .labels
                    .iter()
                    .any(|l| l.number == c.number && delivery_caption(&l.words))
        })
        .cloned()
        .collect()
}

pub(super) async fn field_near(
    controls: &mut dyn Controls,
    target: Option<&str>,
    near: Option<&str>,
) -> Result<Option<(u64, seat::FieldRef)>, &'static str> {
    let Some(d) = controls.world() else {
        return Ok(None);
    };
    let Some(id) = target.map_or(d.focused, |name| snapshot::best(&d.window_candidates(name)))
    else {
        // Leave unresolved explicit window references to the seat's own
        // resolver (including a literal ending in "in ...").
        return Ok(None);
    };
    const MISSING: &str = "I couldn't focus the text box. I didn't type anything.";
    let current = |d: &world::Desktop| {
        d.field
            .filter(|f| f.window.or(d.focused) == Some(id) && d.focused == Some(id))
    };
    let field = match current(&d) {
        Some(field) => field,
        None => {
            if d.field.is_some_and(|f| f.protected) {
                return Err(MISSING);
            }
            let before = field_view(controls, id).await;
            let draft = near.is_some_and(|name| matches!(name, "reply" | "draft" | "message"))
                || before.as_ref().is_some_and(|v| {
                    proof::sent_count(v).is_some()
                        || v.labels.iter().any(|l| is_submission(&l.words))
                });
            if draft && before.is_none() {
                return Err(UNCONFIRMED);
            }
            if controls.world().is_none_or(|now| {
                now.generation != d.generation || now.focused != d.focused || now.field != d.field
            }) {
                return Err(MISSING);
            }
            let done = act(
                controls,
                Request::FocusField {
                    window: seat::WindowTarget::Id(id),
                    near: near.map(str::to_owned),
                    exclude: before
                        .as_ref()
                        .map(|v| exclusions(v, id))
                        .unwrap_or_default(),
                },
            )
            .await?;
            if matches!(done.reason, Some(seat::Reason::StaleExclusions)) {
                return Err(
                    "The window changed while I was looking for the place to type. I didn't press anything.",
                );
            }
            if draft
                && matches!(done.reason, Some(seat::Reason::NoField(_)))
                && done.times.input_ns == 0
            {
                return Err(NOT_PRESSED);
            }
            if draft && let Some(before) = before {
                let after = field_view(controls, id).await.ok_or(UNCONFIRMED)?;
                check_focus(&before, &after, id, done.times.input_ns)?;
            }
            if done.outcome != Outcome::Verified {
                return Err(MISSING);
            }
            let now = after_focus(controls, &d, id).await.ok_or(MISSING)?;
            current(&now).ok_or(MISSING)?
        }
    };
    if field.protected || field.surface == 0 {
        return Err(MISSING);
    }
    Ok(Some((
        id,
        seat::FieldRef {
            surface: field.surface,
            protected: false,
        },
    )))
}

pub(super) async fn holds(
    controls: &mut dyn Controls,
    expected: &str,
    destination: (u64, u64),
) -> bool {
    let same = |d: &world::Desktop| {
        d.generation == destination.0
            && d.focused == Some(destination.1)
            && d.field
                .is_some_and(|f| !f.protected && f.window.or(d.focused) == d.focused)
    };
    let until = Instant::now() + Duration::from_millis(600);
    loop {
        if !controls.world().is_some_and(|d| same(&d)) {
            return false;
        }
        if let Some(SeatReply::Done(done)) = controls
            .seat(Request::FieldHolds(seat::TypedText(expected.into())))
            .await
            && done.outcome == Outcome::Verified
            // Equal immediately, or equal after the worker refreshed
            // the application's one-edit-behind surrounding text.
            && matches!(done.count, 1 | 3)
        {
            return controls.world().is_some_and(|d| same(&d));
        }
        if Instant::now() >= until {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

impl Work {
    /// A detour may change the list order. Neither its old index nor an
    /// unrelated window becomes authority to write to it.
    pub fn selected(&self, d: &world::Desktop, title: &str) -> bool {
        let title = normal(title);
        !title.is_empty()
            && self.destination == d.focused.map(|id| (d.generation, id))
            && intent::workspace::ready(d, "ide")
            && d.focused_window().is_some_and(|w| {
                // A browser can append its name to the page title. Compare
                // complete caption components so “Build” cannot resume in
                // “Rebuild” or “Build notes”.
                w.title
                    .split(['—', '–', '|'])
                    .flat_map(|s| s.split(" - "))
                    .any(|part| normal(part) == title)
            })
    }

    pub fn same_thread(&self, d: &world::Desktop) -> bool {
        self.thread.as_deref().is_some_and(|t| self.selected(d, t))
    }

    pub async fn prepare_turn(
        &self,
        controls: &mut dyn Controls,
        step: &mut Bound,
    ) -> Result<(), &'static str> {
        const CHANGED: &str = "I couldn't verify the original thread. I didn't send the request.";
        if !controls.world().is_some_and(|d| self.same_thread(&d)) {
            return Err(CHANGED);
        }
        if step.op == Operation::Type {
            let (_, field) = field_near(controls, None, Some("message"))
                .await?
                .ok_or(CHANGED)?;
            // Focusing the composer can reveal a draft that was not in the
            // model when the request started. Leave that draft untouched.
            let d = controls
                .world()
                .filter(|d| self.same_thread(d))
                .ok_or(CHANGED)?;
            let editor = d
                .field
                .filter(|f| !f.protected && f.surface == field.surface)
                .ok_or(CHANGED)?;
            if editor.nonempty == Some(true) {
                return Err("There's already a draft in this thread. I left it unsent.");
            }
            step.target = format!(
                "Please give me a plan only. Do not edit any files. {}",
                step.target
            );
        }
        Ok(())
    }

    pub fn plan_turn(&self, words: &str) -> Option<intent::Plan> {
        static ASK: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
            regex::Regex::new(
            r"(?is)^(.+?)[.!,;\s]+(?:just\s+)?(?:ask|request)(?:\s+it)?\s+for\s+(?:a\s+)?plan(?:\s+only)?[.?!]*$"
        ).unwrap()
        });
        let _ = self.thread.as_ref()?;
        let request = ASK.captures(words)?.get(1)?.as_str().trim();
        if !intent::addressed(words)
            || request.is_empty()
            || request.contains(['"', '“', '”'])
            || !understand::limits(words).is_empty()
        {
            return None;
        }
        let mut plan = intent::Plan::default();
        let mut write = Bound::action(Operation::Type, request, "", Evidence::Literal);
        write.binding = Some(snapshot::Binding::PlanTurn);
        let mut send = Bound::action(Operation::Send, "Send", "", Evidence::Changed);
        send.binding = Some(snapshot::Binding::PlanTurn);
        plan.names.extend([
            "write the request for a plan",
            "send the planning request once",
        ]);
        plan.steps.extend([(write, false), (send, false)]);
        Some(plan)
    }

    pub fn resumed(&self, d: &world::Desktop) -> Option<intent::Plan> {
        let title = self.paused_title?;
        if !self.receipts.last().is_some_and(Trace::completed)
            || self.destination != d.focused.map(|id| (d.generation, id))
            || fingerprint(&d.focused_window()?.title) != title
        {
            return None;
        }
        Some(intent::Plan {
            steps: self.remaining.iter().cloned().collect(),
            ..Default::default()
        })
    }

    pub fn still_open(&self, d: &world::Desktop) -> bool {
        self.destination == d.focused.map(|id| (d.generation, id))
            && self.unverified_save.is_some_and(|title| {
                d.focused_window()
                    .is_some_and(|w| fingerprint(&w.title) == title)
            })
    }

    pub fn explain(&self) -> String {
        if self.unverified_save.is_some() {
            return "I couldn't verify the save, so the document is still open. Say “save again” to retry.".into();
        }
        if self.paused_title.is_some() {
            return "The document is saved. I'm waiting to close it.".into();
        }
        if self.thread.is_some() {
            return "The thread is selected. I haven't sent a request.".into();
        }
        if self.receipts.last().is_some_and(|r| r.needs_name) {
            return "The document still needs a name. I haven't closed it.".into();
        }
        if let Some(t) = self
            .receipts
            .last()
            .filter(|t| !t.completed() && !t.said.is_empty())
        {
            return t.said.clone();
        }
        format!(
            "I couldn't finish the request to {}.",
            self.result.join(", then ")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_excludes_only_delivery_buttons_in_the_target_window() {
        for (caption, boxed, width, owner, excluded) in [
            ("Invite URL…", true, 432, 7, false),
            ("Invite URL", true, 432, 7, false),
            ("Reply body...", true, 432, 7, false),
            ("Reply body", true, 432, 7, false),
            ("Send message…", true, 432, 7, false),
            ("Save draft", true, 87, 7, false),
            ("Calendar Invite", false, 206, 7, false),
            ("Send count 0", true, 140, 7, false),
            ("Send", false, 50, 7, false),
            ("Send", true, 87, 7, true),
            ("Send", true, 432, 7, true),
            ("Send invite", true, 108, 7, true),
            ("Reply", true, 98, 7, true),
            ("Post reply", true, 108, 7, true),
            ("Submit form", true, 112, 7, true),
            ("Forward message", true, 120, 7, true),
            ("Send", true, 87, 9, false),
        ] {
            let mut view = queue::tests::view(&[caption]);
            view.controls.push(seat::ControlEvidence {
                number: 1,
                output: 3,
                window: Some(owner),
                rect: [184, 252, width, 37],
                area: [168, 89, 464, 393],
                boxed,
                colour: None,
            });
            let actual = exclusions(&view, 7);
            assert_eq!(
                actual.len(),
                usize::from(excluded),
                "{caption} {boxed} {width} {owner}"
            );
            if excluded {
                assert_eq!(actual, view.controls);
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_draft_with_no_safe_field_gets_a_note_only_when_nothing_was_pressed() {
        use super::super::tests::Seat;
        let mut seat = Seat::default();
        seat.desktop = Some(Arc::new(world::Desktop {
            focused: Some(7),
            ..Default::default()
        }));
        let mut view = queue::tests::view(&["Send"]);
        view.frame_ns = 1;
        view.windows.push(seat::WindowInfo {
            id: 7,
            focused: true,
            title: "Reply".into(),
            output: 1,
            app_id: "mail".into(),
            bounds: [0, 0, 800, 600],
        });
        seat.script.extend([
            Some(SeatReply::Look(Some(view))),
            Some(SeatReply::Done(Done::because(
                Outcome::Refused,
                seat::Reason::NoField("reply".into()),
            ))),
        ]);
        let result = field_near(&mut seat, None, Some("reply")).await;
        assert_eq!(result, Err(NOT_PRESSED));
        assert!(seat.typed.is_empty());
        assert!(seat.presses.lock().unwrap().is_empty());
        let trace = Trace {
            kind: "check",
            outcome: Some(Outcome::Refused),
            said: NOT_PRESSED.into(),
            ..Default::default()
        };
        assert!(matches!(
            Reply::result(NOT_PRESSED, &[trace]).kind,
            Kind::Note
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn a_verified_focus_that_changed_the_sent_count_stops_before_typing() {
        use super::super::tests::Seat;
        let mut seat = Seat::default();
        seat.desktop = Some(Arc::new(world::Desktop {
            focused: Some(7),
            ..Default::default()
        }));
        let picture = |frame, line| {
            let mut view = queue::tests::view(&[line]);
            view.frame_ns = frame;
            view.windows.push(seat::WindowInfo {
                id: 7,
                focused: true,
                title: "Reply".into(),
                output: 1,
                app_id: "mail".into(),
                bounds: [0, 0, 800, 600],
            });
            Some(SeatReply::Look(Some(view)))
        };
        seat.script.extend([
            picture(1, "Sent: 3"),
            Some(SeatReply::Done(Done {
                times: seat::Times {
                    input_ns: 2,
                    ..Default::default()
                },
                ..Done::refused(Outcome::Verified)
            })),
            picture(3, "Sent: 4"),
        ]);
        assert_eq!(field_near(&mut seat, None, Some("reply")).await, Err(SENT));
        assert!(seat.script.is_empty());
        assert_eq!(seat.inputs, 1);
        assert!(seat.typed.is_empty());
    }

    #[test]
    fn focusing_must_not_send_or_lose_the_previously_visible_receipt_count() {
        let view = |frame, window, line| {
            let mut v = queue::tests::view(&[line]);
            v.frame_ns = frame;
            v.windows.push(seat::WindowInfo {
                id: window,
                focused: true,
                title: "Mail".into(),
                output: 1,
                app_id: "mail".into(),
                bounds: [0, 0, 800, 600],
            });
            v
        };
        for (frame, window, line, outcome) in [
            (4, 7, "Sent: 1", Ok(())),
            (4, 7, "Sent: 2", Err(SENT)),
            (4, 7, "Sent: 4", Err(SENT)),
            (4, 7, "Sent: 0", Err(UNCONFIRMED)),
            (4, 7, "Reply", Err(UNCONFIRMED)),
            (3, 7, "Sent: 1", Err(UNCONFIRMED)),
            (4, 8, "Sent: 1", Err(UNCONFIRMED)),
        ] {
            assert_eq!(
                check_focus(&view(1, 7, "Sent: 1"), &view(frame, window, line), 7, 3),
                outcome,
                "{line} window {window}, frame {frame}"
            );
        }
    }
}
