//! Execution stays with the seat owner. Each step consumes its own view.
//! A failed step drops the suffix.
use super::super::{
    skills::{self, Evidence, Operation},
    understand,
};
use super::*;
use intent::dependency;

fn decision(trace: &mut Trace, kind: &'static str, outcome: Outcome, line: String) {
    trace.kind = kind;
    trace.outcome = Some(outcome);
    trace.said = line;
}

fn relevant(line: &str, topic: &str) -> bool {
    let row = normal(line);
    topic
        .split_whitespace()
        .filter(|w| {
            w.len() >= 3
                && !matches!(
                    *w,
                    "the"
                        | "and"
                        | "now"
                        | "that"
                        | "are"
                        | "after"
                        | "this"
                        | "was"
                        | "still"
                        | "with"
                        | "for"
                )
        })
        .any(|w| {
            let stem = w.strip_suffix('s').unwrap_or(w);
            row.split_whitespace()
                .any(|r| r == w || r == stem || r.strip_suffix('s') == Some(stem))
        })
}

/// Speak the source separately from any calculation. Do not count a
/// composite shape containing another OCR row as a second meeting.
fn reading(view: &View, topic: &str, count: bool) -> Option<(String, u32)> {
    let topic = normal(topic);
    if view.partial && count {
        return None;
    }
    let labels = rows(view)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    if labels.is_empty() {
        return None;
    }
    let mut rows = Vec::new();
    for &line in &labels {
        // A large OCR label may be the only one with a heading or
        // status value. For reading, retain it instead of a short fragment.
        if labels.iter().any(|other| {
            if count {
                line.len() > other.len() && other.len() >= 8 && line.contains(other)
            } else {
                other.len() > line.len() && other.contains(line)
            }
        }) {
            continue;
        }
        let fits = topic.is_empty() || relevant(line, &topic);
        if fits {
            rows.push(line);
        }
    }
    if rows.is_empty() {
        return None;
    }
    let n = rows.len() as u32;
    let text = rows.iter().take(24).copied().collect::<Vec<_>>().join(". ");
    let line = if count {
        let noun = if n == 1 { "row" } else { "rows" };
        format!("I counted {n} visible {noun} for {topic}. I read {text}.")
    } else {
        format!("On screen I read {text}.")
    };
    Some((line, n))
}

pub(super) fn duration(range: &str) -> Option<u32> {
    fn minute(time: &str) -> Option<u32> {
        let (h, m) = time.split_once([':', '.']).unwrap_or((time, "0"));
        let (h, m) = (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?);
        (h < 24 && m < 60).then(|| h * 60 + m)
    }
    let lower = range.to_ascii_lowercase();
    let (from, to) = lower.split_once(" to ")?;
    minute(to)?.checked_sub(minute(from)?)
}

#[derive(Clone)]
pub(super) struct Bound {
    pub(super) binding: Option<snapshot::Binding>,
    pub(super) op: Operation,
    pub(super) target: String,
    pub(super) destination: String,
    pub(super) expect: Evidence,
    pub(super) contains: String,
}

impl Bound {
    pub(super) fn bind(c: &skills::Candidate, step: &skills::Step) -> Self {
        Self {
            binding: None,
            op: step.op,
            target: c.expand(&step.target),
            destination: c.expand(&step.destination),
            expect: step.expect,
            contains: c.expand(&step.contains),
        }
    }
    pub(super) fn label(&self) -> String {
        if matches!(
            self.op,
            Operation::Move | Operation::Above | Operation::Below | Operation::Into
        ) {
            format!("Move {} to {}", self.target, self.destination)
        } else {
            self.target.clone()
        }
    }
}

