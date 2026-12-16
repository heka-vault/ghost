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
    let labels = view
        .labels
        .iter()
        .map(|l| l.words.trim())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    if labels.is_empty() {
        return None;
    }
    let months = [
        "january",
        "february",
        "march",
        "april",
        "may",
        "june",
        "july",
        "august",
        "september",
        "october",
        "november",
        "december",
    ];
    let month = count && months.contains(&topic.as_str());
    let mut rows = Vec::new();
    for &line in &labels {
        if labels
            .iter()
            .any(|other| line.len() > other.len() && other.len() >= 8 && line.contains(other))
        {
            continue;
        }
        let fits = if month {
            let lower = normal(line);
            // OCR sometimes orders the event name before the date.
            let parts = lower.split_whitespace().collect::<Vec<_>>();
            parts.windows(2).any(|pair| {
                (pair[0] == &topic[..3] || pair[0] == topic)
                    && pair[1]
                        .parse::<u8>()
                        .is_ok_and(|day| (1..=31).contains(&day))
            })
        } else {
            topic.is_empty() || relevant(line, &topic)
        };
        if fits {
            rows.push(line);
        }
    }
    if rows.is_empty() {
        return None;
    }
    let n = rows.len() as u32;
    let text = rows.iter().take(12).copied().collect::<Vec<_>>().join(". ");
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

fn place(s: &str) -> Option<Placement> {
    match normal(s).as_str() {
        "left" | "left half" => Some(Placement::Left),
        "right" | "right half" => Some(Placement::Right),
        "front" | "forward" => Some(Placement::Front),
        "other monitor" | "other screen" => Some(Placement::OtherMonitor),
        _ => None,
    }
}

struct Bound {
    op: Operation,
    target: String,
    destination: String,
    expect: Evidence,
    contains: String,
}

impl Bound {
    fn bind(c: &skills::Candidate, step: &skills::Step) -> Self {
        Self {
            op: step.op,
            target: c.expand(&step.target),
            destination: c.expand(&step.destination),
            expect: step.expect,
            contains: c.expand(&step.contains),
        }
    }
    fn label(&self) -> String {
        if self.op == Operation::Move {
            format!("Move {} to {}", self.target, self.destination)
        } else {
            self.target.clone()
        }
    }
}

impl Desk {
    pub(super) async fn accepts(&self, p: &understand::Proposal<'_>, revision: u64) -> bool {
        let o = self.observation(0, revision);
        let split = self.ask(
            o,
            Question::Partition {
                words: p.words,
                parts: &p.parts,
            },
            Privacy::Clear,
        );
        let bindings = join_all(p.choices.iter().enumerate().map(|(i, (words, c))| {
            let at = Observation {
                step: o.step + i as u64 + 1,
                ..o
            };
            self.ask(at, understand::question(words, c), Privacy::Clear)
        }));
        let (partition, results) = tokio::join!(split, bindings);
        partition == Some(Answer::Partition)
            && results.into_iter().all(|r| r == Some(Answer::Procedure))
    }

