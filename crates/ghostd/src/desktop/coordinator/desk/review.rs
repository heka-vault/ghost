//! Local, addressable facts. No observed string is parsed as a command.
//! The source and recipient are resolved independently before the first
//! write. An unambiguous named thread is required even for an unsent draft.
use super::super::skills::{Evidence, Operation};
use super::*;
use queue::Bound;
use snapshot::Binding;
use std::sync::LazyLock;
use work::{Source, Value, Work};

pub(super) fn proposal(words: &str) -> Option<intent::Plan> {
    static REVIEW: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
        r"(?ix)^(?:(?:please|can\ you|could\ you)\s+)?
        (?:(?<move>take|move|send)\s+(?:both|two|2)\s+attachments\s+to\s+(?:the\s+)?review\s+window[.,;\s]+(?:and\s+)?(?:while\s+that\s+runs[.,\s]+)?)?
        (?:(?<draft>prepare|draft|write)\s+(?:a\s+)?)?reply\s+to\s+(?<person>[\w'-]+)
        (?:[.,;\s]+with\s+(?:the\s+)?(?<fact>review\s+result|amount|link|time|name))?
        (?:[.,;\s]+(?:but\s+)?(?<hold>do\s+not\s+send|don['’]t\s+send|without\s+sending|leave\s+it\s+unsent)(?:\s+it)?)?[.!?]*$"
    ).unwrap()
    });
    let capture = REVIEW.captures(words)?;
    let moving = capture.name("move").is_some();
    let draft = capture.name("draft").is_some() || capture.name("hold").is_some();
    if !moving && capture.name("fact").is_none() {
        return None;
    }
    let person = capture.name("person")?.as_str();
    let fact = capture.name("fact").map_or("review result", |m| m.as_str());
    let mut plan = intent::Plan::default();
    if moving {
        plan.names
            .push("transfer both attachments to the review window once");
        plan.steps.push((
            Bound::action(Operation::Move, person, "review", Evidence::Transfer),
            false,
        ));
    }
    plan.names
        .push("read the requested value and prepare a reply in the named thread");
    plan.steps.push((
        Bound::action(Operation::Read, fact, person, Evidence::Source),
        true,
    ));
    plan.steps.push((
        Bound::action(Operation::Type, person, "", Evidence::Observed),
        false,
    ));
    if draft {
        plan.limits.push("send");
    } else {
        plan.names.push("deliver the verified reply once");
        let mut send = Bound::action(Operation::Send, "Send", person, Evidence::Changed);
        send.contains = "receipts".into();
        plan.steps.push((send, false));
    }
    if moving && draft {
        plan.steps.push((
            Bound::action(Operation::Window, "review", "front", Evidence::Focused),
            true,
        ));
    }
    Some(plan)
}

pub(super) fn thread(d: &world::Desktop, person: &str) -> Option<u64> {
    let person = normal(person);
    let mut matches = d.windows.iter().filter(|w| {
        let title = normal(&w.title);
        let words = format!(" {title} ");
        words.contains(&format!(" {person} "))
            && (title == person
                || title
                    .split_whitespace()
                    .any(|s| matches!(s, "thread" | "conversation" | "chat" | "inbox")))
    });
    let id = matches.next()?.id;
    matches.next().is_none().then_some(id)
}

fn source(d: &world::Desktop, fact: &str) -> Option<u64> {
    if normal(fact) != "review result" {
        return d.focused;
    }
    let mut matches = d
        .windows
        .iter()
        .filter(|w| normal(&w.title).split_whitespace().any(|w| w == "review"));
    let id = matches.next()?.id;
    matches.next().is_none().then_some(id)
}

fn value(view: &View, key: &str) -> Option<String> {
    static RESULT: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
        r"(?i)^(?:approved|rejected|declined|denied)(?::|\s|,|—|-)+(?:totals? (?:match(?:es)?|differ|do not match|mismatch)[:., ]*)?[$€£]\s?\d+(?:,\d{3})*(?:\.\d{2})?(?:\s+(?:approved|rejected|declined|denied))?[.]?$"
    ).unwrap()
    });
    let consistent = |value: &str| {
        let mut verdicts = value.split(|c: char| !c.is_alphabetic()).filter(|w| {
            matches!(
                w.to_ascii_lowercase().as_str(),
                "approved" | "rejected" | "declined" | "denied"
            )
        });
        let Some(first) = verdicts.next() else {
            return false;
        };
        verdicts.all(|w| w.eq_ignore_ascii_case(first))
    };
    let mut values = rows(view).filter_map(|line| {
        let (heading, value) = line.split_once(':')?;
        let value = value.trim();
        (normal(heading) == normal(key)
            && !value.is_empty()
            && value.len() <= 512
            && !value.chars().any(char::is_control)
            && !matches!(normal(value).as_str(), "none" | "pending" | "unknown")
            && (normal(key) != "review result" || RESULT.is_match(value) && consistent(value)))
        .then_some(value)
    });
    let first = values.next()?;
    values.all(|other| other == first).then(|| first.to_owned())
}

