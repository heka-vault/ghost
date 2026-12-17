//! While Ghost is writing, every utterance is judged for what the person
//! means: more text, finish (keep it), cancel (drop it), the local Stop, or
//! a request about the text or the desktop. The decision engine decides
//! with context; the name is evidence, never a requirement. Without the
//! engine, on a timeout, an abstention or a protected field, a local rule
//! decides. No words reach a log, the journal or a trace from here.
use super::*;
use ghost_infer::wake::{
    detector::{ADDRESS_PHRASE, REMAINDER_FUZZY},
    match_opening,
};
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Meaning {
    Text,
    Finish,
    Cancel,
    Stop,
    Request,
}

/// Who decided. `Private` is the local rule because nothing may be sent:
/// the field is protected or unknown, or this is an explicit private
/// recording (literal dictation, ADR 0082 as amended 2026-12-17).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum By {
    Engine,
    Local,
    Private,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Decided {
    pub meaning: Meaning,
    pub by: By,
    /// CLOCK_MONOTONIC ns when the decision was taken.
    pub at_ns: u64,
}

/// A silence this long before an utterance makes it stand alone.
pub(super) const PAUSE: Duration = Duration::from_millis(600);
/// The most of an utterance that leaves the machine, in bytes.
const WORDS: usize = 240;
/// The decision must land well inside the provisional window.
const DEADLINE: Duration = Duration::from_millis(450);

/// One utterance while writing, with what a person listening would use.
#[derive(Clone, Copy, Debug)]
pub(super) struct Said<'a> {
    pub words: &'a str,
    /// The text written so far in this passage or dictation.
    pub written: &'a str,
    /// Silence since the previous utterance ended; None for the first.
    pub pause: Option<Duration>,
    /// Explicit literal dictation: requests are text by the standing rule.
    pub literal: bool,
    /// The piece just before was only the name, in the same breath.
    pub named_before: bool,
}

const FINISH: &[&str] = &[
    "stop dictating",
    "stop dictation",
    "done dictating",
    "end dictation",
    "end dictating",
    "finish dictation",
    "finish dictating",
    "stop writing",
    "done writing",
    "finish writing",
    "that s all",
    "thats all",
    "that is all",
    "i m done",
    "im done",
    "i am done",
    "i m finished",
    "i am finished",
    "finished",
    "done",
    "that s it",
    "we re done",
];

const CANCEL: &[&str] = &[
    "cancel dictation",
    "cancel dictating",
    "cancel the dictation",
    "cancel writing",
    "discard dictation",
    // How the recogniser writes "cancel dictation" said quickly.
    "canceled dictation",
    "cancelled dictation",
];

const STOP: &[&str] = &["stop", "stop stop", "stop now", "cancel"];

const DANGLING: &[&str] = &[
    "and", "so", "then", "the", "a", "an", "to", "into", "with", "from", "my", "of", "on", "or",
    "him", "her", "them", "you", "me", "us", "that", "for", "said", "says", "say", "told", "asked",
    "but", "because", "was", "is", "are", "be",
];

/// Words that may follow a control without changing it.
const AFTER: &[&str] = &["now", "thanks", "thank you", "please", "here", "for now"];

fn table(rest: &str) -> Option<Meaning> {
    let rest = AFTER
        .iter()
        .find_map(|w| rest.strip_suffix(w).map(str::trim_end))
        .filter(|r| !r.is_empty() && !STOP.contains(r))
        .unwrap_or(rest);
    if FINISH.contains(&rest) {
        Some(Meaning::Finish)
    } else if CANCEL.contains(&rest) {
        Some(Meaning::Cancel)
    } else if STOP.contains(&rest) {
        Some(Meaning::Stop)
    } else {
        None
    }
}

fn controls() -> impl Iterator<Item = &'static str> {
    FINISH.iter().chain(CANCEL).chain(STOP).copied()
}

