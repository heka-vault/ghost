//! A one- or two-word acknowledgment as Ghost goes to an app (#43).
//!
//! The operator asks for something; when the answer needs an app (`apps.json`: GitHub, T3,
//! Mobbin, the scripts app), the model's first tool call to it is the moment Ghost goes off
//! to work, and Ghost says "Sure." or "On it." right then, before the tools run, so the
//! operator knows it heard. An answer Ghost already has, or one from its own quick in-tree
//! tools (the agents, memory, rules, outputs, skills, the waiting list), just comes.
//!
//! The words are Ghost's, from two fixed lists, never the model's: a read gets one of
//! [`READ`], a change one of [`CHANGE`], picked at random and never the same twice in a
//! row. They are rendered once per voice into the cache (`~/.cache/ghost/acks-v1/`) and
//! played as they are, so nothing is synthesized on the turn's path. The model's own
//! narration ("let me check the Acme projects first") is still dropped by
//! `narration`; this is what is said in its place.
//!
//! The acknowledgment is not a turn: not in the transcript, the context, or the last reply
//! the gate reads. It plays without `BotStarted`/`BotStopped` (`Frame::Ack`), so the
//! timeline's reply, the desktop's phase and the phone's speaking events stay the
//! answer's; the shared speaking flag covers it for the barge-in rule, and the echo filter
//! is told its words, since a short clip after silence is where the canceller leaks most
//! (#42). One per turn: a reply that calls tools in several rounds is acknowledged once,
//! and not at all once any of it has been spoken.
//!
//! The moment is the first sign a reply needs a tool ([`Frame::ToolStarting`], as the
//! model begins writing the call), not the call made whole a second or more later, and it
//! is any tool that sends the model round again: Ghost's own lookups (recall, the docs,
//! the tool search) cost a model call as an app's do (2026-11-12: four turns of the live
//! run went five seconds with only the thinking sound, three of them on Ghost's own tools).
//! When the model wrote a few words before its first call ("Checking four thirteen.",
//! `crate::narration::preamble`), those are said instead of a fixed line, rendered then;
//! a goodbye's or a hold's call is not acknowledged, its own words follow.
//!
//! With a fast model in front (ADR 0050) the moment comes sooner: when the fast model
//! hands the turn to the main one ([`Frame::HandOver`]), the acknowledgment is said then,
//! and covers the main model's first token as well as the tools. Nothing has been done
//! for the turn at that point, so the operator may still be going on after a pause
//! (ADR 0049): the acknowledgment waits until the turn's grace has run from the end of
//! their speech, and is not said if they went on first.
//!
//! **It follows the close the turn got** (2026-11-12, first sound). A held answer's
//! frames reach this stage only once the turn has closed (`TurnControl`, ADR 0049), so
//! waiting a further 1.2 s from the end of speech cost up to 0.85 s on a confident close
//! and protected nothing the close had not: the operator going on before the
//! acknowledgment plays still cuts the turn, and with it the word; speech over it takes
//! the turn back as words in silence do. Only a frame seen before the turn closed (none
//! does today) still waits out the grace (`with_settle`).
//!
//! **A first sound when the model is slow** ([`FirstSound`]). When a turn's reply has
//! begun and, `after` it, the model has written no word ([`Frame::ModelWriting`]),
//! started no call, and nothing has been said, Ghost says one of [`WAIT`] then, once.
//! An answer on its way (its first word written) is never preceded by it, so a one-word
//! reply is not given a "Sure." first. `after` is chosen per connection from its measured
//! first word ([`FirstSound::for_connection`]), so a quick connection hears it only on a
//! turn that is slow for it and a slow connection never sits silent past the cap.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use rand::Rng;
use tokio_util::sync::CancellationToken;
use tracing::warn;

use crate::debug;
use crate::frames::{Audio, Direction, Frame, Out, Stage};
use crate::tts::{OnSay, SharedSynth};
use crate::turns::TurnControl;

/// Ghost going to read something.
pub const READ: &[&str] = &["Sure.", "Let's see.", "One sec.", "Checking."];
/// Ghost going to change something.
pub const CHANGE: &[&str] = &["On it.", "Will do.", "Okay.", "Sure thing."];
/// Said when the model has been silent too long (`FirstSound`): words that promise
/// nothing about what comes next, a lookup or a plain answer. Both are in [`READ`], so
/// they are rendered with it.
pub const WAIT: &[&str] = &["One sec.", "Let's see."];
/// Kokoro's rate, and the playback's.
pub const RATE: u32 = 24_000;
/// The cache folder; a new list or a new way of rendering is a new version.
const VERSION: &str = "acks-v2";
/// Kept around the words when a clip is trimmed: enough that it starts and ends softly.
const LEAD_SECS: f64 = 0.02;
const TAIL_SECS: f64 = 0.04;

/// Only the spoken part: Kokoro pads a short phrase with about 0.2 s of silence after it,
/// which the answer would wait behind when it is ready before the acknowledgment ends.
/// Silence is under 2% of the clip's peak (-34 dB).
pub fn trim(pcm: &[i16]) -> Vec<i16> {
    let peak = pcm.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
    let floor = peak / 50;
    let Some(first) = pcm.iter().position(|s| s.unsigned_abs() > floor) else {
        return Vec::new();
    };
    let last = pcm
        .iter()
        .rposition(|s| s.unsigned_abs() > floor)
        .unwrap_or(first);
    let lead = (LEAD_SECS * f64::from(RATE)) as usize;
    let tail = (TAIL_SECS * f64::from(RATE)) as usize;
    pcm[first.saturating_sub(lead)..(last + 1 + tail).min(pcm.len())].to_vec()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AckKind {
    Read,
    Change,
}

impl AckKind {
    pub fn lines(self) -> &'static [&'static str] {
        match self {
            AckKind::Read => READ,
            AckKind::Change => CHANGE,
        }
    }
}

