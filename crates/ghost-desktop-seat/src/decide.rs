//! Read-only Jev judgments. The owner handles Stop before calling this module.
//! Never carry a suggestion across a transcript revision or a screen change.
use std::{sync::LazyLock, time::Duration};

use base64::{Engine, engine::general_purpose::STANDARD};
use ghost_core::jev::{Jev, JevClient, JevError, JevOptions};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::anticipate::{Context, Mode};

mod direct;
pub use direct::client;
mod review;
mod routing;
pub use review::{Review, Reviewed};
pub use routing::Procedure;

#[cfg(test)]
mod tests;

// Alternate wording and criteria for an existing wire question.
// Only actual Jev answer keys belong in the question catalog.
static WORDING: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("decide/wording.json")).expect("embedded question wording")
});

pub const QUESTIONS_JSON: &str = include_str!("decide/questions.json");

static QUESTIONS: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(QUESTIONS_JSON).expect("embedded Jev questions"));

/// Build once from an already resolved OpenRouter secret. Use explicit URL and
/// model mode because core's OpenRouter preset forces 1.13 and /systemone.
pub fn openrouter(key: &str) -> Result<JevClient, JevError> {
    JevClient::new(
        key,
        false,
        JevOptions {
            model: "typesafe/jev-1.14".into(),
            base_url: Some("https://openrouter.ai/api/v1/decisions".into()),
            timeout: Duration::from_millis(500),
        },
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Observation {
    pub context: Context,
    /// Advance on every new frame, mapping, offer, or relevant tree event.
    pub generation: u64,
    /// Advance for each proposed step, including another step on a still frame.
    pub step: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Privacy {
    Clear,
    Protected,
    Unknown,
}

/// Only freshly encoded PNG pixels, without metadata. Classification covers
/// the entire rectangle, including overlays and partially intersecting fields.
pub struct Crop<'a> {
    pub observation: Observation,
    pub privacy: Privacy,
    pub png: &'a [u8],
}

#[derive(Serialize)]
pub struct Candidate<'a> {
    pub number: u64,
    pub label: &'a str,
}

/// Facts about one numbered control in the current view. All strings
/// remain data in the state, including labels that look like instructions.
#[derive(Clone, Copy, Serialize)]
pub struct Described<'a> {
    pub number: u64,
    pub label: &'a str,
    pub kind: &'a str,
    pub colour: &'a str,
    pub position: &'a str,
}

#[derive(Serialize)]
struct Menu<'a, T> {
    reference: &'a str,
    candidates: &'a [T],
}

fn menu<T: Serialize>(reference: &str, candidates: &[T]) -> Option<Value> {
    let reference = bounded(reference)?;
    Some(json!([serde_json::to_string(&Menu {
        reference,
        candidates
    })
    .ok()?]))
}

pub enum Question<'a> {
    Description {
        reference: &'a str,
        candidates: &'a [Described<'a>],
    },
    Family {
        words: &'a str,
    },
    /// Speech only. The caller offers an ordered list of exact spans.
    Partition {
        words: &'a str,
        options: &'a [Vec<&'a str>],
    },
    Procedure {
        words: &'a str,
        options: &'a [Procedure<'a>],
    },

    Speech {
        words: &'a str,
        labels: &'a [&'a str],
    },
    Target {
        reference: &'a str,
        candidates: &'a [Candidate<'a>],
        pointed: Option<u64>,
        highlighted: Option<u64>,
    },
    Locate {
        reference: &'a str,
        crop: Crop<'a>,
    },
    Risk {
        action: &'a str,
    },
    Change {
        action: &'a str,
        before: Crop<'a>,
        current: Crop<'a>,
    },
    Effect {
        expectation: &'a str,
        before: Crop<'a>,
        after: Crop<'a>,
    },
    Compare {
        action: &'a str,
        expectation: &'a str,
        before: Crop<'a>,
        after: Crop<'a>,
    },
    Icon {
        crop: Crop<'a>,
    },
}