/// What the words say before the decision, all local and deterministic.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub(super) struct Facts {
    /// A word that sounds like the name came first.
    pub name_like_first: bool,
    pub quoted: bool,
    /// The written text ends mid-sentence and this picks it up.
    pub continues_sentence: bool,
    /// The written text ends without a sentence's end, or on a word that
    /// needs more ("to", "the"). Worked out here; the text is never sent.
    pub ends_mid_sentence: bool,
    pub nothing_written: bool,
    /// A lone word shaped like "stop" ("Stap", "Stapen", "Stomp"):
    /// evidence for the engine, never a decision by itself.
    pub sounds_like_stop: bool,
    /// Seconds of silence before, to a tenth; None for the first.
    pub pause_seconds: Option<f64>,
    /// The utterance after an optional name, lowercase, without punctuation.
    #[serde(skip)]
    rest: String,
    /// One short word in front of a control phrase, not a name.
    #[serde(skip)]
    extra: bool,
    #[serde(skip)]
    control: Option<Meaning>,
}

fn quoted(words: &str) -> bool {
    let w = words.trim();
    w.starts_with(['"', '“', '‘', '\''])
        || w.trim_end_matches(['.', '!', '?'])
            .ends_with(['"', '”', '’'])
}

/// The name, misheard or not, at the start of the utterance only.
fn after_name(plain: &str) -> Option<String> {
    let openers: Vec<&str> = controls().collect();
    let found = match_opening(plain, ADDRESS_PHRASE, REMAINDER_FUZZY, &openers)?;
    let rest = normal(&found.remainder);
    let before = plain.strip_suffix(rest.as_str())?.trim_end();
    // Only a lead and the name itself: never a sentence before it.
    (!before.is_empty() && before.split_whitespace().count() <= 2).then_some(rest)
}

pub(super) fn facts(said: &Said<'_>) -> Facts {
    let plain = normal(said.words);
    let named = after_name(&plain);
    let rest = named.clone().unwrap_or_else(|| plain.clone());
    let mut control = table(&rest);
    let mut extra = false;
    if control.is_none()
        && let Some((first, tail)) = rest.split_once(' ')
        && first.chars().count() <= 6
        && let Some(m) = table(tail).filter(|m| *m != Meaning::Stop || tail == "stop")
    {
        // "Go stop dictating", "Coast, done dictating", "okay that's all".
        control = Some(m);
        extra = true;
    }
    if control.is_none() && plain.split_whitespace().count() <= 6 {
        // A short utterance with a whole ending as one of its clauses:
        // "That's it, I'm done.", "Never mind. Cancel the dictation."
        control = said
            .words
            .split([',', '.', ';', '!', '?', '…', '—'])
            .map(normal)
            .filter_map(|c| table(&after_name(&c).unwrap_or(c)))
            .find(|m| *m != Meaning::Stop);
        extra = control.is_some();
    }
    let written = normal(said.written);
    let open = !said.written.trim().is_empty()
        && !said
            .written
            .trim_end()
            .ends_with(['.', '!', '?', '…', ':', '"', '”']);
    let dangling = written
        .split_whitespace()
        .last()
        .is_some_and(|w| DANGLING.contains(&w));
    let first_lower = said
        .words
        .trim_start()
        .chars()
        .next()
        .is_some_and(char::is_lowercase);
    let short = said.pause.is_none_or(|p| p < PAUSE);
    Facts {
        name_like_first: named.is_some() || said.named_before,
        quoted: quoted(said.words),
        continues_sentence: dangling || (short && (open || first_lower)),
        ends_mid_sentence: open || dangling,
        nothing_written: written.is_empty(),
        sounds_like_stop: stop_shaped(&plain),
        pause_seconds: said
            .pause
            .map(|p| (p.as_secs_f64().min(30.0) * 10.0).round() / 10.0),
        rest,
        extra,
        control,
    }
}

