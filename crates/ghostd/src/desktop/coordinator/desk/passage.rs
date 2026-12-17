//! Natural drafts and exact quotations have different boundaries. Explicit
//! literal capture stays in dictation.rs. In a draft, an endpoint can start
//! a fresh desktop request. Only the confirmed text span goes to Compose.
use super::*;
use seat::{Compose, FieldRef, TypedText};
use serde_json::json;
use std::sync::LazyLock;

pub(super) struct Passage {
    window: u64,
    generation: u64,
    field: FieldRef,
    token: Option<u64>,
    text: TypedText,
    committed: u32,
    last_input: u64,
    failure: Option<&'static str>,
    /// Active speech cancels this deadline. A quiet, final revision can
    /// commit its last provisional word without ending draft mode.
    quiet_since: Option<Instant>,
    settled: bool,
    continued: bool,
    /// When the last piece ended: the pause before the next one.
    ended: Option<Instant>,
}

/// What the endpoint did with the words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Endpoint {
    /// Written, or the writing ended; nothing else to do.
    Consumed,
    /// Not the passage's: hand the words to normal routing.
    Route,
    /// The local Stop.
    Stop,
}

const QUIET: Duration = Duration::from_secs(2);
pub(super) const UNCONFIRMED: &str =
    "I couldn't confirm the correction. I stopped writing and left the text unsent.";
const MOVED: &str = "The text box changed. I stopped writing.";
const FAILED: &str = "I couldn't verify the last part of the text. I didn't repeat it.";

fn replacement(words: &str) -> Option<&str> {
    static REPLACE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
        r"(?i)^(?:please )?replace (?:the |my |these |this )?(?:notes?|text|draft|message|contents?) with\s+(.+)$"
    ).unwrap()
    });
    Some(REPLACE.captures(words)?.get(1)?.as_str())
}

fn join(left: &str, right: &str) -> String {
    if left.is_empty() {
        right.into()
    } else if right.is_empty() {
        left.into()
    } else {
        // A VAD endpoint often supplies a full stop in the middle of a
        // clause. Rejoin only lowercase continuations in a natural draft.
        let left = if matches!(
            right.split_whitespace().next(),
            Some("to" | "and" | "with" | "for" | "because" | "that" | "which" | "actually")
        ) {
            left.strip_suffix('.').unwrap_or(left)
        } else {
            left
        };
        format!("{left} {right}")
    }
}

#[cfg(test)]
/// The rig's fixture engine: a confident engine's answer to whether a
/// sentence of the rig's fixture speech opens a passage to be written.
pub(in crate::desktop::coordinator) fn fixture_intro(words: &str) -> bool {
    let plain = normal(words);
    [
        "going to write",
        "going to dictate",
        "want to write",
        "jot down for me",
        "words i say next",
        "what i want you to put",
        "let me dictate",
    ]
    .iter()
    .any(|p| plain.contains(p))
}

impl Passage {
    fn current(&self, controls: &dyn Controls) -> bool {
        self.failure.is_none()
            && controls.world().is_some_and(|d| {
                d.generation == self.generation
                    && d.focused == Some(self.window)
                    && d.field.is_some_and(|f| {
                        !f.protected
                            && f.surface == self.field.surface
                            && f.window.or(d.focused) == d.focused
                    })
            })
    }