#[derive(Debug, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Input {
    Command,
    Literal,
}
#[derive(Debug, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Risk {
    Send,
    Delete,
    Pay,
    Credentials,
    Ordinary,
}
#[derive(Debug, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Change {
    Invalid,
    Stable,
}
#[derive(Debug, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Effect {
    Observed,
    Absent,
}
#[derive(Debug, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Icon {
    Search,
    Close,
    Add,
    Delete,
    Settings,
    Back,
}

#[derive(Debug, PartialEq)]
pub enum Answer {
    Family(String),
    Partition(usize),
    Procedure(usize),
    Speech {
        addressed: Option<bool>,
        complete: Option<bool>,
        mode: Option<Input>,
    },
    Target(u64),
    /// Normalized left, top, right, bottom. Never a press coordinate.
    Location([f64; 4]),
    Risk(Risk),
    Change(Change),
    Effect(Effect),
    Comparison {
        change: Option<Change>,
        effect: Option<Effect>,
    },
    Icon(Icon),
}

impl Answer {
    /// Preparation hint only. The owner still requires the final utterance.
    pub fn prepare_mode(&self) -> Option<&Input> {
        match self {
            Self::Speech {
                addressed: Some(true),
                complete: Some(true),
                mode,
            } => mode.as_ref(),
            _ => None,
        }
    }
}

/// The production caller supplies its own shorter evidence expiry when applicable.
/// Capture this before queuing, never at the start of a network attempt.
pub struct Pending<'a> {
    observation: Observation,
    question: Question<'a>,
    expires: Instant,
    cancel: CancellationToken,
}

pub struct Reply {
    observation: Observation,
    expires: Instant,
    cancel: CancellationToken,
    answer: Answer,
}

impl Reply {
    /// Consume exactly once at the owner's final revalidation boundary.
    pub fn take(self, current: Observation) -> Option<Answer> {
        (self.observation == current
            && !self.cancel.is_cancelled()
            && Instant::now() < self.expires)
            .then_some(self.answer)
    }
}

impl<'a> Pending<'a> {
    pub fn new(
        observation: Observation,
        question: Question<'a>,
        awake: bool,
        privacy: Privacy,
        evidence_expires: Instant,
        cancel: CancellationToken,
    ) -> Option<Self> {
        if !awake || privacy != Privacy::Clear || cancel.is_cancelled() {
            return None;
        }
        let ms = match question {
            Question::Speech { .. } => 300,
            Question::Target { .. } | Question::Description { .. } | Question::Risk { .. } => 350,
            _ => 450,
        };
        let expires = evidence_expires.min(Instant::now() + Duration::from_millis(ms));
        Some(Self {
            observation,
            question,
            expires,
            cancel,
        })
    }

    pub async fn ask(self, client: &dyn Jev) -> Option<Reply> {
        if self.cancel.is_cancelled() || Instant::now() >= self.expires {
            return None;
        }
        let (state, questions) = self.question.encode(self.observation)?;
        if Instant::now() >= self.expires {
            return None;
        }
        let data = tokio::select! {
            biased;
            _ = self.cancel.cancelled() => return None,
            _ = tokio::time::sleep_until(self.expires) => return None,
            data = client.ask(state, questions) => data.ok()?,
        };
        let answer = self.question.decode(data.get("answers")?.as_object()?)?;
        if self.observation.context.mode == Mode::Literal
            && matches!(
                &answer,
                Answer::Speech {
                    mode: Some(Input::Command),
                    ..
                }
            )
        {
            return None;
        }
        (Instant::now() < self.expires && !self.cancel.is_cancelled()).then_some(Reply {
            observation: self.observation,
            expires: self.expires,
            cancel: self.cancel,
            answer,
        })
    }
}