/// One word whose consonants open like "stop" (s or z, then t or d, then
/// a vowel): the recogniser's "Stap", "Stapen", "Stomp", "Zdoby".
fn stop_shaped(plain: &str) -> bool {
    let mut words = plain.split_whitespace();
    let (Some(word), None) = (words.next(), words.next()) else {
        return false;
    };
    let b = word.as_bytes();
    word.len() <= 7
        && b.len() >= 3
        && matches!(b[0], b's' | b'z')
        && matches!(b[1], b't' | b'd')
        && matches!(b[2], b'a' | b'o' | b'u')
}

/// A control said as a whole, with or without the name and with no other
/// word: the only control that can end a sentence inside one utterance.
pub(super) fn exact(words: &str) -> Option<Meaning> {
    if words.len() > 96 || quoted(words) {
        return None;
    }
    let f = facts(&Said {
        words,
        written: "",
        pause: None,
        literal: true,
        named_before: false,
    });
    f.control
        .filter(|m| !f.extra && (*m != Meaning::Stop || f.name_like_first))
}

/// A piece that is only the name, misheard or not ("Ghosts", "Go.", "Coast.").
pub(super) fn name_only(words: &str) -> bool {
    let plain = normal(words);
    !plain.is_empty()
        && plain.split_whitespace().count() <= 2
        && after_name(&format!("{plain} stop dictating")).as_deref() == Some("stop dictating")
}

/// The local rule, used alone when the engine is absent, slow, unsure or
/// not allowed to see the words:
///
/// - quoted speech, or speech that picks up a sentence the text left
///   open, is text unless it opens with the name;
/// - a finish or cancel phrase alone is that control;
/// - with one short extra word in front ("Go stop dictating"), only
///   after a pause or with the name;
/// - a lone "Stop" only after a pause or with the name;
/// - in a draft, a standalone command the router knows ("Open Files",
///   "Save it as heating") after a pause is a request;
/// - everything else is text.
pub(super) fn local(said: &Said<'_>) -> Meaning {
    let f = facts(said);
    let paused = said.pause.is_some_and(|p| p >= PAUSE);
    if f.quoted || (f.continues_sentence && !f.name_like_first) {
        return Meaning::Text;
    }
    match f.control {
        Some(Meaning::Stop) if paused || f.name_like_first => return Meaning::Stop,
        Some(Meaning::Stop) => return Meaning::Text,
        Some(m) if !f.extra || paused || f.name_like_first => return m,
        _ => {}
    }
    if !said.literal && paused && request(said.words) {
        return Meaning::Request;
    }
    Meaning::Text
}

/// The deterministic router recognises a command, not a sentence.
fn request(words: &str) -> bool {
    let plain = normal(words);
    if plain.split_whitespace().count() > 8 {
        return false;
    }
    matches!(
        plain.as_str(),
        "send it" | "send it now" | "send this draft" | "send the draft" | "read it back"
    ) || matches!(
        route(words, None),
        Action::Window(_)
            | Action::Shell(_)
            | Action::Browser(..)
            | Action::Edit(_)
            | Action::Notes(_)
            | Action::Terminal(_)
            | Action::Read(_)
            | Action::Help
            | Action::Show
    ) || fast(words).is_some_and(|t| !matches!(t, Task::Type(_)))
}

/// Exactly what leaves the machine for one decision in an ordinary draft:
/// the utterance, at most 240 bytes, and facts about the draft worked out
/// here. Never the written text, a literal span or partial speech.
pub(super) fn state(said: &Said<'_>, f: &Facts) -> Option<Value> {
    let words = said.words.trim();
    if said.literal || words.is_empty() || words.len() > WORDS {
        return None;
    }
    Some(json!({
        "words": words,
        "name_like_first": f.name_like_first,
        "quoted": f.quoted,
        "continues_sentence": f.continues_sentence,
        "ends_mid_sentence": f.ends_mid_sentence,
        "nothing_written": f.nothing_written,
        "sounds_like_stop": f.sounds_like_stop,
        "pause_seconds": f.pause_seconds,
    }))
}

