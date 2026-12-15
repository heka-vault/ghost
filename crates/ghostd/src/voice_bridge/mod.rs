//! The voice bridge: spoken commands to the linked T3 Code thread and the harness's voice
//! channel, spoken through Ghost's own voice (ADR 0081; `docs/design/ghost-voice-refactor.md`,
//! M5 and M6).
//!
//! Off unless the operator sets the developer switch `GHOST_COMMANDS=t3` ([`enabled`]). With it
//! off nothing here is built: no voice socket is bound, and a spoken wake opens Ghost's own
//! session exactly as before.
//!
//! # What it joins
//!
//! - **One [`crate::commands::Router`]**, shared by the spoken commands and the voice channel's
//!   questions, so a harness question and the operator's answer meet in the one place that
//!   binds them.
//! - **One private voice socket** ([`crate::mcp::voice_channel::VoiceSocket`]) whose speech side
//!   is this bridge ([`BridgeVoice`]).
//! - **Ghost's voice** through a [`Mouth`] and the desk's state through a [`Desk`]; the daemon's
//!   are in [`live`], the tests' are fakes.
//!
//! # The rules it holds
//!
//! - **Only a spoken wake is a command.** The passive loop hands [`Bridge::heard`] the words
//!   said after Ghost's name by the local speech detector (`PassiveWake::Spoken`). The manual
//!   trigger, the tray's Wake and a typed turn never reach it, and never answer a question.
//! - **Dictation and Ghost's own controls come first.** A dictation opening is taken by the
//!   passive loop before the bridge sees anything; "stop speaking" and "stop listening"
//!   ([`controls::local`]) are handled here and never sent. Everything else goes to the router,
//!   which reads it with fixed rules only.
//! - **The thread works on its own time.** Each command runs in its own task, so a slow thread
//!   never holds the wake loop, a dictation or an answer.
//! - **Nothing is said during a dictation.** A reply, a `say` or a question waits until the
//!   dictation is over ([`SayOutcome::Deferred`] for a `say`); one that starts while Ghost is
//!   speaking cuts it off. What waited longer than [`BridgeConfig::defer_for`] is dropped.
//! - **No echo.** While Ghost speaks, and for [`BridgeConfig::echo_grace`] after, a spoken wake
//!   is let go unless it is one of Ghost's own controls (which only ever stop things).
//! - **Never sent twice.** The bridge calls the router once per utterance and never retries;
//!   the router holds and reconciles what may not have arrived.
//! - **A cancel is a cancel.** A request's cancellation, its connection closing or Ghost
//!   stopping silences what it would have said and withdraws its question; nothing is said for
//!   it afterwards.
//! - **An answer is the operator's, addressed, after the question was heard.** One question at a
//!   time. While it plays, nothing is taken as its answer; once it has played, the operator's
//!   next spoken command ("Ghost, the second one") is matched by the router to that question and
//!   returned on that request only. A dictation starting, the request's cancel or its channel
//!   closing withdraws it; another channel's request can never receive it.
//! - **A `say` and a matching reply are said once in 60 seconds** ([`BridgeConfig::dedup_for`]).
//!   A repeated `say`, or a reply that only repeats one, is not said again (the `say` answers
//!   `spoken`: the operator has heard it); a reply that adds to it says only the new words.
//! - **Words are never logged** and never stored: the desktop gets the same ephemeral turn and
//!   `saying` events a spoken reply has, nothing reaches the transcript in SQLite.
//!
//! # Not here yet
//!
//! - A bare "Ghost" with no command after it is answered with one sentence; listening for a
//!   follow-up utterance needs a one-utterance capture the passive loop doesn't have.
//! - "Read the rest" and "repeat that" are the router's (`Input::ReadTheRest`, `Input::Repeat`).

mod controls;
pub mod live;
mod ports;