/// Every word an acknowledgment can say, lowercased: what the echo filter drops.
pub fn words() -> HashSet<String> {
    READ.iter()
        .chain(CHANGE)
        .flat_map(|l| crate::echo::words(l))
        .collect()
}

/// One clip: the words and their audio at [`RATE`].
#[derive(Clone)]
pub struct Clip {
    pub text: &'static str,
    pub pcm: Arc<Vec<i16>>,
}

/// The lists rendered in one voice at one speed.
#[derive(Clone, Default)]
pub struct Voiced {
    pub read: Vec<Clip>,
    pub change: Vec<Clip>,
}

impl Voiced {
    pub fn of(&self, kind: AckKind) -> &[Clip] {
        match kind {
            AckKind::Read => &self.read,
            AckKind::Change => &self.change,
        }
    }
}

fn key(voice: &str, speed: f64) -> String {
    let voice: String = voice
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("{voice}@{speed:.2}")
}

fn slug(text: &str) -> String {
    crate::echo::words(text).join("-")
}

/// The rendered clips, by voice, shared by every session: rendered once from the loaded
/// Kokoro (on a thread of its own, a phrase at a time so a reply's speech can go between)
/// and kept on disk, so a voice is rendered once per machine.
pub struct Acks {
    dir: Option<PathBuf>,
    ready: Mutex<HashMap<String, Arc<Voiced>>>,
    warming: Mutex<HashSet<String>>,
}

impl Acks {
    /// `cache_dir` None: memory only (tests).
    pub fn new(cache_dir: Option<&Path>) -> Arc<Self> {
        Arc::new(Self {
            dir: cache_dir.map(|d| d.join(VERSION)),
            ready: Mutex::new(HashMap::new()),
            warming: Mutex::new(HashSet::new()),
        })
    }

    /// The clips for this voice, if they are rendered.
    pub fn get(&self, voice: &str, speed: f64) -> Option<Arc<Voiced>> {
        self.ready.lock().unwrap().get(&key(voice, speed)).cloned()
    }

    pub fn insert(&self, voice: &str, speed: f64, voiced: Voiced) {
        self.ready
            .lock()
            .unwrap()
            .insert(key(voice, speed), Arc::new(voiced));
    }

    /// Render this voice in the background unless it is ready or on its way.
    pub fn warm(self: &Arc<Self>, synth: SharedSynth, voice: &str, speed: f64) {
        let k = key(voice, speed);
        if self.ready.lock().unwrap().contains_key(&k)
            || !self.warming.lock().unwrap().insert(k.clone())
        {
            return;
        }
        let me = self.clone();
        let owned = voice.to_string();
        let done = k.clone();
        let spawned = std::thread::Builder::new()
            .name("ghost-acks".into())
            .spawn(move || {
                let voiced = me.render(&synth, &owned, speed);
                if voiced.read.is_empty() && voiced.change.is_empty() {
                    warn!("acks: nothing rendered in voice {owned}; Ghost goes to apps silently");
                } else {
                    me.ready
                        .lock()
                        .unwrap()
                        .insert(done.clone(), Arc::new(voiced));
                }
                me.warming.lock().unwrap().remove(&done);
            });
        if let Err(e) = spawned {
            warn!("acks: {e}");
            self.warming.lock().unwrap().remove(&k);
        }
    }

    /// Both lists in this voice: each from the cache, or rendered and written there.
    /// Blocking. A phrase that fails is left out.
    pub fn render(&self, synth: &SharedSynth, voice: &str, speed: f64) -> Voiced {
        let one = |text: &'static str| -> Option<Clip> {
            let path = self.dir.as_ref().map(|d| {
                d.join(key(voice, speed))
                    .join(format!("{}.wav", slug(text)))
            });
            if let Some(p) = &path
                && p.exists()
            {
                match ghost_audio::sounds::load_wav(p, RATE) {
                    Ok(pcm) if !pcm.is_empty() => {
                        return Some(Clip {
                            text,
                            pcm: Arc::new(pcm),
                        });
                    }
                    Ok(_) => {}
                    Err(e) => warn!("acks: {e}; rendering it again"),
                }
            }
            let rendered = {
                let mut s = synth.lock().unwrap_or_else(|e| e.into_inner());
                s.synthesize(text, voice, speed as f32)
            };
            let pcm = match rendered.map(|pcm| trim(&pcm)) {
                Ok(pcm) if !pcm.is_empty() => pcm,
                Ok(_) => return None,
                Err(e) => {
                    warn!("acks: Kokoro could not say {text:?} in {voice}: {e}");
                    return None;
                }
            };
            if let Some(p) = &path
                && let Err(e) = ghost_audio::sounds::write_wav(p, RATE, &pcm)
            {
                warn!("acks: {e}");
            }
            Some(Clip {
                text,
                pcm: Arc::new(pcm),
            })
        };
        Voiced {
            read: READ.iter().filter_map(|t| one(t)).collect(),
            change: CHANGE.iter().filter_map(|t| one(t)).collect(),
        }
    }
}

/// The model's own words before its first call, rendered for the acknowledgment; None
/// when they cannot be (the fixed line is said instead).
async fn render(
    synth: SharedSynth,
    words: String,
    voice: String,
    speed: f64,
) -> Option<(String, Vec<i16>)> {
    tokio::task::spawn_blocking(move || {
        let rendered = {
            let mut s = synth.lock().unwrap_or_else(|e| e.into_inner());
            s.synthesize(&words, &voice, speed as f32)
        };
        match rendered.map(|pcm| trim(&pcm)) {
            Ok(pcm) if !pcm.is_empty() => Some((words, pcm)),
            Ok(_) => None,
            Err(e) => {
                warn!("ack: Kokoro could not say the model's words: {e}");
                None
            }
        }
    })
    .await
    .ok()
    .flatten()
}

