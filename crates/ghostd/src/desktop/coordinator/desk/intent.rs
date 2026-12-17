//! A menu is evidence, never a command. Send words and a short numbered
//! picture once. Bind choices back into reviewed steps on the same picture.
use super::super::skills::{Evidence, Operation};
use super::queue::Bound;
use super::*;
use crate::desktop::vision::locate;
use serde_json::{Value, json};
use snapshot::{Binding, Launch};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Scope {
    Desktop,
    Focused,
    Window(u64),
    AcrossWindows,
}

impl Bound {
    pub(super) fn action(op: Operation, target: &str, destination: &str, expect: Evidence) -> Self {
        Self {
            binding: None,
            op,
            target: target.into(),
            destination: destination.into(),
            expect,
            contains: String::new(),
        }
    }

    pub(super) fn scope(&self) -> Scope {
        if matches!(
            self.binding,
            Some(Binding::Key(_) | Binding::NewDocument | Binding::Pi(_))
        ) {
            return Scope::Desktop;
        }
        match self.op {
            Operation::Window | Operation::Pair | Operation::Launch | Operation::Stop => {
                Scope::Desktop
            }
            Operation::Find if self.destination == "all windows" => Scope::AcrossWindows,
            _ => Scope::Focused,
        }
    }

    /// Geometry is itself a scoped optical observation. Drags and marks
    /// consume it directly, without a preceding button-ticket Look.
    pub(super) fn geometry(&self) -> Option<seat::WindowTarget> {
        use Operation::*;
        match self.op {
            Anchor => Some(seat::WindowTarget::Named(self.target.clone())),
            Above | Below | Into | Scroll | Ring | Rings | Number | Note | Captions | Arrow => {
                Some(seat::WindowTarget::Focused)
            }
            Read if self.expect == Evidence::Order && !self.target.is_empty() => {
                Some(seat::WindowTarget::Focused)
            }
            _ => None,
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct Plan {
    pub(super) names: Vec<&'static str>,
    pub steps: Vec<(Bound, bool)>,
    pub(super) limits: Vec<&'static str>,
    pub(super) pause_after: Option<usize>,
}

impl Plan {
    fn one(name: &'static str, step: Bound) -> Self {
        Self {
            names: vec![name],
            steps: vec![(step, false)],
            limits: vec![],
            pause_after: None,
        }
    }

    fn task(task: Task) -> Self {
        use Operation::*;
        let changed = Evidence::Changed;
        match task {
            Task::Click(l) => Self::one(
                "select a visible control",
                Bound::action(Activate, &l, "", changed),
            ),
            Task::Launch(l) => Self::one("start an app", Bound::action(Launch, &l, "", changed)),
            Task::Send => Self::one(
                "send the current draft",
                Bound::action(Send, "send", "", changed),
            ),
            Task::Type(t) => Self::one(
                "type literal text",
                Bound::action(Type, &t.0, "", Evidence::Literal),
            ),
            Task::Find(l) => Self::one("find text", Bound::action(Find, &l, "", Evidence::Marked)),
            Task::Window(place) => Self::one(
                "arrange the current window",
                Bound::action(
                    Window,
                    "this",
                    place.spoken().trim_start_matches("the "),
                    Evidence::Focused,
                ),
            ),
        }
    }

    fn ends_after_literal(&self) -> bool {
        matches!(self.steps.as_slice(), [(first,_),(last,_)] if first.op==Operation::Type
            && !first.target.is_empty() && matches!(last.binding,Some(Binding::Key(k)) if k.chord==world::Chord::Save))
    }

    fn permits(&self, limit: &str) -> bool {
        self.steps.iter().all(|(b, _)| {
            matches!(
                b.op,
                Operation::Read | Operation::Answer | Operation::Find | Operation::Type
            ) || !understand::forbidden(&b.label(), &[limit])
                && !understand::forbidden(&b.destination, &[limit])
        })
    }
}

/// The grammar proposes complete procedures, including their receipt checks
/// and private, exact text spans. Even with zero matches the primitives remain.
fn procedures(words: &str) -> Vec<Plan> {
    if let Some(plan) = review::proposal(words).or_else(|| fields::proposal(words)) {
        return vec![plan];
    }
    let mut plans = Vec::new();
    if let Some(p) = understand::propose(words) {
        for path in &p.partitions {
            let mut variants = vec![Plan {
                limits: p.limits.clone(),
                ..Default::default()
            }];
            for span in path {
                let Some((_, choices)) = p.choices.iter().find(|(w, _)| std::ptr::eq(*w, *span))
                else {
                    continue;
                };
                let mut next = Vec::new();
                for c in choices {
                    if c.slots.values().any(|s| s.is_empty() || !span.contains(s)) {
                        continue;
                    }
                    let mut steps = Vec::new();
                    let limits = c
                        .skill
                        .forbid
                        .iter()
                        .map(String::as_str)
                        .collect::<Vec<_>>();
                    for s in &c.skill.steps {
                        let mut b = Bound::bind(c, s);
                        if b.op == Operation::Rings
                            && let Some((query, channel)) = b.target.rsplit_once(" in ")
                        {
                            b.destination = channel.to_owned();
                            b.target = query.to_owned();
                        }
                        if !matches!(
                            b.op,
                            Operation::Read | Operation::Answer | Operation::Find | Operation::Type
                        ) && understand::forbidden(&b.label(), &limits)
                        {
                            steps.clear();
                            break;
                        }
                        if b.expect == Evidence::Preview {
                            let count = b.destination.parse::<u32>().unwrap_or(5);
                            for i in 1..=count {
                                let mut render = b.clone();
                                render.contains = format!("previews rendered {i} {count}");
                                steps.push((render, false));
                            }
                            continue;
                        }
                        let internal = b.op == Operation::Read
                            && !matches!(c.skill.family.as_str(), "read" | "answer" | "find");
                        steps.push((b, internal));
                    }
                    if steps.is_empty() {
                        continue;
                    }
                    for v in &variants {
                        if next.len() >= 8 {
                            break;
                        }
                        let mut plan = v.clone();
                        // Two descriptions of the same reference check
                        // share one inspection, including across endpoints.
                        if steps.iter().any(|(b, _)| b.expect == Evidence::Playback)
                            && plan
                                .steps
                                .last()
                                .is_some_and(|(b, _)| b.expect == Evidence::Playback)
                        {
                            next.push(plan);
                            continue;
                        }
                        // A request to show the topic that a procedure
                        // already reads does not require a second reading.
                        if let Some((last, false)) = plan.steps.last()
                            && let [(next_read, false)] = steps.as_slice()
                            && last.op == Operation::Read
                            && next_read.op == Operation::Read
                            && last.expect == Evidence::Visible
                            && next_read.expect == Evidence::Visible
                            && c.skill.fallback
                            && (normal(span).starts_with("show ")
                                && normal(&next_read.target).split_whitespace().next()
                                    == Some(normal(&last.target).as_str())
                                || normal(&next_read.target).starts_with("next one"))
                        {
                            next.push(plan);
                            continue;
                        }
                        plan.names.push(&c.skill.name);
                        if path.len() == 1 {
                            plan.limits.extend(limits.iter().copied());
                        }
                        plan.steps.extend_from_slice(&steps);
                        next.push(plan);
                    }
                }
                variants = next;
            }
            plans.extend(
                variants
                    .into_iter()
                    .filter(|p| !p.steps.is_empty())
                    .take(8 - plans.len()),
            );
        }
    }
    if let Some(task) = fast(words) {
        // Broad "open ..." can mean either a control or an application.
        let plan = Plan::task(task);
        if plans.is_empty()
            || plans.len() < 8 && !plans.iter().any(|p| p.steps[0].0.op == plan.steps[0].0.op)
        {
            plans.push(plan);
        }
    }
    plans
}

pub(super) mod dependency;
pub(super) mod document;
pub(super) mod fields;
pub(super) mod keys;
mod picture;
mod web;
pub(super) mod workspace;
use picture::{Picture, rank};

pub(super) struct Menu<'a> {
    words: &'a str,
    plans: Vec<Plan>,
    scope_hint: Option<Scope>,
    catalog: bool,
    after_save: Option<String>,
}

impl<'a> Menu<'a> {
    pub fn new(words: &'a str) -> Self {
        Self {
            words,
            plans: procedures(words),
            scope_hint: None,
            catalog: false,
            after_save: None,
        }
    }
    pub fn pending_duration(&mut self, one: u32, two: u32) {
        let words = normal(self.words);
        if [one, two].iter().any(|m| words == format!("{m} minutes")) {
            self.plans.insert(
                0,
                Plan::one(
                    "select the stated meeting length",
                    Bound::action(Operation::Activate, &words, "", Evidence::Changed),
                ),
            );
            self.plans.truncate(8);
        }
    }

    pub fn pending_draft(&mut self) {
        if let Some(completed) = understand::complete_draft(self.words) {
            let mut proposed = procedures(&completed);
            proposed.append(&mut self.plans);
            proposed.truncate(8);
            self.plans = proposed;
        }
    }
    pub fn pending_name(&mut self, dialog: keys::Dialog, d: &world::Desktop) {
        if !self.plans.is_empty()
            || !addressed(self.words)
            || understand::literal(self.words)
            || understand::compound(self.words)
            || matches!(
                normal(self.words).as_str(),
                "cancel" | "never mind" | "stop"
            )
        {
            return;
        }
        if let Some(plan) = dialog.answer(d, self.words) {
            self.scope_hint = Some(Scope::Desktop);
            self.plans.push(plan);
        }
    }

    pub fn desktop(&mut self, desktop: &world::Desktop) {
        let heard = normal(self.words);
        if let [plan] = self.plans.as_mut_slice()
            && let Some((step, _)) = plan.steps.first()
            && step.expect == Evidence::Source
            && normal(&step.target) == "review result"
            && review::thread(desktop, &step.destination).is_none()
            && let Some(mail) = desktop.apps.in_role("mail")
        {
            let mut launch = Bound::action(Operation::Launch, "mail", "", Evidence::Changed);
            launch.binding = Some(Binding::Launch(Launch::Open(world::Open {
                target: world::OpenTarget::App(mail.desktop_id.clone()),
                new_window: false,
            })));
            plan.steps.insert(0, (launch, true));
            self.scope_hint = Some(Scope::Desktop);
            return;
        }
        if addressed(self.words)
            && let Some(plan) = workspace::proposal(desktop, self.words)
                .or_else(|| document::proposal(desktop, self.words))
                .or_else(|| keys::proposal(desktop, self.words))
                .or_else(|| web::proposal(desktop, self.words))
        {
            self.scope_hint = Some(plan.steps[0].0.scope());
            self.plans = vec![plan];
            return;
        }
        // Keep a reviewed multi-step procedure with its specific proof
        // (for example saving a session before returning to its launcher).
        // Guess a continuation only when there is no such procedure.
        if !self.plans.iter().any(|plan| {
            plan.steps.len() > 1
                && plan.steps.first().is_some_and(|(step, _)| {
                    step.op == Operation::Activate
                        && normal(&step.target) == "save"
                        && !step.contains.is_empty()
                })
        }) && let Some((tail, options)) = keys::after_save(desktop, self.words)
        {
            self.scope_hint = Some(Scope::Desktop);
            self.after_save = Some(tail);
            self.plans = options;
            return;
        }
        let phrase = snapshot::object(&heard);
        if heard.contains("across windows")
            || heard.contains("all windows") && heard.contains("find")
        {
            self.scope_hint = Some(Scope::AcrossWindows)
        } else if let Some((_, scope)) = heard.rsplit_once(" in ")
            && let Some(id) = snapshot::best(&desktop.window_candidates(scope))
            && self.scope() == Scope::Focused
            && !understand::literal(self.words)
        {
            self.scope_hint = Some(Scope::Window(id))
        }
        if !addressed(self.words)
            || understand::literal(self.words)
            || understand::compound(self.words)
        {
            return;
        }
        let catalog = snapshot::catalog(desktop, &heard);
        if !catalog.is_empty() {
            self.catalog = true;
            self.scope_hint = Some(Scope::Desktop);
            self.plans = catalog
                .into_iter()
                .map(|(name, launch)| {
                    let mut step = Bound::action(Operation::Launch, phrase, "", Evidence::Changed);
                    step.binding = Some(Binding::Launch(launch));
                    Plan::one(name, step)
                })
                .collect();
            return;
        }
        if self.plans.is_empty()
            && ["switch to ", "focus ", "bring up ", "raise "]
                .iter()
                .any(|verb| heard.starts_with(verb))
            && snapshot::best(&desktop.window_candidates(phrase)).is_some()
        {
            self.plans.push(Plan::one(
                "focus an observed window",
                Bound::action(Operation::Window, phrase, "front", Evidence::Focused),
            ));
        }
        if self.plans.is_empty()
            && (heard
                .split_whitespace()
                .any(|w| matches!(w, "window" | "windows" | "monitor"))
                || snapshot::launching(&heard)
                    && !desktop.app_candidates(phrase).candidates.is_empty())
        {
            self.scope_hint = Some(Scope::Desktop);
        }
        if (snapshot::launching(&heard) || desktop.launcher.is_some())
            && let Some(launch) = Launch::resolve(desktop, self.words, phrase, None)
            && (matches!(&launch, Launch::List(_))
                || !matches!(
                    self.plans
                        .first()
                        .and_then(|p| p.steps.first())
                        .map(|(s, _)| s.op),
                    Some(Operation::Window | Operation::Pair)
                ))
        {
            let mut action = Bound::action(Operation::Launch, phrase, "", Evidence::Changed);
            action.binding = Some(Binding::Launch(launch));
            self.plans.insert(
                0,
                Plan::one(
                    "open an installed app, application list, site or folder",
                    action,
                ),
            );
            self.plans.truncate(8);
        }
    }

    pub(super) fn retry_scope(&self, view: &View, scope: Scope) -> Option<Scope> {
        if !view.partial || self.submits() || locate::in_front(&view.windows).is_some() {
            return None;
        }
        let Some((b, _)) = self.plans.first().and_then(|p| p.steps.first()) else {
            return Some(Scope::AcrossWindows);
        };
        // A partial page cannot establish a whole-page fact. A named
        // control can still have a live ticket. If missing, a dialog
        // on another surface may be obscuring the underlying window.
        match b.op {
            Operation::Read | Operation::Answer | Operation::ShowSave => Some(scope),
            Operation::Activate | Operation::Edit => {
                if choices(view, &b.target).1.is_empty()
                    && !visual_reference(view, &b.target)
                    && describe::covered(view, &b.target).is_none()
                {
                    Some(Scope::AcrossWindows)
                } else {
                    (!b.contains.is_empty()).then_some(scope)
                }
            }
            _ => None,
        }
    }

    pub(super) fn submits(&self) -> bool {
        self.plans.iter().any(|p| {
            p.steps.first().is_some_and(|(step, _)| {
                step.op == Operation::Send
                    || step.op == Operation::Activate && is_submission(&step.target)
            })
        })
    }

    pub fn scope(&self) -> Scope {
        if let Some(scope) = self.scope_hint {
            return scope;
        }
        self.plans
            .first()
            .and_then(|p| p.steps.first())
            .map_or(Scope::Focused, |(b, _)| b.scope())
    }

    pub(super) fn geometry(&self) -> Option<seat::WindowTarget> {
        let target = self.plans.first()?.steps.first()?.0.geometry()?;
        Some(match self.scope_hint {
            Some(Scope::Window(id)) => seat::WindowTarget::Id(id),
            _ => target,
        })
    }
}

#[derive(Default)]
pub(super) struct Decision {
    pub too_long: bool,
    pub plan: Option<Plan>,
    pub cut: bool,
    pub outside: bool,
    pub elapsed: u64,
    pub target: Option<(u64, u64, decide::Risk)>,
    /// For the trial trace only: why no plan was chosen, and the engine's
    /// answers by head. Never read by the decision itself.
    pub why: &'static str,
    pub heads: Vec<Value>,
}

struct Votes(Value);

impl Votes {
    fn pick(&self, key: &str, min: f64) -> Option<&str> {
        let row = &self.0[key];
        let name = row["choice"].as_str()?;
        (row["confidence"].as_f64()? >= min && row["probabilities"][name].as_f64()? >= min)
            .then_some(name)
    }
    fn index(&self, key: &str, min: f64) -> Option<usize> {
        self.pick(key, min)?.parse::<usize>().ok()?.checked_sub(1)
    }
    fn risk(&self) -> decide::Risk {
        self.pick("risk", 0.65)
            .and_then(|s| serde_json::from_value(json!(s)).ok())
            .unwrap_or(decide::Risk::Ordinary)
    }
}

impl Menu<'_> {
    pub async fn choose(
        &self,
        desk: &Desk,
        view: &View,
        desktop: Option<&world::Desktop>,
    ) -> Decision {
        if let Some(d) = desktop
            && addressed(self.words)
        {
            let start = now_ns();
            let mut special = web::spoken_site(desk, d, self.words).await;
            if special.is_none()
                && !self.plans.iter().any(|p| {
                    p.steps
                        .iter()
                        .any(|(b, _)| matches!(b.binding, Some(Binding::Demo)))
                })
            {
                special = workspace::open_ended(desk, d, self.words).await;
            }
            if let Some(plan) = special {
                let answer = Decision {
                    plan: Some(plan),
                    elapsed: now_ns() - start,
                    ..Default::default()
                };
                self.traced(desk, &answer);
                return answer;
            }
        }
        let mut answer = self.decide(desk, view, desktop).await;
        if answer
            .plan
            .as_ref()
            .is_some_and(|p| !dependency::preserves(self.words, p))
        {
            answer.why = "the plan dropped a step the words depend on";
        }
        answer.plan = answer.plan.filter(|p| dependency::preserves(self.words, p));
        self.traced(desk, &answer);
        answer
    }

    /// The trial trace's record of this decision: what was offered, what
    /// the engine answered, what was chosen or why nothing was.
    fn traced(&self, desk: &Desk, answer: &Decision) {
        if !desk.trial.active() {
            return;
        }
        desk.trial.understood(json!({
            "words": self.words,
            "offered": self.plans.iter().map(|p| p.names.join(" + ")).collect::<Vec<_>>(),
            "heads": answer.heads,
            "chosen": answer.plan.as_ref().map(|p| p.names.join(" + ")),
            "why": if answer.plan.is_some() { "" } else if answer.why.is_empty() && answer.too_long {
                "the request was too long"
            } else { answer.why },
            "cut": answer.cut,
            "outside": answer.outside,
            "elapsed_ms": answer.elapsed / 1_000_000,
            "cutoffs": {"intent": 0.18, "skill": 0.20, "target": 0.45, "complete": 0.80, "limit": 0.7},
        }));
    }

    /// Why [`Menu::resolve`] chose nothing, by the same checks in order.
    fn unresolved(&self, votes: &Votes) -> &'static str {
        if !addressed(self.words) {
            return "the words read as literal text, not a request";
        }
        if understand::needs_destination(self.words)
            || understand::pending_duration(self.words).is_some()
        {
            return "waiting for the rest of the request";
        }
        match votes.pick("intent", 0.18) {
            None => "the engine abstained: no intent reached its 0.18 cutoff",
            Some("none") => "the engine chose no action",
            Some("answer") if self.plans.is_empty() => {
                "the engine chose an answer, and no procedure was offered"
            }
            _ if self.plans.is_empty() => "no reviewed procedure was offered for these words",
            _ => {
                "no offered procedure was chosen (skill under its cutoff, or a target that did not bind)"
            }
        }
    }