const INSTRUCTIONS: &str = "Ghost is writing what the person says into a text box. Every word is spoken to Ghost, and the speech recogniser often mishears it. What does words mean here? The text written so far is not shown: ends_mid_sentence says whether it stops in the middle of a sentence, continues_sentence whether words pick it up, sounds_like_stop whether a lone word sounds like Stop (Stap, Stapen). A word that sounds like the name Ghost first (name_like_first) is evidence of a control, but the name is often misheard (Go, Coast, Ghosts) or left out. A short utterance standing alone after a pause that is a way of ending, discarding or halting the writing, even misheard, is that control. A sentence that says more after the ending words (That's all we know so far), quotes or reports what someone said, picks up an unfinished sentence, or is a short reply like Okay or Thanks is text.";

pub(super) fn criteria(literal: bool) -> Value {
    let mut c = json!({
        "text": "More words to write: content that continues or adds to the text, including quoted or reported speech that mentions stopping or dictating.",
        "finish": "The person is done writing and keeps the text: stop dictating, stop writing, done dictating, end dictation, that's all, I'm done, possibly misheard.",
        "cancel": "The person wants the dictation thrown away: cancel dictation, discard it.",
        "stop": "A bare halt with nothing about writing, such as Stop or Stop now, possibly misheard.",
    });
    if !literal {
        c["request"] = json!(
            "A command to the desktop or about this text, not content: send it, save it, read it back, scratch that, open an app, close a window."
        );
    }
    c
}

fn meaning(choice: &str) -> Option<Meaning> {
    Some(match choice {
        "text" => Meaning::Text,
        "finish" => Meaning::Finish,
        "cancel" => Meaning::Cancel,
        "stop" => Meaning::Stop,
        "request" => Meaning::Request,
        _ => return None,
    })
}

/// One closed question. Returns the choice and its confidence, or None on
/// a timeout, an error or an answer outside the criteria.
pub(super) async fn ask(jev: &dyn Jev, said: &Said<'_>) -> Option<(Meaning, f64)> {
    let f = facts(said);
    let state = serde_json::to_string(&state(said, &f)?).ok()?;
    let criteria = criteria(said.literal);
    let mut questions = serde_json::Map::new();
    questions.insert(
        "writing".into(),
        json!({"type":"choice","instructions":INSTRUCTIONS,"criteria":criteria}),
    );
    let answer = tokio::time::timeout(DEADLINE, jev.ask(json!([state]), questions))
        .await
        .ok()?
        .ok()?;
    let row = &answer["answers"]["writing"];
    let choice = row["choice"].as_str()?;
    criteria.get(choice)?;
    let confidence = row["confidence"]
        .as_f64()
        .filter(|c| (0.0..=1.0).contains(c))?;
    let p = row["probabilities"][choice].as_f64().unwrap_or(confidence);
    Some((meaning(choice)?, confidence.min(p)))
}

/// The engine's answer counts at this confidence or above.
pub(super) const SURE: f64 = 0.5;

/// The engine's answer when it is sure; an unsure Stop when the lone word
/// is also shaped like "stop" after a pause; else the local rule. Literal
/// dictation never becomes a request.
pub(super) fn choose(
    engine: Option<(Meaning, f64)>,
    said: &Said<'_>,
    private: bool,
) -> (Meaning, By) {
    let (meaning, by) = match engine {
        Some((m, confidence)) if confidence >= SURE => (m, By::Engine),
        // Two weak signals that agree: the engine leans to Stop and the
        // lone word, after a pause, is shaped like "stop" ("Stap.").
        Some((Meaning::Stop, _))
            if facts(said).sounds_like_stop && said.pause.is_some_and(|p| p >= PAUSE) =>
        {
            (Meaning::Stop, By::Engine)
        }
        _ => (local(said), if private { By::Private } else { By::Local }),
    };
    if said.literal && meaning == Meaning::Request {
        (Meaning::Text, by)
    } else {
        (meaning, by)
    }
}