    async fn inspect(&mut self, controls: &mut dyn Controls) -> Option<View> {
        self.early = Early::default();
        match controls.seat(Request::Look).await {
            Some(SeatReply::Look(v)) => v,
            _ => None,
        }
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
            Operation::Read | Operation::Answer => {
                let Some(view) = self.inspect(controls).await else {
                    return refuse("read", "I can't see the screen right now.".into());
                };
                if step.expect == Evidence::Literal {
                    let Some(line) = view
                        .labels
                        .iter()
                        .find(|l| Some(fingerprint(&l.words)) == self.readback)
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
                        format!("On screen I read {}", line.words),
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
            Operation::Window => {
                let Some(view) = self.inspect(controls).await else {
                    return refuse("window", "I can't see the windows.".into());
                };
                if step.expect == Evidence::Visible {
                    let apps = view
                        .windows
                        .iter()
                        .map(|w| w.app_id.as_str())
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>();
                    if apps.is_empty() {
                        return refuse("window", "I don't see named windows.".into());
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
                if !matches!(normal(target).as_str(), "this" | "it")
                    && !view.windows.iter().any(|w| {
                        w.focused
                            && normal(&w.app_id)
                                .split_whitespace()
                                .any(|s| s == normal(target))
                    })
                {
                    return refuse("window", format!("I don't see {target} in focus."));
                }
                let Some(p) = place(&step.destination) else {
                    return refuse("window", "Left or right?".into());
                };
                Task::Window(p)
            }
            Operation::Type => {
                // The current worker accepts text at focus only. Never
                // reinterpret a named destination as "whatever has focus".
                if !step.destination.is_empty() {
                    return refuse(
                        "type",
                        format!(
                            "I can't see which field is the {} field. I didn't type.",
                            step.destination
                        ),
                    );
                }
                Task::Type(seat::TypedText(understand::unquote(target).to_owned()))
            }
            Operation::Launch => Task::Launch(target.clone()),
            Operation::Find => Task::Find(target.clone()),
            Operation::Move => {
                // A visible move command can stand in for dragging. Only
                // the exact item and destination pair is eligible.
                let Some(view) = self.inspect(controls).await else {
                    return refuse("move", "I can't see the screen right now.".into());
                };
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
            Operation::Activate
            | Operation::Scroll
            | Operation::Edit
            | Operation::Draw
            | Operation::Send => Task::Click(label),
            Operation::Stop => {
                controls.cancel();
                decision(&mut t, "stop", Outcome::Verified, "Stopped.".into());
                return t;
            }
        };
        let (_, mut result) = self.run(controls, task, heard).await;
        if result.outcome == Some(Outcome::Verified)
            && result.effect != Some(false)
            && !step.contains.is_empty()
        {
            let ok = self.inspect(controls).await.is_some_and(|v| {
                v.labels.iter().any(|l| {
                    normal(&l.words)
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .windows(normal(&step.contains).split_whitespace().count().max(1))
                        .any(|w| w.join(" ") == normal(&step.contains))
                })
            });
            if !ok {
                result.outcome = Some(Outcome::Unverified);
                result.said = format!("{} I couldn't verify the result.", result.said);
            }
        }
        result
    }

    pub(super) async fn natural(
        &mut self,
        controls: &mut dyn Controls,
        heard: &Utterance,
    ) -> (Reply, Vec<Trace>) {
        let words = strip_address(&heard.words);
        let clarify = |family| (Reply::say(skills::clarify(&words, family)), Vec::new());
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
                    (Reply::say(skills::clarify(&words, Some(&name))), Vec::new())
                }
                _ => clarify(None),
            };
        };
        let start = now_ns();
        self.turn += 1;
        self.early = Early::default();
        let accepted = self.accepts(&proposal, u64::MAX).await;
        #[cfg(test)]
        if std::env::var_os("GHOST_E2E_OUT").is_some() {
            eprintln!(
                "e2e proposed {} calls {} ms accepted={accepted}",
                1 + proposal.choices.len(),
                (now_ns() - start) / 1_000_000
            );
        }
        if !accepted {
            return clarify(
                proposal
                    .choices
                    .first()
                    .map(|(_, c)| c.skill.family.as_str()),
            );
        }
        let decided = now_ns();
        let mut queue = Vec::new();
        for (_, c) in &proposal.choices {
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
                queue.push(b);
            }
        }
        #[cfg(test)]
        if std::env::var_os("GHOST_E2E_OUT").is_some() {
            eprintln!(
                "e2e understood {} requests in {} ms",
                proposal.choices.len(),
                (decided - start) / 1_000_000
            );
        }
        let mut lines = Vec::new();
        let mut traces = Vec::new();
        for (i, step) in queue.iter().enumerate() {
            let mut t = self.perform_step(controls, heard, step).await;
            if i == 0 {
                t.understand_ns = decided - start;
                t.questions = 1 + proposal.choices.len() as u32;
            }
            lines.push(t.said.clone());
            let ok = t.outcome == Some(Outcome::Verified) && t.effect != Some(false);
            traces.push(t);
            if !ok {
                let left = queue.len() - i - 1;
                if left > 0 {
                    lines.push(format!("I left {left} more steps undone."))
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
mod tests {
    use super::*;
    fn view(lines: &[&str]) -> View {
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
        }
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
            assert_eq!(reading(&v, month, true).map(|(_, n)| n), n, "{month:?}");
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