    async fn begin(controls: &mut dyn Controls, replacing: bool) -> Result<Self, &'static str> {
        let (window, field) = work::field(controls, None).await?.ok_or(MOVED)?;
        let d = controls.world().ok_or(MOVED)?;
        if replacing {
            let done = act(
                controls,
                Request::Keys {
                    window: seat::WindowTarget::Id(window),
                    chord: world::Chord::SelectAll,
                },
            )
            .await?;
            if done.outcome != Outcome::Verified {
                return Err("I couldn't select the text to replace.");
            }
        }
        let start = journal::compose(controls, Compose::Begin(field)).await?;
        let token = if !start.inline
            && start.ended
            && !start.moved
            && start.token == 0
            && start.input_ns == 0
            && start.committed == 0
            && start.provisional == 0
            && start.field.is_none_or(|f| f == field)
        {
            // No IME support and no input. Accumulate for a single Type at
            // the end. Once a live token exists, never fall back to Type.
            None
        } else if !start.ended && start.field == Some(field) && start.token != 0 {
            Some(start.token)
        } else {
            return Err(MOVED);
        };
        Ok(Self {
            window,
            generation: d.generation,
            field,
            token,
            text: TypedText::default(),
            committed: 0,
            last_input: 0,
            failure: None,
            quiet_since: None,
            settled: false,
            continued: false,
            ended: None,
        })
    }

    async fn update(
        &mut self,
        controls: &mut dyn Controls,
        stable: &str,
        tail: &str,
        pause: bool,
    ) -> Result<(), &'static str> {
        if !self.current(controls) {
            return Err(MOVED);
        }
        if self.settled {
            // Fresh composition, still in the very same editor. The last
            // segment is committed and must never be submitted again.
            let next = Self::begin(controls, false).await?;
            if (self.window, self.generation, self.field)
                != (next.window, next.generation, next.field)
            {
                return Err(MOVED);
            }
            // The silence before the next words is measured from the last
            // piece, not from the new composition.
            let ended = self.ended;
            *self = next;
            self.ended = ended;
            self.continued = true;
        }
        self.quiet_since = None;
        let words = join(&self.text.0, stable);
        if words.len() + tail.len() > 4000
            || words.chars().chain(tail.chars()).any(char::is_control)
        {
            return Err("I reached the text box limit. I stopped writing.");
        }
        if let Some(token) = self.token {
            let reply = journal::compose(
                controls,
                Compose::Heard(seat::Heard {
                    stable: TypedText(words.clone()),
                    tail: TypedText(tail.into()),
                    pause,
                }),
            )
            .await?;
            if reply.moved || reply.ended || reply.token != token || reply.field != Some(self.field)
            {
                return Err(MOVED);
            }
            self.committed = reply.committed;
            self.last_input = reply.input_ns;
        }
        if pause {
            self.text = TypedText(words);
            if !self.text.0.is_empty() {
                self.quiet_since = Some(Instant::now());
            }
        }
        Ok(())
    }
}

impl Desk {
    /// Focus can move during the silence between two requests. Retire the
    /// old editor without waiting for somebody to speak into the next one.
    pub(super) async fn retire_moved_passage(
        &mut self,
        controls: &mut dyn Controls,
    ) -> Option<(Instant, Reply)> {
        let mut p = self.passage.take()?;
        let moved = Instant::now();
        if p.current(controls) {
            let Some(at) = p.quiet_since.filter(|at| at.elapsed() >= QUIET) else {
                self.passage = Some(p);
                return None;
            };
            // No transcript is retained for the fallback Type receipt.
            let heard = Utterance {
                words: Default::default(),
                began: at,
                endpoint: at,
                recognized: at,
            };
            match self.close_passage(controls, &p, &heard).await {
                Ok(()) => {
                    p.settled = true;
                    p.token = None;
                    p.text = TypedText::default();
                    p.quiet_since = None;
                    self.passage = Some(p);
                    return None;
                }
                Err(line) => p.failure = Some(line),
            }
        } else if p.settled && p.failure.is_none() {
            // Nothing provisional remained when the person moved on.
            return None;
        }
        let line = p.failure.unwrap_or(MOVED);
        self.draft = None;
        if p.token.is_some() && line != UNCONFIRMED {
            let _ = journal::compose(controls, Compose::Cancel).await;
        }
        if let Some(traces) = &self.traces {
            let _ = traces.send(Trace {
                kind: "compose",
                outcome: Some(Outcome::Refused),
                count: p.committed,
                said: line.into(),
                feedback_ns: now_ns(),
                ..Default::default()
            });
        }
        Some((moved, Reply::classified(line, Kind::Note)))
    }