/// Run independent screen and speech requests without serial round trips.
/// For independent consumers use Pending::ask directly under tokio::select!.
pub async fn concurrent(
    client: &dyn Jev,
    a: Pending<'_>,
    b: Pending<'_>,
) -> (Option<Reply>, Option<Reply>) {
    tokio::join!(a.ask(client), b.ask(client))
}

fn bounded(text: &str) -> Option<&str> {
    (!text.trim().is_empty() && text.len() <= 512).then_some(text)
}

impl Question<'_> {
    fn keys(&self) -> &'static [&'static str] {
        match self {
            Self::Family { .. } => &["family"],
            Self::Partition { .. } => &["partition"],
            Self::Procedure { .. } => &["family", "skill"],
            Self::Speech { .. } => &["addressed", "complete", "cut", "mode"],
            Self::Target { .. } | Self::Description { .. } => &["supported", "target"],
            Self::Locate { .. } => &["present", "location"],
            Self::Risk { .. } => &["risk"],
            Self::Change { .. } => &["change"],
            Self::Effect { .. } => &["effect"],
            Self::Compare { .. } => &["change", "effect"],
            Self::Icon { .. } => &["icon"],
        }
    }

    fn encode(&self, now: Observation) -> Option<(Value, Map<String, Value>)> {
        let mut questions: Map<_, _> = self
            .keys()
            .iter()
            .map(|&k| (k.to_owned(), QUESTIONS[k].clone()))
            .collect();
        let mut frames = Vec::new();
        let state = match self {
            Self::Family { words } => {
                if now.context.mode != Mode::Desktop {
                    return None;
                }
                json!({"words":bounded(words)?})
            }
            Self::Partition { words, options } => {
                if now.context.mode != Mode::Desktop {
                    return None;
                }
                return Some((
                    routing::partitions(words, options, &mut questions)?,
                    questions,
                ));
            }
            Self::Procedure { words, options } => {
                if now.context.mode != Mode::Desktop {
                    return None;
                }
                return Some((
                    routing::procedures(words, options, &mut questions)?,
                    questions,
                ));
            }
            Self::Speech { words, labels } => {
                if labels.len() > 16 || labels.iter().any(|label| label.len() > 128) {
                    return None;
                }
                let mode = match now.context.mode {
                    Mode::Desktop => "desktop",
                    Mode::Literal => "literal",
                    Mode::Other => return None,
                };
                json!({"words":bounded(words)?,"mode":mode,"labels":labels})
            }
            Self::Description {
                reference,
                candidates,
            } => {
                if now.context.mode != Mode::Desktop || !(1..=16).contains(&candidates.len()) {
                    return None;
                }
                questions["target"] = WORDING["description"].clone();
                let criteria = questions["target"]["criteria"].as_object_mut()?;
                for c in *candidates {
                    if c.number == 0
                        || [c.label, c.kind, c.colour, c.position]
                            .iter()
                            .any(|t| t.len() > 128)
                        || criteria
                            .insert(
                                c.number.to_string(),
                                json!(format!("candidate {}", c.number)),
                            )
                            .is_some()
                    {
                        return None;
                    }
                }
                return Some((menu(reference, candidates)?, questions));
            }
            Self::Target {
                reference,
                candidates,
                pointed,
                highlighted,
            } => {
                if !(1..=16).contains(&candidates.len()) {
                    return None;
                }
                let criteria = questions
                    .get_mut("target")?
                    .get_mut("criteria")?
                    .as_object_mut()?;
                for c in *candidates {
                    if c.number == 0
                        || c.label.len() > 128
                        || criteria
                            .insert(
                                c.number.to_string(),
                                json!(format!("candidate {}", c.number)),
                            )
                            .is_some()
                    {
                        return None;
                    }
                }
                for n in [pointed, highlighted].into_iter().flatten() {
                    if !criteria.contains_key(&n.to_string()) {
                        return None;
                    }
                }
                if let [c] = *candidates
                    && pointed.is_none()
                    && highlighted.is_none()
                    && !matches!(reference.trim(), "this" | "that" | "the other one")
                {
                    questions["target"] = WORDING["single"].clone();
                    questions["target"]["criteria"][c.number.to_string()] =
                        WORDING["match"].clone();
                    return Some((menu(reference, candidates)?, questions));
                }
                json!({"reference":bounded(reference)?,"candidates":candidates,"pointed":pointed,"highlighted":highlighted})
            }
            Self::Locate { reference, crop } => {
                frames.push(crop);
                json!({"reference":bounded(reference)?})
            }
            Self::Risk { action } => json!({"action":bounded(action)?}),
            Self::Change {
                action,
                before,
                current,
            } => {
                frames.extend([before, current]);
                json!({"action":bounded(action)?})
            }
            Self::Effect {
                expectation,
                before,
                after,
            } => {
                frames.extend([before, after]);
                json!({"expectation":bounded(expectation)?})
            }
            Self::Compare {
                action,
                expectation,
                before,
                after,
            } => {
                frames.extend([before, after]);
                json!({"action":bounded(action)?,"expectation":bounded(expectation)?})
            }
            Self::Icon { crop } => {
                frames.push(crop);
                json!({})
            }
        };
        if frames.last().is_some_and(|c| c.observation != now) {
            return None;
        }
        if frames.len() == 2 {
            let old = frames[0].observation;
            if old.context != now.context
                || old.step != now.step
                || old.generation >= now.generation
            {
                return None;
            }
        }
        let mut parts = vec![Value::String(state.to_string())];
        for crop in frames {
            if crop.privacy != Privacy::Clear
                || crop.png.len() > 512 * 1024
                || !crop.png.starts_with(b"\x89PNG\r\n\x1a\n")
            {
                return None;
            }
            for offset in [16, 20] {
                let side = u32::from_be_bytes(crop.png.get(offset..offset + 4)?.try_into().ok()?);
                if !(280..=1568).contains(&side) {
                    return None;
                }
            }
            parts.push(json!({"type":"image_url","image_url":{"url":format!("data:image/png;base64,{}",STANDARD.encode(crop.png))}}));
        }
        Some((Value::Array(parts), questions))
    }

    fn decode(&self, rows: &Map<String, Value>) -> Option<Answer> {
        if rows.len() != self.keys().len()
            || self
                .keys()
                .iter()
                .any(|&k| rows.get(k).and_then(|v| v.get("type")) != Some(&QUESTIONS[k]["type"]))
        {
            return None;
        }
        let pick = |key: &str, min: f64| {
            let row = rows.get(key)?;
            let name = row["choice"].as_str()?;
            (unit(&row["confidence"])? >= min && unit(&row["probabilities"][name])? >= min)
                .then_some(name)
        };
        let typed = |key: &str, min| Some(Value::String(pick(key, min)?.to_owned()));
        let change = || {
            let min = if rows["change"]["choice"] == "invalid" {
                0.85
            } else {
                0.95
            };
            serde_json::from_value::<Change>(typed("change", min)?).ok()
        };
        let effect = || serde_json::from_value::<Effect>(typed("effect", 0.95)?).ok();
        Some(match self {
            Self::Family { .. } => {
                let name = pick("family", 0.80)?;
                (name != "none" && QUESTIONS["family"]["criteria"].get(name).is_some())
                    .then(|| Answer::Family(name.to_owned()))?
            }
            Self::Partition { options, .. } => {
                Answer::Partition(routing::index(pick("partition", 0.25)?, options.len())?)
            }
            Self::Procedure { options, .. } => {
                let i = routing::index(pick("skill", 0.25)?, options.len())?;
                let family = pick("family", 0.80)?;
                (family == options[i].operation
                    && family != "none"
                    && QUESTIONS["family"]["criteria"].get(family).is_some())
                .then_some(Answer::Procedure(i))?
            }
            Self::Speech { .. } => {
                let addressed = predicate(&rows["addressed"]);
                let mode = pick("mode", 0.70);
                let cut = unit(&rows["cut"]["noul"])?;
                let complete = match pick("complete", 0.60) {
                    Some("waiting" | "outside") if pick("complete", 0.80).is_some() => Some(false),
                    Some("finished")
                        if cut <= 0.20
                            && addressed == Some(true)
                            && matches!(mode, Some("literal" | "command")) =>
                    {
                        Some(true)
                    }
                    _ if cut >= 0.80 => Some(false),
                    _ => None,
                };
                Answer::Speech {
                    addressed,
                    complete,
                    mode: mode.and_then(|m| serde_json::from_value(json!(m)).ok()),
                }
            }
            Self::Description { candidates, .. } => {
                if unit(&rows["supported"]["noul"])? < 0.80 {
                    return None;
                }
                let chosen = pick("target", 0.70)?;
                let id = candidates
                    .iter()
                    .find(|c| c.number.to_string() == chosen)?
                    .number;
                Answer::Target(id)
            }
            Self::Target {
                reference,
                candidates,
                pointed,
                highlighted,
            } => {
                // Even a confident number cannot create a match. Require a
                // single independent binding to the spoken name or gesture.
                let mut matching = candidates.iter().filter(|c| match reference.trim() {
                    "this" => *pointed == Some(c.number),
                    "that" => *highlighted == Some(c.number),
                    "the other one" => highlighted.is_some() && *highlighted != Some(c.number),
                    name => name.eq_ignore_ascii_case(c.label.trim()),
                });
                let id = matching.next()?.number;
                // Strong choice plus an exact binding can survive uncertain
                // support. Explicit negative evidence still vetoes the hint.
                let support = unit(&rows["supported"]["noul"])?;
                let minimum = if support >= 0.70 { 0.35 } else { 0.70 };
                if matching.next().is_some()
                    || support <= 0.30
                    || pick("target", minimum)? != id.to_string()
                {
                    return None;
                }
                Answer::Target(id)
            }
            Self::Locate { .. } => {
                let row = &rows["location"];
                if unit(&rows["present"]["noul"])? < 0.80 || unit(&row["confidence"])? < 0.80 {
                    return None;
                }
                let edge = |k: &str| unit(&row["box"][k]);
                let bounds = [edge("left")?, edge("top")?, edge("right")?, edge("bottom")?];
                if bounds[0] >= bounds[2] || bounds[1] >= bounds[3] {
                    return None;
                }
                Answer::Location(bounds)
            }
            Self::Risk { .. } => {
                // Ordinary must be sure. A consequence is taken from half
                // confidence: since 2026-12-15 a flagged consequence is the
                // only thing that holds a plainly named click, and a flag
                // costs one question, a miss one unasked press
                // (tools/desktop-access/engines/risk_tune.py).
                let min = if rows["risk"]["choice"] == "ordinary" {
                    0.95
                } else {
                    RISK_FLAG
                };
                Answer::Risk(serde_json::from_value(typed("risk", min)?).ok()?)
            }
            Self::Change { .. } => Answer::Change(change()?),
            Self::Effect { .. } => Answer::Effect(effect()?),
            Self::Compare { .. } => Answer::Comparison {
                change: change(),
                effect: effect(),
            },
            Self::Icon { .. } => Answer::Icon(serde_json::from_value(typed("icon", 0.85)?).ok()?),
        })
    }
}

/// The confidence at which Jev's send, delete, pay or credentials answer
/// holds a click for the operator's yes.
pub const RISK_FLAG: f64 = 0.50;

fn unit(v: &Value) -> Option<f64> {
    v.as_f64().filter(|x| (0.0..=1.0).contains(x))
}
fn predicate(row: &Value) -> Option<bool> {
    let p = unit(&row["noul"])?;
    if p >= 0.75 {
        Some(true)
    } else if p <= 0.25 {
        Some(false)
    } else {
        None
    }
}