#[cfg(test)]
mod daemon_tests;
#[cfg(test)]
mod tests;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use async_trait::async_trait;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use tracing::{debug, info};
use zeroize::Zeroizing;

use crate::commands::{AskAnswer, AskError, Outcome, Speech, Voice as Whose};
use crate::mcp::voice_channel::{Ask, AskOutcome, Say, SayOutcome, Voice, VoiceError};

pub use controls::Local;
pub use live::{COMMANDS_SWITCH, enabled};
pub use ports::{Block, Commands, Desk, Floor, Mouth, MouthError, Spoke};

/// Said when the wake heard Ghost's name and nothing after it.
pub const BARE_LINE: &str = "Say Ghost and what to send together.";
/// Said once the microphone is closed by voice.
pub const STOPPED_LINE: &str = "Okay, I've stopped listening. Turn me back on from the tray.";
/// Said when the switch could not be kept.
pub const NOT_STOPPED_LINE: &str = "I couldn't turn listening off. Use the tray.";

/// The bridge's timings.
#[derive(Clone, Copy, Debug)]
pub struct BridgeConfig {
    /// After Ghost's voice stops, how long a spoken wake is still taken as its own echo.
    pub echo_grace: Duration,
    /// How long a `say` or a reply keeps an identical one from being said again.
    pub dedup_for: Duration,
    /// How long something to say waits for a dictation or a session to end.
    pub defer_for: Duration,
    /// How often the desk is looked at while waiting or speaking.
    pub poll: Duration,
}

impl Default for BridgeConfig {
    fn default() -> Self {
        Self {
            echo_grace: Duration::from_millis(1_000),
            dedup_for: Duration::from_secs(60),
            defer_for: Duration::from_secs(600),
            poll: Duration::from_millis(100),
        }
    }
}

/// What [`Bridge::heard`] did with a spoken wake, for the passive loop's log. No words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Heard {
    /// Handed to the router in a task of its own.
    Sent,
    /// One of Ghost's own controls, handled here.
    Control(Local),
    /// Ghost was speaking, or had just stopped: its own voice, let go.
    Echo,
    /// A question is being asked: nothing is its answer until it has been heard.
    NotAddressed,
    /// Only Ghost's name.
    Bare,
}

/// How something waiting to be said ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Said {
    Spoken,
    Silenced,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Asking {
    Idle,
    /// The question is being said: nothing is its answer yet.
    Playing,
    /// Said; the operator's next spoken command is its answer.
    Listening,
}

struct Recent {
    at: Instant,
    words: Vec<String>,
    from_say: bool,
}

struct Inner {
    recent: VecDeque<Recent>,
    asking: Asking,
    desktop: bool,
    /// Desktop entry revokes the previous question, even across a quick exit.
    owner: CancellationToken,
    suspended: bool,
    speaking: bool,
    spoke_at: Option<Instant>,
    /// The playback in progress, cut by "stop speaking".
    current: Option<CancellationToken>,
    /// Bumped by "stop speaking": everything waiting from before is dropped.
    generation: u64,
}

/// The spoken side of commands and the voice channel. Shared as an `Arc`.
pub struct Bridge {
    commands: Arc<dyn Commands>,
    mouth: Arc<dyn Mouth>,
    desk: Arc<dyn Desk>,
    config: BridgeConfig,
    stop: CancellationToken,
    inner: Mutex<Inner>,
    /// One voice at a time, in the order things asked to be said.
    voice: tokio::sync::Mutex<()>,
    /// One question at a time.
    question: tokio::sync::Mutex<()>,
}