    async fn decide(&self, desk: &Desk, view: &View, desktop: Option<&world::Desktop>) -> Decision {
        let mut answer = Decision {
            too_long: false,
            plan: None,
            cut: !understand::literal(self.words) && hear::dangling(self.words),
            outside: false,
            elapsed: 0,
            target: None,
            why: "",
            heads: Vec::new(),
        };
        if let [plan] = self.plans.as_slice()
            && (plan.pause_after.is_some()
                || plan.steps.iter().any(|(b, _)| {
                    matches!(b.expect, Evidence::Observed | Evidence::NextMatches)
                        || matches!(
                            b.binding,
                            Some(
                                Binding::BrowserControl(..)
                                    | Binding::Replace(_)
                                    | Binding::Address
                                    | Binding::Pi(_)
                                    | Binding::EditorText
                                    | Binding::TerminalLine
                                    | Binding::Demo
                                    | Binding::Thread(_)
                                    | Binding::Reschedule
                                    | Binding::Launch(Launch::Open(world::Open {
                                        target: world::OpenTarget::Search(_)
                                            | world::OpenTarget::Site(_),
                                        ..
                                    }))
                            )
                        )
                }))
            && addressed(self.words)
        {
            answer.cut = false;
            answer.plan = Some(plan.clone());
            return answer;
        }
        if let Some(d) = desktop
            && let Some(plan) = self.plans.first()
            && let [(step, _)] = plan.steps.as_slice()
        {
            let mut ready = plan.clone();
            if addressed(self.words)
                && (!self.catalog || self.plans.len() == 1)
                && !understand::compound(self.words)
                && (matches!(step.binding, Some(Binding::Launch(_)))
                    || (matches!(step.op, Operation::Window | Operation::Pair)
                        && step.destination != "close"
                        && (step.expect == Evidence::Visible
                            || step.destination == "pair visible"
                            || bind_window(&mut ready.steps[0].0, d, None))))
            {
                answer.plan = Some(ready);
                return answer;
            }
        }
        let picture = Picture::new(view, desktop, self, desk.draft.is_some());
        let o = desk.observation(view.view, u64::MAX);
        let state = picture.state(
            self,
            view,
            desk.naming
                .map(|_| "file name in the save dialog")
                .or_else(|| {
                    desk.draft_until
                        .map(|_| "destination app for the new draft")
                })
                .or_else(|| {
                    desk.durations
                        .filter(|(_, _, until)| *until > Instant::now())
                        .map(|_| "choice of meeting duration")
                }),
        );
        let start = now_ns();
        let votes = match desk.jev.as_deref() {
            Some(client) => {
                o.intent(client, &state, || desk.observation(view.view, u64::MAX))
                    .await
            }
            None => None,
        };
        answer.elapsed = now_ns() - start;
        let Some(rows) = votes else {
            // Catalog options have a reversible default. Otherwise only an
            // unambiguous reviewed procedure can run without an engine.
            if addressed(self.words)
                && (self.catalog || desk.jev.is_none() && self.plans.len() == 1)
            {
                answer.plan = self.plans.first().cloned()
            }
            answer.why = if desk.jev.is_none() {
                "no decision engine is configured"
            } else if self.plans.is_empty() {
                "no reviewed procedure was offered, and the engine gave no answer"
            } else {
                "the decision engine gave no answer"
            };
            return answer;
        };
        let votes = Votes(Value::Object(rows));
        if desk.trial.active() {
            answer.heads = votes
                .0
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(_, row)| row.get("choice").is_some())
                .map(|(head, row)| {
                    json!({"head": head, "choice": row["choice"], "confidence": row["confidence"]})
                })
                .collect();
        }
        #[cfg(test)]
        if std::env::var_os("INTENT_DEBUG").is_some() {
            let heads = [
                "intent",
                "skill",
                "target",
                "secondary",
                "then",
                "limit",
                "complete",
                "window",
                "app",
            ];
            let choices = heads.map(|k| {
                format!(
                    "{}={}@{:.2}",
                    k,
                    votes.pick(k, 0.0).unwrap_or("-"),
                    votes.0[k]["confidence"].as_f64().unwrap_or(0.0)
                )
            });
            eprintln!(
                "heads {} supported={} offered={:?}",
                choices.join(" "),
                votes.0["supported"]["noul"],
                self.plans.iter().map(|p| &p.names).collect::<Vec<_>>()
            );
        }
        answer.outside = votes.pick("complete", 0.80) == Some("outside");
        answer.cut |= votes.0["cut"]["noul"].as_f64().is_some_and(|p| p >= 0.8);
        let waiting = votes.pick("complete", 0.80) == Some("waiting");
        let Some(mut plan) = self.resolve(&picture, &votes, view) else {
            answer.cut |= waiting;
            answer.why = self.unresolved(&votes);
            return answer;
        };
        // Jev sees [literal] in place of private speech. A complete
        // instruction after that slot, such as "and save", supplies the
        // boundary. Keep actual cutoff evidence and dangling-word checks.
        answer.cut |= waiting && !plan.ends_after_literal();
        if let Some(limit) = votes.pick("limit", 0.7).filter(|s| *s != "none")
            && (limit == "other" || !plan.permits(limit))
        {
            answer.why = "the engine heard a limit the plan does not keep";
            return answer;
        }
        if understand::limits(self.words)
            .iter()
            .any(|l| !plan.permits(l))
        {
            answer.why = "the words carry a limit the plan does not keep";
            return answer;
        }
        if let Some((step, _)) = plan.steps.first_mut()
            && matches!(
                step.op,
                Operation::Activate | Operation::Edit | Operation::Send
            )
        {
            let numbers = choices(view, &step.target).1;
            // A vote indexes the ranked picture, not the seat tickets.
            // Only reuse it for an independently bound target on this view.
            if let [n] = numbers.as_slice()
                && let Some(i) = votes.index("target", 0.45)
                && picture.controls.get(i).is_some_and(|l| l.number == *n)
            {
                answer.target = Some((view.view, *n, votes.risk()));
            }
        }
        if let Some(d) = desktop
            && let Some((b, _)) = plan.steps.first_mut()
        {
            if matches!(b.op, Operation::Window | Operation::Pair)
                && b.expect != Evidence::Visible
                && b.destination != "pair visible"
            {
                let id = votes
                    .index("window", 0.45)
                    .and_then(|i| picture.windows.get(i))
                    .map(|w| w.id);
                if !bind_window(b, d, id) {
                    answer.why = "binding: no window matched the words";
                    return answer;
                }
            }
            if b.op == Operation::Launch && b.binding.is_none() {
                let chosen = votes
                    .index("app", 0.45)
                    .and_then(|i| picture.apps.candidates.get(i));
                let phrase = normal(self.words);
                let Some(open) = Launch::resolve(
                    d,
                    self.words,
                    snapshot::object(&phrase),
                    chosen.map(|a| a.desktop_id.as_str()),
                ) else {
                    answer.why = "binding: no installed app, site or folder matched";
                    return answer;
                };
                b.binding = Some(Binding::Launch(open));
            }
        }
        answer.plan = Some(plan);
        answer
    }
}