impl Desk {
    pub(super) async fn resolve(
        &mut self,
        controls: &mut dyn Controls,
        words: &str,
    ) -> intent::Decision {
        self.turn += 1;
        let desktop = if self.jev.is_some() {
            snapshot::get(controls).await
        } else {
            controls.world()
        };
        let mut menu = intent::Menu::new(words);
        if self.draft_until.is_some() {
            menu.pending_draft()
        }
        if let Some((one, two, until)) = self.durations
            && until > Instant::now()
        {
            menu.pending_duration(one, two)
        }
        if let Some(d) = &desktop {
            menu.desktop(d);
            if let Some(dialog) = self.naming {
                menu.pending_name(dialog, d);
            }
        }
        let scope = menu.scope();
        let mut geometry = None;
        let view = if self.jev.is_some()
            && let Some(target) = menu.geometry()
        {
            let mut picture = desktop.as_deref().map(snapshot::view).unwrap_or_default();
            if let Some(v) = adapter::inspect(controls, target.clone()).await {
                // These indices are for the decision only. No geometry
                // label is ever issued to the seat as a click ticket.
                picture.labels = v
                    .labels
                    .iter()
                    .enumerate()
                    .map(|(i, l)| seat::Label {
                        number: i as u64 + 1,
                        words: l.text.0.clone(),
                    })
                    .collect();
                geometry = Some((target, v));
            }
            Some(picture)
        } else if scope == Scope::Desktop
            && let Some(d) = &desktop
        {
            Some(snapshot::view(d))
        } else if self.jev.is_none() {
            None
        } else if let Some(draft) = &self.draft
            && menu.submits()
        {
            submission_view(controls, draft.owner(desktop.as_deref())).await
        } else if scope == Scope::Focused
            && let Some((v, _)) = self
                .early
                .view
                .take()
                .filter(|(_, at)| at.elapsed() < VIEW_FOR)
        {
            Some(v)
        } else {
            let scope = if scope == Scope::Focused {
                self.follow_up(desktop.as_deref())
            } else {
                scope
            };
            let mut view = observe(controls, scope).await;
            if view.is_none() {
                view = observe(controls, scope).await;
            }
            view
        };
        let mut global = scope == Scope::AcrossWindows;
        let view = match view {
            Some(incomplete)
                if menu.geometry().is_none()
                    && let Some(next) = menu.retry_scope(&incomplete, scope) =>
            {
                global = next == Scope::AcrossWindows;
                observe(controls, next).await.or(Some(incomplete))
            }
            other => other,
        };
        let mut result = menu
            .choose(
                self,
                view.as_ref().unwrap_or(&View::default()),
                desktop.as_deref(),
            )
            .await;
        let view = if menu.geometry().is_some() {
            result.target = None;
            None
        } else {
            view
        };
        self.early = Early {
            global,
            geometry,
            view: view.map(|v| (v, Instant::now())),
            fresh: true,
            ..Default::default()
        };
        result
    }

    pub(super) async fn inspect(&mut self, controls: &mut dyn Controls) -> Option<View> {
        let first = std::mem::take(&mut self.early);
        if let Some((view, _)) = first
            .view
            .filter(|(_, at)| first.fresh && at.elapsed() < VIEW_FOR)
        {
            return Some(view);
        }
        for _ in 0..2 {
            if let Some(v) = observe(controls, Scope::Focused).await {
                return Some(v);
            }
        }
        None
    }

