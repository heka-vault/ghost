//! The writing decision on a labelled set of utterances in context, and the
//! local rule's rows. The set's heard words come from the test voice through
//! Silero and Parakeet (`hear_the_writing_set`), not from invention.
use super::*;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Mutex;

/// Today's rule before this change, kept only to measure against: the
/// phrase list and the loose-name test of dictation.rs at db4a516e.
mod before {
    use super::super::super::normal;
    use ghost_infer::wake::{
        detector::{ADDRESS_PHRASE, REMAINDER_FUZZY},
        match_opening,
    };

    const FINISH: &[&str] = &[
        "stop dictating",
        "done dictating",
        "end dictation",
        "that s all",
        "thats all",
    ];

    fn addressed_request(words: &str) -> Option<String> {
        if let Some(found) = match_opening(words, ADDRESS_PHRASE, REMAINDER_FUZZY, &[] as &[&str]) {
            return Some(found.remainder);
        }
        let found = match_opening(words, ADDRESS_PHRASE, REMAINDER_FUZZY, FINISH)?;
        let address = words.strip_suffix(&found.remainder)?.trim_end();
        address.ends_with("st").then_some(found.remainder)
    }

    /// "finish", "cancel", "stop" or "text", as the old code judged a whole
    /// piece. In a draft the old path also ended on the local Stop and asked
    /// Jev about addressed requests; only the phrase rule is measured here.
    pub fn rule(words: &str, draft: bool) -> &'static str {
        if words.len() > 96
            || words.trim().starts_with(['"', '“', '‘', '\''])
            || words.trim().ends_with(['"', '”', '’', '\''])
        {
            return "text";
        }
        let plain = normal(words);
        if draft && matches!(plain.as_str(), "stop" | "cancel") {
            return "stop";
        }
        if FINISH.contains(&plain.as_str()) {
            return "finish";
        }
        if plain == "cancel dictation" {
            return "cancel";
        }
        if plain.split_whitespace().count() > 5 {
            return "text";
        }
        match addressed_request(&plain).as_deref() {
            Some(r) if FINISH.contains(&r) => "finish",
            Some("stop" | "cancel dictation") if !draft => "cancel",
            Some("stop") => "stop",
            Some("cancel dictation") => "cancel",
            _ => "text",
        }
    }
}

fn said(words: &str, written: &str, pause: f64, literal: bool) -> Said<'static> {
    Said {
        words: Box::leak(words.to_owned().into_boxed_str()),
        written: Box::leak(written.to_owned().into_boxed_str()),
        pause: Some(Duration::from_secs_f64(pause)),
        literal,
        named_before: false,
    }
}

#[test]
fn the_local_rule_reads_intent_from_the_words_and_their_context() {
    const T: &str = "Meet Alex at noon to review the checklist.";
    use Meaning::*;
    for (words, written, pause, literal, want) in [
        // The name is evidence, never required.
        ("Ghost, stop dictating.", T, 1.0, true, Finish),
        ("Stop dictating.", T, 1.0, true, Finish),
        ("Stop dictating.", T, 0.2, true, Finish),
        ("Go stop dictating.", T, 1.5, true, Finish),
        ("Go stop dictating.", T, 0.2, true, Finish),
        ("Coast, done dictating!", T, 1.0, true, Finish),
        ("Okay, that's all.", T, 1.0, false, Finish),
        ("Ghost, I'm done.", T, 1.0, false, Finish),
        ("I'm done.", T, 1.0, false, Finish),
        ("Ghost, cancel dictation.", T, 1.0, true, Cancel),
        // A lone Stop after a pause is the local Stop; mid-sentence it is text.
        ("Stop.", T, 1.0, true, Stop),
        ("Ghost, stop.", T, 0.2, true, Stop),
        ("Stop.", "I told him to", 0.2, true, Text),
        ("Stop.", T, 0.2, true, Text),
        // Quotation, continuation and mentions are text.
        ("He said, “stop dictating.”", T, 1.0, true, Text),
        (
            "stop dictating the agenda.",
            "I told him to",
            0.3,
            true,
            Text,
        ),
        ("I told him to stop dictating terms.", T, 0.4, true, Text),
        ("Good news, the parts arrived.", T, 1.0, false, Text),
        ("Go.", T, 1.0, true, Text),
        ("Stapen!", T, 1.5, false, Text),
        // In a draft a standalone command after a pause is a request; in
        // literal dictation it stays text.
        ("Open Files.", T, 1.5, false, Request),
        ("Open Files.", T, 1.5, true, Text),
        ("Send it.", T, 1.5, false, Request),
        ("Send it.", T, 0.2, false, Text),
    ] {
        let s = said(words, written, pause, literal);
        assert_eq!(
            local(&s),
            want,
            "{words:?} after {written:?}, {pause} s, literal {literal}"
        );
    }
}

