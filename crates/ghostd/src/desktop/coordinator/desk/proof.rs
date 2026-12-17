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
        self.proof = done.proof;
        self.field_source = done.field_source;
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
    if old.partial {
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

pub(super) fn sent_count(view: &View) -> Option<u32> {
    const NAMES: [&str; 4] = ["receipts", "sent", "delivered", "receipt"];
    let mut counts = rows(view).filter_map(|row| {
        let line = normal(row);
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            ["no", rest @ ..] if rest.iter().any(|w| NAMES.contains(w)) && rest.len() <= 2 => {
                Some(0)
            }
            [label @ .., n] if !label.is_empty() && label.len() <= 3 => {
                let n = n.parse::<u32>().ok()?;
                label.iter().any(|w| NAMES.contains(w)).then_some(n)
            }
            _ => None,
        }
    });
    let first = counts.next()?;
    counts.next().is_none().then_some(first)
}

fn sent(old: &View, new: &View) -> bool {
    // Both values must be read, even zero. A redacted composer elsewhere
    // on the page need not invalidate a separately observed receipt.
    // Any one count whose label names a sent or delivered count:
    // "Receipts: 1", "Sent receipts: 1", "Sent: 2", "Delivered 3",
    // "Messages sent: 1", or "No receipts" for zero.
    matches!((sent_count(old),sent_count(new)),(Some(a),Some(b)) if a.checked_add(1)==Some(b))
}

/// The draft field that took the text is empty after the send: the same
/// surface, read by the compositor after the input, reporting no text.
/// A field that lost focus or a client that does not say proves nothing.
fn emptied(typed: seat::Typed, input_ns: u64, now: &world::Desktop) -> bool {
    typed.nonempty
        && now.taken_ns > input_ns
        && now
            .field
            .is_some_and(|f| f.surface == typed.field.surface && f.nonempty == Some(false))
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
        let ordered_delivery = ordered(&done.times);
        trace.visible_delivery = ordered_delivery
            && done.outcome == Outcome::Verified
            && !matches!(task, Task::Send)
            && !matches!(task, Task::Click(label) if is_submission(label));
        if !ordered_delivery
            || prior.is_some_and(|v| v.frame_ns == 0 || v.frame_ns >= done.times.input_ns)
        {
            done.outcome = Outcome::Unverified;
            return None;
        }
        // The worker proved window placement or matched the newly focused
        // application's identity in the compositor's scene.
        if matches!(task, Task::Window(_) | Task::Launch(_)) {
            return None;
        }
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
        if done.closed_dialog && !private && marker.is_empty() {
            done.outcome = Outcome::Verified;
            return None;
        }
        // The compositor's own model saw the press take effect (a window
        // opened or closed, a title changed, a field took the keyboard):
        // a fact, never overruled by a reading of pixels. A submission or
        // a typed draft still needs its own receipt.
        if done.proof.is_some() && !private && marker.is_empty() {
            done.outcome = Outcome::Verified;
            return None;
        }
        let effect = if private || !marker.is_empty() {
            None
        } else {
            self.judge_effect(done, &expectation, trace).await
        };
        let verified = if effect == Some(false) {
            false
        } else if !marker.is_empty() {
            // Safe local OCR and scene data only, including when the seat
            // withheld a crop. Never attempt to reconstruct that crop.
            let draft_window = prior
                .filter(|_| marker == "receipts")
                .and_then(|view| view.windows.iter().find(|w| w.focused));
            let fresh = match draft_window {
                Some(window) => match controls.seat(Request::LookWindow(window.id)).await {
                    Some(SeatReply::Look(view)) => view,
                    _ => None,
                },
                None => self.inspect(controls).await,
            };
            // A send is also proved by the draft field itself: it held
            // the text and is empty now (the compositor's own report).
            // The receipt comes back with the worker's own reply to the
            // send (`Done::typed`); the coordinator's draft is not read.
            let cleared = marker == "receipts"
                && done.outcome == Outcome::Verified
                && done
                    .typed
                    .zip(controls.world())
                    .is_some_and(|(typed, now)| emptied(typed, done.times.input_ns, &now));
            match (prior, fresh) {
                _ if cleared => true,
                (Some(old), Some(new))
                    if new.frame_ns >= done.times.fresh_ns && new.frame_ns > old.frame_ns =>
                {
                    if marker == "receipts" {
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
            // Type already carries the compositor's receipt and the field
            // repaint. For a click the bound effect answer can establish a
            // result the worker's pixel comparison alone could not prove.
            (matches!(task, Task::Type(_)) && done.outcome == Outcome::Verified)
                || effect == Some(true)
        };
        done.outcome = if verified {
            Outcome::Verified
        } else {
            Outcome::Unverified
        };
        effect
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
            (vec!["Sent receipts: 1"], true),
            (vec!["Messages sent: 1"], true),
            (vec!["Delivered 1"], true),
            (vec!["Drafts: 1"], false),
            (vec!["Sent receipts: 1", "Delivered 1"], false),
        ] {
            assert_eq!(sent(&old, &view(&lines)), ok, "{lines:?}");
        }
    }

    #[test]
    fn an_emptied_draft_field_proves_a_send() {
        use crate::desktop::world::{Desktop, FocusedField};
        let typed = seat::Typed {
            field: seat::FieldRef {
                surface: 9,
                protected: false,
            },
            serial: 3,
            nonempty: true,
            generation: 1,
        };
        let at = |surface, nonempty, taken_ns| Desktop {
            taken_ns,
            field: Some(FocusedField {
                surface,
                window: Some(surface),
                protected: false,
                nonempty,
            }),
            ..Desktop::default()
        };
        for (name, now, want) in [
            ("empty after the input", at(9, Some(false), 20), true),
            ("still holds text", at(9, Some(true), 20), false),
            ("client does not say", at(9, None, 20), false),
            ("another field", at(8, Some(false), 20), false),
            ("read before the input", at(9, Some(false), 5), false),
            (
                "no field focused",
                Desktop {
                    taken_ns: 20,
                    ..Desktop::default()
                },
                false,
            ),
        ] {
            assert_eq!(emptied(typed, 10, &now), want, "{name}");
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
