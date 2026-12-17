//! Count only visibly dated rows. A repeated boundary is one row, not
//! another meeting. An unreadable page cannot prove the end of a list.
use super::*;
use std::collections::BTreeSet;

const MONTHS: [&str; 12] = [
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

#[derive(Default)]
pub(super) struct Calendar {
    rows: BTreeSet<String>,
    previous: BTreeSet<String>,
}

fn row(text: &str, month: &str) -> Option<String> {
    let text = normal(text);
    let tokens = text.split_whitespace().collect::<Vec<_>>();
    let at = tokens.windows(2).position(|pair| {
        (pair[0] == month || pair[0] == &month[..3])
            && pair[1]
                .parse::<u8>()
                .is_ok_and(|day| (1..=31).contains(&day))
    })?;
    let mut rest = tokens.clone();
    rest.drain(at..at + 2);
    if !rest.iter().any(|s| s.chars().any(char::is_alphabetic)) {
        return None;
    }
    // The title and date sometimes exchange places under OCR.
    Some(format!(
        "{} {}",
        tokens[at + 1].parse::<u8>().ok()?,
        rest.join(" ")
    ))
}

impl Calendar {
    pub(super) fn observe(&mut self, view: &View, month: &str) -> Option<usize> {
        if view.partial {
            return None;
        }
        self.extend(rows(view), month)
    }

    fn extend<'a>(&mut self, lines: impl Iterator<Item = &'a str>, month: &str) -> Option<usize> {
        let month = normal(month);
        if !MONTHS.contains(&month.as_str()) {
            return None;
        }
        let mut page = BTreeSet::new();
        for line in lines {
            if let Some(key) = row(line, &month)
                && !page.insert(key)
            {
                // Two indistinguishable meetings in one viewport.
                return None;
            }
        }
        if page.is_empty() || (!self.previous.is_empty() && page.is_disjoint(&self.previous)) {
            return None;
        }
        self.rows.extend(page.iter().cloned());
        self.previous = page;
        Some(self.rows.len())
    }
}

use super::super::skills::{Evidence, Operation};
use super::adapter::*;
use super::queue::Bound;

/// A chat message needs a stable, visible row number. Never infer that
/// identical text means the same message.
fn message(line: &str) -> Option<(u32, &str)> {
    let rest = line.trim_start().strip_prefix('#')?;
    let (id, body) = rest.split_once(char::is_whitespace)?;
    let (_, body) = body.split_once(':')?;
    (!body.trim().is_empty()).then_some((id.parse().ok()?, body))
}

#[derive(Default)]
struct Messages {
    seen: std::collections::BTreeMap<u32, [u8; 32]>,
    previous: BTreeSet<u32>,
    count: usize,
}

impl Messages {
    fn observe(&mut self, view: &ActionView, topic: &str) -> Option<usize> {
        self.extend(view.labels.iter().map(|l| l.text.0.as_str()), topic)
    }

    fn extend<'a>(&mut self, lines: impl Iterator<Item = &'a str>, topic: &str) -> Option<usize> {
        let mut page = BTreeSet::new();
        let query = format!(" {} ", normal(topic));
        for (id, body) in lines.filter_map(message) {
            if !page.insert(id) {
                return None;
            }
            let hash = fingerprint(body);
            if let Some(old) = self.seen.insert(id, hash) {
                if old != hash {
                    return None;
                }
            } else if format!(" {} ", normal(body)).contains(&query) {
                self.count += 1;
            }
        }
        if page.is_empty()
            || (!self.previous.is_empty() && self.previous.is_disjoint(&page))
            || page.last()?.checked_sub(*page.first()?)? as usize != page.len() - 1
        {
            return None;
        }
        self.previous = page;
        Some(self.count)
    }
}