impl Desk {
    /// Decide one utterance while writing. A protected or unknown field
    /// sends nothing; the local rule decides there.
    pub(super) async fn writing(
        &self,
        desktop: Option<Arc<world::Desktop>>,
        said: &Said<'_>,
    ) -> Decided {
        let private = said.literal || desktop.is_none_or(|d| d.field.is_none_or(|f| f.protected));
        let engine = match self.jev.as_deref() {
            Some(jev) if !private => ask(jev, said).await,
            _ => None,
        };
        let (meaning, by) = choose(engine, said, private);
        Decided {
            meaning,
            by,
            at_ns: now_ns(),
        }
    }
}

// ---- Opening a draft ---------------------------------------------------------

/// First-person openers that announce what comes next.
const ANNOUNCE_WHO: &[&str] = &[
    "i m going to ",
    "i am going to ",
    "i m gonna ",
    "i want to ",
    "i d like to ",
    "i ll ",
    "i need to ",
    "let me ",
    "let s ",
];

const ANNOUNCE_WHAT: &[&str] = &[
    "write",
    "dictate",
    "type",
    "jot down",
    "put down",
    "take down",
];

/// The local stand-in for the opening, used only where the engine is not
/// there or is unsure: a first-person announcement that writing comes
/// next ("I'm going to write a short note about the heating"), or a plain
/// "take this down" / "write what I say".
pub(super) fn local_opening(words: &str) -> bool {
    if quoted(words) {
        return false;
    }
    let plain = normal(words);
    let plain = ["okay ", "ok ", "so ", "alright ", "right "]
        .iter()
        .find_map(|lead| plain.strip_prefix(lead))
        .unwrap_or(&plain);
    let plain = after_name(plain).unwrap_or_else(|| plain.to_owned());
    let announced = ANNOUNCE_WHO.iter().any(|who| {
        plain
            .strip_prefix(who)
            .is_some_and(|rest| ANNOUNCE_WHAT.iter().any(|what| rest.starts_with(what)))
    });
    announced
        || [
            "take this down",
            "take a note",
            "start writing",
            "write what i say",
            "type what i say",
            "write down what i say",
        ]
        .iter()
        .any(|p| plain.starts_with(p))
}

const OPENING: &str = "A text box is focused and nothing is being written yet. Ghost writes what the person dictates. Is the person about to dictate? words is what they just said, as a speech recogniser heard it. Announcing the subject of what they will now say for Ghost to write (I'm going to write a note about the heating, let me dictate a reply to Sam, here is what I want to put in this message, take this down, start writing) is dictate: the words that follow are the text, and these words are not. A request that holds its own text or asks Ghost to write something by itself is request. Talk about writing by someone else, at another time or in the past is talk.";

pub(super) fn opening_criteria() -> Value {
    json!({
        "intro": "dictate: the person announces that they will now say the text to be written here",
        "request": "request: a command, or a request that already holds its text or asks Ghost to compose it",
        "talk": "talk: about writing by someone else, at another time, in the past, or about something else",
    })
}

/// Exactly what leaves the machine to judge an opening: the utterance and
/// two facts. Never the field's contents.
pub(super) fn opening_state(words: &str, field_has_text: Option<bool>) -> Option<Value> {
    let words = words.trim();
    if words.is_empty() || words.len() > WORDS {
        return None;
    }
    let plain = normal(words);
    Some(json!({
        "words": words,
        "name_like_first": after_name(&plain).is_some(),
        "field_has_text": field_has_text,
    }))
}