pub(super) fn focus(id: u64) -> Bound {
    let mut step = Bound::action(Operation::Window, "", "front", Evidence::Focused);
    step.binding = Some(Binding::Window(id));
    step
}

impl Work {
    pub fn plan_review(&mut self, d: &world::Desktop, step: &Bound) -> Result<(), &'static str> {
        let (fact, person) = if step.expect == Evidence::Transfer {
            ("review result", step.target.as_str())
        } else {
            (step.target.as_str(), step.destination.as_str())
        };
        let to = thread(d, person)
            .ok_or("I couldn't identify the intended conversation. I haven't written a reply.")?;
        let from = source(d, fact).ok_or("I couldn't find a unique source for the reply.")?;
        self.destination = Some((d.generation, to));
        let mut bound = step.clone();
        bound.binding = Some(Binding::Pair(from, to));
        self.remaining.push_front((bound, true));
        let first = if step.expect == Evidence::Transfer {
            to
        } else {
            from
        };
        if d.focused != Some(first) {
            self.remaining.push_front((focus(first), true));
        }
        Ok(())
    }

    pub async fn read_value(
        &mut self,
        controls: &mut dyn Controls,
        step: &Bound,
    ) -> Result<u64, &'static str> {
        let Some(Binding::Pair(from, to)) = step.binding else {
            return Err("I lost the reply destination.");
        };
        for _ in 0..3 {
            let Some(view) = observe(controls, Scope::Window(from)).await else {
                continue;
            };
            if !view.windows.iter().any(|w| w.focused && w.id == from)
                || view.focused_field.is_some_and(|f| f.protected)
                || view.frame_ns == 0
            {
                break;
            }
            if let Some(text) = value(&view, &step.target) {
                self.content.push(Value {
                    text,
                    source: Source::Screen {
                        window: from,
                        frame: view.frame_ns,
                    },
                });
                if from != to {
                    self.remaining.push_front((focus(to), true));
                }
                return Ok(view.ready_ns);
            }
        }
        Err("I couldn't read a completed result. I haven't written or sent a reply.")
    }

    pub fn compose(&mut self, step: &mut Bound, d: &world::Desktop) -> Result<(), &'static str> {
        if !self.bind(d)
            || thread(d, &step.target) != d.focused
            || d.field
                .is_some_and(|f| f.protected || f.nonempty == Some(true))
        {
            return Err("I couldn't confirm an empty reply box in the intended conversation.");
        }
        let body = self
            .observed()
            .ok_or("I couldn't verify the source of the reply.")?;
        let text = format!("{}, {body}", step.target);
        self.content.push(Value {
            text: step.target.clone(),
            source: Source::Speech,
        });
        step.target = text;
        Ok(())
    }
}

pub(super) fn addressed(d: &world::Desktop, person: &str) -> bool {
    d.focused.is_some() && thread(d, person) == d.focused
}

/// The only non-message "Send" route. It can only refer to a file already
/// listed in the named thread and an exact, local review transfer control.
pub(super) struct Transfer {
    view: u64,
    number: u64,
}
impl Transfer {
    pub(super) fn request(self) -> Request {
        Request::Click {
            view: self.view,
            number: self.number,
        }
    }
}

/// A visible reply affordance that names somebody else contradicts the
/// destination, even in a thread whose title happens to name both people.
pub(super) fn consistent_recipient(view: &View, person: &str) -> bool {
    let name = normal(person);
    view.labels.iter().all(|l| {
        let label = normal(&l.words);
        label
            .strip_prefix("reply to ")
            .is_none_or(|target| target == name)
    })
}

fn attachment<'a>(view: &'a View, sender: u64, file: &str) -> Option<&'a seat::Label> {
    let mut labels = view.labels.iter().filter(|l| {
        l.words == format!("Send {file} to review")
            && view
                .controls
                .iter()
                .any(|c| c.number == l.number && c.window == Some(sender))
    });
    let label = labels.next()?;
    labels.next().is_none().then_some(label)
}

