//! The compositor proves delivery. A local change alone (focus, hover,
//! caret) cannot establish a click's intended result.
use super::*;
use seat::Times;

pub(super) fn ordered(t: &Times) -> bool {
    t.evidence_ns != 0
        && t.evidence_ns < t.input_ns
        && t.input_ns < t.fresh_ns
        && t.fresh_ns <= t.verified_ns
}

impl Trace {
    pub(super) fn record(&mut self, done: &Done) {
        self.outcome = Some(done.outcome);
        self.count = done.count;
        let t = done.times;
        self.evidence_ns = t.evidence_ns;
        self.permit_ns = t.permit_ns;
        self.motion_ns = t.motion_ns;
        self.input_ns = t.input_ns;
        self.fresh_ns = t.fresh_ns;
        self.verified_ns = t.verified_ns;
    }
}

fn contains(line: &str, marker: &str) -> bool {
    let wanted = normal(marker);
    !wanted.is_empty()
        && normal(line)
            .split_whitespace()
            .collect::<Vec<_>>()
            .windows(wanted.split_whitespace().count())
            .any(|w| w.join(" ") == wanted)
}

fn changed_row<'a>(old: &View, new: &'a View, marker: &str) -> Option<&'a str> {
    if old.partial || new.partial {
        return None;
    }
    rows(new).find(|line| contains(line, marker) && !rows(old).any(|l| normal(l) == normal(line)))
}

/// A repaint of a counter is insufficient. One additional draft or
/// reply means one increment in the same row, with its peers unchanged.
fn incremented(old: &View, new: &View, marker: &str) -> bool {
    use std::collections::BTreeMap;
    fn counters(view: &View, marker: &str) -> Option<BTreeMap<String, u32>> {
        let mut counts = BTreeMap::new();
        if view.partial {
            return None;
        }
        for label in rows(view) {
            let line = normal(label);
            let words = line.split_whitespace().collect::<Vec<_>>();
            for (i, pair) in words.windows(2).enumerate() {
                if pair[0] != marker {
                    continue;
                }
                if let Ok(n) = pair[1].parse::<u32>()
                    && counts.insert(words[..i].join(" "), n).is_some()
                {
                    return None;
                }
            }
        }
        Some(counts)
    }
    let (Some(before), Some(after)) = (counters(old, marker), counters(new, marker)) else {
        return false;
    };
    if before.len() != after.len() {
        return false;
    }
    let mut increments = 0;
    for (key, n) in before {
        match after.get(&key) {
            Some(&v) if v == n => {}
            Some(&v) if n.checked_add(1) == Some(v) => increments += 1,
            _ => return false,
        }
    }
    increments == 1
}

fn sent(old: &View, new: &View) -> bool {
    // Both values must be read, even zero. A redacted composer elsewhere
    // on the page need not invalidate a separately observed receipt.
    fn count(view: &View) -> Option<u32> {
        let mut counts = rows(view).filter_map(|row| {
            let line = normal(row);
            if line == "no receipts" {
                Some(0)
            } else {
                line.strip_prefix("receipts ")?.parse::<u32>().ok()
            }
        });
        let first = counts.next()?;
        counts.next().is_none().then_some(first)
    }
    matches!((count(old),count(new)),(Some(a),Some(b)) if a.checked_add(1)==Some(b))
}

fn launched(view: &View, old: &View, name: &str) -> bool {
    view.windows.iter().any(|w| {
        w.focused
            && w.output != 0
            && !old.windows.iter().any(|prior| prior.id == w.id)
            && contains(&w.app_id, name)
    })
}

impl Desk {
    async fn judge_effect(
        &self,
        done: &Done,
        expectation: &str,
        trace: &mut Trace,
    ) -> Option<bool> {
        let (before, after) = done.crops.as_ref()?.decode()?;
        // These are producer sample times, not invented sequence numbers.
        // Equal crops are never evidence of a transition.
        if before == after {
            return Some(false);
        }
        let b = self.observation(done.times.evidence_ns, u64::MAX);
        let a = self.observation(done.times.fresh_ns, u64::MAX);
        let question = Question::Effect {
            expectation,
            before: Crop {
                observation: b,
                privacy: Privacy::Clear,
                png: &before,
            },
            after: Crop {
                observation: a,
                privacy: Privacy::Clear,
                png: &after,
            },
        };
        let answer = self.ask(a, question, Privacy::Clear).await;
        trace.jev_effect_ns = now_ns();
        trace.jev.push(format!("effect={answer:?}"));
        match answer {
            Some(Answer::Effect(decide::Effect::Observed)) => Some(true),
            Some(Answer::Effect(decide::Effect::Absent)) => Some(false),
            _ => None,
        }
    }

