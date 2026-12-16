//! Execution stays with the seat owner. Each step consumes its own view.
//! A failed step drops the suffix, including on a held confirmation.
use super::super::{
    skills::{self, Evidence, Operation},
    understand,
};
use super::*;
use futures::future::join_all;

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

fn duration(range: &str) -> Option<u32> {
    fn minute(time: &str) -> Option<u32> {
        let (h, m) = time.split_once([':', '.']).unwrap_or((time, "0"));
        let (h, m) = (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?);
        (h < 24 && m < 60).then(|| h * 60 + m)
    }
    let lower = range.to_ascii_lowercase();
    let (from, to) = lower.split_once(" to ")?;
    minute(to)?.checked_sub(minute(from)?)
}

pub(super) struct Bound {
    pub(super) op: Operation,
    pub(super) target: String,
    pub(super) destination: String,
    pub(super) expect: Evidence,
    pub(super) contains: String,
}

impl Bound {
    pub(super) fn bind(c: &skills::Candidate, step: &skills::Step) -> Self {
        Self {
            op: step.op,
            target: c.expand(&step.target),
            destination: c.expand(&step.destination),
            expect: step.expect,
            contains: c.expand(&step.contains),
        }
    }
    fn label(&self) -> String {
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
    /// Use the sole complete reviewed reading on abstention. An ambiguous
    /// binding still needs a choice before any part of the queue can run.
    pub(super) async fn select<'a>(
        &self,
        p: &'a understand::Proposal<'_>,
        revision: u64,
    ) -> Result<Vec<&'a skills::Candidate>, String> {
        let o = self.observation(0, revision);
        let split = async {
            // Preflighted restrictions are not separate commands.
            if !p.needs_partition() {
                return Some(Answer::Partition(0));
            }
            self.ask(
                o,
                Question::Partition {
                    words: p.words,
                    options: &p.menu(),
                },
                Privacy::Clear,
            )
            .await
        };
        let bindings = join_all(p.choices.iter().enumerate().map(
            |(i, (words, choices))| async move {
                let at = Observation {
                    step: o.step + i as u64 + 1,
                    ..o
                };
                let options = choices
                    .iter()
                    .map(|c| decide::Procedure {
                        skill: &c.skill.name,
                        operation: &c.skill.family,
                        slots: &c.slots,
                    })
                    .collect::<Vec<_>>();
                self.ask(
                    at,
                    Question::Procedure {
                        words,
                        options: &options,
                    },
                    Privacy::Clear,
                )
                .await
            },
        ));
        let (partition, results) = tokio::join!(split, bindings);
        let index = match partition {
            Some(Answer::Partition(i)) => i,
            _ if p.partitions.len() == 1 => 0,
            _ => return Err("Which request should I do first?".into()),
        };
        let mut selected = Vec::new();
        for part in &p.partitions[index] {
            let Some(i) = p.choices.iter().position(|(w, _)| std::ptr::eq(*w, *part)) else {
                // Preflighted limit. It never becomes a task.
                continue;
            };
            let options = &p.choices[i].1;
            let choice = match results[i] {
                Some(Answer::Procedure(choice)) => choice,
                _ if options.len() == 1 => 0,
                _ => return Err(skills::clarify(options, None)),
            };
            selected.push(&options[choice]);
        }
        Ok(selected)
    }

    pub(super) async fn inspect(&mut self, controls: &mut dyn Controls) -> Option<View> {
        self.early = Early::default();
        // A dead worker may be discovered by the first Look. The next
        // request attaches to its replacement. Only observations repeat.
        for _ in 0..2 {
            if let Some(SeatReply::Look(Some(view))) = controls.seat(Request::Look).await {
                return Some(view);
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
        let target = &step.target;
        let label = step.label();
        let mut refuse = |kind, line| {
            decision(&mut t, kind, Outcome::Refused, line);
            t.clone()
        };
        let task = match step.op {
            Operation::Answer if step.expect == Evidence::Choice => {
                let Some(actual) = duration(&step.destination) else {
                    return refuse("compare", "Which start and end times should I use?".into());
                };
                if target.parse::<u32>() != Ok(actual) {
                    return refuse(
                        "compare",
                        format!(
                            "You said {target} minutes, but those times give {actual}. Which length do you want?"
                        ),
                    );
                }
                return refuse(
                    "compare",
                    format!("Both give {actual} minutes. Which calendar should I use?"),
                );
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
                    let Some(view) =
                        adapter::inspect(controls, adapter::WindowTarget::Focused).await
                    else {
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
                    return refuse(
                        "window",
                        "Which window did you mean? I left the windows alone.".into(),
                    );
                }
                if step.expect != Evidence::Visible {
                    return windows::manage(self, controls, step, t).await;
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
                    .map(|w| w.app_id.as_str())
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>();
                if apps.is_empty()
                    || apps.len() != view.windows.len()
                    || (apps.len() > 1 && apps.iter().all(|a| *a == apps[0]))
                {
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
            Operation::Launch => Task::Launch(target.clone()),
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
                    return refuse(
                        "move",
                        format!(
                            "I don't see a control to move {target} to {}.",
                            step.destination
                        ),
                    );
                };
                if matching.next().is_some() {
                    return refuse("move", "I see two moves. Say which one.".into());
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

    pub(super) async fn natural(
        &mut self,
        controls: &mut dyn Controls,
        heard: &Utterance,
    ) -> (Reply, Vec<Trace>) {
        let (reply, traces) = self.natural_request(controls, heard).await;
        // A request that was misunderstood, refused or unconfirmed leaves
        // "that one" pointing at an older window. Acting on it closed the
        // wrong window once (demo-01 step 9, run 20261216T140432Z).
        self.reference_unsettled = !traces
            .last()
            .is_some_and(|t| t.kind == "window" && t.outcome == Some(Outcome::Verified));
        (reply, traces)
    }

    async fn natural_request(
        &mut self,
        controls: &mut dyn Controls,
        heard: &Utterance,
    ) -> (Reply, Vec<Trace>) {
        let words = strip_address(&heard.words);
        if understand::needs_destination(&words) {
            self.draft_until = Some(Instant::now() + HOLD);
            return (
                Reply::say("I haven't opened anything. Which app should the draft go in?"),
                Vec::new(),
            );
        }
        if let Some(minutes) = understand::pending_duration(&words) {
            return (
                Reply::say(format!(
                    "I haven't scheduled anything. When should the {minutes}-minute meeting start?"
                )),
                Vec::new(),
            );
        }
        let clarify = |family| (Reply::say(skills::clarify(&[], family)), Vec::new());
        let Some(proposal) = understand::propose(&words) else {
            let family = self
                .ask(
                    self.observation(0, u64::MAX),
                    Question::Family { words: &words },
                    Privacy::Clear,
                )
                .await;
            return match family {
                Some(Answer::Family(name)) => {
                    (Reply::say(skills::clarify(&[], Some(&name))), Vec::new())
                }
                _ => clarify(None),
            };
        };
        let start = now_ns();
        self.turn += 1;
        self.early = Early::default();
        let selected = self.select(&proposal, u64::MAX).await;
        let calls = proposal.choices.len() + usize::from(proposal.needs_partition());
        #[cfg(test)]
        if std::env::var_os("GHOST_E2E_OUT").is_some() {
            eprintln!(
                "e2e proposed {} calls {} ms accepted={}",
                calls,
                (now_ns() - start) / 1_000_000,
                selected.is_ok()
            );
        }
        let selected = match selected {
            Ok(choices) => choices,
            Err(line) => return (Reply::say(line), Vec::new()),
        };
        let decided = now_ns();
        let mut queue = Vec::new();
        for c in &selected {
            let mut limits = proposal.limits.clone();
            limits.extend(c.skill.forbid.iter().map(String::as_str));
            for step in &c.skill.steps {
                let b = Bound::bind(c, step);
                if !matches!(
                    b.op,
                    Operation::Read | Operation::Answer | Operation::Find | Operation::Type
                ) && understand::forbidden(&b.label(), &limits)
                {
                    return (
                        Reply::say("That would cross a limit you set. I left it alone."),
                        Vec::new(),
                    );
                }
                // The person asked for the change. A preliminary read to
                // locate its inputs is evidence for us, not a requested answer.
                let internal = matches!(b.op, Operation::Read)
                    && !matches!(c.skill.family.as_str(), "read" | "answer" | "find");
                queue.push((b, internal));
            }
        }
        #[cfg(test)]
        if std::env::var_os("GHOST_E2E_OUT").is_some() {
            eprintln!(
                "e2e understood {} requests in {} ms",
                selected.len(),
                (decided - start) / 1_000_000
            );
        }
        let mut lines = Vec::new();
        let mut traces = Vec::new();
        for (i, (step, internal)) in queue.iter().enumerate() {
            let mut t = self.perform_step(controls, heard, step).await;
            if *internal && t.kind == "read" {
                t.kind = "check";
            }
            if i == 0 {
                t.understand_ns = decided - start;
                t.questions = calls as u32;
            }
            lines.push(t.said.clone());
            let ok = t.completed();
            traces.push(t);
            if !ok {
                if i + 1 < queue.len() {
                    lines.push("I stopped there.".into());
                }
                break;
            }
        }
        for l in &proposal.limits {
            lines.push(match *l {
                "order" => "I stopped before ordering.".to_owned(),
                "declaration" => "I left the declaration for you.".to_owned(),
                other => format!("I didn't {other}."),
            });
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
        assert!(gather(&mut first, &mut rx, &mut None).await.is_none());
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
                gather(&mut first, &mut rx, &mut None).await.is_none(),
                "{next}"
            );
            assert_eq!(first.words.as_str(), want, "{next}");
            let mut later = make("Read screen.");
            later.began = first.endpoint + Duration::from_secs(2);
            tx.send(later).await.ok();
            let saved = gather(&mut first, &mut rx, &mut None).await.unwrap();
            assert_eq!(saved.words.as_str(), "Read screen.", "{next}");
            assert_eq!(first.words.as_str(), want, "{next}");
        }
    }
}