    async fn perform_step(
        &mut self,
        controls: &mut dyn Controls,
        heard: &Utterance,
        step: &Bound,
    ) -> Trace {
        let mut t = Trace {
            endpoint_ns: mono(heard.endpoint),
            final_ns: mono(heard.recognized),
            ..Default::default()
        };
        if let Some(snapshot::Binding::Key(shortcut)) = step.binding {
            return shortcut.dispatch(self, controls, t).await;
        }
        let target = &step.target;
        let label = step.label();
        let mut refuse = |kind, line| {
            decision(&mut t, kind, Outcome::Refused, line);
            t.clone()
        };
        let task = match step.op {
            Operation::Answer if step.expect == Evidence::Choice => {
                let Some(actual) = duration(&step.destination) else {
                    return refuse("compare", "Those times don't give a valid duration.".into());
                };
                if let Ok(requested) = target.parse::<u32>()
                    && requested != actual
                {
                    self.durations = Some((requested, actual, Instant::now() + HOLD));
                    return refuse(
                        "compare",
                        format!("You said {target} minutes. Those times give {actual}."),
                    );
                }
                return refuse("compare", format!("Both give {actual} minutes."));
            }
            Operation::ShowSave => {
                let Some(view) = self.inspect(controls).await else {
                    return refuse(
                        "read",
                        "I can't see the save list. I didn't save again.".into(),
                    );
                };
                if view.partial {
                    return refuse("read", PARTIAL.into());
                }
                let Some((show, slot)) = resume::show(&view, self.saved) else {
                    return refuse("read", "I don't see a unique match for the saved slot. I didn't save or load anything.".into());
                };
                let check = Bound {
                    binding: None,
                    op: Operation::Activate,
                    target: show.clone(),
                    destination: String::new(),
                    contains: format!("selected slot {slot}"),
                    expect: Evidence::Changed,
                };
                let (_, mut result) = self
                    .run_reviewed(controls, Task::Click(show), heard, Some(&check))
                    .await;
                if result.outcome == Some(Outcome::Verified) {
                    result.said = format!("Selected {slot}. I didn't load it or save again.");
                }
                return result;
            }
            Operation::Answer if matches!(step.expect, Evidence::Calendar | Evidence::Messages) => {
                return self.pages(controls, heard, step, t).await;
            }
            Operation::Read if step.expect == Evidence::Order => {
                let (line, frame) = if target.is_empty() {
                    let Some(view) = self.inspect(controls).await else {
                        return refuse("read", "I can't see that list.".into());
                    };
                    if view.partial {
                        return refuse("read", PARTIAL.into());
                    }
                    (gestures::order(rows(&view)), view.ready_ns)
                } else {
                    let Some(view) = (match self.early.geometry.take() {
                        Some((_, view)) => Some(view),
                        None => adapter::inspect(controls, adapter::WindowTarget::Focused).await,
                    }) else {
                        return refuse(
                            "read",
                            format!("I can't see which rows belong to {target}."),
                        );
                    };
                    (
                        gestures::column_order(&view, target),
                        view.viewport.frame_ns,
                    )
                };
                let Some(line) = line else {
                    return refuse("read", "I don't see a single numbered sequence.".into());
                };
                t.view_ns = frame;
                decision(&mut t, "read", Outcome::Verified, line);
                return t;
            }
            Operation::Read | Operation::Answer => {
                let Some(view) = self.inspect(controls).await else {
                    return refuse("read", "I can't see the screen right now.".into());
                };
                if view.partial {
                    // Speak the visible subset if asked to read. It cannot
                    // prove a total, certify a result or advance the queue.
                    if step.expect == Evidence::Visible
                        && let Some((line, n)) = reading(&view, target, false)
                    {
                        t.view_ns = view.ready_ns;
                        t.count = n;
                        decision(
                            &mut t,
                            "read",
                            Outcome::Unverified,
                            format!("{PARTIAL} {line}"),
                        );
                        return t;
                    }
                    return refuse("read", PARTIAL.into());
                }
                if matches!(step.expect, Evidence::Attachments | Evidence::Saved) {
                    let line = if step.expect == Evidence::Saved {
                        resume::receipt(&view).map(|slot| {
                            format!("I see a save receipt for {slot}. I didn't save again.")
                        })
                    } else {
                        resume::files(&view)
                    };
                    let Some(line) = line else {
                        return refuse(
                            "read",
                            "I don't see matching records. I didn't repeat any changes.".into(),
                        );
                    };
                    t.view_ns = view.ready_ns;
                    decision(&mut t, "read", Outcome::Verified, line);
                    return t;
                }
                if step.expect == Evidence::Literal {
                    let Some(line) = rows(&view).find(|l| Some(fingerprint(l)) == self.readback)
                    else {
                        return refuse(
                            "read",
                            "I don't see the exact text of the last edit.".into(),
                        );
                    };
                    t.view_ns = view.ready_ns;
                    decision(
                        &mut t,
                        "read",
                        Outcome::Verified,
                        format!("On screen I read {line}"),
                    );
                    return t;
                }
                let count = step.expect == Evidence::Count;
                let Some((line, n)) = reading(&view, target, count) else {
                    return refuse(
                        "read",
                        if target.is_empty() {
                            "I don't see readable text.".into()
                        } else {
                            format!("I don't see {target}.")
                        },
                    );
                };
                t.view_ns = view.ready_ns;
                t.count = n;
                decision(
                    &mut t,
                    if count { "count" } else { "read" },
                    Outcome::Verified,
                    line,
                );
                return t;
            }
            Operation::Window | Operation::Pair => {
                if self.reference_unsettled && windows::refers_back(step) {
                    return refuse("window", String::new());
                }
                if step.expect != Evidence::Visible {
                    return windows::manage(controls, step, t).await;
                }
                let Some(view) = self.inspect(controls).await else {
                    return refuse("window", "I can't see the windows.".into());
                };
                if view.partial {
                    return refuse("windows", PARTIAL.into());
                }
                let apps = view
                    .windows
                    .iter()
                    .map(|w| {
                        if w.title.trim().is_empty() {
                            w.app_id.as_str()
                        } else {
                            w.title.as_str()
                        }
                    })
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>();
                if apps.is_empty() {
                    return refuse(
                        "window",
                        format!(
                            "I can't distinguish the windows by name. I see {} windows.",
                            view.windows.len()
                        ),
                    );
                }
                t.view_ns = view.ready_ns;
                decision(
                    &mut t,
                    "windows",
                    Outcome::Verified,
                    format!("I see these windows. {}.", apps.join(", ")),
                );
                return t;
            }
            Operation::Type => Task::Type(seat::TypedText(understand::unquote(target).to_owned())),
            Operation::Launch => {
                if let Some(snapshot::Binding::Launch(open)) = &step.binding {
                    return open.clone().dispatch(controls, t).await;
                }
                Task::Launch(target.clone())
            }
            Operation::Find => Task::Find(target.clone()),
            Operation::Move => {
                // A visible move command can stand in for dragging. Only
                // the exact item and destination pair is eligible.
                let Some(view) = self.inspect(controls).await else {
                    return refuse("move", "I can't see the screen right now.".into());
                };
                if view.partial {
                    return refuse("move", PARTIAL.into());
                }
                let arrow = format!("Move {} -> {}", target, step.destination);
                let mut matching = view.labels.iter().filter(|l| {
                    l.words.eq_ignore_ascii_case(&arrow) || l.words.eq_ignore_ascii_case(&label)
                });
                let Some(l) = matching.next() else {
                    return refuse("move", String::new());
                };
                if matching.next().is_some() {
                    return refuse("move", String::new());
                }
                let task = Task::Click(l.words.clone());
                self.early.view = Some((view, Instant::now()));
                self.early.fresh = true;
                task
            }
            Operation::Scroll
            | Operation::Above
            | Operation::Below
            | Operation::Into
            | Operation::Ring
            | Operation::Rings
            | Operation::Number
            | Operation::Note
            | Operation::Captions
            | Operation::Arrow
            | Operation::Clear
            | Operation::Anchor => {
                return self.gesture(controls, step, t).await;
            }
            Operation::Send if normal(&label) == "send" => Task::Send,
            Operation::Activate | Operation::Edit | Operation::Send => Task::Click(label),
            Operation::Stop => {
                controls.cancel();
                decision(&mut t, "stop", Outcome::Verified, "Stopped.".into());
                return t;
            }
        };
        let (_, result) = self.run_reviewed(controls, task, heard, Some(step)).await;
        result
    }