/// Which clip, at random, never the one said last.
#[derive(Debug, Default)]
pub struct Picker {
    last: Option<&'static str>,
}

impl Picker {
    pub fn pick<'a>(&mut self, clips: &'a [Clip]) -> Option<&'a Clip> {
        let choices: Vec<&Clip> = clips
            .iter()
            .filter(|c| clips.len() < 2 || Some(c.text) != self.last)
            .collect();
        if choices.is_empty() {
            return None;
        }
        let clip = choices[rand::rng().random_range(0..choices.len())];
        self.last = Some(clip.text);
        Some(clip)
    }
}

/// When Ghost says a word because the model has been silent (see the module doc).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FirstSound {
    /// From the start of the turn's first reply.
    pub after: std::time::Duration,
}

impl FirstSound {
    /// Never sooner than this after the reply begins.
    pub const FLOOR_SECS: f64 = 0.7;
    /// Never later: past this the silence is long whatever the connection.
    pub const CAP_SECS: f64 = 1.4;
    /// A connection whose first word usually comes within this is quick: the word waits
    /// until it is late for it, and is said only on a turn slower than usual.
    pub const QUICK_SECS: f64 = 0.75;
    /// On a quick connection, past its usual first word by this.
    pub const MARGIN_SECS: f64 = 0.25;
    /// On a slow one, this far ahead of its usual first word: said well before the answer,
    /// never a moment before it (measured 2026-11-12: at 0.8 s after the reply began the
    /// word came about 0.9 s before a plain answer; at the slow connection's own first
    /// word it would have come 0.35 s before it, "One sec. Doing well.").
    pub const AHEAD_SECS: f64 = 0.8;
    /// With no measure of the connection.
    pub const UNKNOWN_SECS: f64 = 1.0;

    /// The wait for a connection whose first word usually comes `first_word` seconds
    /// after the call (the median of its last spoken turns, or of its latest check).
    ///
    /// The word must not land just before an answer. On a quick connection that means
    /// late: after its usual first word, so it is said only when this turn is slow. On a
    /// slow one (OpenRouter's Haiku 5.5, 1.5 to 1.9 s; a real-size prompt through the
    /// proxy, 1.5 s) it means early: most turns are long enough to need it, and said
    /// `AHEAD_SECS` before the usual answer it is a word and a pause, then the answer.
    pub fn for_connection(first_word: Option<f64>) -> Self {
        let secs = match first_word.filter(|s| s.is_finite() && *s > 0.0) {
            None => Self::UNKNOWN_SECS,
            Some(s) if s <= Self::QUICK_SECS => (s + Self::MARGIN_SECS).max(Self::FLOOR_SECS),
            Some(s) => (s - Self::AHEAD_SECS).clamp(Self::FLOOR_SECS, Self::CAP_SECS),
        };
        Self {
            after: std::time::Duration::from_secs_f64(secs),
        }
    }
}

/// Whether a tool the model called goes to an app, and as a read or a change.
pub type Outside = Arc<dyn Fn(&str) -> Option<AckKind> + Send + Sync>;

/// After the narration cut: says the acknowledgment at the turn's first call to an app,
/// when nothing of the reply has been spoken yet.
pub struct AckStage {
    acks: Arc<Acks>,
    synth: SharedSynth,
    outside: Outside,
    voice: String,
    speed: f64,
    turns: Arc<TurnControl>,
    reply_turn: Option<CancellationToken>,
    on_ack: Option<OnSay>,
    /// This turn has been acknowledged: by a call, a hand-over or the first sound,
    /// whichever came first (the first sound's timer sets it from its own task).
    acked: Arc<std::sync::atomic::AtomicBool>,
    /// Something of this turn's reply went to the voice.
    spoke: bool,
    picker: Picker,
    /// How long after the operator's speech ended a hand-over is acknowledged at the
    /// soonest (`with_settle`), and when that speech ended.
    settle: std::time::Duration,
    segment_ended: Option<std::time::Instant>,
    /// The operator's turn has closed (`UserStopped`, or a turn the session queued).
    closed: bool,
    /// The first sound (`with_first_sound`); None, nothing is said for a silent model.
    first_sound: Option<FirstSound>,
    /// Cancelled when the model shows it is not silent, or the turn moves on: the first
    /// sound's timer for this turn is then not said.
    quiet: Option<CancellationToken>,
    /// The first sound's timer was started for this turn.
    armed: bool,
}

impl AckStage {
    pub fn new(
        acks: Arc<Acks>,
        synth: SharedSynth,
        outside: Outside,
        voice: &str,
        speed: f64,
        turns: Arc<TurnControl>,
    ) -> Self {
        acks.warm(synth.clone(), voice, speed);
        Self {
            acks,
            synth,
            outside,
            voice: voice.to_string(),
            speed,
            turns,
            reply_turn: None,
            on_ack: None,
            acked: Arc::default(),
            spoke: false,
            picker: Picker::default(),
            settle: std::time::Duration::ZERO,
            segment_ended: None,
            closed: false,
            first_sound: None,
            quiet: None,
            armed: false,
        }
    }

    /// A hand-over is acknowledged no sooner than `secs` after the operator's speech
    /// ended (the turn's grace): before that they may only be pausing.
    pub fn with_settle(mut self, secs: f64) -> Self {
        self.settle = std::time::Duration::from_secs_f64(secs.max(0.0));
        self
    }