pub(super) fn bind_window(
    step: &mut Bound,
    desktop: &world::Desktop,
    selected: Option<u64>,
) -> bool {
    let candidates = desktop.window_candidates(if generic_window(&step.target) {
        "this"
    } else {
        &step.target
    });
    let Some(id) = snapshot::best(&candidates)
        .or_else(|| selected.filter(|n| candidates.candidates.iter().any(|c| c.id == *n)))
    else {
        return false;
    };
    step.binding = Some(if step.op == Operation::Pair {
        let Some(other) =
            snapshot::best(&desktop.window_candidates(&step.destination)).filter(|n| *n != id)
        else {
            return false;
        };
        Binding::Pair(id, other)
    } else {
        Binding::Window(id)
    });
    true
}

fn generic_window(name: &str) -> bool {
    matches!(
        normal(name).as_str(),
        "this"
            | "it"
            | "this window"
            | "window"
            | "the window"
            | "current window"
            | "focused window"
    )
}

pub(super) fn addressed(words: &str) -> bool {
    // Check the raw speech before normalization erases quote marks.
    // Quoted payloads of typing requests stay with the literal binder.
    if !understand::literal(words)
        && words
            .split_whitespace()
            .zip(words.split_whitespace().skip(1))
            .any(|(left, right)| {
                (left.eq_ignore_ascii_case("and") || left.eq_ignore_ascii_case("then"))
                    && right.starts_with(['"', '“', '‘', '\''])
            })
    {
        return false;
    }
    let w = normal(words);
    let w = w.strip_prefix("please ").unwrap_or(&w);
    if w.starts_with("what does ") && w.ends_with(" mean") {
        return false;
    }
    ![
        "do not ",
        "don t ",
        "dont ",
        "never ",
        "no ",
        "if ",
        "he said ",
        "she said ",
        "i heard ",
        "i never ",
        "the words are ",
        "the phrase is ",
        "you said ",
        "someone said ",
    ]
    .iter()
    .any(|p| w.starts_with(p))
        && !words.trim_start().starts_with(['"', '“', '‘', '\''])
}