fn page(view: &ActionView, month: Option<&str>, direction: ScrollDirection) -> Option<ScrollPage> {
    let [mut left, mut top, mut right, mut bottom] = [u16::MAX, u16::MAX, 0, 0];
    for l in &view.labels {
        let data = match month {
            Some(m) => row(&l.text.0, m).is_some(),
            None => message(&l.text.0).is_some(),
        };
        if !data {
            continue;
        }
        let [x, y, w, h] = l.rect;
        left = left.min(x);
        top = top.min(y);
        right = right.max(x.checked_add(w)?);
        bottom = bottom.max(y.checked_add(h)?);
    }
    let region = [
        left,
        top,
        right.checked_sub(left)?,
        bottom.checked_sub(top)?,
    ];
    Some(ScrollPage {
        view: view.viewport,
        region,
        pointer: gestures::center(region)?,
        direction,
        detents: if month.is_some() { 2 } else { 10 },
    })
}

fn follows(old: Viewport, new: Viewport, since: u64) -> bool {
    new.frame_ns >= since
        && new.frame_ns > old.frame_ns
        && old.surface == new.surface
        && old.generation == new.generation
        && old.output == new.output
        && old.epoch == new.epoch
}

impl Desk {
    pub(super) async fn pages(
        &mut self,
        controls: &mut dyn Controls,
        heard: &Utterance,
        step: &Bound,
        mut t: Trace,
    ) -> Trace {
        t.kind = "count";
        let topic = &step.target;
        let month = (step.expect == Evidence::Calendar).then(|| normal(topic));
        let mut calendar = Calendar::default();
        let mut messages = Messages::default();
        let mut direction = ScrollDirection::Up;
        let mut prior = None;
        for _ in 0..32 {
            let Some(view) = adapter::inspect(controls, WindowTarget::Focused).await else {
                // On a seat without scroll coverage only a partial count is possible.
                if prior.is_none()
                    && let Some(v) = self.inspect(controls).await
                {
                    t.view_ns = v.ready_ns;
                    if v.partial {
                        t.outcome = Some(Outcome::Unverified);
                        t.said = PARTIAL.into();
                        return t;
                    }
                    let n = if month.is_some() {
                        calendar.observe(&v, topic)
                    } else {
                        messages.extend(rows(&v), topic)
                    };
                    t.count = n.unwrap_or_default() as u32;
                }
                if prior.is_none() {
                    t.outcome = Some(Outcome::Unavailable);
                    t.said = if t.count == 0 {
                        format!("I can't scroll this view to count {topic}. I didn't change it.")
                    } else if month.is_none() {
                        format!(
                            "I see {} messages about {topic}. I can't scroll to check the rest.",
                            t.count
                        )
                    } else {
                        format!(
                            "I see {} dated rows for {topic}. I can't scroll to check the rest.",
                            t.count
                        )
                    };
                    return t;
                }
                break;
            };
            if prior.is_some_and(|(old, since)| !follows(old, view.viewport, since)) {
                break;
            }
            t.view_ns = view.viewport.frame_ns;
            let Some(scroll) = page(&view, month.as_deref(), direction) else {
                if prior.is_none()
                    && let Some(m) = &month
                    && MONTHS.contains(&m.as_str())
                    && view
                        .labels
                        .iter()
                        .any(|l| MONTHS.iter().any(|other| row(&l.text.0, other).is_some()))
                {
                    // One visible navigation control, then require a new
                    // requested month before allowing any scroll.
                    let named = view
                        .labels
                        .iter()
                        .filter(|l| normal(&l.text.0) == *m)
                        .count();
                    let label = if named == 1 {
                        topic.clone()
                    } else if named == 0
                        && view
                            .labels
                            .iter()
                            .filter(|l| normal(&l.text.0) == "next month")
                            .count()
                            == 1
                    {
                        "Next month".into()
                    } else {
                        break;
                    };
                    let select = Bound {
                        binding: None,
                        op: Operation::Activate,
                        target: label.clone(),
                        destination: String::new(),
                        expect: Evidence::Changed,
                        contains: topic.clone(),
                    };
                    let (_, r) = self
                        .run_reviewed(controls, Task::Click(label), heard, Some(&select))
                        .await;
                    if r.outcome != Some(Outcome::Verified) {
                        return r;
                    }
                    prior = Some((view.viewport, r.fresh_ns));
                    continue;
                }
                break;
            };
            let n = if let Some(m) = &month {
                calendar.extend(view.labels.iter().map(|l| l.text.0.as_str()), m)
            } else {
                messages.observe(&view, topic)
            };
            let Some(n) = n else {
                break;
            };
            t.count = n as u32;
            let Some(request) = adapter::request(Plan::Scroll(scroll)) else {
                break;
            };
            let Ok(done) = act(controls, request).await else {
                return journal::blocked(t);
            };
            t.record(&done);
            t.count = n as u32;
            if done.outcome != Outcome::Verified
                || !proof::ordered(&done.times)
                || done.times.evidence_ns < view.viewport.frame_ns
                || done.count > 1
            {
                break;
            }
            prior = Some((view.viewport, done.times.fresh_ns));
            if done.count == 0 {
                if direction == ScrollDirection::Up {
                    direction = ScrollDirection::Down;
                } else {
                    t.said = if month.is_some() {
                        format!("{topic}: {n} meetings.")
                    } else {
                        format!("{n} messages mention {topic}.")
                    };
                    return t;
                }
            }
        }
        t.outcome = Some(Outcome::Unverified);
        t.said = if t.count == 0 {
            format!("I couldn't confirm the count for {topic}.")
        } else {
            format!(
                "I saw {} rows for {topic}. I couldn't confirm the full count.",
                t.count
            )
        };
        t
    }
}