    /// Report progress for silent draft endpoints too. The field receipt
    /// describes a change in this passage, not completion of the whole task.
    pub(super) fn passage_progress(&mut self, heard: &Utterance, error: Option<&str>) {
        let decided = self.decided.take();
        let Some(traces) = &self.traces else { return };
        let mut trace = Trace {
            kind: "compose",
            endpoint_ns: mono(heard.endpoint),
            final_ns: mono(heard.recognized),
            understand_ns: decided.map_or(0, |d| d.at_ns),
            jev: decided
                .map(|d| vec![format!("writing={:?} by={:?}", d.meaning, d.by)])
                .unwrap_or_default(),
            feedback_ns: now_ns(),
            ..Default::default()
        };
        if let Some(line) = error {
            trace.said = line.into();
            trace.outcome = Some(Outcome::Refused);
        } else if let Some(p) = &self.passage {
            trace.count = p.committed;
            if p.last_input >= mono(heard.began) {
                trace.input_ns = p.last_input;
            }
        }
        let _ = traces.send(trace);
    }

    /// Whether this sentence introduces a passage to be written next.
    async fn passage_kind(&self, words: &str, d: &world::Desktop) -> Option<String> {
        let make = || self.observation(d.serial, u64::MAX);
        let criteria = json!({"intro":"The speaker is introducing a passage they will speak NEXT to be written in a text box, for example announcing what they are about to write. This sentence itself supplies no content.",
            "request":"All other speech, including requests containing the text to write, literal text, descriptions, commands and ordinary conversation."});
        make().select(self.jev.as_deref()?,json!({"words":words,"in_draft":false,"field":d.field.is_some()}),
            "passage","Decide whether this is dictation or a desktop request. A short standalone editing, window or delivery command after a complete passage is a desktop request. Quoted sentences and directions to a recipient remain message content.",criteria,make).await
    }

    pub(super) async fn passage_partial(
        &mut self,
        controls: &mut dyn Controls,
        stable: &str,
        tail: &str,
    ) -> bool {
        let Some(p) = self.passage.as_mut() else {
            return false;
        };
        // Only the first segment is unconditionally content. Later speech
        // remains provisional until the end-of-utterance decision.
        let all = join(stable, tail);
        let (stable, tail) = if !p.continued
            && !p.settled
            && p.text.0.is_empty()
            && !hear::immediate(&all)
            && !dictation::finish(&all)
        {
            (stable, tail)
        } else {
            ("", all.as_str())
        };
        if p.failure.is_none()
            && let Err(line) = p.update(controls, stable, tail, false).await
        {
            p.failure = Some(line);
        }
        true
    }