/// One closed question: whether the words open a draft, with confidence.
pub(super) async fn ask_opening(
    jev: &dyn Jev,
    words: &str,
    field_has_text: Option<bool>,
) -> Option<(bool, f64)> {
    let state = serde_json::to_string(&opening_state(words, field_has_text)?).ok()?;
    let criteria = opening_criteria();
    let mut questions = serde_json::Map::new();
    questions.insert(
        "opening".into(),
        json!({"type":"choice","instructions":OPENING,"criteria":criteria}),
    );
    let answer = tokio::time::timeout(DEADLINE, jev.ask(json!([state]), questions))
        .await
        .ok()?
        .ok()?;
    let row = &answer["answers"]["opening"];
    let choice = row["choice"].as_str()?;
    criteria.get(choice)?;
    let confidence = row["confidence"]
        .as_f64()
        .filter(|c| (0.0..=1.0).contains(c))?;
    let p = row["probabilities"][choice].as_f64().unwrap_or(confidence);
    Some((choice == "intro", confidence.min(p)))
}

/// The engine's answer when it is sure, else the local stand-in.
pub(super) fn choose_opening(engine: Option<(bool, f64)>, words: &str) -> (bool, By) {
    match engine {
        Some((intro, confidence)) if confidence >= SURE => (intro, By::Engine),
        _ => (local_opening(words), By::Local),
    }
}

/// Whether to ask at all: a long sentence, or one the local stand-in
/// already suspects. Short ordinary requests pay no second question.
pub(super) fn worth_asking(words: &str) -> bool {
    words.split_whitespace().count() >= 6 || local_opening(words)
}

#[cfg(test)]
/// The rig's fixture engine for the opening: what a confident engine says
/// for the rig's own fixture speech.
pub(in crate::desktop::coordinator) fn fixture_opening(state: &Value) -> &'static str {
    let words = state["words"].as_str().unwrap_or_default();
    if local_opening(words) {
        "intro"
    } else if normal(words).starts_with("i ") {
        "talk"
    } else {
        "request"
    }
}

#[cfg(test)]
/// The fixture engine's answer for the rig: what a confident engine says
/// for the rig's own fixture speech. It reads the facts Ghost sends and
/// the words, and is deliberately simple; it is not the local rule.
pub(in crate::desktop::coordinator) fn fixture_answer(state: &Value) -> &'static str {
    let words = state["words"].as_str().unwrap_or_default();
    let plain = normal(words);
    let paused = state["pause_seconds"].as_f64().is_some_and(|p| p >= 0.6);
    let named = state["name_like_first"] == true;
    let continues = state["continues_sentence"] == true;
    if state["quoted"] == true || (continues && !named) {
        return "text";
    }
    let rest = plain
        .split_once(' ')
        .filter(|(first, rest)| (named || first.len() <= 6) && table(rest).is_some())
        .map_or(plain.as_str(), |(_, rest)| rest);
    match table(rest) {
        Some(Meaning::Finish) => return "finish",
        Some(Meaning::Cancel) => return "cancel",
        Some(_) => return "stop",
        None => {}
    }
    // One edit from "stop", alone after a pause: the recogniser's "Stapen".
    if paused && plain.split_whitespace().count() == 1 && near_stop(&plain) {
        return "stop";
    }
    // A standalone command in a draft: the rig's own requests.
    let verb = plain.split_whitespace().next().unwrap_or_default();
    if paused && plain.split_whitespace().count() <= 8 && FIXTURE_VERBS.contains(&verb) {
        return "request";
    }
    "text"
}

#[cfg(test)]
const FIXTURE_VERBS: &[&str] = &[
    "open", "save", "close", "send", "switch", "read", "undo", "scratch", "start", "show", "make",
    "quit", "delete", "select", "copy", "paste", "submit",
];

#[cfg(test)]
fn near_stop(word: &str) -> bool {
    word.starts_with("st")
        && word.len() <= 7
        && word.contains(['o', 'a'])
        && word.ends_with(['p', 'n'])
}

#[cfg(test)]
pub(super) mod tests;