    /// Say one of [`WAIT`] when the model has been silent this long (`FirstSound`).
    pub fn with_first_sound(mut self, first_sound: Option<FirstSound>) -> Self {
        self.first_sound = first_sound;
        self
    }

    /// Told the words as the acknowledgment goes out: the echo filter (`EchoFilter::acked`).
    pub fn with_on_ack(mut self, on_ack: OnSay) -> Self {
        self.on_ack = Some(on_ack);
        self
    }

    fn new_turn(&mut self) {
        self.acked = Arc::default();
        self.spoke = false;
        self.armed = false;
        self.not_quiet();
    }

    fn acked(&self) -> bool {
        self.acked.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// The model is not silent, or the turn moved on: no first sound for it.
    fn not_quiet(&mut self) {
        if let Some(q) = self.quiet.take() {
            q.cancel();
        }
    }

    /// A turn's first reply began: unless the model writes or calls within the first
    /// sound's wait, one of [`WAIT`] is said then.
    fn arm(&mut self, out: &Out) {
        let Some(first) = self.first_sound else {
            return;
        };
        if self.armed || self.spoke || self.acked() {
            return;
        }
        self.armed = true;
        let quiet = CancellationToken::new();
        self.quiet = Some(quiet.clone());
        let turn = self
            .reply_turn
            .clone()
            .unwrap_or_else(|| self.turns.current());
        let clip = match self.acks.get(&self.voice, self.speed) {
            Some(voiced) => {
                let waits: Vec<Clip> = voiced
                    .read
                    .iter()
                    .filter(|c| WAIT.contains(&c.text))
                    .cloned()
                    .collect();
                self.picker.pick(&waits).cloned()
            }
            None => None,
        };
        let Some(clip) = clip else {
            return;
        };
        let (out, on_ack, acked) = (out.clone(), self.on_ack.clone(), self.acked.clone());
        tokio::spawn(async move {
            tokio::select! {
                biased;
                () = turn.cancelled() => return,
                () = quiet.cancelled() => return,
                () = tokio::time::sleep(first.after) => {}
            }
            if acked.swap(true, std::sync::atomic::Ordering::SeqCst) {
                return;
            }
            debug::audio(|| {
                format!(
                    "ack: {:?}, the model silent {:.2}s",
                    clip.text,
                    first.after.as_secs_f64()
                )
            });
            if let Some(on_ack) = &on_ack {
                on_ack(clip.text);
            }
            out.push(Frame::Ack {
                text: clip.text.to_string(),
                audio: Audio::new((*clip.pcm).clone(), RATE),
                turn,
            })
            .await;
        });
    }

    /// What a call sends Ghost to: an app's read or change, Ghost's own `change`, or any
    /// other of Ghost's own tools, which is a read. None for a goodbye or a hold.
    fn kind_of(&self, names: &[String]) -> Option<AckKind> {
        let quick = names
            .iter()
            .all(|n| crate::narration::SPOKEN_WITH.contains(&n.as_str()));
        if names.is_empty() || quick {
            return None;
        }
        names
            .iter()
            .filter(|n| !crate::narration::SPOKEN_WITH.contains(&n.as_str()))
            .map(|n| {
                (self.outside)(n).unwrap_or(if n == "change" {
                    AckKind::Change
                } else {
                    AckKind::Read
                })
            })
            .max()
    }

    async fn acknowledge(&mut self, names: &[String], out: &Out) {
        let kind = self.kind_of(names);
        let turn = self
            .reply_turn
            .clone()
            .unwrap_or_else(|| self.turns.current());
        self.say(kind, None, names, turn, std::time::Duration::ZERO, out)
            .await;
    }

    /// Once the turn has closed, nothing: the close the turn got (the short grace or the
    /// full one, ADR 0049) is the wait. Before it closed, no sooner than the turn's grace
    /// from the end of the operator's speech: they may only be pausing.
    fn settle_wait(&self) -> std::time::Duration {
        if self.closed {
            return std::time::Duration::ZERO;
        }
        self.segment_ended.map_or(std::time::Duration::ZERO, |at| {
            self.settle.saturating_sub(at.elapsed())
        })
    }

    /// A reply began a call: said now, with the model's own words when it wrote a few.
    async fn starting(&mut self, name: &str, said: Option<String>, out: &Out) {
        let names = vec![name.to_string()];
        let kind = self.kind_of(&names);
        let turn = self
            .reply_turn
            .clone()
            .unwrap_or_else(|| self.turns.current());
        let wait = self.settle_wait();
        self.say(kind, said, &names, turn, wait, out).await;
    }

    /// The fast model handed the turn over: the main model's first token is a second or
    /// more away whatever it then does, so Ghost says it heard, unless what was asked
    /// for is a goodbye or a hold, whose own words follow.
    async fn handed_over(&mut self, names: &[String], out: &Out) {
        let quick = !names.is_empty()
            && names
                .iter()
                .all(|n| crate::narration::SPOKEN_WITH.contains(&n.as_str()));
        if quick {
            return;
        }
        let kind = self.kind_of(names).unwrap_or(AckKind::Read);
        let wait = self.settle_wait();
        self.say(Some(kind), None, names, self.turns.current(), wait, out)
            .await;
    }

    /// Say `words` (the model's own, rendered now) or else one of `kind`'s lines for
    /// `turn`, after `wait`, unless the turn is cut first.
    async fn say(
        &mut self,
        kind: Option<AckKind>,
        words: Option<String>,
        names: &[String],
        turn: CancellationToken,
        wait: std::time::Duration,
        out: &Out,
    ) {
        self.not_quiet(); // a call or a hand-over is acknowledged on its own
        if self.acked() || self.spoke {
            return;
        }
        let Some(kind) = kind else {
            return;
        };
        // Once per turn, said or not; the first sound's timer may have taken it.
        if self.acked.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        if turn.is_cancelled() {
            return;
        }
        let clip = match self.acks.get(&self.voice, self.speed) {
            Some(voiced) => self.picker.pick(voiced.of(kind)).cloned(),
            None => {
                self.acks.warm(self.synth.clone(), &self.voice, self.speed);
                None
            }
        };
        if words.is_none() && clip.is_none() {
            debug::audio(|| format!("ack: none yet in {}", self.voice));
            return;
        }
        if words.is_none()
            && wait.is_zero()
            && let Some(clip) = &clip
        {
            // A fixed line, due now: in order, before anything after it.
            debug::audio(|| format!("ack: {:?} before {}", clip.text, names.join(", ")));
            if let Some(on_ack) = &self.on_ack {
                on_ack(clip.text);
            }
            out.push(Frame::Ack {
                text: clip.text.to_string(),
                audio: Audio::new((*clip.pcm).clone(), RATE),
                turn,
            })
            .await;
            return;
        }
        // The stage's inbox is not held while the words render or the grace runs.
        let (out, on_ack) = (out.clone(), self.on_ack.clone());
        let (synth, voice, speed) = (self.synth.clone(), self.voice.clone(), self.speed);
        let names = names.join(", ");
        let work = async move {
            let rendered = match words {
                Some(words) => render(synth, words, voice, speed).await,
                None => None,
            };
            let (text, pcm) = match (rendered, clip) {
                (Some((text, pcm)), _) => (text, pcm),
                (None, Some(clip)) => (clip.text.to_string(), (*clip.pcm).clone()),
                (None, None) => return,
            };
            tokio::select! {
                biased;
                () = turn.cancelled() => return,
                () = tokio::time::sleep(wait) => {}
            }
            debug::audio(|| format!("ack: {text:?} before {names}"));
            if let Some(on_ack) = &on_ack {
                on_ack(&text);
            }
            out.push(Frame::Ack {
                text,
                audio: Audio::new(pcm, RATE),
                turn,
            })
            .await;
        };
        tokio::spawn(work);
    }
}

#[async_trait]
impl Stage for AckStage {
    fn name(&self) -> &'static str {
        "ack"
    }