#[test]
fn only_the_utterance_and_facts_about_the_draft_are_sent() {
    let long = "word ".repeat(40);
    let written = format!("{long}The secret end of the text is here and");
    let s = said("Stop dictating.", &written, 1.0, false);
    let f = facts(&s);
    let state = state(&s, &f).unwrap();
    let keys: Vec<_> = state.as_object().unwrap().keys().cloned().collect();
    assert_eq!(
        keys,
        [
            "continues_sentence",
            "ends_mid_sentence",
            "name_like_first",
            "nothing_written",
            "pause_seconds",
            "quoted",
            "sounds_like_stop",
            "words",
        ]
    );
    assert_eq!(state["ends_mid_sentence"], true);
    assert!(!state.to_string().contains("secret"), "{state}");
    // Too long, or an explicit private recording: nothing at all.
    assert!(super::state(&said(&"x".repeat(241), "", 1.0, false), &f).is_none());
    assert!(super::state(&said("Stop dictating.", "", 1.0, true), &f).is_none());
}

/// An engine that answers one choice, records each state and can fail.
pub(in crate::desktop::coordinator::desk) struct Engine {
    answer: Option<(&'static str, f64)>,
    delay: Duration,
    pub(in crate::desktop::coordinator::desk) states: Mutex<Vec<Value>>,
}

#[async_trait::async_trait]
impl Jev for Engine {
    async fn ask(
        &self,
        state: Value,
        questions: serde_json::Map<String, Value>,
    ) -> Result<Value, ghost_core::jev::JevError> {
        self.states
            .lock()
            .unwrap()
            .push(serde_json::from_str(state[0].as_str().unwrap()).unwrap());
        tokio::time::sleep(self.delay).await;
        assert_eq!(questions.keys().collect::<Vec<_>>(), ["writing"]);
        let (choice, p) = self.answer.ok_or(ghost_core::jev::JevError::Status(503))?;
        Ok(
            json!({"answers":{"writing":{"type":"choice","choice":choice,"confidence":p,"probabilities":{choice:p}}}}),
        )
    }