    async fn close_passage(
        &mut self,
        controls: &mut dyn Controls,
        p: &Passage,
        heard: &Utterance,
    ) -> Result<(), &'static str> {
        if !p.current(controls) {
            return Err(MOVED);
        }
        if let Some(token) = p.token {
            let done = journal::compose(controls, Compose::Finish).await?;
            if !done.ended || done.moved || done.token != token {
                return Err(MOVED);
            }
            if p.text.0.is_empty() {
                return Ok(());
            }
            let typed = done
                .typed
                .filter(|r| r.generation == p.generation && r.field == p.field && r.nonempty)
                .ok_or(FAILED)?;
            let cleaned = crate::dictation::cleanup::live(&p.text.0);
            let mut draft = dictation::Draft::new(typed, &cleaned);
            draft.window = Some(p.window);
            self.draft = Some(draft);
            self.readback = Some(fingerprint(&cleaned));
        } else if !p.text.0.is_empty() {
            let cleaned = crate::dictation::cleanup::live(&p.text.0);
            let step = queue::Bound::action(
                super::super::skills::Operation::Type,
                &cleaned,
                "",
                super::super::skills::Evidence::Literal,
            );
            let (_, trace) = self
                .run_reviewed(
                    controls,
                    Task::Type(TypedText(cleaned.to_string())),
                    heard,
                    Some(&step),
                )
                .await;
            if !trace.completed() {
                return Err(FAILED);
            }
        }
        Ok(())
    }

    /// Consumed keeps the endpoint. Route hands only a new request back to
    /// normal routing, never a piece that was passed to the editor.
    pub(super) async fn passage_endpoint(
        &mut self,
        controls: &mut dyn Controls,
        heard: &Utterance,
    ) -> Result<Endpoint, &'static str> {
        let words = heard.words.trim();
        if hear::immediate(words) && !dictation::finish(words) {
            if self.passage.take().is_some() {
                controls.cancel();
                let _ = journal::compose(controls, Compose::Cancel).await;
            }
            return Ok(Endpoint::Route);
        }
        let Some(mut p) = self.passage.take() else {
            if dictation::opening(words).is_some() || !intent::addressed(words) {
                return Ok(Endpoint::Route);
            }
            // A worker started again has no model yet: wait for it, briefly.
            let desktop = match controls.world() {
                Some(d) => Some(d),
                None => controls.ready(Duration::from_secs(3)).await,
            };
            let Some(d) =
                desktop.filter(|d| d.focused.is_some() && !d.field.is_some_and(|f| f.protected))
            else {
                return Ok(Endpoint::Route);
            };
            let payload = replacement(words);
            if payload.is_none()
                && (words.split_whitespace().count() < 6
                    || fast(words).is_some()
                    || self.passage_kind(words, &d).await.as_deref() != Some("intro"))
            {
                return Ok(Endpoint::Route);
            }
            if !controls.world().is_some_and(|now| {
                now.generation == d.generation && now.focused == d.focused && now.field == d.field
            }) {
                return Err(MOVED);
            }
            self.draft = None;
            let mut p = Passage::begin(controls, payload.is_some()).await?;
            if let Some(text) = payload {
                p.update(controls, text, "", true).await?;
            }
            p.ended = Some(heard.endpoint);
            self.passage = Some(p);
            return Ok(Endpoint::Consumed);
        };
        if !p.current(controls) {
            return Err(p.failure.unwrap_or(MOVED));
        }
        // The first words after the opening were already shown as content
        // while spoken; only a whole control can end the passage there.
        let fresh = !p.settled && !p.continued && p.text.0.is_empty();
        let meaning = if fresh {
            if dictation::finish(words) {
                control::Meaning::Finish
            } else {
                control::Meaning::Text
            }
        } else {
            let said = control::Said {
                words,
                written: &p.text.0,
                pause: p.ended.map(|at| heard.began.saturating_duration_since(at)),
                literal: false,
                named_before: false,
            };
            let decided = self.writing(controls.world(), &said).await;
            self.decided = Some(decided);
            decided.meaning
        };
        match meaning {
            control::Meaning::Text => {
                self.draft = None;
                p.update(controls, words, "", true).await?;
                p.ended = Some(heard.endpoint);
                self.passage = Some(p);
                Ok(Endpoint::Consumed)
            }
            control::Meaning::Finish | control::Meaning::Request => {
                // Withdraw the provisional words of the control or request.
                if !p.settled {
                    p.update(controls, "", "", true).await?;
                    self.close_passage(controls, &p, heard).await?;
                }
                Ok(if meaning == control::Meaning::Finish {
                    Endpoint::Consumed
                } else {
                    Endpoint::Route
                })
            }
            control::Meaning::Cancel | control::Meaning::Stop => {
                // Drop what is provisional. Committed text stays: there is no undo.
                if p.token.is_some() && !p.settled {
                    let _ = journal::compose(controls, Compose::Cancel).await;
                }
                self.draft = None;
                Ok(if meaning == control::Meaning::Stop {
                    Endpoint::Stop
                } else {
                    Endpoint::Consumed
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Seat, heard};
    use super::*;
    use seat::Composed;

    fn editor() -> (Seat, FieldRef) {
        let mut seat = Seat::default();
        let field = FieldRef {
            surface: 11,
            protected: false,
        };
        seat.desktop = Some(Arc::new(world::Desktop {
            focused: Some(7),
            generation: 1,
            field: Some(world::FocusedField {
                surface: 11,
                window: Some(7),
                ..Default::default()
            }),
            ..Default::default()
        }));
        (seat, field)
    }
    #[tokio::test(start_paused = true)]
    async fn provisional_words_are_data_and_only_finish_supplies_a_send_receipt() {
        let (mut seat, field) = editor();
        let mut desk = Desk::new(None);
        let report = Composed {
            token: 13,
            field: Some(field),
            inline: true,
            ..Default::default()
        };
        let typed = seat::Typed {
            field,
            serial: 10,
            generation: 1,
            nonempty: true,
        };
        for i in 0..5 {
            seat.script.push_back(Some(SeatReply::Composed(if i == 4 {
                Composed {
                    ended: true,
                    typed: Some(typed),
                    ..report
                }
            } else {
                report
            })));
        }
        desk.passage = Some(Passage::begin(&mut seat, false).await.unwrap());
        assert!(desk.passage_partial(&mut seat, "please", "send").await);
        assert_eq!(
            desk.passage_endpoint(&mut seat, &heard("Please send this now."))
                .await,
            Ok(Endpoint::Consumed)
        );
        assert!(desk.draft.is_none());
        assert_eq!(
            desk.passage_endpoint(&mut seat, &heard("Ghost, stop dictating."))
                .await,
            Ok(Endpoint::Consumed)
        );
        assert_eq!(desk.draft.unwrap().typed, typed);
        assert!(seat.typed.is_empty());
        assert!(seat.presses.lock().unwrap().is_empty());
        let journal = seat
            .memory()
            .unwrap()
            .store()
            .unwrap()
            .desktop_journal(8)
            .unwrap();
        assert_eq!(journal.len(), 6);
        assert_eq!(
            journal[0].outcome,
            ghost_core::desktop_memory::Outcome::Done
        );
        assert_eq!(
            journal[0].verified,
            ghost_core::desktop_memory::Verified::Receipt
        );
        assert!(!format!("{journal:?}").contains("Please send"));
    }
    #[tokio::test(start_paused = true)]
    async fn quiet_finishes_the_held_word_once_and_more_content_starts_a_new_segment() {
        let (mut seat, field) = editor();
        let mut desk = Desk::new(None);
        for token in [12, 13] {
            let report = Composed {
                token,
                field: Some(field),
                inline: true,
                ..Default::default()
            };
            let typed = seat::Typed {
                field,
                serial: 5,
                generation: 1,
                nonempty: true,
            };
            for event in [
                report,
                report,
                Composed {
                    ended: true,
                    typed: Some(typed),
                    ..report
                },
            ] {
                seat.script.push_back(Some(SeatReply::Composed(event)));
            }
        }
        desk.passage = Some(Passage::begin(&mut seat, false).await.unwrap());
        for words in ["Send that file.", "Tomorrow afternoon."] {
            assert_eq!(
                desk.passage_endpoint(&mut seat, &heard(words)).await,
                Ok(Endpoint::Consumed),
                "{words}"
            );
            assert!(desk.draft.is_none());
            assert!(desk.retire_moved_passage(&mut seat).await.is_none());
            tokio::time::advance(QUIET).await;
            assert!(desk.retire_moved_passage(&mut seat).await.is_none());
            assert!(desk.draft.is_some());
            assert!(desk.passage.as_ref().unwrap().settled);
            assert!(desk.retire_moved_passage(&mut seat).await.is_none());
        }
        assert_eq!(
            desk.passage_endpoint(&mut seat, &heard("Send it now."))
                .await,
            Ok(Endpoint::Route)
        );
        assert!(desk.passage.is_none());
        assert!(desk.draft.is_some());
        assert!(seat.script.is_empty());
        assert_eq!(seat.inputs, 6);
        assert!(seat.presses.lock().unwrap().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn a_correction_that_was_not_confirmed_never_retries_or_grants_a_send() {
        for partial in [false, true] {
            let (mut seat, field) = editor();
            let mut desk = Desk::new(None);
            let began = Composed {
                token: 13,
                field: Some(field),
                inline: true,
                ..Default::default()
            };
            for state in [
                began,
                Composed {
                    ended: true,
                    unconfirmed: true,
                    ..began
                },
            ] {
                seat.script.push_back(Some(SeatReply::Composed(state)));
            }
            desk.passage = Some(Passage::begin(&mut seat, false).await.unwrap());
            if partial {
                assert!(desk.passage_partial(&mut seat, "actually", "Friday").await);
                let (_, reply) = desk.retire_moved_passage(&mut seat).await.unwrap();
                assert_eq!(reply.line, UNCONFIRMED);
                assert!(matches!(reply.kind, Kind::Note));
            } else {
                assert_eq!(
                    desk.passage_endpoint(&mut seat, &heard("Actually Friday."))
                        .await,
                    Err(UNCONFIRMED)
                );
            }
            assert!(desk.draft.is_none() && desk.passage.is_none());
            assert_eq!(seat.inputs, 2);
            let log = seat
                .memory()
                .unwrap()
                .store()
                .unwrap()
                .desktop_journal(4)
                .unwrap();
            assert_eq!(
                log[0].outcome,
                ghost_core::desktop_memory::Outcome::Uncertain
            );
            assert!(!format!("{log:?}").contains("Friday"));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn only_an_unsupported_editor_can_fall_back_to_one_insert() {
        for (moved, provisional, fallback) in
            [(false, 0, true), (true, 0, false), (false, 2, false)]
        {
            let (mut seat, field) = editor();
            seat.script.push_back(Some(SeatReply::Composed(Composed {
                field: Some(field),
                ended: true,
                moved,
                provisional,
                ..Default::default()
            })));
            let begin = Passage::begin(&mut seat, false).await;
            assert_eq!(
                begin.is_ok_and(|p| p.token.is_none()),
                fallback,
                "moved={moved} provisional={provisional}"
            );
            assert!(seat.typed.is_empty());
        }
    }

    #[tokio::test(start_paused = true)]
    async fn focus_loss_abandons_revisions_instead_of_retyping() {
        let (mut seat, field) = editor();
        seat.script.push_back(Some(SeatReply::Composed(Composed {
            token: 13,
            field: Some(field),
            ..Default::default()
        })));
        let mut desk = Desk::new(None);
        desk.passage = Some(Passage::begin(&mut seat, false).await.unwrap());
        Arc::make_mut(seat.desktop.as_mut().unwrap()).focused = Some(8);
        assert_eq!(
            desk.passage_endpoint(&mut seat, &heard("Click Send")).await,
            Err(MOVED)
        );
        assert!(seat.typed.is_empty());
        assert!(desk.passage.is_none());
        assert!(desk.draft.is_none());
        assert_eq!(seat.inputs, 1);
    }
    #[tokio::test(start_paused = true)]
    async fn a_changed_editor_between_requests_does_not_consume_the_next_request() {
        let (mut seat, field) = editor();
        let mut desk = Desk::new(None);
        let report = Composed {
            token: 13,
            field: Some(field),
            inline: true,
            ..Default::default()
        };
        for moved in [false, false, true] {
            seat.script.push_back(Some(SeatReply::Composed(Composed {
                moved,
                ended: moved,
                ..report
            })));
        }
        desk.passage = Some(Passage::begin(&mut seat, false).await.unwrap());
        assert_eq!(
            desk.passage_endpoint(&mut seat, &heard("Tomorrow.")).await,
            Ok(Endpoint::Consumed)
        );
        assert!(desk.retire_moved_passage(&mut seat).await.is_none());
        Arc::make_mut(seat.desktop.as_mut().unwrap()).focused = Some(8);
        let (_, reply) = desk.retire_moved_passage(&mut seat).await.unwrap();
        assert_eq!(reply.line, MOVED);
        assert!(desk.retire_moved_passage(&mut seat).await.is_none());
        assert_eq!(
            desk.passage_endpoint(&mut seat, &heard("Reply to Sam."))
                .await,
            Ok(Endpoint::Route)
        );
        assert!(seat.typed.is_empty());
        assert!(desk.draft.is_none());
        assert!(seat.script.is_empty());
    }

    #[test]
    fn a_correction_can_span_sentences_but_cannot_invent_a_time() {
        let text = join("Schedule it for Thursday.", "Actually Friday.");
        assert_eq!(
            &*crate::dictation::cleanup::live(&text),
            "Schedule it for Friday."
        );
        let text = join("Um, uh.", "Confirm the budget review for new.");
        assert!(crate::dictation::cleanup::live(&text).ends_with("for new."));
    }

    /// While a draft is being written, what the person meant decides each
    /// utterance after the first: the engine when it is sure, else the
    /// local rule. A control or request is withdrawn before it is committed.
    #[tokio::test(start_paused = true)]
    async fn each_utterance_in_a_draft_is_judged_for_what_it_means() {
        use control::Meaning::*;
        for (words, pause, answer, want, meaning) in [
            ("Go stop dictating.", 1.5, None, Endpoint::Consumed, Finish),
            ("Stop dictating.", 1.5, None, Endpoint::Consumed, Finish),
            ("Okay, that's all.", 1.2, None, Endpoint::Consumed, Finish),
            ("Open Files.", 1.6, None, Endpoint::Route, Request),
            (
                "Save it as heating.",
                1.6,
                Some(("request", 0.9)),
                Endpoint::Route,
                Request,
            ),
            ("Stapen!", 1.5, Some(("stop", 0.8)), Endpoint::Stop, Stop),
            (
                "Ghost, throw all of that away.",
                1.3,
                Some(("cancel", 0.9)),
                Endpoint::Consumed,
                Cancel,
            ),
            (
                "I told him to stop dictating terms.",
                0.4,
                None,
                Endpoint::Consumed,
                Text,
            ),
            ("Stapen!", 1.5, None, Endpoint::Consumed, Text),
        ] {
            let label = format!("{words:?} after {pause} s, engine {answer:?}");
            let (mut seat, field) = editor();
            let jev = answer.map(|a| super::super::control::tests::engine(Some(a), 90));
            let mut desk = Desk::new(jev.clone().map(|j| j as Arc<dyn Jev>));
            let report = Composed {
                token: 13,
                field: Some(field),
                inline: true,
                ..Default::default()
            };
            let typed = seat::Typed {
                field,
                serial: 10,
                generation: 1,
                nonempty: true,
            };
            let finished = Composed {
                ended: true,
                typed: Some(typed),
                ..report
            };
            let tail: &[Composed] = match meaning {
                Finish | Request => &[report, finished],
                Stop | Cancel => &[Composed {
                    ended: true,
                    ..report
                }],
                Text => &[report],
            };
            for r in [report, report].iter().chain(tail) {
                seat.script.push_back(Some(SeatReply::Composed(*r)));
            }
            desk.passage = Some(Passage::begin(&mut seat, false).await.unwrap());
            assert_eq!(
                desk.passage_endpoint(
                    &mut seat,
                    &heard("Meet Alex at noon to review the checklist.")
                )
                .await,
                Ok(Endpoint::Consumed),
                "{label}"
            );
            tokio::time::advance(Duration::from_secs_f64(pause)).await;
            let got = desk.passage_endpoint(&mut seat, &heard(words)).await;
            assert_eq!(got, Ok(want), "{label}");
            assert_eq!(desk.decided.map(|d| d.meaning), Some(meaning), "{label}");
            assert!(
                seat.script.is_empty(),
                "{label}: {} replies left",
                seat.script.len()
            );
            match meaning {
                Text => {
                    let p = desk.passage.as_ref().expect("still writing");
                    assert!(p.text.0.ends_with(words), "{label}");
                }
                Finish | Request => {
                    assert!(desk.passage.is_none(), "{label}");
                    assert_eq!(desk.draft.as_ref().map(|d| d.typed), Some(typed), "{label}");
                }
                Stop | Cancel => {
                    assert!(desk.passage.is_none() && desk.draft.is_none(), "{label}");
                }
            }
            // The state sent holds the utterance, never the written text.
            if let Some(jev) = jev {
                let states = jev.states.lock().unwrap();
                assert_eq!(states.len(), 1, "{label}");
                assert_eq!(states[0]["words"], words, "{label}");
                assert!(!states[0].to_string().contains("Alex"), "{label}");
            }
            assert!(seat.presses.lock().unwrap().is_empty(), "{label}");
        }
    }

    /// After a quiet commit the next words start a new composition while
    /// they are spoken. The pause before them still counts, so a request
    /// after the quiet is a request, not more text (fleet check, offline).
    #[tokio::test(start_paused = true)]
    async fn the_pause_survives_a_new_composition_after_a_quiet_commit() {
        let (mut seat, field) = editor();
        let mut desk = Desk::new(None);
        let typed = seat::Typed {
            field,
            serial: 5,
            generation: 1,
            nonempty: true,
        };
        let (first, second) = [12, 13]
            .map(|token| Composed {
                token,
                field: Some(field),
                inline: true,
                ..Default::default()
            })
            .into();
        let done = |r: Composed| Composed {
            ended: true,
            typed: Some(typed),
            ..r
        };
        for r in [
            first,
            first,
            done(first),
            second,
            second,
            second,
            done(second),
        ] {
            seat.script.push_back(Some(SeatReply::Composed(r)));
        }
        desk.passage = Some(Passage::begin(&mut seat, false).await.unwrap());
        assert_eq!(
            desk.passage_endpoint(&mut seat, &heard("Meet Alex at noon."))
                .await,
            Ok(Endpoint::Consumed)
        );
        tokio::time::advance(QUIET).await;
        assert!(desk.retire_moved_passage(&mut seat).await.is_none());
        assert!(desk.passage.as_ref().unwrap().settled);
        assert!(desk.passage_partial(&mut seat, "", "Open").await);
        assert_eq!(
            desk.passage_endpoint(&mut seat, &heard("Open Files."))
                .await,
            Ok(Endpoint::Route)
        );
        assert_eq!(
            desk.decided.map(|d| d.meaning),
            Some(control::Meaning::Request)
        );
        assert!(desk.passage.is_none());
        assert!(seat.script.is_empty(), "{} replies left", seat.script.len());
    }

    /// A protected field never sends a word to the engine.
    #[tokio::test(start_paused = true)]
    async fn nothing_is_sent_for_a_protected_field() {
        let mut seat = Seat::default();
        seat.desktop = Some(Arc::new(world::Desktop {
            focused: Some(7),
            generation: 1,
            field: Some(world::FocusedField {
                surface: 11,
                window: Some(7),
                protected: true,
                ..Default::default()
            }),
            ..Default::default()
        }));
        let jev = super::super::control::tests::engine(Some(("stop", 0.9)), 90);
        let desk = Desk::new(Some(jev.clone()));
        for words in ["Stapen!", "Go stop dictating.", "Hello there."] {
            let said = control::Said {
                words,
                written: "a secret",
                pause: Some(Duration::from_secs(2)),
                literal: false,
                named_before: false,
            };
            let d = desk.writing(seat.world(), &said).await;
            assert_eq!(d.by, control::By::Private, "{words}");
        }
        assert!(jev.states.lock().unwrap().is_empty());
    }

    #[tokio::test]
    #[ignore = "live Jev, synthetic speech and text field only"]
    async fn fixture_draft_boundaries() {
        // The ends of a draft are measured with the writing decision
        // (control_tests.rs); this asks only whether a passage begins.
        let (seat, _) = editor();
        let jev = decide::client(Some(&std::env::var("TYPESAFE_API_KEY").unwrap()), None).unwrap();
        let desk = Desk::new(Some(jev.into()));
        let mut errors = vec![];
        for (words, want) in [
            (
                "I'm going to dictate what I want you to put in the text box",
                "intro",
            ),
            ("Here's what I want you to jot down for me", "intro"),
            ("Can you put the words I say next in this field?", "intro"),
            (
                "I'm going to write a short note about the heating.",
                "intro",
            ),
            (
                "Let's open our text editor, create a new document and write down the first 42 digits of pi.",
                "request",
            ),
        ] {
            let got = desk
                .passage_kind(words, seat.desktop.as_deref().unwrap())
                .await;
            if got.as_deref() != Some(want) {
                errors.push((words, want, got));
            }
        }
        assert!(errors.is_empty(), "{errors:?}");
    }
}