    async fn process(&mut self, frame: Frame, direction: Direction, out: &Out) {
        if direction == Direction::Down {
            match &frame {
                // A new turn: the operator's (its end, or a barge-in) or one the session
                // queued (the wake's own request, a typed turn).
                Frame::UserStarted | Frame::Interruption => {
                    self.new_turn();
                    self.closed = false;
                }
                Frame::UserStopped | Frame::ThinkingStart => {
                    self.new_turn();
                    self.closed = true;
                }
                Frame::ReplyTurn(t) => {
                    self.reply_turn = Some(t.clone());
                    self.arm(out);
                }
                Frame::VadStopped { .. } => {
                    self.segment_ended = Some(std::time::Instant::now());
                    self.closed = false;
                }
                Frame::ModelWriting => self.not_quiet(),
                Frame::LlmText(_) | Frame::Speak(_) => {
                    self.spoke = true;
                    self.not_quiet();
                }
                // A goodbye's or a hold's call: its own words follow, never a first sound.
                Frame::ToolStarting { name, .. }
                    if crate::narration::SPOKEN_WITH.contains(&name.as_str()) =>
                {
                    self.not_quiet();
                }
                Frame::VoiceChange { voice, speed } => {
                    self.voice = voice.clone();
                    self.speed = *speed;
                    self.acks.warm(self.synth.clone(), voice, *speed);
                }
                Frame::FunctionCallsStarted(names) => {
                    let names = names.clone();
                    self.acknowledge(&names, out).await;
                }
                Frame::HandOver { names, .. } => {
                    let names = names.clone();
                    self.handed_over(&names, out).await;
                }
                Frame::ToolStarting { name, said } => {
                    let (name, said) = (name.clone(), said.clone());
                    self.starting(&name, said, out).await;
                }
                _ => {}
            }
        }
        out.forward(frame, direction).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frames::drain;
    use crate::tts::Synth;

    struct Fake;

    impl Synth for Fake {
        fn voices(&self) -> Vec<String> {
            vec!["af_heart".into()]
        }
        fn synthesize(&mut self, text: &str, _: &str, _: f32) -> ghost_infer::Result<Vec<i16>> {
            Ok(vec![1000; 100 * text.len()])
        }
    }

    fn synth() -> SharedSynth {
        Arc::new(Mutex::new(Fake))
    }

    #[test]
    fn ack_lines_trim_picker_and_cache() {
        for line in READ.iter().chain(CHANGE) {
            let n = crate::echo::words(line).len();
            assert!((1..=2).contains(&n), "{line}");
        }
        assert!(words().contains("sure") && words().contains("let's"));
        for w in WAIT {
            assert!(READ.contains(w), "{w}");
        }

        // Trimming strips leading silence and quiet tail to LEAD_SECS + speech + TAIL_SECS.
        let rate = RATE as usize;
        let mut pcm = vec![0i16; rate / 10];
        pcm.extend(vec![8000i16; rate / 4]);
        pcm.extend(vec![30i16; rate / 5]);
        let t = trim(&pcm);
        let secs = t.len() as f64 / f64::from(RATE);
        assert!(
            (secs - (0.25 + LEAD_SECS + TAIL_SECS)).abs() < 0.002,
            "{secs}"
        );
        assert!(trim(&[0; 100]).is_empty());

        // Picker never repeats consecutively when > 1 clip exists, and repeats a single-clip list.
        let acks = Acks::new(None);
        let v = acks.render(&synth(), "af_heart", 1.0);
        assert_eq!(v.read.len(), READ.len());
        assert_eq!(v.change.len(), CHANGE.len());
        let mut p = Picker::default();
        let mut last = "";
        for _ in 0..200 {
            let c = p.pick(&v.read).unwrap();
            assert_ne!(c.text, last);
            last = c.text;
        }
        let one = vec![v.read[0].clone()];
        assert_eq!(p.pick(&one).unwrap().text, v.read[0].text);

        // Disk cache renders once and reloads without calling the synthesizer again.
        let dir = tempfile::tempdir().unwrap();
        let first = Acks::new(Some(dir.path())).render(&synth(), "af_heart", 1.0);
        let file = dir
            .path()
            .join(VERSION)
            .join("af_heart@1.00")
            .join("one-sec.wav");
        assert!(file.exists(), "{file:?}");
        struct Mute;
        impl Synth for Mute {
            fn voices(&self) -> Vec<String> {
                Vec::new()
            }
            fn synthesize(&mut self, _: &str, _: &str, _: f32) -> ghost_infer::Result<Vec<i16>> {
                panic!("rendered again")
            }
        }
        let again = Acks::new(Some(dir.path())).render(
            &(Arc::new(Mutex::new(Mute)) as SharedSynth),
            "af_heart",
            1.0,
        );
        assert_eq!(again.read[1].pcm, first.read[1].pcm);
    }

    #[tokio::test]
    async fn warm_renders_in_background_and_unrendered_voice_stays_silent() {
        let acks = Acks::new(None);
        let outside: Outside = Arc::new(|_| Some(AckKind::Read));
        let mut s = AckStage::new(
            acks.clone(),
            Arc::new(Mutex::new(crate::tts::NoSynth)),
            outside,
            "am_adam",
            1.0,
            TurnControl::new(CancellationToken::new()),
        );
        assert!(
            run(&mut s, vec![Frame::UserStopped, calls(&["github_x"])])
                .await
                .is_empty()
        );

        acks.warm(synth(), "af_heart", 1.0);
        for _ in 0..200 {
            if acks.get("af_heart", 1.0).is_some() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        panic!("never rendered");
    }

    // --- the stage ----------------------------------------------------------------

    fn stage(said: Arc<Mutex<Vec<String>>>) -> AckStage {
        stage_with(said, TurnControl::new(CancellationToken::new()))
    }

    fn stage_with(said: Arc<Mutex<Vec<String>>>, turns: Arc<TurnControl>) -> AckStage {
        let acks = Acks::new(None);
        acks.insert("af_heart", 1.0, acks.render(&synth(), "af_heart", 1.0));
        let outside: Outside = Arc::new(|name: &str| match name {
            n if n.starts_with("github_issue_write") => Some(AckKind::Change),
            n if n.starts_with("github_") => Some(AckKind::Read),
            _ => None,
        });
        AckStage::new(acks, synth(), outside, "af_heart", 1.0, turns)
            .with_on_ack(Arc::new(move |t: &str| said.lock().unwrap().push(t.into())))
    }

    async fn run(s: &mut AckStage, frames: Vec<Frame>) -> Vec<String> {
        let (out, mut rx) = Out::capture();
        for f in frames {
            s.process(f, Direction::Down, &out).await;
        }
        drain(&mut rx)
            .await
            .into_iter()
            .filter_map(|f| match f {
                Frame::Ack { text, .. } => Some(text),
                _ => None,
            })
            .collect()
    }

    fn calls(names: &[&str]) -> Frame {
        Frame::FunctionCallsStarted(names.iter().map(|n| n.to_string()).collect())
    }

    fn handed(names: &[&str]) -> Frame {
        Frame::HandOver {
            names: names.iter().map(|n| n.to_string()).collect(),
            secs: 0.6,
        }
    }

    fn starting(name: &str, said: Option<&str>) -> Frame {
        Frame::ToolStarting {
            name: name.into(),
            said: said.map(String::from),
        }
    }

    async fn acks_within(
        rx: &mut tokio::sync::mpsc::Receiver<crate::frames::Pushed>,
        ms: u64,
    ) -> Vec<String> {
        tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
        drain(rx)
            .await
            .into_iter()
            .filter_map(|f| match f {
                Frame::Ack { text, .. } => Some(text),
                _ => None,
            })
            .collect()
    }

    #[tokio::test]
    async fn ack_stage_classifies_handovers_calls_changes_and_skips() {
        // ADR 0050: handover acknowledges once (read/change) and suppresses a duplicate call ack; hang_up skips.
        for names in [vec!["github_issue_read"], vec!["think_harder"], vec![]] {
            let mut s = stage(Arc::default());
            let acks = run(
                &mut s,
                vec![
                    Frame::UserStopped,
                    handed(&names),
                    calls(&["github_issue_read"]),
                ],
            )
            .await;
            assert_eq!(acks.len(), 1, "{names:?}");
            assert!(READ.contains(&acks[0].as_str()), "{acks:?}");
        }
        let mut s = stage(Arc::default());
        let acks = run(
            &mut s,
            vec![Frame::UserStopped, handed(&["github_issue_write"])],
        )
        .await;
        assert!(CHANGE.contains(&acks[0].as_str()), "{acks:?}");
        assert!(
            run(&mut s, vec![Frame::UserStopped, handed(&["hang_up"])])
                .await
                .is_empty()
        );

        // Multi-round app calls ack once per turn, notify echo filter, and pick a different phrase next turn.
        let said = Arc::new(Mutex::new(Vec::new()));
        let mut s = stage(said.clone());
        let acks = run(
            &mut s,
            vec![
                Frame::UserStopped,
                Frame::LlmStart,
                calls(&["github_acme_search_issues"]),
                Frame::LlmEnd,
                Frame::LlmStart,
                calls(&["github_acme_issue_read"]),
                Frame::LlmEnd,
            ],
        )
        .await;
        assert_eq!(acks.len(), 1);
        assert!(READ.contains(&acks[0].as_str()), "{acks:?}");
        assert_eq!(*said.lock().unwrap(), acks);
        let next = run(
            &mut s,
            vec![Frame::UserStopped, calls(&["github_acme_issue_read"])],
        )
        .await;
        assert_eq!(next.len(), 1);
        assert_ne!(next[0], acks[0]);

        // Mixed read+change or Ghost's own lookups/changes pick the right bank.
        let wake_change = run(
            &mut s,
            vec![
                Frame::ThinkingStart,
                calls(&["github_acme_search_issues", "github_issue_write"]),
            ],
        )
        .await;
        assert!(CHANGE.contains(&wake_change[0].as_str()), "{wake_change:?}");
        let ghost_read = run(&mut s, vec![Frame::UserStopped, calls(&["ghost_recall"])]).await;
        assert!(READ.contains(&ghost_read[0].as_str()), "{ghost_read:?}");
        let ghost_change = run(&mut s, vec![Frame::UserStopped, calls(&["change"])]).await;
        assert!(
            CHANGE.contains(&ghost_change[0].as_str()),
            "{ghost_change:?}"
        );

        // ToolStarting uses the model's own words when provided (without duplicating on FunctionCallsStarted)
        // and falls back to fixed read lines otherwise.
        let said = Arc::new(Mutex::new(Vec::new()));
        let mut s = stage(said.clone());
        let (out, mut rx) = Out::capture();
        for f in [
            Frame::UserStopped,
            starting("github_issue_read", Some("Checking four thirteen.")),
            calls(&["github_issue_read"]),
        ] {
            s.process(f, Direction::Down, &out).await;
        }
        assert_eq!(
            acks_within(&mut rx, 100).await,
            vec!["Checking four thirteen."]
        );
        assert_eq!(*said.lock().unwrap(), vec!["Checking four thirteen."]);
        let fixed = run(
            &mut s,
            vec![Frame::UserStopped, starting("ghost_tools_search", None)],
        )
        .await;
        assert!(READ.contains(&fixed[0].as_str()), "{fixed:?}");

        // Direct text answers, hang_up, hold, already-speaking turns, and cancelled turns emit no ack.
        let cancelled = CancellationToken::new();
        cancelled.cancel();
        let none = run(
            &mut s,
            vec![
                Frame::UserStopped,
                Frame::LlmStart,
                Frame::LlmText("The first one was the Redis timeout.".into()),
                Frame::LlmEnd,
                Frame::UserStopped,
                calls(&["hang_up"]),
                Frame::UserStopped,
                starting("hold", None),
                Frame::UserStopped,
                Frame::LlmText("Here are the three. ".into()),
                calls(&["github_acme_issue_read"]),
                Frame::UserStopped,
                Frame::ReplyTurn(cancelled),
                calls(&["github_acme_search_issues"]),
            ],
        )
        .await;
        assert!(none.is_empty(), "{none:?}");
    }

    #[tokio::test]
    async fn pre_close_handover_and_call_start_wait_out_grace_and_cancel_on_interrupt() {
        for frame in [
            handed(&["github_issue_read"]),
            starting("github_issue_read", Some("Checking.")),
        ] {
            for goes_on in [false, true] {
                let said = Arc::new(Mutex::new(Vec::new()));
                let turns = TurnControl::new(CancellationToken::new());
                let mut s = stage_with(said.clone(), turns.clone()).with_settle(0.3);
                let (out, mut rx) = Out::capture();
                for f in [Frame::VadStopped { stop_secs: 0.2 }, frame.clone()] {
                    s.process(f, Direction::Down, &out).await;
                }
                assert!(acks_within(&mut rx, 50).await.is_empty(), "not yet");
                if goes_on {
                    turns.interrupt();
                }
                let later = acks_within(&mut rx, 400).await;
                assert_eq!(
                    later.len(),
                    usize::from(!goes_on),
                    "{frame:?} goes_on={goes_on}: {later:?}"
                );
                assert_eq!(said.lock().unwrap().len(), usize::from(!goes_on));
            }
        }
    }

    // --- the close the turn got, and the first sound (2026-11-12) ----------------------

    #[tokio::test]
    async fn after_a_close_the_acknowledgment_waits_no_more_grace() {
        // After UserStopped the ack fires immediately without waiting out the full settle grace.
        for frame in [
            starting("github_issue_read", None),
            handed(&["github_issue_read"]),
        ] {
            let mut s = stage(Arc::default()).with_settle(1.2);
            let (out, mut rx) = Out::capture();
            for f in [
                Frame::VadStopped { stop_secs: 0.2 },
                Frame::UserStopped,
                frame.clone(),
            ] {
                s.process(f, Direction::Down, &out).await;
            }
            assert_eq!(acks_within(&mut rx, 30).await.len(), 1, "{frame:?}");
        }

        // If the operator goes on while custom model words are rendering, the ack is dropped.
        struct Slow;
        impl Synth for Slow {
            fn voices(&self) -> Vec<String> {
                vec!["af_heart".into()]
            }
            fn synthesize(&mut self, text: &str, _: &str, _: f32) -> ghost_infer::Result<Vec<i16>> {
                std::thread::sleep(std::time::Duration::from_millis(80));
                Ok(vec![1000; 100 * text.len()])
            }
        }
        let turns = TurnControl::new(CancellationToken::new());
        let acks = Acks::new(None);
        acks.insert("af_heart", 1.0, acks.render(&synth(), "af_heart", 1.0));
        let mut s = AckStage::new(
            acks,
            Arc::new(Mutex::new(Slow)),
            Arc::new(|_: &str| Some(AckKind::Read)),
            "af_heart",
            1.0,
            turns.clone(),
        );
        let (out, mut rx) = Out::capture();
        for f in [
            Frame::VadStopped { stop_secs: 0.2 },
            Frame::UserStopped,
            starting("github_issue_read", Some("Checking four thirteen.")),
        ] {
            s.process(f, Direction::Down, &out).await;
        }
        turns.interrupt();
        assert!(acks_within(&mut rx, 200).await.is_empty());
    }

    fn first_sound(said: Arc<Mutex<Vec<String>>>, ms: u64) -> AckStage {
        stage(said).with_first_sound(Some(FirstSound {
            after: std::time::Duration::from_millis(ms),
        }))
    }

    fn reply_begins() -> Vec<Frame> {
        let turn = CancellationToken::new();
        vec![Frame::UserStopped, Frame::LlmStart, Frame::ReplyTurn(turn)]
    }

    #[tokio::test]
    async fn first_sound_wait_line_fires_once_and_skips_active_or_cancelled_turns() {
        // Off by default.
        let mut s = stage(Arc::default());
        let (out, mut rx) = Out::capture();
        for f in reply_begins() {
            s.process(f, Direction::Down, &out).await;
        }
        assert!(acks_within(&mut rx, 100).await.is_empty(), "off by default");

        // Silent model gets one wait line (echo filter notified) and suppresses subsequent call ack.
        let said = Arc::new(Mutex::new(Vec::new()));
        let mut s = first_sound(said.clone(), 60);
        let (out, mut rx) = Out::capture();
        for f in reply_begins() {
            s.process(f, Direction::Down, &out).await;
        }
        assert!(acks_within(&mut rx, 20).await.is_empty(), "not yet");
        let first = acks_within(&mut rx, 80).await;
        assert_eq!(first.len(), 1, "{first:?}");
        assert!(WAIT.contains(&first[0].as_str()), "{first:?}");
        assert_eq!(*said.lock().unwrap(), first);
        s.process(
            starting("github_issue_read", Some("Checking.")),
            Direction::Down,
            &out,
        )
        .await;
        assert!(acks_within(&mut rx, 50).await.is_empty());

        // Writing, spoken text, calls, hang_up, hold, operator resuming, and cancelled turns skip wait line.
        let cases: Vec<(&str, Vec<Frame>, usize)> = vec![
            ("writing", vec![Frame::ModelWriting], 0),
            ("spoken", vec![Frame::LlmText("Yes.".into())], 0),
            ("call", vec![starting("github_issue_read", None)], 1),
            ("goodbye", vec![starting("hang_up", None)], 0),
            ("hold", vec![starting("hold", None)], 0),
            ("operator went on", vec![Frame::UserStarted], 0),
        ];
        for (what, frames, n) in cases {
            let mut s = first_sound(Arc::default(), 60);
            let (out, mut rx) = Out::capture();
            for f in reply_begins().into_iter().chain(frames) {
                s.process(f, Direction::Down, &out).await;
            }
            let acks = acks_within(&mut rx, 150).await;
            assert_eq!(acks.len(), n, "{what}: {acks:?}");
            if n == 1 {
                assert!(!WAIT.contains(&acks[0].as_str()) || READ.contains(&acks[0].as_str()));
            }
        }

        let mut s = first_sound(Arc::default(), 60);
        let (out, mut rx) = Out::capture();
        let turn = CancellationToken::new();
        for f in [
            Frame::UserStopped,
            Frame::LlmStart,
            Frame::ReplyTurn(turn.clone()),
        ] {
            s.process(f, Direction::Down, &out).await;
        }
        turn.cancel();
        assert!(acks_within(&mut rx, 150).await.is_empty());

        // Never fires on a later LLM round within the same turn.
        let mut s = first_sound(Arc::default(), 40);
        let (out, mut rx) = Out::capture();
        for f in reply_begins()
            .into_iter()
            .chain([starting("github_issue_read", None), Frame::LlmEnd])
            .chain([Frame::LlmStart, Frame::ReplyTurn(CancellationToken::new())])
        {
            s.process(f, Direction::Down, &out).await;
        }
        assert_eq!(acks_within(&mut rx, 120).await.len(), 1);
    }

    #[test]
    fn the_first_sound_follows_the_connections_first_word() {
        let secs = |w: Option<f64>| FirstSound::for_connection(w).after.as_secs_f64();
        let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
        for (input, expected) in [
            (Some(0.3), FirstSound::FLOOR_SECS),
            (Some(0.6), 0.85),
            (Some(1.47), FirstSound::FLOOR_SECS),
            (Some(1.9), 1.1),
            (Some(3.0), FirstSound::CAP_SECS),
            (None, FirstSound::UNKNOWN_SECS),
            (Some(f64::NAN), FirstSound::UNKNOWN_SECS),
        ] {
            assert!(
                near(secs(input), expected),
                "{input:?}: got {}, expected {expected}",
                secs(input)
            );
        }
        for w in [0.1, 0.5, 0.75, 0.76, 1.0, 1.5, 2.0, 2.5, 5.0] {
            let s = secs(Some(w));
            assert!(
                (FirstSound::FLOOR_SECS..=FirstSound::CAP_SECS).contains(&s),
                "{w}: {s}"
            );
        }
    }
}