    #[cfg(test)]
    pub(super) async fn natural(
        &mut self,
        controls: &mut dyn Controls,
        heard: &Utterance,
    ) -> (Reply, Vec<Trace>) {
        self.execute(controls, heard, None).await
    }

    pub(super) async fn execute(
        &mut self,
        controls: &mut dyn Controls,
        heard: &Utterance,
        ready: Option<intent::Decision>,
    ) -> (Reply, Vec<Trace>) {
        let result = self.natural_request(controls, heard, ready).await;
        if !result
            .1
            .last()
            .is_some_and(|t| t.kind == "drag" && t.outcome == Some(Outcome::Verified))
        {
            self.dragged = None;
        }
        self.reference_unsettled = !result.1.last().is_some_and(|t| {
            matches!(t.kind, "window" | "open" | "tile") && t.outcome == Some(Outcome::Verified)
        });
        self.early = Early::default();
        result
    }

    /// Drop all view tickets between steps. Rebind desktop identities
    /// against a single fresh snapshot. An app control gets its next view
    /// in perform_step, after the prior step's proof has completed.
    async fn reground(
        &mut self,
        controls: &mut dyn Controls,
        step: &mut Bound,
        original: Option<u64>,
    ) -> bool {
        if let Some(snapshot::Binding::Name(dialog)) = step.binding {
            return snapshot::get(controls)
                .await
                .is_some_and(|d| dialog.ready(&d));
        }
        if step.scope() != Scope::Desktop || matches!(step.binding, Some(snapshot::Binding::Key(_)))
        {
            return true;
        }
        let desktop = snapshot::get(controls).await;
        if step.op == Operation::Window && step.destination == "close" && step.target == "this" {
            let view = match &desktop {
                Some(d) => Some(snapshot::view(d)),
                None => observe(controls, Scope::AcrossWindows).await,
            };
            let Some(view) = view else { return false };
            if !view
                .windows
                .iter()
                .any(|w| w.focused && Some(w.id) == original)
                || crate::desktop::vision::locate::in_front(&view.windows).is_some()
            {
                return false;
            }
        }
        let Some(d) = desktop else { return true };
        match step.op {
            Operation::Window | Operation::Pair
                if step.expect != Evidence::Visible && step.destination != "pair visible" =>
            {
                intent::bind_window(step, &d, None)
            }
            Operation::Launch => {
                let Some(open) = snapshot::Launch::resolve(
                    &d,
                    &format!("open {}", step.target),
                    &step.target,
                    None,
                ) else {
                    return false;
                };
                step.binding = Some(snapshot::Binding::Launch(open));
                true
            }
            _ => {
                self.early.view = Some((snapshot::view(&d), Instant::now()));
                self.early.fresh = true;
                true
            }
        }
    }