#[cfg(test)]
mod tests {
    use super::super::queue::tests::view;
    use super::*;

    #[test]
    fn pages_must_overlap_and_duplicate_rows_need_identity() {
        let mut month = Calendar::default();
        for (lines, n) in [
            (
                vec![
                    "May 2026",
                    "May 1 Review",
                    "May 8 Standup",
                    "Jun 10 Offsite",
                ],
                Some(2),
            ),
            (
                vec!["Standup May 08", "May 8 Planning", "May 9 Review"],
                Some(4),
            ),
            (vec!["May 9 Review", "May 11 Schedule"], Some(5)),
            (vec!["May 11 Schedule", "May 11 Schedule"], None),
            (vec!["May 20 Far away"], None),
            (vec!["May 2026", "May 99 Invalid", "May 01"], None),
        ] {
            assert_eq!(month.observe(&view(&lines), "May"), n, "{lines:?}");
        }
    }
}

#[cfg(test)]
mod page_tests {
    use super::super::gestures::tests::view;
    use super::*;
    #[test]
    fn scope_wheel_to_dated_rows_and_rebind_each_page() {
        let v = view(&[
            ("May 2026", [80, 20, 70, 20]),
            ("May 1 Planning", [20, 80, 150, 15]),
            ("May 3 Design", [20, 130, 100, 15]),
            ("Submit", [20, 220, 130, 40]),
        ]);
        let p = page(&v, Some("may"), ScrollDirection::Down).unwrap();
        assert_eq!(p.region, [20, 80, 150, 65]);
        assert_eq!(p.pointer, [95, 112]);
        assert!(page(&v, Some("june"), ScrollDirection::Down).is_none());
        for (frame_ns, surface, ok) in [
            (17, 4, false),
            (19, 4, false),
            (20, 4, true),
            (25, 7, false),
        ] {
            let next = Viewport {
                frame_ns,
                surface,
                ..p.view
            };
            assert_eq!(follows(p.view, next, 20), ok, "{next:?}");
        }
    }
    #[test]
    fn count_overlapping_numbered_messages_once() {
        let mut messages = Messages::default();
        for (lines, want) in [
            (["#01 A: host", "#02 B: hosted", "#03 A: host"], Some(2)),
            (["#03 A: host", "#04 A: host", "#05 C: hostess"], Some(3)),
            (["#05 C: host", "#06 A: host", "#07 C: host"], None),
        ] {
            let v = view(&lines.map(|s| (s, [10, 20, 40, 20])));
            assert_eq!(messages.observe(&v, "host"), want, "{lines:?}");
        }
    }
}