    pub(super) async fn verify(
        &mut self,
        controls: &mut dyn Controls,
        task: &Task,
        done: &mut Done,
        trace: &mut Trace,
        prior: Option<&View>,
        marker: &str,
    ) -> Option<bool> {
        if !matches!(done.outcome, Outcome::Verified | Outcome::Unverified)
            || matches!(task, Task::Find(_))
        {
            return None;
        }
        // Look carries the newest sample across all outputs. The seat's
        // evidence is for one display and may reuse an unchanged image.
        // Both must precede input, in either order.
        if !ordered(&done.times)
            || prior.is_some_and(|v| v.frame_ns == 0 || v.frame_ns >= done.times.input_ns)
        {
            done.outcome = Outcome::Unverified;
            return None;
        }
        // A window crop has no monitor origin. Its geometry comes from
        // the seat's scene receipt. A launch has no before crop at all:
        // the worker currently returns two rectangles of the *after* frame.
        if matches!(task, Task::Window(_)) {
            return None;
        }
        let launch = matches!(task, Task::Launch(_));
        let expectation = if marker.is_empty() {
            expectation(task)
        } else {
            format!(
                "A new or changed result row containing {marker} is visible. A hover or focus change alone is insufficient."
            )
        };
        // The composer can occupy either crop of a type or submission.
        // Verify those locally. Never send dictated words back as pixels.
        let private = matches!(task, Task::Type(_) | Task::Send)
            || matches!(task,Task::Click(l) if is_submission(l));
        // An explicit result row can be anywhere on the screen. A crop of
        // the pressed button missed the new project heading in both live
        // runs. Require the fresh row itself after a verified delivery.
        let receipt = !marker.is_empty() && done.outcome == Outcome::Verified;
        let effect = if launch || private || receipt {
            None
        } else {
            self.judge_effect(done, &expectation, trace).await
        };
        let verified = if effect == Some(false) {
            false
        } else if launch || !marker.is_empty() {
            // Safe local OCR and scene data only, including when the seat
            // withheld a crop. Never attempt to reconstruct that crop.
            let fresh = self.inspect(controls).await;
            match (prior, fresh) {
                (Some(old), Some(new))
                    if new.frame_ns >= done.times.fresh_ns && new.frame_ns > old.frame_ns =>
                {
                    if let Task::Launch(name) = task {
                        launched(&new, old, name)
                    } else if marker == "receipts" {
                        sent(old, &new)
                    } else if matches!(marker, "drafts" | "replies" | "comment") {
                        incremented(old, &new, marker)
                    } else {
                        let changed = changed_row(old, &new, marker).is_some();
                        if changed
                            && marker == "saved"
                            && done.outcome == Outcome::Verified
                            && let Some(slot) = resume::receipt(&new)
                            && resume::receipt(old) != Some(slot)
                        {
                            self.saved = Some(fingerprint(slot));
                        }
                        changed && (marker != "saved" || self.saved.is_some())
                    }
                }
                _ => false,
            }
        } else {
            // Typing has a separate compositor receipt: editor serial,
            // keyboard identity, change inside the field and nowhere else.
            matches!(task, Task::Type(_)) || effect == Some(true)
        };
        if !verified {
            done.outcome = Outcome::Unverified;
        }
        effect
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn launch_needs_a_new_focused_window_with_the_app_name() {
        for (app, focused, seen, ok) in [
            ("t3", true, false, true),
            ("t3", true, true, false),
            ("t3", false, false, false),
            ("T33", true, false, false),
            ("electron", true, false, false),
        ] {
            let mut current = View::default();
            current.windows.push(seat::WindowInfo {
                id: 2,
                output: 1,
                focused,
                bounds: [0, 0, 400, 300],
                app_id: app.into(),
                title: "T3 — Lab threads".into(),
            });
            let old = if seen {
                current.clone()
            } else {
                View::default()
            };
            assert_eq!(
                launched(&current, &old, "t3"),
                ok,
                "{app} focus={focused} seen={seen}"
            );
        }
    }

    #[test]
    fn only_one_new_receipt_can_confirm_a_send() {
        use super::super::queue::tests::view;
        let mut old = view(&["No receipts", "Send"]);
        old.partial = true;
        let mut missing = view(&["Send"]);
        missing.partial = true;
        assert!(!sent(&missing, &view(&["Receipts 1"])));
        for (lines, ok) in [
            (vec!["Receipts 1"], true),
            (vec!["Receipts 2"], false),
            (vec!["Send"], false),
            (vec!["Receipts 1", "Receipts 1"], false),
        ] {
            assert_eq!(sent(&old, &view(&lines)), ok, "{lines:?}");
        }
    }

    #[test]
    fn one_write_requires_one_matching_counter_change() {
        use super::super::queue::tests::view;
        let old = view(&["A replies: 2", "B replies: 0"]);
        for (lines, want) in [
            (["A replies: 3 — done", "B replies: 0"], true),
            (["A replies: 2 — error", "B replies: 0"], false),
            (["A replies: 4", "B replies: 0"], false),
            (["A replies: 3", "B replies: 1"], false),
            (["A replies: 3", "A replies: 3"], false),
            (["B replies: 0", "C replies: 3"], false),
        ] {
            assert_eq!(
                incremented(&old, &view(&lines), "replies"),
                want,
                "{lines:?}"
            );
        }
    }

    #[test]
    fn a_receipt_requires_a_later_export() {
        for (evidence_ns, input_ns, fresh_ns, verified_ns, want) in [
            (1, 2, 3, 4, true),
            (0, 2, 3, 4, false),
            (2, 2, 3, 4, false),
            (1, 2, 2, 3, false),
            (1, 2, 4, 3, false),
            (1, 2, 0, 0, false),
        ] {
            let times = Times {
                evidence_ns,
                input_ns,
                fresh_ns,
                verified_ns,
                ..Default::default()
            };
            assert_eq!(ordered(&times), want, "{times:?}");
        }
    }
}