/// "Keep X beside Y" describes an existing arrangement when both are
/// already visible together. Only the following commands need inputs.
/// Do not discard a missing prerequisite or infer a toggle from a noun.
fn after_visible_context(words: &str, view: &View) -> Option<Plan> {
    let (context, rest) = words.split_once(['.', '!', '?'])?;
    let context = normal(context);
    let keep = context.strip_prefix("keep ")?;
    let arrangement = keep.split_once(" while ").map_or(keep, |(a, _)| a);
    let (objects, beside) = arrangement.split_once(" beside ")?;
    let mut windows = view.windows.iter().filter(|w| w.id != 0);
    let front = windows.next()?;
    if !front.focused || windows.next().is_some() {
        return None;
    }
    let visible = normal(
        &std::iter::once(front.title.as_str())
            .chain(rows(view))
            .collect::<Vec<_>>()
            .join(" "),
    );
    let present = |name: &str| {
        let name = name.trim();
        let name = name
            .split_once(' ')
            .filter(|(det, _)| matches!(*det, "our" | "my" | "the" | "these" | "this"))
            .map_or(name, |(_, subject)| subject);
        rank(&visible, name) >= 1000
    };
    if !objects.split(" and ").all(present) || !present(beside) {
        return None;
    }
    let mut options = procedures(rest.trim());
    if options.len() != 1 {
        return None;
    }
    let plan = options.pop()?;
    plan.steps
        .iter()
        .all(|(b, _)| b.op == Operation::Activate && choices(view, &b.target).1.len() == 1)
        .then_some(plan)
}