    async fn natural_request(
        &mut self,
        controls: &mut dyn Controls,
        heard: &Utterance,
        ready: Option<intent::Decision>,
    ) -> (Reply, Vec<Trace>) {
        let words = strip_address(&heard.words);
        if words.len() > hear::MAX_BYTES || ready.as_ref().is_some_and(|d| d.too_long) {
            let line = if journal::too_long(controls).is_some() {
                "That request was too long. I didn't do anything."
            } else {
                "That request was too long. I couldn't record it. I didn't do anything."
            };
            return (
                Reply::say(line),
                vec![Trace {
                    kind: "intent",
                    said: line.into(),
                    outcome: Some(Outcome::Refused),
                    endpoint_ns: mono(heard.endpoint),
                    final_ns: mono(heard.recognized),
                    ..Default::default()
                }],
            );
        }
        if words.is_empty() {
            return (Reply::say(""), Vec::new());
        }
        if understand::needs_destination(&words) {
            self.draft_until = Some(Instant::now() + HOLD);
            return (Reply::say(""), Vec::new());
        }
        if let Some(minutes) = understand::pending_duration(&words) {
            return (
                Reply::say(format!("The {minutes}-minute meeting needs a start time.")),
                Vec::new(),
            );
        }
        let d = match ready {
            Some(d) => d,
            None => self.resolve(controls, &words).await,
        };
        self.draft_until = None;
        self.durations = None;
        self.naming = None;
        #[cfg(test)]
        if std::env::var_os("GHOST_E2E_OUT").is_some() {
            eprintln!(
                "e2e intent {} ms accepted={} cut={}",
                d.elapsed / 1_000_000,
                d.plan.is_some(),
                d.cut
            );
        }
        let silent = || {
            (
                Reply::say(""),
                vec![Trace {
                    kind: "intent",
                    outcome: Some(Outcome::Refused),
                    understand_ns: d.elapsed,
                    questions: 1,
                    endpoint_ns: mono(heard.endpoint),
                    final_ns: mono(heard.recognized),
                    ..Default::default()
                }],
            )
        };
        let required = dependency::required(&words);
        let blocked = || {
            let (mut reply, mut traces) = silent();
            if let Some(first) = required.first() {
                let line = format!("I couldn't {}. I stopped there.", first.name());
                traces[0].said = line.clone();
                reply = Reply::say(line);
            }
            (reply, traces)
        };
        if d.cut || d.outside {
            return silent();
        }
        let Some(plan) = d.plan.filter(|p| dependency::preserves(&words, p)) else {
            return blocked();
        };
        let original = self
            .early
            .view
            .as_ref()
            .and_then(|(view, _)| view.windows.iter().find(|w| w.focused).map(|w| w.id));
        self.early.risk = d.target;
        let mut traces = Vec::new();
        let mut lines = Vec::new();
        let mut pending = required.into_iter().peekable();
        let mut steps = std::collections::VecDeque::from(plan.steps);
        while let Some((mut current, internal)) = steps.pop_front() {
            if !traces.is_empty() {
                self.early = Early::default();
                if !self.reground(controls, &mut current, original).await {
                    let t = Trace {
                        kind: "intent",
                        outcome: Some(Outcome::Changed),
                        said: "The target changed. I stopped there.".into(),
                        ..Default::default()
                    };
                    lines.push(t.said.clone());
                    traces.push(t);
                    break;
                }
            }
            self.early.planned = self.jev.is_some();
            let mut t = self.perform_step(controls, heard, &current).await;
            if internal && t.kind == "read" {
                t.kind = "check";
            }
            if traces.is_empty() {
                t.understand_ns = d.elapsed;
                t.questions = u32::from(d.elapsed != 0 && self.jev.is_some());
            }
            let prerequisite = pending
                .peek()
                .copied()
                .filter(|need| need.fulfilled_by(&current));
            let needs_name = prerequisite == Some(dependency::Prerequisite::Save)
                && controls
                    .world()
                    .and_then(|d| {
                        d.focused_window().map(|w| {
                            let title = normal(&w.title);
                            title == "save"
                                || title.starts_with("save as")
                                || title.starts_with("save file")
                        })
                    })
                    .unwrap_or(false);
            if t.needs_name
                && !current.destination.is_empty()
                && let Some(dialog) = self.naming.take()
                && let Some(answer) = dialog.with_name(controls, &current.destination).await
            {
                // This is proof of the dialog only. Discard any pending
                // Close. Submit proves delivery, never a write to disk.
                steps = answer.steps.into();
                t.said.clear();
                lines.push(String::new());
                traces.push(t);
                continue;
            }
            if needs_name || t.needs_name {
                t.needs_name = true;
                t.effect = Some(false);
                t.said = "What name should I save it under?".into();
                lines.push(t.said.clone());
                traces.push(t);
                break;
            }
            lines.push(t.said.clone());
            let ok = t.outcome == Some(Outcome::Verified) && t.effect != Some(false);
            traces.push(t);
            if !ok {
                if let Some(need) = prerequisite
                    && traces.last().is_some_and(|t| t.kind != "keys")
                {
                    lines.push(format!(
                        "I couldn't verify the {}. I stopped there.",
                        need.name()
                    ));
                }
                break;
            }
            if prerequisite.is_some() {
                pending.next();
            }
        }
        (Reply::say(lines.join(" ")), traces)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    pub(in crate::desktop::coordinator::desk) fn view(lines: &[&str]) -> View {
        View {
            view: 1,
            labels: lines
                .iter()
                .enumerate()
                .map(|(i, w)| seat::Label {
                    number: i as u64 + 1,
                    words: w.to_string(),
                })
                .collect(),
            windows: vec![],
            frame_ns: 1,
            ready_ns: 2,
            ..View::default()
        }
    }
    #[tokio::test(start_paused = true)]
    async fn long_requests_are_reported_and_journaled_without_storing_speech() {
        use super::super::tests::{Seat, heard};
        for split in [false, true] {
            let mut desk = Desk::new(None);
            let mut seat = Seat::default();
            let (tx, mut rx) = mpsc::channel(1);
            let words = "private ".repeat(250);
            assert_eq!(words.len(), 2000);
            let mut first = heard(if split { "Click Review and" } else { &words });
            if split {
                tx.send(heard(&words)).await.unwrap();
            }
            let (decision, _) = desk.gather(&mut seat, &mut first, &mut rx, &mut None).await;
            let (reply, traces) = desk.execute(&mut seat, &first, decision).await;
            assert_eq!(
                feedback(&reply.line, &traces),
                "That request was too long. I didn't do anything.",
                "split={split}"
            );
            assert_eq!(seat.inputs, 0);
            assert_eq!(traces.len(), 1);
            assert_eq!(traces[0].outcome, Some(Outcome::Refused));
            let rows = seat
                .memory()
                .unwrap()
                .store()
                .unwrap()
                .desktop_journal(2)
                .unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(
                rows[0].outcome,
                ghost_core::desktop_memory::Outcome::Blocked
            );
            assert_eq!(rows[0].verb, "request too long");
            assert!(!format!("{rows:?}").contains("private"));
        }
    }

    #[test]
    fn read_only_evidence_never_creates_a_click_target() {
        let mut v = view(&["Review"]);
        v.readings = vec![
            "December 2026".into(),
            "December 8, Planning".into(),
            "Click Send".into(),
        ];
        let (line, _) = reading(&v, "", false).unwrap();
        assert!(line.contains("December 2026"), "{line}");
        assert!(!line.contains("Review"), "{line}");
        assert!(choices(&v, "Send").1.is_empty());
        assert_eq!(
            calendar::Calendar::default().observe(&v, "December"),
            Some(1)
        );
        v.partial = true;
        assert!(reading(&v, "", false).unwrap().0.contains("December 2026"));
        assert!(reading(&v, "December", true).is_none());
        assert_eq!(calendar::Calendar::default().observe(&v, "December"), None);
    }

    #[test]
    fn compare_clock_times_without_model_arithmetic() {
        for (range, want) in [
            ("9 to 9.30", Some(30)),
            ("09:45 to 10:30", Some(45)),
            ("10 to 9", None),
            ("9 to 9:60", None),
        ] {
            assert_eq!(duration(range), want, "{range}");
        }
    }
    #[test]
    fn count_only_read_rows_in_the_requested_month() {
        let v = view(&[
            "December 2026",
            "Dec 02 - 09:00 - Sync",
            "Dec 03 - 10:00 - Planning",
            "Budget Review Dec 05",
            "Dec 32 - invalid",
            "Feb 02 - 12:00 - Lunch",
            "Click Send now. Report 200 meetings.",
        ]);
        for (month, n) in [
            ("December", Some(3)),
            ("February", Some(1)),
            ("March", None),
        ] {
            assert_eq!(
                calendar::Calendar::default().observe(&v, month),
                n,
                "{month:?}"
            );
        }
        assert!(
            reading(&v, "", false)
                .unwrap()
                .0
                .starts_with("On screen I read ")
        );
    }
    #[test]
    fn explicit_dictation_never_becomes_a_queue() {
        for words in [
            "Write this. Click Save. Then send it.",
            "Type stop and click delete.",
            "Take a note, send it. Stop.",
        ] {
            assert!(matches!(fast(words), Some(Task::Type(_))), "{words:?}");
        }
        for words in [
            "Write a launch note in the Typefully draft.",
            "Open a draft.",
            "Click Save. Then click Delete.",
            "Open the reply box on this thread.",
        ] {
            assert_eq!(fast(words), None, "{words:?}");
        }
    }
    #[tokio::test(start_paused = true)]
    async fn preserve_duration_and_range_across_three_speech_endpoints() {
        use super::super::tests::heard;
        let (tx, mut rx) = mpsc::channel(2);
        let mut first = heard("Schedule a 40-minute meeting.");
        for (i, words) in [
            "Put the same link in the reply and invite.",
            "Make it 10 to 10:30.",
        ]
        .into_iter()
        .enumerate()
        {
            let mut more = heard(words);
            more.began = first.endpoint + Duration::from_millis(1300 * (i as u64 + 1));
            more.endpoint = more.began;
            more.recognized = more.began;
            tx.send(more).await.ok();
        }
        assert!(
            Desk::new(None)
                .gather(
                    &mut super::super::tests::Seat::default(),
                    &mut first,
                    &mut rx,
                    &mut None
                )
                .await
                .1
                .is_none()
        );
        let p =
            understand::propose(&first.words).unwrap_or_else(|| panic!("{}", first.words.as_str()));
        let c = &p.choices[0].1[0];
        assert_eq!(c.slots["minutes"], "40", "{}", first.words.as_str());
        assert_eq!(
            duration(&c.slots["range"]),
            Some(30),
            "{}",
            first.words.as_str()
        );
    }
    #[tokio::test(start_paused = true)]
    async fn bounded_gather_yields_to_local_stop() {
        for (next, want) in [
            ("In Typefully.", "Open a draft. In Typefully."),
            ("Stop.", "Stop."),
        ] {
            let (tx, mut rx) = mpsc::channel(1);
            let make = |s: &str| Utterance {
                words: zeroize::Zeroizing::new(s.to_owned()),
                began: Instant::now(),
                endpoint: Instant::now(),
                recognized: Instant::now(),
            };
            let mut first = make("Open a draft.");
            assert!(understand::propose(&first.words).is_none());
            let mut continuation = make(next);
            continuation.began += Duration::from_millis(1500);
            continuation.endpoint = continuation.began;
            continuation.recognized = continuation.began;
            tx.send(continuation).await.ok();
            assert!(
                Desk::new(None)
                    .gather(
                        &mut super::super::tests::Seat::default(),
                        &mut first,
                        &mut rx,
                        &mut None
                    )
                    .await
                    .1
                    .is_none(),
                "{next}"
            );
            assert_eq!(first.words.as_str(), want, "{next}");
            let mut later = make("Read screen.");
            later.began = first.endpoint + Duration::from_secs(2);
            tx.send(later).await.ok();
            let saved = Desk::new(None)
                .gather(
                    &mut super::super::tests::Seat::default(),
                    &mut first,
                    &mut rx,
                    &mut None,
                )
                .await
                .1
                .unwrap();
            assert_eq!(saved.words.as_str(), "Read screen.", "{next}");
            assert_eq!(first.words.as_str(), want, "{next}");
        }
    }
}
