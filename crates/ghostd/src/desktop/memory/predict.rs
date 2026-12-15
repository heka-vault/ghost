//! What memory feeds the decision layer (docs/research/decision-engines.md): the next
//! task (proposal 7), an alias worth offering (proposal 19), a run worth keeping as a
//! skill, and where "back to it" resumes (proposal 22). All of it prepares or offers;
//! none of it acts.

use chrono::{DateTime, Duration, Utc};
use ghost_core::desktop_memory::{Cue, Entry, Fact, Family, MAX_STEPS, Outcome, Step, Target};

use super::fresh::app_key;

/// Steps further apart than this are not one run.
pub const RUN_GAP: Duration = Duration::seconds(120);
/// Explicit picks of one target for one cue before an alias is offered.
pub const ALIAS_AFTER: i64 = 3;
/// Times a run is seen before it is offered as a skill.
pub const SKILL_AFTER: usize = 3;
/// The longest run offered as a skill without being asked.
pub const SKILL_OFFER_STEPS: usize = 6;

/// Entries that change nothing on screen and so do not break a run.
fn transparent(e: &Entry) -> bool {
    matches!(
        e.family,
        Family::Read | Family::ReadBack | Family::Alias | Family::Skill
    )
}

/// The run just done in `session`, oldest step first: the newest entries that memory can
/// repeat, each within [`RUN_GAP`] of the next, stopping at anything else.
pub fn trailing_run(newest_first: &[Entry], session: &str) -> Vec<Step> {
    let mut steps = Vec::new();
    let mut later: Option<DateTime<Utc>> = None;
    for e in newest_first {
        if e.session != session {
            break;
        }
        if later.is_some_and(|t| t - e.at > RUN_GAP) {
            break;
        }
        if transparent(e) {
            continue;
        }
        let Some(step) = Step::from_entry(e) else {
            break;
        };
        later = Some(e.at);
        steps.push(step);
        if steps.len() == MAX_STEPS {
            break;
        }
    }
    steps.reverse();
    steps
}

/// The steps of the whole history, oldest first, with `None` where something broke a
/// run.
fn history(newest_first: &[Entry]) -> Vec<Option<Step>> {
    let mut out = Vec::new();
    let mut later: Option<&Entry> = None;
    for e in newest_first {
        if transparent(e) {
            continue;
        }
        if let Some(l) = later
            && (l.session != e.session || l.at - e.at > RUN_GAP)
        {
            out.push(None);
        }
        out.push(Step::from_entry(e));
        later = Some(e);
    }
    out.reverse();
    out
}

/// A run worth offering as a skill: the longest tail of the run just done (two steps or
/// more) that the history holds [`SKILL_AFTER`] times without overlap.
pub fn repeated(newest_first: &[Entry], session: &str) -> Option<Vec<Step>> {
    let run = trailing_run(newest_first, session);
    let all = history(newest_first);
    for len in (2..=run.len().min(SKILL_OFFER_STEPS)).rev() {
        let tail = &run[run.len() - len..];
        let mut seen = 0;
        let mut i = 0;
        while i + len <= all.len() {
            if all[i..i + len]
                .iter()
                .zip(tail)
                .all(|(a, b)| a.as_ref() == Some(b))
            {
                seen += 1;
                i += len;
            } else {
                i += 1;
            }
        }
        if seen >= SKILL_AFTER {
            return Some(tail.to_vec());
        }
    }
    None
}

/// Whether to offer `cue` as an alias for `chosen` (proposal 19): the operator picked it
/// explicitly at least [`ALIAS_AFTER`] times after these words, never missed, never
/// picked anything else for them, and the words are not already its name. Never learned
/// from a prediction: `picks` count explicit choices only.
pub fn alias_offer(picks: &[Fact], cue: &Cue, chosen: &Target) -> bool {
    if chosen.spoken_name().as_deref() == Some(cue.as_str()) || chosen.name.is_none() {
        return false;
    }
    let mut mine = None;
    for p in picks.iter().filter(|p| p.key == cue.as_str()) {
        if p.target.as_ref() == Some(chosen) {
            mine = Some(p);
        } else if p.hits > 0 {
            return false;
        }
    }
    mine.is_some_and(|p| p.hits >= ALIAS_AFTER && p.misses == 0)
}

/// A likely next step, to prepare (read-only geometry and checks), never to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prediction {
    pub step: Step,
    pub seen: usize,
}

/// Up to two steps that followed the newest step before (proposal 7), each seen at least
/// twice, most frequent first.
pub fn next(newest_first: &[Entry]) -> Vec<Prediction> {
    let all = history(newest_first);
    let Some(Some(last)) = all.last() else {
        return vec![];
    };
    let mut counts: Vec<(Step, usize, usize)> = Vec::new();
    for (i, pair) in all.windows(2).enumerate() {
        if let [Some(a), Some(b)] = pair
            && a == last
        {
            match counts.iter_mut().find(|(s, ..)| s == b) {
                Some((_, n, at)) => {
                    *n += 1;
                    *at = i;
                }
                None => counts.push((b.clone(), 1, i)),
            }
        }
    }
    counts.sort_by(|a, b| b.1.cmp(&a.1).then(b.2.cmp(&a.2)));
    counts
        .into_iter()
        .filter(|(_, n, _)| *n >= 2)
        .take(2)
        .map(|(step, seen, _)| Prediction { step, seen })
        .collect()
}

/// Where "back to it" goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bookmark {
    pub app: String,
    pub app_name: Option<String>,
    pub at: DateTime<Utc>,
}

/// The application of the newest verified action somewhere other than `current`
/// (proposal 22). Its window is found afresh; a document's state is never restored from
/// memory.
pub fn back_to_it(newest_first: &[Entry], current: Option<&str>) -> Option<Bookmark> {
    newest_first
        .iter()
        .filter(|e| {
            e.outcome == Outcome::Done && !matches!(e.family, Family::Alias | Family::Skill)
        })
        .find_map(|e| {
            let app = e.app.as_deref()?;
            (current.map(app_key) != Some(app_key(app))).then(|| Bookmark {
                app: app.to_owned(),
                app_name: e.app_name.clone(),
                at: e.at,
            })
        })
}