    fn model(&self) -> &str {
        "test"
    }
}

pub(in crate::desktop::coordinator::desk) fn engine(
    answer: Option<(&'static str, f64)>,
    delay_ms: u64,
) -> Arc<Engine> {
    Arc::new(Engine {
        answer,
        delay: Duration::from_millis(delay_ms),
        states: Mutex::new(vec![]),
    })
}

fn field(protected: bool) -> super::super::tests::Seat {
    let mut seat = super::super::tests::Seat::default();
    seat.desktop = Some(Arc::new(world::Desktop {
        focused: Some(7),
        generation: 1,
        field: Some(world::FocusedField {
            surface: 11,
            window: Some(7),
            protected,
            ..Default::default()
        }),
        ..Default::default()
    }));
    seat
}

#[tokio::test(start_paused = true)]
async fn the_engine_decides_and_the_local_rule_covers_its_absence() {
    use Meaning::*;
    let go = said("Go stop dictating.", "Hello.", 1.5, false);
    let literal = said("Go stop dictating.", "Hello.", 1.5, true);
    let stapen = said("Stapen!", "Hello.", 1.5, false);
    let lone_go = said("Go.", "Hello.", 1.5, false);
    let quick_stap = said("Stap.", "Hello.", 0.2, false);
    for (answer, delay, protected, s, want, by, asked) in [
        // The engine's reading wins when it is sure.
        (
            Some(("finish", 0.9)),
            90,
            false,
            go,
            Finish,
            By::Engine,
            true,
        ),
        (
            Some(("stop", 0.8)),
            90,
            false,
            stapen,
            Stop,
            By::Engine,
            true,
        ),
        // Unsure, failed or late: the local rule.
        (
            Some(("finish", 0.3)),
            90,
            false,
            stapen,
            Text,
            By::Local,
            true,
        ),
        // An unsure Stop counts only for a lone word shaped like "stop",
        // after a pause.
        (
            Some(("stop", 0.3)),
            90,
            false,
            stapen,
            Stop,
            By::Engine,
            true,
        ),
        (
            Some(("stop", 0.3)),
            90,
            false,
            lone_go,
            Text,
            By::Local,
            true,
        ),
        (
            Some(("stop", 0.3)),
            90,
            false,
            quick_stap,
            Text,
            By::Local,
            true,
        ),
        (None, 90, false, go, Finish, By::Local, true),
        (
            Some(("stop", 0.9)),
            900,
            false,
            stapen,
            Text,
            By::Local,
            true,
        ),
        // An explicit private recording is never sent; the local rule decides.
        (
            Some(("text", 0.9)),
            90,
            false,
            literal,
            Finish,
            By::Private,
            false,
        ),
        // A protected field sends nothing at all.
        (
            Some(("stop", 0.9)),
            90,
            true,
            stapen,
            Text,
            By::Private,
            false,
        ),
        (
            Some(("text", 0.9)),
            90,
            true,
            go,
            Finish,
            By::Private,
            false,
        ),
    ] {
        let jev = engine(answer, delay);
        let desk = Desk::new(Some(jev.clone()));
        let seat = field(protected);
        let started = Instant::now();
        let d = desk.writing(seat.world(), &s).await;
        let label = format!(
            "{:?} {answer:?} after {delay} ms, protected {protected}",
            s.words
        );
        assert_eq!((d.meaning, d.by), (want, by), "{label}");
        assert!(started.elapsed() <= Duration::from_millis(460), "{label}");
        assert_eq!(!jev.states.lock().unwrap().is_empty(), asked, "{label}");
    }
}

// ---- The labelled set ------------------------------------------------------

#[derive(Clone, Debug)]
struct Item {
    id: String,
    said: String,
    heard: String,
    written: String,
    pause: f64,
    literal: bool,
    want: Meaning,
}

fn want(s: &str) -> Meaning {
    match s {
        "text" => Meaning::Text,
        "finish" => Meaning::Finish,
        "cancel" => Meaning::Cancel,
        "stop" => Meaning::Stop,
        _ => Meaning::Request,
    }
}

/// The plan crossed with what the recogniser heard for each voice, plus
/// the recogniser outputs recorded in earlier runs.
fn set() -> Vec<Item> {
    let plan: Value = serde_json::from_str(include_str!("said.json")).unwrap();
    let mut by_id = BTreeMap::new();
    for i in plan["items"].as_array().unwrap() {
        by_id.insert(i["id"].as_str().unwrap().to_owned(), i.clone());
    }
    let mut items = vec![];
    for line in include_str!("heard.jsonl").lines() {
        let h: Value = serde_json::from_str(line).unwrap();
        let p = &by_id[h["id"].as_str().unwrap()];
        items.push(Item {
            id: format!(
                "{}/{}",
                h["id"].as_str().unwrap(),
                h["voice"].as_str().unwrap()
            ),
            said: p["said"].as_str().unwrap().into(),
            heard: h["heard"].as_str().unwrap().into(),
            written: p["written"].as_str().unwrap().into(),
            pause: p["pause"].as_f64().unwrap(),
            literal: p["mode"] == "literal",
            want: want(p["want"].as_str().unwrap()),
        });
    }
    for r in plan["recorded"].as_array().unwrap() {
        items.push(Item {
            id: r["id"].as_str().unwrap().into(),
            said: r["said"].as_str().unwrap().into(),
            heard: r["heard"].as_str().unwrap().into(),
            written: r["written"].as_str().unwrap().into(),
            pause: r["pause"].as_f64().unwrap(),
            literal: r["mode"] == "literal",
            want: want(r["want"].as_str().unwrap()),
        });
    }
    items
}

impl Item {
    fn said(&self) -> Said<'_> {
        Said {
            words: &self.heard,
            written: &self.written,
            pause: Some(Duration::from_secs_f64(self.pause)),
            literal: self.literal,
            named_before: false,
        }
    }
    /// In literal dictation a request is text by the standing rule.
    fn want(&self) -> Meaning {
        if self.literal && self.want == Meaning::Request {
            Meaning::Text
        } else {
            self.want
        }
    }
}

const ORDER: [Meaning; 5] = [
    Meaning::Text,
    Meaning::Finish,
    Meaning::Cancel,
    Meaning::Stop,
    Meaning::Request,
];

/// A confusion table, with the two errors that matter counted apart:
/// a control written into the document, and writing ended mid-text.
fn table(name: &str, rows: &[(&Item, Meaning, Meaning)]) -> (usize, usize, usize) {
    let mut m = BTreeMap::new();
    for (_, want, got) in rows {
        *m.entry((*want as u8, *got as u8)).or_insert(0usize) += 1;
    }
    let typed = rows
        .iter()
        .filter(|(_, w, g)| *w != Meaning::Text && *g == Meaning::Text)
        .count();
    let ended = rows
        .iter()
        .filter(|(_, w, g)| *w == Meaning::Text && *g != Meaning::Text)
        .count();
    let right = rows.iter().filter(|(_, w, g)| w == g).count();
    println!("\n### {name}: {right} of {} right\n", rows.len());
    println!("| wanted \\ decided | text | finish | cancel | stop | request |");
    println!("|---|---|---|---|---|---|");
    for w in ORDER {
        let cells: Vec<String> = ORDER
            .iter()
            .map(|g| {
                m.get(&(w as u8, *g as u8))
                    .copied()
                    .unwrap_or(0)
                    .to_string()
            })
            .collect();
        println!("| {w:?} | {} |", cells.join(" | "));
    }
    println!(
        "\nA control typed into the document: {typed}. Writing ended in the middle of text: {ended}."
    );
    (right, typed, ended)
}

fn misses(rows: &[(&Item, Meaning, Meaning)]) {
    for (i, w, g) in rows.iter().filter(|(_, w, g)| w != g) {
        println!(
            "- {} [{}] said {:?} heard {:?}: wanted {w:?}, got {g:?}",
            i.id,
            if i.literal { "literal" } else { "draft" },
            i.said,
            i.heard,
        );
    }
}

#[test]
fn the_local_rule_beats_todays_on_the_labelled_set() {
    let items = set();
    assert!(items.len() >= 200, "{} items", items.len());
    let before: Vec<_> = items
        .iter()
        .map(|i| (i, i.want(), want(before::rule(&i.heard, !i.literal))))
        .collect();
    let after: Vec<_> = items
        .iter()
        .map(|i| (i, i.want(), local(&i.said())))
        .collect();
    let (b_right, b_typed, _) = table("Today's rule", &before);
    misses(&before);
    let (a_right, a_typed, a_ended) = table("The new local rule", &after);
    misses(&after);
    // A regression guard on the numbers in the report.
    assert!(
        a_right > b_right && a_typed < b_typed,
        "{a_right} right, {a_typed} typed"
    );
    assert!(a_ended <= 6, "{a_ended} ended mid-text");
}

/// The rig's fixture engines answer the new question; their answers are
/// what a confident engine says for the rig's fixture speech.
#[test]
fn the_fixture_engine_answers_the_writing_question() {
    for (words, pause, named, want) in [
        ("Go stop dictating.", 1.5, true, "finish"),
        ("Stop dictating.", 1.5, false, "finish"),
        ("Stapen!", 1.5, false, "stop"),
        ("Stop.", 1.5, false, "stop"),
        ("Open Files.", 1.5, false, "request"),
        ("Save it as heating.", 1.6, false, "request"),
        ("I told him to stop dictating terms.", 0.4, false, "text"),
    ] {
        let state = json!({"words": words, "pause_seconds": pause,
            "name_like_first": named, "quoted": false, "continues_sentence": false});
        assert_eq!(fixture_answer(&state), want, "{words}");
    }
}

// ---- Generating the set and asking the engine (by hand) ---------------------

/// Render each line in three voices and read it through Silero's segments
/// and Parakeet, as the rig does, and write what came back to the file in
/// `WRITING_HEARD`. `GHOST_CACHE_DIR` must hold the models. Fixture speech
/// only.
#[test]
#[ignore = "renders speech with Kokoro and reads it with Parakeet"]
fn hear_the_writing_set() {
    use ghost_infer::{Parakeet, Silero, VadAnalyzer, VadParams};
    use ghost_voice::frames::{Audio, Direction, Frame, Out, Stage};
    use ghost_voice::stt::{ParakeetStt, SharedRecognizer};
    let s = ghost_voice::VoiceSettings::from_env().unwrap();
    let synth: ghost_voice::tts::SharedSynth = Arc::new(std::sync::Mutex::new(
        ghost_infer::Kokoro::load(&s.kokoro_paths()).expect("Kokoro"),
    ));
    let cache = std::path::PathBuf::from(
        std::env::var("GHOST_E2E_UTTERANCES")
            .unwrap_or_else(|_| "/tmp/ghost-e2e-utterances".into()),
    );
    let base = ghost_voice::perf::audio::Voice::new(synth, &cache);
    let model: SharedRecognizer = Arc::new(std::sync::Mutex::new(
        Parakeet::load(&s.parakeet_paths(), s.stt_threads).unwrap(),
    ));
    // WRITING_PLAN=openings reads the openings instead of the endings.
    let plan: Value = serde_json::from_str(match std::env::var("WRITING_PLAN").as_deref() {
        Ok("openings") => include_str!("openings.json"),
        _ => include_str!("said.json"),
    })
    .unwrap();
    let out = std::env::var("WRITING_HEARD").unwrap();
    let mut lines = vec![];
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    for voice in ["am_michael", "af_heart", "bm_george"] {
        let speaker = base.with_voice(voice);
        for item in plan["items"].as_array().unwrap() {
            let text = item["said"].as_str().unwrap();
            let pcm = speaker.render(text).unwrap().pcm;
            let vad =
                VadAnalyzer::new(Silero::load(&s.silero_model).unwrap(), VadParams::default());
            let mut stt = ParakeetStt::new(model.clone(), Some(vad), VadParams::default(), 0.0);
            let segments = rt.block_on(async {
                let (o, mut rx) = Out::capture();
                let mut frames: Vec<Vec<i16>> = vec![vec![0i16; 320]; 25];
                frames.extend(pcm.chunks(320).map(|c| c.to_vec()));
                frames.extend(std::iter::repeat_n(vec![0i16; 320], 50));
                for f in frames {
                    stt.process(Frame::AudioIn(Audio::new(f, 16000)), Direction::Down, &o)
                        .await;
                }
                tokio::time::sleep(Duration::from_millis(300)).await;
                let mut segments = vec![];
                while let Ok(p) = rx.try_recv() {
                    if let Frame::Transcript(t) = p.frame {
                        segments.push(t);
                    }
                }
                segments
            });
            lines.push(json!({
                "id": item["id"],
                "voice": voice,
                "heard": segments.join(" "),
                "segments": segments.len(),
            }));
        }
    }
    let body: Vec<String> = lines.iter().map(Value::to_string).collect();
    std::fs::write(out, body.join("\n") + "\n").unwrap();
}

/// Ask the live engine about every item, then print the tables for the
/// engine alone and the engine with the local rule behind it. The key is
/// read from the environment for this run only; only choices, confidences
/// and times are written.
#[tokio::test]
#[ignore = "live Jev, generated fixture text only"]
async fn writing_set_live_engine() {
    let key = std::env::var("TYPESAFE_API_KEY").unwrap();
    let jev = decide::client(Some(&key), None).unwrap();
    let items = set();
    let mut alone = vec![];
    let mut both = vec![];
    let mut times = vec![];
    let mut unsure = 0;
    let mut failed = 0;
    let mut answers = vec![];
    for item in &items {
        // The engine's skill is measured on every item as a draft; as
        // built, literal dictation is decided locally and never sent.
        let draft = Said {
            literal: false,
            ..item.said()
        };
        let started = std::time::Instant::now();
        let got = ask(jev.as_ref(), &draft).await;
        times.push(started.elapsed().as_secs_f64() * 1000.0);
        let engine = match got {
            Some((m, c)) if c >= SURE => Some(m),
            Some(_) => {
                unsure += 1;
                None
            }
            None => {
                failed += 1;
                None
            }
        };
        answers.push(json!({"id": item.id, "choice": got.map(|g| format!("{:?}", g.0)), "confidence": got.map(|g| g.1)}));
        // Alone, an unsure or failed answer counts as text: no control.
        alone.push((item, item.want, engine.unwrap_or(Meaning::Text)));
        let built = choose(
            if item.literal { None } else { got },
            &item.said(),
            item.literal,
        )
        .0;
        both.push((item, item.want(), built));
    }
    table("The engine alone, every item as a draft", &alone);
    misses(&alone);
    table(
        "As built: the engine in drafts with the local rule behind it, the local rule in literal dictation",
        &both,
    );
    misses(&both);
    // How often the engine is unsure and its top choice disagrees with the
    // local rule about whether writing goes on: the "unclear" case.
    let unclear = items
        .iter()
        .zip(&answers)
        .filter(|(item, a)| {
            let c = a["confidence"].as_f64().unwrap_or(1.0);
            let top_text = a["choice"] == "Text";
            !item.literal && c < SURE && top_text != (local(&item.said()) == Meaning::Text)
        })
        .count();
    println!(
        "\nUnsure, with the engine's top choice and the local rule on different sides of text or control: {unclear} of {}.",
        items.len()
    );
    times.sort_by(f64::total_cmp);
    let pct = |q: f64| times[((times.len() - 1) as f64 * q) as usize];
    println!(
        "\nAnswered under {SURE}: {unsure}. No answer in time or an error: {failed}. Round trip ms p50 {:.0} p90 {:.0} max {:.0}.",
        pct(0.5),
        pct(0.9),
        pct(1.0)
    );
    if let Ok(path) = std::env::var("WRITING_ANSWERS") {
        let body: Vec<String> = answers.iter().map(Value::to_string).collect();
        std::fs::write(path, body.join("\n") + "\n").unwrap();
    }
}

// ---- Openings -----------------------------------------------------------------

#[test]
fn the_local_opening_hears_an_announcement_by_the_person_only() {
    for (words, want) in [
        ("I'm going to write a short note about the heating.", true),
        ("Okay, let me dictate a reply to Sam.", true),
        ("Ghost, take a note.", true),
        ("Take this down.", true),
        ("He's going to write a note about the heating.", false),
        ("I wrote a note about the heating yesterday.", false),
        ("I'm going to get a coffee.", false),
        ("Write a short note about the heating.", false),
        ("“I'm going to write” is what she said.", false),
    ] {
        assert_eq!(local_opening(words), want, "{words:?}");
    }
    let state = opening_state("Take this down.", Some(true)).unwrap();
    let keys: Vec<_> = state.as_object().unwrap().keys().cloned().collect();
    assert_eq!(keys, ["field_has_text", "name_like_first", "words"]);
}

struct Opening {
    id: String,
    said: String,
    heard: String,
    field_has_text: bool,
    want: bool,
}

fn openings() -> Vec<Opening> {
    let plan: Value = serde_json::from_str(include_str!("openings.json")).unwrap();
    let by_id: BTreeMap<String, Value> = plan["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| (i["id"].as_str().unwrap().to_owned(), i.clone()))
        .collect();
    include_str!("openings_heard.jsonl")
        .lines()
        .map(|line| {
            let h: Value = serde_json::from_str(line).unwrap();
            let p = &by_id[h["id"].as_str().unwrap()];
            Opening {
                id: format!(
                    "{}/{}",
                    h["id"].as_str().unwrap(),
                    h["voice"].as_str().unwrap()
                ),
                said: p["said"].as_str().unwrap().into(),
                heard: h["heard"].as_str().unwrap().into(),
                field_has_text: p["field_has_text"] == true,
                want: p["want"] == "intro",
            }
        })
        .collect()
}

/// As built, before the engine: a known command or a short sentence the
/// local stand-in does not suspect is never asked about.
fn asked(o: &Opening) -> bool {
    worth_asking(&o.heard) && (fast(&o.heard).is_none() || local_opening(&o.heard))
}

/// Right, a draft started while the person was only talking or asking,
/// and no draft when they meant to write.
fn opening_table(name: &str, rows: &[(&Opening, bool)]) -> (usize, usize, usize) {
    let right = rows.iter().filter(|(o, g)| o.want == *g).count();
    let started = rows.iter().filter(|(o, g)| !o.want && *g).count();
    let missed = rows.iter().filter(|(o, g)| o.want && !*g).count();
    println!(
        "\n### {name}: {right} of {} right. A draft started when the person was not writing: {started}. No draft when they meant to write: {missed}.",
        rows.len()
    );
    for (o, g) in rows.iter().filter(|(o, g)| o.want != *g) {
        println!(
            "- {} said {:?} heard {:?}: wanted {}, got {}",
            o.id,
            o.said,
            o.heard,
            if o.want { "a draft" } else { "no draft" },
            if *g { "a draft" } else { "no draft" }
        );
    }
    (right, started, missed)
}

#[test]
fn the_local_opening_on_the_labelled_openings() {
    let items = openings();
    assert!(items.len() >= 90, "{} openings", items.len());
    let rows: Vec<_> = items
        .iter()
        .map(|o| (o, asked(o) && local_opening(&o.heard)))
        .collect();
    let (_, started, missed) = opening_table("The local stand-in alone", &rows);
    assert!(
        started <= 6 && missed <= 12,
        "{started} started, {missed} missed"
    );
}

#[tokio::test]
#[ignore = "live Jev, generated fixture text only"]
async fn openings_live_engine() {
    let key = std::env::var("TYPESAFE_API_KEY").unwrap();
    let jev = decide::client(Some(&key), None).unwrap();
    let items = openings();
    let (mut alone, mut built, mut unsure, mut times) = (vec![], vec![], 0, vec![]);
    for o in &items {
        let started = std::time::Instant::now();
        let got = ask_opening(jev.as_ref(), &o.heard, Some(o.field_has_text)).await;
        times.push(started.elapsed().as_secs_f64() * 1000.0);
        if got.is_some_and(|(_, c)| c < SURE) {
            unsure += 1;
        }
        if o.want {
            println!("engine on {:?}: {got:?}", o.heard);
        }
        alone.push((o, got.is_some_and(|(intro, c)| intro && c >= SURE)));
        built.push((o, asked(o) && choose_opening(got, &o.heard).0));
    }
    let local: Vec<_> = items
        .iter()
        .map(|o| (o, asked(o) && local_opening(&o.heard)))
        .collect();
    opening_table("The local stand-in alone", &local);
    opening_table("The engine alone", &alone);
    opening_table(
        "As built: asked when worth it, the engine, the stand-in behind it",
        &built,
    );
    times.sort_by(f64::total_cmp);
    println!(
        "\nUnsure: {unsure}. Round trip ms p50 {:.0} p90 {:.0}.",
        times[times.len() / 2],
        times[times.len() * 9 / 10]
    );
}