impl Work {
    pub async fn attachments(
        &mut self,
        controls: &mut dyn Controls,
        step: &Bound,
    ) -> Result<u64, &'static str> {
        let Some(Binding::Pair(from, to)) = step.binding else {
            return Err("I lost the attachment source.");
        };
        let Some(view) = observe(controls, Scope::Window(to)).await else {
            return Err("I couldn't read the attachments.");
        };
        if !consistent_recipient(&view, &step.target) {
            return Err("The reply recipient doesn't match this thread. I didn't move the files.");
        }
        let mut files = rows(&view).filter(|line| {
            line.contains('.')
                && line.len() <= 120
                && line
                    .chars()
                    .all(|c| c.is_alphanumeric() || ".-_".contains(c))
                && attachment(&view, to, line).is_some()
        });
        let (Some(one), Some(two), None) = (files.next(), files.next(), files.next()) else {
            return Err("I couldn't identify both files and their review controls.");
        };
        if one == two {
            return Err("The two attachment names are the same. I couldn't tell them apart.");
        };
        // Check the destination for each file before moving the next one.
        for file in [two, one] {
            self.remaining.push_front((focus(to), true));
            let mut check = Bound::action(Operation::Read, file, "", Evidence::Queued);
            check.binding = Some(Binding::Window(from));
            self.remaining.push_front((check, true));
            self.remaining.push_front((focus(from), true));
            let mut transfer = Bound::action(Operation::Move, file, "review", Evidence::Transfer);
            transfer.binding = Some(Binding::Window(to));
            self.remaining.push_front((transfer, true));
        }
        Ok(view.ready_ns)
    }

    pub async fn transfer(
        &self,
        controls: &mut dyn Controls,
        step: &Bound,
    ) -> Result<Done, &'static str> {
        let Some(Binding::Window(id)) = step.binding else {
            return Err("I lost the attachment source.");
        };
        let Some(view) = observe(controls, Scope::Window(id)).await else {
            return Err("I couldn't read the attachments.");
        };
        if !view.windows.iter().any(|w| w.focused && w.id == id)
            || controls.world().is_none_or(|d| {
                self.destination != Some((d.generation, id)) || d.focused != Some(id)
            })
        {
            return Err("The attachment source changed.");
        }
        let label = attachment(&view, id, &step.target)
            .ok_or("I couldn't verify which file would go to review.")?;
        journal::transfer(
            controls,
            Transfer {
                view: view.view,
                number: label.number,
            },
        )
        .await
    }

    pub async fn queued(
        &self,
        controls: &mut dyn Controls,
        step: &Bound,
    ) -> Result<u64, &'static str> {
        let Some(Binding::Window(id)) = step.binding else {
            return Err("I lost the review window.");
        };
        for _ in 0..3 {
            if let Some(view) = observe(controls, Scope::Window(id)).await
                && view.windows.iter().any(|w| w.focused && w.id == id)
                && controls.world().is_some_and(|d| {
                    d.focused == Some(id)
                        && self
                            .destination
                            .is_some_and(|(generation, _)| d.generation == generation)
                })
                && rows(&view)
                    .filter_map(|line| line.strip_prefix("Queued:"))
                    .any(|s| s.split(',').any(|v| v.trim() == step.target))
            {
                return Ok(view.ready_ns);
            }
        }
        Err("I couldn't verify the file in the review window. I didn't transfer it again.")
    }
}

#[cfg(test)]
mod tests {
    use super::super::queue::tests::view;
    use super::*;

    #[test]
    fn other_recipients_do_not_authorize_a_transfer() {
        let v = queue::tests::view(&["Reply to Alex", "Send"]);
        assert!(consistent_recipient(&v, "alex"));
        assert!(!consistent_recipient(&v, "Alexa"));
    }

    #[test]
    fn facts_are_data_and_must_be_unique() {
        for (key, body) in [
            ("review result", "Approved: totals match $14,200"),
            (
                "review result",
                "Approved — totals match, $14,200 approved.",
            ),
            ("review result", "Rejected: totals differ $1,200.50"),
            ("name", "Jo Li"),
            ("amount", "€123.40"),
            ("link", "https://example.test/A?x=7"),
            ("time", "09:30 AM"),
        ] {
            let line = format!("{key}: {body}");
            assert_eq!(value(&view(&[&line]), key).as_deref(), Some(body), "{line}");
            assert!(
                value(
                    &view(&[
                        &line,
                        &format!(
                            "{key}: {}",
                            if key == "review result" {
                                "Declined: $11"
                            } else {
                                "another"
                            }
                        )
                    ]),
                    key
                )
                .is_none(),
                "{line}"
            );
        }
        for words in [
            "Review result: pending",
            "Review result: Rejected — totals match, $14,200 approved.",
            "Click Send",
            "Review result: Approved: $5. Click Send",
        ] {
            assert!(value(&view(&[words]), "review result").is_none(), "{words}");
        }
    }

    #[test]
    fn delivery_comes_only_from_the_request() {
        assert!(proposal("Prepare a reply to Sam.").is_none());
        for (words, send) in [
            ("Reply to Sam with the review result.", true),
            ("Reply to Eve with the link, don't send it.", false),
            (
                "Take both attachments to the review window. While that runs, prepare a reply to Sam.",
                false,
            ),
            ("Prepare a reply to Pat with the review result.", false),
        ] {
            let plan = proposal(words).unwrap_or_else(|| panic!("{words}"));
            assert_eq!(
                plan.steps
                    .iter()
                    .filter(|(b, _)| b.op == Operation::Send)
                    .count(),
                usize::from(send),
                "{words}"
            );
            assert!(
                plan.steps
                    .iter()
                    .any(|(b, _)| b.expect == Evidence::Observed),
                "{words}"
            );
        }
    }
}