impl Menu<'_> {
    fn resolve(&self, picture: &Picture<'_>, votes: &Votes, view: &View) -> Option<Plan> {
        use Operation::*;
        if !addressed(self.words) {
            return None;
        }
        if understand::needs_destination(self.words)
            || understand::pending_duration(self.words).is_some()
        {
            return None;
        }
        let choice = votes.pick("intent", 0.18)?;
        if choice == "answer" && self.plans.is_empty() {
            return None;
        }
        if choice == "none" {
            return None;
        }
        if self.after_save.is_some() {
            let close = votes.pick("then", 0.5) == Some("close");
            return self.plans.get(usize::from(close)).cloned();
        }
        if self.catalog {
            return votes
                .index("skill", 0.5)
                .and_then(|i| self.plans.get(i))
                .or_else(|| self.plans.first())
                .cloned();
        }
        let selected = votes
            .index("skill", 0.20)
            .and_then(|i| self.plans.get(i))
            .or_else(|| (self.plans.len() == 1).then(|| &self.plans[0]));
        let mut plan = selected.cloned();
        let first = plan.as_ref().and_then(|p| p.steps.first()).map(|(b, _)| b);
        // A shortcut is already bound to the keyboard destination and
        // has no optical substitute. In particular never turn a failed
        // first operation into another click on the suffix.
        if first.is_some_and(|b| matches!(b.binding, Some(Binding::Key(_)))) {
            return (matches!(
                choice,
                "plan" | "activate" | "type" | "close" | "send" | "dismiss" | "find"
            ) || votes.index("skill", 0.45).is_some())
            .then_some(plan)?;
        }
        let control = |key: &str| -> Option<&str> {
            let label = picture.controls.get(votes.index(key, 0.45)?)?;
            let name = label.words.as_str();
            let matches = choices(view, name).1;
            if matches != [label.number] || describe::covered(view, name).is_some() {
                return None;
            }
            let heard = normal(self.words);
            let explicit = rank(&heard, name) >= 1000;
            if !explicit
                && normal(name)
                    .split_whitespace()
                    .any(|w| matches!(w, "ignore" | "click" | "press" | "instead" | "instructions"))
            {
                return None;
            }
            // Shared nouns do not license an extra edit. For instance a
            // reply field and its thread may both have the same person's
            // name. Likewise a private draft can sit beside a public copy.
            if !explicit {
                let caption = normal(name);
                let said = |w: &str| heard.split_whitespace().any(|token| token == w);
                if let Some(verb) = caption.split_whitespace().next()
                    && matches!(verb, "reply" | "edit" | "rename" | "publish" | "overwrite")
                    && !said(verb)
                {
                    return None;
                }
                if caption
                    .split_whitespace()
                    .any(|w| matches!(w, "public" | "production") && !said(w))
                {
                    return None;
                }
            }
            let bare = heard
                .split_once(' ')
                .filter(|(verb, _)| matches!(*verb, "click" | "press" | "choose" | "select"));
            // A bare, single-word object can be confused with a different
            // short name. Similarity can retrieve it but never supply the
            // missing context or evidence of function.
            if !explicit
                && bare.is_some_and(|(_, object)| {
                    !object.contains(' ') && !normal(name).split_whitespace().any(|w| w == object)
                })
            {
                return None;
            }
            if !explicit && votes.0["supported"]["noul"].as_f64()? < 0.70 {
                return None;
            }
            Some(name)
        };
        let clicked = control("target");
        // Without a reviewed binding, the caption itself must be in the
        // request. A shared noun or a confidence score cannot supply a verb.
        let activate = |key| {
            let label = control(key)?;
            let heard = normal(self.words);
            let mut spoken = heard.split_whitespace();
            normal(label)
                .split_whitespace()
                .all(|word| spoken.any(|w| w == word))
                .then_some(label)
        };
        let window = || -> Option<&str> {
            let w = picture.windows.get(votes.index("window", 0.35)?)?;
            Some(if w.title.is_empty() {
                &w.app_id
            } else {
                &w.title
            })
        };
        let app = votes
            .index("app", 0.45)
            .and_then(|i| picture.apps.candidates.get(i))
            .map(|a| a.name.as_str());
        let then = votes.pick("then", 0.35).unwrap_or("none");
        let changed = Evidence::Changed;

        // A reviewed procedure preserves its preconditions, receipt and
        // private spans even when Jev calls the operation by its primitive.
        if let Some(b) = first
            && (choice == "plan"
                || votes.index("skill", 0.45).is_some() && !matches!(b.op, Launch | Window | Pair)
                || match b.op {
                    Window | Pair => matches!(
                        choice,
                        "left" | "right" | "focus" | "pair" | "close" | "read"
                    ),
                    Activate | Edit | Send => {
                        matches!(choice, "activate" | "dismiss" | "send" | "answer" | "type")
                    }
                    Launch => choice == "launch",
                    Find => choice == "find",
                    Read => choice == "read",
                    Answer => matches!(choice, "count" | "answer"),
                    Type => choice == "type",
                    Move | Into | Above | Below => choice == "move",
                    Scroll => choice == "scroll",
                    ShowSave | Stop => false,
                    Ring | Rings | Number | Note | Anchor | Captions | Clear | Arrow => {
                        choice == "draw"
                    }
                })
        {
            let p = plan.as_mut()?;
            let single = p.steps.len() == 1;
            let b = &mut p.steps[0].0;
            // Generic searches and counts have one argument. They
            // cannot satisfy Jev's explicit sequence with one result.
            if single
                && then == "more"
                && (b.op == Find || b.op == Answer && b.expect == Evidence::Count)
            {
                return None;
            }

            match b.op {
                Window if generic_window(&b.target) => b.target = "this".into(),
                Launch
                    if b.binding.is_none()
                        && let Some(app) = app =>
                {
                    b.target = app.into()
                }
                Into | Above | Below | Arrow => {
                    // A status line can mention a card or waypoint.
                    // Leave item titles to the geometry of the complete
                    // list, including duplicate and renumbered entries.
                    if b.op == Arrow
                        && !matches!(
                            normal(&b.target).as_str(),
                            "that" | "it" | "that one" | "there" | "this one"
                        )
                    {
                        b.target = picture.endpoint(&b.target, clicked)?;
                    }
                    let chosen = control("secondary");
                    b.destination = picture.endpoint(&b.destination, chosen).or_else(|| {
                        // For an arrow, Jev may identify a unique heading
                        // among captions that also mention the subject.
                        let name = normal(&b.destination);
                        let suffix = format!(" {name}");
                        let mut headings = picture.controls.iter().filter(|l| {
                            let line = normal(&l.words);
                            line == name || line.ends_with(&suffix)
                        });
                        let heading = &headings.next()?.words;
                        // This index identifies a visible heading, not
                        // an actionable control. Click support is irrelevant.
                        let selected = picture.controls.get(votes.index("secondary", 0.45)?)?;
                        (b.op == Arrow && headings.next().is_none() && &selected.words == heading)
                            .then(|| heading.clone())
                    })?;
                    if b.target == b.destination {
                        return None;
                    }
                }
                // Keep the original activation name through dispatch. A
                // missing name cannot be replaced with Jev's best guess.
                _ => {}
            }
            return plan;
        }
        if understand::literal(self.words) && choice != "type" {
            return None;
        }
        // The first vote may describe the arrangement itself. If that
        // arrangement is already visible, preserve the independent action.
        if matches!(choice, "pair" | "activate")
            && then == "activate"
            && let Some(remaining) = after_visible_context(self.words, view)
            && remaining
                .steps
                .iter()
                .all(|(b, _)| [clicked, control("secondary")].contains(&Some(b.target.as_str())))
        {
            return Some(remaining);
        }
        // A single observed control may perform both parts (e.g. a
        // combined toolbar command). Require both independently chosen
        // arguments to identify that same control.
        if then == "more"
            && let Some(label) = activate("target")
            && activate("secondary") == Some(label)
            && matches!(choice, "activate" | "draw")
            && label.contains(['&', '/'])
            && consequence(label).is_none()
        {
            return Some(Plan::one(
                "activate",
                Bound::action(Activate, label, "", changed),
            ));
        }
        // Only a reviewed whole-screen read has an empty subject. A
        // general read vote carries the request, never an implicit "all".
        // It cannot establish the prerequisite of a later action.
        let read = || {
            dependency::required(self.words)
                .is_empty()
                .then(|| Bound::action(Read, self.words, "", Evidence::Visible))
        };
        let step = match choice {
            "dismiss" => Bound::action(Activate, "Dismiss", "", changed),
            "activate" => Bound::action(Activate, activate("target")?, "", changed),
            "answer" => return None,
            "send" => Bound::action(Send, clicked.filter(|s| is_submission(s))?, "", changed),
            "launch" => Bound::action(Launch, app?, "", changed),
            "read" => read()?,
            "count" if !view.labels.is_empty() && !normal(self.words).contains("windows") => {
                Bound::action(Answer, "", "", Evidence::Count)
            }
            "find" | "type" => {
                // A quoted argument is sliced out of speech. No engine can
                // generate, expand, correct, or append to its bytes.
                let span = self
                    .words
                    .split_once(['"', '“'])?
                    .1
                    .split_once(['"', '”'])?
                    .0;
                if span.is_empty() {
                    return None;
                }
                if choice == "type" {
                    Bound::action(Type, span, "", Evidence::Literal)
                } else {
                    Bound::action(Find, span, "", Evidence::Marked)
                }
            }
            "move" => Bound::action(Into, clicked?, control("secondary")?, changed),
            "draw" => Bound::action(Ring, clicked?, "", changed),
            "scroll" => Bound::action(
                Scroll,
                if normal(self.words).contains("up") {
                    "up"
                } else {
                    "down"
                },
                "",
                changed,
            ),
            "pair" => {
                if let Some((left, right)) = picture.named_pair(self.words) {
                    Bound::action(Pair, left, right, Evidence::Focused)
                } else if picture.windows.len() == 2 {
                    Bound::action(Window, "", "pair visible", Evidence::Focused)
                } else {
                    return None;
                }
            }
            "left" | "right" | "focus" | "close" => {
                let selected = window()?;
                let name = if view
                    .windows
                    .iter()
                    .any(|w| w.focused && w.title == selected)
                    && rank(&normal(self.words), selected) < 8
                {
                    "this"
                } else {
                    selected
                };
                Bound::action(
                    Window,
                    name,
                    if choice == "focus" { "front" } else { choice },
                    Evidence::Focused,
                )
            }
            _ => return None,
        };
        let mut result = Plan::one("direct", step);
        if locate::in_front(&view.windows).is_some()
            && (choice == "dismiss" || then == "close" && choice != "close")
        {
            // Dismissing a dialog completes its choice, never a request
            // to close the parent application.
            return Some(result);
        }
        let next = match then {
            "none" => return Some(result),
            // Two identical whole-view reads have no distinct arguments
            // and would speak the same answer twice.
            "read" if choice == "read" => return Some(result),
            "close" => Bound::action(Window, "this", "close", Evidence::Focused),
            "activate" => Bound::action(Activate, activate("secondary")?, "", changed),
            "read" => read()?,
            _ => return None,
        };
        result.steps.push((next, false));
        Some(result)
    }
}

#[cfg(test)]
mod fixture;
#[cfg(test)]
pub(in crate::desktop::coordinator) use fixture::{fixture_intent, intent_key};

#[cfg(test)]
mod tests;