impl Bridge {
    pub fn new(
        commands: Arc<dyn Commands>,
        mouth: Arc<dyn Mouth>,
        desk: Arc<dyn Desk>,
        config: BridgeConfig,
        stop: CancellationToken,
    ) -> Arc<Self> {
        Arc::new(Self {
            commands,
            mouth,
            desk,
            config,
            stop,
            inner: Mutex::new(Inner {
                recent: VecDeque::new(),
                asking: Asking::Idle,
                desktop: false,
                owner: CancellationToken::new(),
                suspended: false,
                speaking: false,
                spoke_at: None,
                current: None,
                generation: 0,
            }),
            voice: tokio::sync::Mutex::new(()),
            question: tokio::sync::Mutex::new(()),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Ghost's voice is playing a block now (the passive loop leaves the phase alone then).
    pub fn speaking(&self) -> bool {
        self.lock().speaking
    }

    /// Ghost is speaking, or stopped within the echo grace.
    pub fn own_voice_now(&self) -> bool {
        let inner = self.lock();
        inner.speaking
            || inner
                .spoke_at
                .is_some_and(|t| t.elapsed() < self.config.echo_grace)
    }

    /// Reserve the voice and all follow-up utterances for local navigation.
    /// New announcements wait. A previously spoken question loses its answer.
    pub(crate) fn desktop(&self, active: bool) {
        let mut inner = self.lock();
        inner.desktop = active;
        if active {
            inner.owner.cancel();
            inner.owner = CancellationToken::new();
            inner.suspended = true;
            drop(inner);
            self.silence();
        }
    }

    fn floor(&self) -> Floor {
        if self.lock().desktop {
            Floor::Busy
        } else {
            self.desk.floor()
        }
    }

    /// A spoken wake's words, from the local speech detector only. Returns at once; the
    /// router's work and the speaking happen in tasks of their own.
    pub fn heard(self: &Arc<Self>, words: &str) -> Heard {
        let owner = {
            let inner = self.lock();
            if inner.desktop {
                return Heard::NotAddressed;
            }
            inner.owner.clone()
        };
        let text = words.trim();
        if text.is_empty() || ghost_voice::intents::only_the_name(text) {
            if self.own_voice_now() {
                return Heard::Echo;
            }
            self.spawn_ghost_line(BARE_LINE);
            return Heard::Bare;
        }
        if let Some(control) = controls::local(text) {
            self.silence();
            if control == Local::StopListening {
                let line = if self.desk.stop_listening() {
                    STOPPED_LINE
                } else {
                    NOT_STOPPED_LINE
                };
                self.spawn_ghost_line(line);
            }
            info!("voice bridge: {control:?}");
            return Heard::Control(control);
        }
        if self.own_voice_now() {
            debug!("voice bridge: a wake while Ghost spoke, let go");
            return Heard::Echo;
        }
        if self.lock().asking == Asking::Playing {
            debug!("voice bridge: a wake while a question played, let go");
            return Heard::NotAddressed;
        }
        let this = Arc::clone(self);
        let words = Zeroizing::new(text.to_string());
        tokio::spawn(async move {
            // A router question or thread picker can outlive its speech.
            // Reject a stale answer until a fresh question or picker has
            // actually played. Repeat can replay an unrelated last reply.
            let suspended = this.lock().suspended;
            if suspended {
                use crate::commands::Input;
                let answer = matches!(
                    crate::commands::parse(&words),
                    Input::Choose(_) | Input::Command(_)
                );
                if answer && this.commands.pending() {
                    this.spawn_ghost_line(
                        "That question was interrupted. Say never mind to leave it.",
                    );
                    return;
                }
            }
            if owner.is_cancelled() {
                return;
            }
            let cancel = this.stop.child_token();
            let outcome = this.commands.hear(&words, &cancel).await;
            drop(words);
            debug!(
                "voice bridge: the router answered {:?} ({} lines)",
                outcome.kind,
                outcome.say.len()
            );
            let offers = matches!(
                outcome.kind,
                crate::commands::Kind::Asking | crate::commands::Kind::Choosing
            );
            if this.say_outcome(outcome).await == Said::Spoken && offers {
                let mut inner = this.lock();
                if !owner.is_cancelled() {
                    inner.suspended = false;
                }
            }
        });
        Heard::Sent
    }

    /// Something to say from the router while a call is still running ("Queued on …").
    pub fn notice(self: &Arc<Self>, line: Speech) {
        let this = Arc::clone(self);
        tokio::spawn(async move {
            this.say_outcome(Outcome {
                kind: crate::commands::Kind::Info,
                say: vec![line],
            })
            .await;
        });
    }

    /// "Stop speaking": cut what plays and drop everything waiting from before.
    pub fn silence(&self) {
        let mut inner = self.lock();
        inner.generation = inner.generation.wrapping_add(1);
        if let Some(c) = inner.current.take() {
            c.cancel();
        }
    }

    fn spawn_ghost_line(self: &Arc<Self>, line: &'static str) {
        let this = Arc::clone(self);
        tokio::spawn(async move {
            let cancel = this.stop.child_token();
            let block = Block {
                lines: vec![Speech::ghost(line)],
            };
            this.speak_block(block, &cancel, false).await;
        });
    }

    /// A router outcome, with what a recent `say` already said taken out.
    async fn say_outcome(&self, outcome: Outcome) -> Said {
        let lines = self.dedup_reply(outcome.say);
        if lines.is_empty() {
            return Said::Silenced;
        }
        let cancel = self.stop.child_token();
        self.speak_block(Block { lines }, &cancel, false).await
    }

    // --- deduplication ------------------------------------------------------------------------

    fn prune(&self, inner: &mut Inner) {
        let keep = self.config.dedup_for;
        while inner.recent.front().is_some_and(|r| r.at.elapsed() >= keep) {
            inner.recent.pop_front();
        }
    }

    /// The thread's lines of a reply, less what a `say` within the window already said. Ghost's
    /// own lines are kept as they are. What is kept is remembered for the next `say`.
    fn dedup_reply(&self, lines: Vec<Speech>) -> Vec<Speech> {
        let mut inner = self.lock();
        self.prune(&mut inner);
        let mut out = Vec::with_capacity(lines.len());
        for line in lines {
            if line.voice != Whose::Thread {
                out.push(line);
                continue;
            }
            let mut text = Some(line.text.clone());
            for r in inner.recent.iter().filter(|r| r.from_say) {
                text = text.and_then(|t| controls::after_said(&t, &r.words));
            }
            let Some(text) = text else {
                debug!("voice bridge: a reply line a say had just said, not said again");
                continue;
            };
            inner.recent.push_back(Recent {
                at: Instant::now(),
                words: controls::words(&text),
                from_say: false,
            });
            out.push(Speech {
                voice: line.voice,
                text,
            });
        }
        out
    }

    /// The `say` was said (by a `say` or a reply) within the window: true. Otherwise it is
    /// remembered now and false.
    fn said_recently(&self, text: &str) -> bool {
        let words = controls::words(text);
        let mut inner = self.lock();
        self.prune(&mut inner);
        if inner.recent.iter().any(|r| r.words == words) {
            return true;
        }
        inner.recent.push_back(Recent {
            at: Instant::now(),
            words,
            from_say: true,
        });
        false
    }

    // --- speaking -------------------------------------------------------------------------------

    /// Say `block` when the desk lets Ghost speak, one block at a time. `need_ears`: only when
    /// the microphone is open too (a question).
    async fn speak_block(&self, block: Block, cancel: &CancellationToken, need_ears: bool) -> Said {
        let generation = self.lock().generation;
        let deadline = Instant::now() + self.config.defer_for;
        let _voice = tokio::select! {
            g = self.voice.lock() => g,
            _ = cancel.cancelled() => return Said::Silenced,
        };
        loop {
            if cancel.is_cancelled() || self.lock().generation != generation {
                return Said::Silenced;
            }
            let floor = self.floor();
            if floor == Floor::Free || (!need_ears && floor.speakable()) {
                break;
            }
            if floor == Floor::Gone {
                return Said::Unavailable;
            }
            if Instant::now() >= deadline {
                debug!("voice bridge: waited too long to speak, dropped");
                return Said::Silenced;
            }
            tokio::select! {
                _ = tokio::time::sleep(self.config.poll) => {}
                _ = cancel.cancelled() => return Said::Silenced,
            }
        }
        let play = cancel.child_token();
        {
            let mut inner = self.lock();
            if inner.desktop || inner.generation != generation {
                return Said::Silenced;
            }
            inner.speaking = true;
            inner.current = Some(play.clone());
        }
        let _done = SpeakingDone(self);
        let watch = async {
            loop {
                tokio::time::sleep(self.config.poll).await;
                let floor = self.floor();
                if !floor.speakable() || self.lock().generation != generation {
                    play.cancel();
                    std::future::pending::<()>().await;
                }
            }
        };
        let spoke = tokio::select! {
            r = self.mouth.speak(&block, &play) => r,
            _ = watch => unreachable!("the watch never ends"),
        };
        match spoke {
            Ok(Spoke::Whole) if !play.is_cancelled() => Said::Spoken,
            Ok(_) => Said::Silenced,
            Err(MouthError::Unavailable) => Said::Unavailable,
        }
    }

    // --- the voice channel ------------------------------------------------------------------

    /// A harness's `say`.
    pub async fn say(
        self: &Arc<Self>,
        text: Zeroizing<String>,
        cancel: CancellationToken,
    ) -> Result<SayOutcome, VoiceError> {
        if self.said_recently(&text) {
            debug!("voice bridge: a say said within the window, not said again");
            return Ok(SayOutcome::Spoken);
        }
        let block = Block {
            lines: vec![Speech::thread(text.to_string())],
        };
        drop(text);
        match self.floor() {
            Floor::Gone => Err(VoiceError::Unavailable),
            Floor::Dictating | Floor::Busy => {
                let this = Arc::clone(self);
                tokio::spawn(async move {
                    this.speak_block(block, &cancel, false).await;
                });
                Ok(SayOutcome::Deferred)
            }
            Floor::Free | Floor::NotListening => {
                match self.speak_block(block, &cancel, false).await {
                    Said::Spoken => Ok(SayOutcome::Spoken),
                    Said::Silenced => Ok(SayOutcome::Silenced),
                    Said::Unavailable => Err(VoiceError::Unavailable),
                }
            }
        }
    }

    /// A harness's question: said once the desk is free, then the operator's next spoken
    /// command is its answer, on this request only.
    pub async fn ask(
        self: &Arc<Self>,
        ask: Ask,
        cancel: CancellationToken,
    ) -> Result<AskOutcome, VoiceError> {
        let _one = tokio::select! {
            g = self.question.lock() => g,
            _ = cancel.cancelled() => return Ok(AskOutcome::Cancelled),
        };
        let _asking = AskingDone(self);
        let choices: Vec<String> = ask.choices.iter().map(|c| c.to_string()).collect();
        // The router takes it once it has no other question or choice going. It is marked as
        // playing before the router has it, so no command heard meanwhile becomes its answer.
        let (outcome, mut answer, owner) = loop {
            if cancel.is_cancelled() {
                return Ok(AskOutcome::Cancelled);
            }
            match self.floor() {
                Floor::Gone => return Err(VoiceError::Unavailable),
                Floor::Free => {
                    let owner = {
                        let mut inner = self.lock();
                        if inner.desktop {
                            continue;
                        }
                        inner.asking = Asking::Playing;
                        inner.owner.clone()
                    };
                    match self.commands.ask(&ask.question, &choices) {
                        Ok((outcome, answer)) => break (outcome, answer, owner),
                        Err(AskError::Empty) => return Err(VoiceError::Unavailable),
                        Err(AskError::Busy) => self.lock().asking = Asking::Idle,
                    }
                }
                _ => {}
            }
            tokio::select! {
                _ = tokio::time::sleep(self.config.poll) => {}
                _ = cancel.cancelled() => return Ok(AskOutcome::Cancelled),
            }
        };
        let said = tokio::select! {
            biased;
            _ = owner.cancelled() => Said::Silenced,
            result = self.speak_block(Block { lines: outcome.say }, &cancel, true) => result,
        };
        if said != Said::Spoken {
            // Cut by "stop speaking", a dictation, its cancel or no voice: the harness is told
            // it was cancelled, and nothing more is said for it.
            drop(answer);
            self.withdraw(false);
            return match said {
                Said::Unavailable => Err(VoiceError::Unavailable),
                _ => Ok(AskOutcome::Cancelled),
            };
        }
        {
            let mut inner = self.lock();
            if !owner.is_cancelled() {
                inner.asking = Asking::Listening;
                inner.suspended = false;
            }
        }
        debug!(
            "voice bridge: question from channel {} heard; listening for its answer",
            ask.channel
        );
        let got = loop {
            tokio::select! {
                biased;
                _ = owner.cancelled() => break None,
                a = &mut answer => break a.ok(),
                _ = cancel.cancelled() => break None,
                _ = tokio::time::sleep(self.config.poll) => {
                    if self.floor() == Floor::Dictating {
                        break None;
                    }
                }
            }
        };
        match got {
            Some(AskAnswer::Answer(words)) => Ok(AskOutcome::Answer(Zeroizing::new(words))),
            Some(AskAnswer::Choice(words)) => {
                let said = controls::words(&words);
                Ok(
                    match ask.choices.iter().position(|c| controls::words(c) == said) {
                        Some(i) => AskOutcome::Choice(i),
                        None => AskOutcome::Answer(Zeroizing::new(words)),
                    },
                )
            }
            Some(AskAnswer::Cancelled) => Ok(AskOutcome::Cancelled),
            None => {
                drop(answer);
                let dictating = self.floor() == Floor::Dictating;
                // Withdrawn by its asker: say so. By a dictation: say nothing.
                self.withdraw(!dictating && !owner.is_cancelled());
                Ok(AskOutcome::Cancelled)
            }
        }
    }

    /// Leave the router's question whose receiver is gone; say the router's line only when
    /// asked to and the desk is free for it now.
    fn withdraw(self: &Arc<Self>, say: bool) {
        let Some(outcome) = self.commands.withdraw_closed() else {
            return;
        };
        if !say || !self.floor().speakable() {
            return;
        }
        // A task of its own, under Ghost's token: the question's request has ended. Its line is
        // Ghost's ("T3 Code withdrew its question."), never the question's words.
        let this = Arc::clone(self);
        tokio::spawn(async move {
            let cancel = this.stop.child_token();
            this.speak_block(Block { lines: outcome.say }, &cancel, false)
                .await;
        });
    }
}

struct SpeakingDone<'a>(&'a Bridge);

impl Drop for SpeakingDone<'_> {
    fn drop(&mut self) {
        let mut inner = self.0.lock();
        inner.speaking = false;
        inner.spoke_at = Some(Instant::now());
        inner.current = None;
    }
}

struct AskingDone<'a>(&'a Bridge);

impl Drop for AskingDone<'_> {
    fn drop(&mut self) {
        self.0.lock().asking = Asking::Idle;
    }
}

/// The voice channel's speech side, over the bridge.
pub struct BridgeVoice(pub Arc<Bridge>);

#[async_trait]
impl Voice for BridgeVoice {
    async fn say(&self, say: Say, cancel: CancellationToken) -> Result<SayOutcome, VoiceError> {
        self.0.say(say.text, cancel).await
    }

    async fn ask(&self, ask: Ask, cancel: CancellationToken) -> Result<AskOutcome, VoiceError> {
        self.0.ask(ask, cancel).await
    }
}
